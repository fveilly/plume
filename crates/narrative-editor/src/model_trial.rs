use crate::{
    ChapterBinding, Editor, EditorialTurn, Error, PassageConnection, Result,
    editorial_review::{
        Dispatch, EditorialScope, dependency_of, dispatch, prepare, resolve, simulated_review,
    },
    passage_revision::{EncodedRevision, INSERT_INSTRUCTIONS, INSTRUCTIONS},
};
use narrative_core::{ByteRange, ContentHash};
use narrative_project::{Project, authoring::FormatVersion, utf16_source_offset};
use narrative_providers::{
    Attempt, EditorialRequest, EvidenceRole, Outcome as AttemptOutcome, RequestEvidence, Route,
};
use narrative_workflows::{
    editorial_review::{Assessment, EditorialReview, Grounding, RUBRIC_VERSION, Target},
    model_trial::{Configuration, Frozen, FrozenReview, ModelTrial, Outcome, Task},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// The end of a scene a continuation reads, in bytes.
const CONTINUE_EXCERPT_BYTES: usize = 6_000;
const MAX_INSTRUCTION_CHARS: usize = 4_000;

/// Operations on blind comparisons of one frozen request across settings.
/// Creating a comparison and running it go through the AI connection.
#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelTrialRequest {
    /// Adds settings to run on the comparison's frozen request.
    Add {
        id: Uuid,
        configurations: Vec<Configuration>,
        #[serde(default)]
        repeat: bool,
    },
    Decide {
        id: Uuid,
        chosen: usize,
        #[serde(default)]
        notes: String,
    },
    Show {
        id: Uuid,
    },
    /// Every comparison of the book, or those of one chapter.
    List {
        #[serde(default)]
        document_id: Option<Uuid>,
    },
    Delete {
        id: Uuid,
    },
}

/// What a new comparison asks every model to do.
#[derive(Debug, Deserialize)]
#[serde(tag = "task", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrialSource {
    Review {
        turn: EditorialTurn,
    },
    /// Rewrite the selected passage.
    Replace {
        binding: ChapterBinding,
        scope: EditorialScope,
        instruction: String,
    },
    /// Write what follows the end of a scene.
    Continue {
        binding: ChapterBinding,
        scene_id: Uuid,
        #[serde(default)]
        instruction: String,
    },
    Insert {
        binding: ChapterBinding,
        scene_id: Option<Uuid>,
        offset_utf16: usize,
        #[serde(default)]
        instruction: String,
    },
}

impl TrialSource {
    pub fn task(&self) -> Task {
        match self {
            Self::Review { .. } => Task::Review,
            Self::Replace { .. } => Task::Replace,
            Self::Continue { .. } => Task::Continue,
            Self::Insert { .. } => Task::Insert,
        }
    }
}

/// What one run of a comparison would send, for the author's approval.
#[derive(Serialize)]
pub struct TrialRunPreview {
    run_id: Uuid,
    approval: ContentHash,
    prompt_sha256: ContentHash,
    route: Route,
    model: String,
    input_units: usize,
    output_limit: usize,
    /// The frozen evidence, for the metered-use disclosure.
    context: Vec<RequestEvidence>,
}

struct Encoded {
    preview: TrialRunPreview,
    wire: Vec<u8>,
}

#[derive(Deserialize)]
struct Replacement {
    replacement: String,
}

impl Editor {
    pub fn model_trial(&self, command: ModelTrialRequest) -> Result<Value> {
        let project = &self.project();
        let trial = match command {
            ModelTrialRequest::Add {
                id,
                configurations,
                repeat,
            } => ModelTrial::add(project, id, configurations, repeat)?,
            ModelTrialRequest::Decide { id, chosen, notes } => {
                ModelTrial::decide(project, id, chosen, &notes)?
            }
            ModelTrialRequest::Show { id } => {
                let trial = ModelTrial::read(project, id)?;
                trial.require_present()?;
                trial
            }
            ModelTrialRequest::Delete { id } => {
                ModelTrial::delete(project, id)?;
                return Ok(json!({ "deleted": id }));
            }
            ModelTrialRequest::List { document_id } => {
                let rows = ModelTrial::list(project, document_id)?
                    .into_iter()
                    .map(|item| {
                        json!({
                            "id": item.id,
                            "created_at_unix_ms": item.created_at_unix_ms,
                            "task": item.task,
                            "name": item.name,
                            "title": item.frozen.as_ref().map(|frozen| &frozen.title),
                            "scope": item.scope,
                            "completed": item.completed(),
                            "total": item.variants.len(),
                            "decided": item.verdict.is_some(),
                            "runnable": item.frozen.is_some(),
                        })
                    })
                    .collect::<Vec<_>>();
                return Ok(json!(rows));
            }
        };
        view(project, trial, TrialView::Workspace)
    }

    /// Returns the printable source and results. The named export also includes
    /// model settings and execution measurements.
    pub fn model_trial_report(&self, id: Uuid, include_models: bool) -> Result<Value> {
        let project = &self.project();
        let trial = ModelTrial::read(project, id)?;
        trial.require_present()?;
        view(project, trial, TrialView::Report { include_models })
    }

    /// Freezes the request `source` describes, as `connection` would build
    /// it, and records a comparison of `configurations` on it.
    pub fn create_model_trial(
        &self,
        source: TrialSource,
        name: &str,
        configurations: Vec<Configuration>,
        connection: &PassageConnection,
    ) -> Result<Value> {
        let project = self.project().reopen()?;
        let task = source.task();
        let (scope, frozen) = match source {
            TrialSource::Review { turn } => {
                let only_reviews =
                    Error::InvalidTask("Only editorial reviews can be compared across settings.");
                let EditorialTurn::Evaluate {
                    instruction, notes, ..
                } = &turn
                else {
                    return Err(only_reviews);
                };
                if !notes.is_empty() {
                    return Err(Error::InvalidTask(
                        "A comparison keeps its request to send it again, so it takes no notes.",
                    ));
                }
                let prepared = prepare(&project, &turn, connection, Uuid::new_v4())?;
                let (scope, chapter) = prepared.evaluated().ok_or(only_reviews)?;
                let frozen = Frozen {
                    request: prepared.request.clone(),
                    title: chapter.chapter().file_name.clone(),
                    source: String::new(),
                    instruction: instruction.clone().unwrap_or_default(),
                    review: Some(FrozenReview {
                        grounding: Grounding::of(scope, chapter)?,
                        configuration: prepared.configuration.clone(),
                        dependency_scope: prepared.dependency_scope.clone(),
                    }),
                };
                (scope.clone(), frozen)
            }
            TrialSource::Replace {
                binding,
                scope,
                instruction,
            } => {
                if !matches!(scope, EditorialScope::Selection { .. }) {
                    return Err(Error::InvalidTask("Select the passage to rewrite."));
                }
                let instruction = instruction_text(&instruction, None)?;
                let chapter = project.chapter_by_id(binding.document_id)?;
                let scope = resolve(&chapter, &binding, &scope)?;
                let passage = scope
                    .range
                    .slice(chapter.source())
                    .ok_or(Error::ChangedChapter)?
                    .to_owned();
                if passage.trim().is_empty() {
                    return Err(Error::InvalidTask("Select a passage with text to rewrite."));
                }
                let request = EditorialRequest {
                    instruction: INSTRUCTIONS.into(),
                    source_locale: project.config().source_locale.to_string(),
                    evidence: vec![
                        evidence(EvidenceRole::AuthorInstruction, instruction.clone()),
                        evidence(EvidenceRole::Selection, passage.clone()),
                    ],
                };
                let frozen = Frozen {
                    request,
                    title: chapter.chapter().file_name.clone(),
                    source: passage,
                    instruction,
                    review: None,
                };
                (scope, frozen)
            }
            TrialSource::Continue {
                binding,
                scene_id,
                instruction,
            } => {
                let instruction =
                    instruction_text(&instruction, Some("Continue the scene from where it ends."))?;
                let chapter = project.chapter_by_id(binding.document_id)?;
                let scope = resolve(&chapter, &binding, &EditorialScope::Scene { scene_id })?;
                let scene = scope
                    .range
                    .slice(chapter.source())
                    .ok_or(Error::ChangedChapter)?;
                let start = excerpt_start(scene, scene.len());
                let before = scene[start..].to_owned();
                if before.trim().is_empty() {
                    return Err(Error::InvalidTask("Choose a scene with text to continue."));
                }
                let request = EditorialRequest {
                    instruction: INSERT_INSTRUCTIONS.into(),
                    source_locale: project.config().source_locale.to_string(),
                    evidence: vec![
                        evidence(EvidenceRole::AuthorInstruction, instruction.clone()),
                        evidence(
                            EvidenceRole::SupportingExcerpt,
                            format!("Immediately before the insertion point:\n{before}"),
                        ),
                        evidence(
                            EvidenceRole::SupportingExcerpt,
                            "Immediately after the insertion point:\n".to_owned(),
                        ),
                    ],
                };
                let frozen = Frozen {
                    request,
                    title: chapter.chapter().file_name.clone(),
                    source: before,
                    instruction,
                    review: None,
                };
                (scope, frozen)
            }
            TrialSource::Insert {
                binding,
                scene_id,
                offset_utf16,
                instruction,
            } => {
                let instruction = instruction_text(
                    &instruction,
                    Some("Write a short continuation at the insertion point."),
                )?;
                let chapter = project.chapter_by_id(binding.document_id)?;
                let source_scope = scene_id
                    .map(|scene_id| EditorialScope::Scene { scene_id })
                    .unwrap_or(EditorialScope::Chapter);
                let mut scope = resolve(&chapter, &binding, &source_scope)?;
                let source = scope
                    .range
                    .slice(chapter.source())
                    .ok_or(Error::ChangedChapter)?;
                let offset = utf16_source_offset(source, offset_utf16)
                    .ok_or(Error::InvalidTask("Choose a valid insertion point."))?;
                let before = &source[excerpt_start(source, offset)..offset];
                let mut end = offset
                    .saturating_add(CONTINUE_EXCERPT_BYTES)
                    .min(source.len());
                while !source.is_char_boundary(end) {
                    end -= 1;
                }
                let after = &source[offset..end];
                let point = scope.range.start + offset;
                scope.range = ByteRange::from(point..point);
                scope.target = Target::Insertion { scene_id };
                let request = EditorialRequest {
                    instruction: INSERT_INSTRUCTIONS.into(),
                    source_locale: project.config().source_locale.to_string(),
                    evidence: vec![
                        evidence(EvidenceRole::AuthorInstruction, instruction.clone()),
                        evidence(
                            EvidenceRole::SupportingExcerpt,
                            format!("Immediately before the insertion point:\n{before}"),
                        ),
                        evidence(
                            EvidenceRole::SupportingExcerpt,
                            format!("Immediately after the insertion point:\n{after}"),
                        ),
                    ],
                };
                let frozen = Frozen {
                    request,
                    title: chapter.chapter().file_name.clone(),
                    source: format!("{before}│{after}"),
                    instruction,
                    review: None,
                };
                (scope, frozen)
            }
        };
        // The request must fit the connection it is created with.
        encode(&frozen, connection, Uuid::new_v4(), Uuid::nil(), 0)?;
        let trial = ModelTrial::create(&project, task, name, scope, frozen, configurations)?;
        view(&project, trial, TrialView::Workspace)
    }

    pub fn preview_model_trial_run(
        &self,
        id: Uuid,
        index: usize,
        task: Task,
        connection: &PassageConnection,
    ) -> Result<TrialRunPreview> {
        let trial = runnable(&self.project(), id, index, task)?;
        Ok(encode(trial.runnable()?, connection, Uuid::new_v4(), id, index)?.preview)
    }

    /// Runs the configuration at `index` on the frozen request and records
    /// its result: a review, or the candidate text of a writing task.
    pub async fn run_model_trial(
        &self,
        id: Uuid,
        index: usize,
        task: Task,
        connection: &PassageConnection,
        run_id: Uuid,
        approval: &ContentHash,
    ) -> Result<Value> {
        let project = self.project().reopen()?;
        let run = self.composer_runs.begin(run_id)?;
        let trial = runnable(&project, id, index, task)?;
        let frozen = trial.runnable()?;
        let Encoded { preview, wire } = encode(frozen, connection, run_id, id, index)?;
        if run_id.is_nil() || &preview.approval != approval {
            return Err(Error::InvalidTask(
                "The comparison request changed before approval.",
            ));
        }
        let route = serde_json::to_value(&preview.route)?;
        let settings = Configuration::ran(&route, &preview.model, connection.effort());
        // Refuse other settings before anything is sent or spent.
        if !trial.variants[index].configuration.admits(&settings) {
            return Err(Error::InvalidTask(
                "These settings are not the ones this configuration compares.",
            ));
        }
        let simulate = || match &frozen.review {
            Some(review) => simulated_review(
                &review.configuration.locale,
                &trial.scope,
                &review.grounding,
            ),
            None => simulated_text(trial.task, &frozen.source),
        };
        let (reply, execution) = dispatch(
            &project,
            run,
            connection,
            Dispatch {
                whole_part: None,
                again: None,
                run_id,
                approval,
                wire: &wire,
                route: &preview.route,
                model: &preview.model,
                input_units: preview.input_units,
                output_limit: preview.output_limit,
                prompt_sha256: &preview.prompt_sha256,
            },
            simulate,
        )
        .await?;
        let (outcome, receipt) = match &frozen.review {
            Some(frozen_review) => {
                let assessment =
                    Assessment::parse_grounded(&reply, &trial.scope, &frozen_review.grounding)?;
                let mut configuration = frozen_review.configuration.clone();
                configuration.model = preview.model.clone();
                configuration.route = route;
                configuration.output_limit = preview.output_limit;
                configuration.effort = connection.effort().map(str::to_owned);
                let dependency = dependency_of(
                    &frozen_review.dependency_scope,
                    &configuration,
                    preview.output_limit,
                    &wire,
                )?;
                let review = EditorialReview {
                    schema_version: FormatVersion,
                    rubric_version: RUBRIC_VERSION,
                    id: run_id,
                    project_id: project.config().project_id,
                    title: frozen.title.clone(),
                    created_at_unix_ms: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64,
                    scope: trial.scope.clone(),
                    configuration,
                    dependency,
                    assessment,
                    execution,
                    discussions: Vec::new(),
                };
                review.create(&project)?;
                (Outcome::Review(review.id), None)
            }
            None => {
                let Replacement { replacement } =
                    serde_json::from_str(reply.trim()).map_err(|_| {
                        Error::PassageRevision(
                            "The model did not return a valid replacement.".into(),
                        )
                    })?;
                let mut receipt = execution.receipt;
                receipt["route"] = route;
                receipt["run_id"] = json!(run_id);
                receipt["prompt_sha256"] = json!(preview.prompt_sha256);
                (Outcome::Text(replacement), Some(receipt))
            }
        };
        let trial = ModelTrial::record(&project, id, index, &settings, outcome, receipt)?;
        view(&project, trial, TrialView::Workspace)
    }
}

fn evidence(role: EvidenceRole, text: String) -> RequestEvidence {
    RequestEvidence { role, text }
}

fn excerpt_start(source: &str, end: usize) -> usize {
    let mut start = end.saturating_sub(CONTINUE_EXCERPT_BYTES);
    while !source.is_char_boundary(start) {
        start += 1;
    }
    start
}
/// The author's instruction, or `default` when it may be left empty.
fn instruction_text(instruction: &str, default: Option<&str>) -> Result<String> {
    let instruction = instruction.trim();
    if instruction.is_empty()
        && let Some(default) = default
    {
        return Ok(default.to_owned());
    }
    if instruction.is_empty() || instruction.chars().count() > MAX_INSTRUCTION_CHARS {
        return Err(Error::InvalidTask(
            "Enter an instruction of 1–4,000 characters.",
        ));
    }
    Ok(instruction.to_owned())
}

/// Reads a comparison that accepts a run for `index` on `task`.
fn runnable(project: &Project, id: Uuid, index: usize, task: Task) -> Result<ModelTrial> {
    let trial = ModelTrial::read(project, id)?;
    trial.runnable()?;
    if trial.task != task {
        return Err(Error::InvalidTask("The comparison is for another task."));
    }
    if trial
        .variants
        .get(index)
        .is_none_or(|variant| variant.finished())
    {
        return Err(Error::InvalidTask(
            "This configuration is not waiting for a result.",
        ));
    }
    Ok(trial)
}

/// Encodes the frozen request for `connection` and checks that it fits.
fn encode(
    frozen: &Frozen,
    connection: &PassageConnection,
    run_id: Uuid,
    trial: Uuid,
    index: usize,
) -> Result<Encoded> {
    let EncodedRevision {
        route,
        model,
        wire,
        input_units,
    } = connection.encode(&frozen.request)?;
    let (window, output_limit) = connection.limits();
    // The local fixture has no model window. Bound its request size independently.
    let window = if matches!(connection, PassageConnection::Simulation) {
        32 * 1024
    } else {
        window
    };
    if input_units > window.saturating_sub(output_limit).saturating_sub(128) {
        return Err(Error::InvalidTask(
            "This request exceeds the context window of these settings. Choose a model with a larger window or adjust the connection settings.",
        ));
    }
    let prompt_sha256 = ModelTrial::prompt_of(&frozen.request)?;
    let approval = ContentHash::of(&serde_json::to_vec(&(
        "model_trial",
        trial,
        index,
        run_id,
        &prompt_sha256,
        &route,
        &model,
        output_limit,
        ContentHash::of(&wire),
    ))?);
    Ok(Encoded {
        preview: TrialRunPreview {
            run_id,
            approval,
            prompt_sha256,
            route,
            model,
            input_units,
            output_limit,
            context: frozen.request.evidence.clone(),
        },
        wire,
    })
}

fn simulated_text(task: Task, source: &str) -> Result<Attempt> {
    let replacement = match task {
        Task::Continue | Task::Insert => {
            "\n\nLe lendemain, le port retrouva son silence. [simulation]".to_owned()
        }
        _ => format!("{source} [simulation]"),
    };
    let mut attempt = Attempt::new(AttemptOutcome::Completed);
    attempt.output = Some(serde_json::to_string(
        &json!({ "replacement": replacement }),
    )?);
    Ok(attempt)
}

const LABELS: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];

enum TrialView {
    Workspace,
    Report { include_models: bool },
}

fn view(project: &Project, trial: ModelTrial, presentation: TrialView) -> Result<Value> {
    let report = matches!(presentation, TrialView::Report { .. });
    let revealed = trial.revealed();
    let settings_visible = match presentation {
        TrialView::Workspace => revealed,
        TrialView::Report { include_models } => include_models,
    };
    let variants = trial
        .variants
        .iter()
        .zip(LABELS)
        .map(|(variant, label)| -> Result<Value> {
            let review = variant
                .review
                .map(|id| EditorialReview::read(project, id))
                .transpose()?;
            let mut entry = json!({
                "label": label,
                "finished": variant.finished(),
                "assessment": review.as_ref().map(|review| &review.assessment),
                "text": variant.text,
            });
            if (settings_visible && variant.finished()) || (!report && !variant.finished()) {
                entry["configuration"] = json!(variant.configuration);
            }
            let receipt = review
                .as_ref()
                .map(|review| &review.execution.receipt)
                .or(variant.receipt.as_ref());
            if let Some(receipt) = receipt.filter(|_| settings_visible && variant.finished()) {
                entry["latency_ms"] = receipt["latency_ms"].clone();
                entry["usage"] = receipt["usage"].clone();
                entry["actual_model"] = receipt["actual_model"].clone();
            }
            if revealed && settings_visible {
                entry["repeat"] = json!(variant.repeat);
                if let Some(review) = &review {
                    entry["review_id"] = json!(review.id);
                    entry["simulated"] = json!(review.configuration.route["provider"] == "mock");
                } else if let Some(receipt) = &variant.receipt {
                    entry["simulated"] = json!(receipt["route"]["provider"] == "mock");
                }
            }
            Ok(entry)
        })
        .collect::<Result<Vec<_>>>()?;
    let frozen = trial.frozen.as_ref();
    let source = if report {
        match frozen {
            Some(frozen) => Some(frozen.review.as_ref().map_or_else(
                || frozen.source.clone(),
                |review| review.grounding.text.clone(),
            )),
            None => historical_trial_source(project, &trial),
        }
    } else {
        frozen.map(|frozen| frozen.source.clone())
    };
    Ok(json!({
        "id": trial.id,
        "created_at_unix_ms": trial.created_at_unix_ms,
        "task": trial.task,
        "name": trial.name,
        "scope": trial.scope,
        "title": frozen.map(|frozen| &frozen.title),
        "source": source,
        "instruction": frozen.map(|frozen| &frozen.instruction),
        "prompt_sha256": trial.prompt_sha256,
        "runnable": frozen.is_some(),
        "revealed": revealed && settings_visible,
        "settings_visible": settings_visible,
        "variants": variants,
        "verdict": if report && !settings_visible { None } else { trial.verdict },
    }))
}

fn historical_trial_source(project: &Project, trial: &ModelTrial) -> Option<String> {
    let binding = &trial.scope.source;
    let manifest = project.manifest().ok()?;
    let chapter = manifest
        .chapters
        .iter()
        .chain(&manifest.archived_chapters)
        .find(|chapter| chapter.document_id == binding.document_id)?;
    let revision = chapter
        .revisions
        .iter()
        .find(|revision| revision.id == binding.revision_id && revision.sha256 == binding.sha256)?;
    let snapshot = project.load_snapshot(revision).ok()?;
    trial.scope.range.slice(&snapshot).map(str::to_owned)
}
