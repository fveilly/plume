use crate::{ChapterBinding, Editor, Error, Result};
use crate::{
    diagnostics::{AnalysisSource, DiagnosticsRequest},
    editorial_review::{EditorialScope, SuggestedAction, resolve},
    opinion::{MAX_VERSION_BYTES, Opinion},
    rewrite::{RewriteRef, passage_changes, rewrite_changes},
};
use narrative_context::authoring::Budget;
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    CreationPlacement, Error as ProjectError, Project, authoring::EditTarget,
    authoring::FormatVersion, canon::SceneRef,
};
use narrative_workflows::authoring::{self, Mode, Prepare};
use narrative_workflows::editorial_review::{EditorialReview, Execution, ReviewScope, Target};
use narrative_workflows::model_trial::ModelTrial;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum AssistantRequest {
    List,
    ReserveCreation {
        binding: ChapterBinding,
        target: CreationTarget,
    },
    InspectCreation {
        proposal: ContentHash,
    },
    ApplyCreation {
        proposal: ContentHash,
    },
    /// The changes of a proposal, for its card in the conversation.
    ProposalChanges {
        proposal: ProposalReference,
    },
    Diagnostics {
        binding: ChapterBinding,
        scope: EditorialScope,
    },
    New,
    Show {
        id: Uuid,
    },
    Rename {
        id: Uuid,
        title: String,
    },
    Delete {
        id: Uuid,
    },
    /// Deletes every conversation of the project.
    Clear,
    Append {
        id: Uuid,
        turn: Box<Turn>,
    },
    /// Makes one version of an opinion a proposal for the passage, ready to
    /// be looked at. Nothing changes in the manuscript.
    TakeVersion {
        id: Uuid,
        turn: Uuid,
        version: usize,
        /// The passage the author selected since, once the one the opinion
        /// was about has changed.
        #[serde(default)]
        passage: Option<ChosenPassage>,
    },
    ProposalStatus {
        id: Uuid,
        proposal: ProposalReference,
        status: ProposalStatus,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChosenPassage {
    binding: ChapterBinding,
    scope: EditorialScope,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CreationTarget {
    Scene { after_scene_id: Option<Uuid> },
    Chapter { file_name: String },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    id: Uuid,
    text: String,
    source: Option<ChapterBinding>,
    #[serde(default)]
    context: Option<ReviewScope>,
    reply: Reply,
    /// When the reply was recorded, set by the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded_at_unix_ms: Option<u64>,
    /// How long the reply took, as the author saw it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Reply {
    Action {
        action: SuggestedAction,
        scope: EditorialScope,
        simulated: bool,
        /// The whole request the action carries out, when the author's
        /// message completed an earlier one by answering a question.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    Text {
        text: String,
        simulated: bool,
        references: Vec<Reference>,
        execution: Option<Execution>,
    },
    /// What the author's own version of a passage is worth, with versions to use.
    Opinion {
        opinion: Opinion,
        /// The author's message, when the turn shows a shorter label.
        request: String,
        scope: EditorialScope,
        /// The versions the author took, by their place in the opinion.
        #[serde(default)]
        taken: Vec<TakenVersion>,
        simulated: bool,
        execution: Option<Execution>,
    },
    Review {
        review: Uuid,
        compare_to: Option<Uuid>,
    },
    Comparison {
        trial: Uuid,
    },
    Discussion {
        review: Uuid,
        recommendation: ContentHash,
        run: Uuid,
    },
    Proposal {
        reference: ProposalReference,
        status: ProposalStatus,
        #[serde(default)]
        simulated: bool,
    },
    Knowledge {
        records: Vec<Knowledge>,
    },
    Diagnostics {
        findings: Vec<Reference>,
        complete: bool,
    },
    /// An editorial council, read back from its saved plan and run.
    Council {
        plan: ContentHash,
    },
    Notice {
        code: Notice,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TakenVersion {
    version: usize,
    reference: ProposalReference,
    status: ProposalStatus,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Notice {
    Clarify,
    CommandHelp,
    Impact,
    NoReview,
    NoComparison,
    WhichRecommendation,
    ChoosePassage,
    EditPrepared,
    ScopeUnavailable,
    /// A question about the whole book while book research is off.
    BookNeedsResearch,
    /// Every chapter already has a summary of its current text.
    SummariesCurrent,
    /// A council needs a scene, or a passage within one scene.
    CouncilScene,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    source: SourceRef,
    quote: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Knowledge {
    id: Uuid,
    title: String,
    evidence: Vec<SourceRef>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProposalReference {
    Rewrite {
        run_id: Uuid,
        sha256: ContentHash,
    },
    Passage {
        session_id: Uuid,
        sha256: ContentHash,
        scene_id: Option<Uuid>,
    },
    Creation {
        sha256: ContentHash,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Ready,
    Applied,
    Rejected,
    Undone,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    id: Uuid,
    title: String,
    updated: u64,
    deleted: bool,
    turns: Vec<Turn>,
}

impl Editor {
    pub fn assistant(&self, command: AssistantRequest) -> Result<Value> {
        let project = &self.project();
        let store = project.assistant_storage();
        match command {
            AssistantRequest::ReserveCreation { binding, target } => {
                let project = project.reopen()?;
                let chapter = project.chapter_by_id(binding.document_id)?;
                resolve(&chapter, &binding, &EditorialScope::Chapter)?;
                let placement = match target {
                    CreationTarget::Scene { after_scene_id } => CreationPlacement::Scene {
                        base: binding.revision(),
                        after_scene_id,
                    },
                    CreationTarget::Chapter { file_name } => CreationPlacement::Chapter {
                        file_name,
                        after_document_id: Some(binding.document_id),
                    },
                };
                let book = project.book_of(binding.document_id)?;
                Ok(serde_json::to_value(book.reserve_creation(placement)?)?)
            }
            AssistantRequest::InspectCreation { proposal } => Ok(serde_json::to_value(
                project.reopen()?.inspect_creation(&proposal)?,
            )?),
            AssistantRequest::ApplyCreation { proposal } => Ok(serde_json::to_value(
                project.reopen()?.apply_creation(&proposal)?,
            )?),
            AssistantRequest::Diagnostics { binding, scope } => {
                let chapter = project.chapter_by_id(binding.document_id)?;
                let scope = resolve(&chapter, &binding, &scope)?;
                let report = self.diagnostics(DiagnosticsRequest::Analyze {
                    input: AnalysisSource::Saved {
                        document_id: binding.document_id,
                        scene_id: None,
                    },
                })?;
                if report["binding"] != serde_json::to_value(&scope.source)? {
                    return Err(Error::ChangedChapter);
                }
                let mut findings = Vec::new();
                for item in report["findings"].as_array().into_iter().flatten() {
                    let range: narrative_core::ByteRange =
                        serde_json::from_value(item["range"].clone())?;
                    if range.start < scope.range.start || range.end > scope.range.end {
                        continue;
                    }
                    let Some(block) = chapter
                        .revision()
                        .scenes
                        .iter()
                        .flat_map(|scene| &scene.blocks)
                        .find(|block| {
                            block.byte_range.start <= range.start
                                && range.end <= block.byte_range.end
                        })
                    else {
                        continue;
                    };
                    let Some(quote) = range.slice(chapter.source()) else {
                        continue;
                    };
                    findings.push(Reference {
                        source: SourceRef {
                            document_id: scope.source.document_id,
                            revision_id: scope.source.revision_id,
                            revision_sha256: scope.source.sha256.clone(),
                            block_id: block.id,
                            byte_range: range,
                        },
                        quote: quote.to_owned(),
                    });
                    if findings.len() == 20 {
                        break;
                    }
                }
                let complete = findings.len() < 20 && report["complete"] == true;
                Ok(json!({ "scope": scope, "findings": findings, "complete": complete }))
            }
            AssistantRequest::ProposalChanges { proposal } => {
                let project = &project.reopen()?;
                let changes = match proposal {
                    ProposalReference::Rewrite { run_id, sha256 } => {
                        rewrite_changes(project, &RewriteRef { run_id, sha256 })?
                    }
                    ProposalReference::Passage {
                        session_id, sha256, ..
                    } => passage_changes(project, session_id, &sha256)?,
                    ProposalReference::Creation { .. } => {
                        return Err(Error::InvalidTask("A draft has no changes to compare."));
                    }
                };
                Ok(json!(changes))
            }
            AssistantRequest::List => {
                let mut entries = Vec::new();
                for id in store.ids()? {
                    let (_, row) = read(project, id)?;
                    if !row.deleted {
                        entries.push((row.updated, row.id, row.title));
                    }
                }
                entries.sort_by_key(|row| std::cmp::Reverse((row.0, row.1)));
                Ok(json!(entries.into_iter().map(|(updated, id, title)| json!({ "id": id, "title": title, "updated": updated })).collect::<Vec<_>>()))
            }
            AssistantRequest::New => {
                let id = Uuid::new_v4();
                let row = Conversation {
                    schema_version: FormatVersion,
                    project_id: project.config().project_id,
                    id,
                    title: String::new(),
                    updated: timestamp(),
                    deleted: false,
                    turns: Vec::new(),
                };
                if !store.create_checked(id, &serde_json::to_vec(&row)?, || Ok(()))? {
                    return Err(Error::InvalidTask("Conversation already exists."));
                }
                Ok(serde_json::to_value(row)?)
            }
            AssistantRequest::Show { id } => {
                let (_, row) = read(project, id)?;
                require_open(&row)?;
                Ok(serde_json::to_value(row)?)
            }
            AssistantRequest::Rename { id, title } => update(project, id, |row| {
                let title = title.trim();
                if title.is_empty() || title.chars().count() > 100 {
                    return Err(Error::InvalidTask(
                        "Enter a conversation title of 1–100 characters.",
                    ));
                }
                row.title = title.into();
                Ok(())
            }),
            AssistantRequest::Delete { id } => update(project, id, forget),
            AssistantRequest::Clear => {
                let mut cleared = 0;
                for id in store.ids()? {
                    if !read(project, id)?.1.deleted {
                        update(project, id, forget)?;
                        cleared += 1;
                    }
                }
                Ok(json!({ "cleared": cleared }))
            }
            AssistantRequest::Append { id, mut turn } => update(project, id, |row| {
                if row.turns.iter().any(|entry| entry.id == turn.id) {
                    return Ok(());
                }
                if turn.id.is_nil()
                    || turn.text.trim().is_empty()
                    || turn.text.chars().count() > 4000
                {
                    return Err(Error::InvalidTask(
                        "Enter an instruction of 1–4,000 characters.",
                    ));
                }
                if row.turns.len() >= 500 {
                    return Err(Error::InvalidTask("Start a new conversation to continue."));
                }
                check_reply(project, &turn)?;
                if row.title.is_empty() {
                    row.title = turn
                        .text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(64)
                        .collect();
                }
                turn.recorded_at_unix_ms = Some(timestamp());
                row.turns.push(*turn);
                Ok(())
            }),
            AssistantRequest::TakeVersion {
                id,
                turn,
                version,
                passage,
            } => {
                let project = &project.reopen()?;
                update(project, id, |row| {
                    take_version(project, row, turn, version, passage.as_ref())
                })
            }
            AssistantRequest::ProposalStatus {
                id,
                proposal,
                status,
            } => update(project, id, |row| {
                let replies = row.turns.iter_mut().rev().map(|turn| &mut turn.reply);
                let mut taken = replies.filter_map(|reply| match reply {
                    Reply::Opinion { taken, .. } => Some(taken),
                    _ => None,
                });
                if let Some(version) =
                    taken.find_map(|taken| taken.iter_mut().find(|item| item.reference == proposal))
                {
                    version.status = status;
                    return Ok(());
                }
                if let Some(Reply::Proposal { status: current, .. }) = row.turns.iter_mut().rev().map(|turn| &mut turn.reply)
                    .find(|reply| matches!(reply, Reply::Proposal { reference, .. } if reference == &proposal)) {
                    *current = status;
                }
                Ok(())
            }),
        }
    }
}

fn check_reply(project: &Project, turn: &Turn) -> Result<()> {
    match &turn.reply {
        Reply::Action {
            request: Some(request),
            ..
        } if request.trim().is_empty() || request.chars().count() > 4000 => {
            return Err(Error::InvalidTask(
                "Enter an instruction of 1–4,000 characters.",
            ));
        }
        Reply::Proposal {
            reference: ProposalReference::Creation { sha256 },
            ..
        } => {
            project.inspect_creation(sha256)?;
        }
        Reply::Opinion {
            opinion,
            request,
            taken,
            ..
        } => {
            if !opinion.is_usable() || !taken.is_empty() || request.chars().count() > 4000 {
                return Err(Error::InvalidTask("The opinion is not valid."));
            }
        }
        Reply::Review { review, compare_to } => {
            EditorialReview::read(project, *review)?;
            if let Some(previous) = compare_to {
                EditorialReview::read(project, *previous)?;
            }
        }
        Reply::Council { plan } => {
            project.council_plan(plan)?;
        }
        Reply::Comparison { trial } => {
            let trial = ModelTrial::read(project, *trial)?;
            trial.require_present()?;
            if turn.source.as_ref().map(ChapterBinding::revision).as_ref()
                != Some(&trial.scope.source)
                || turn.context.as_ref() != Some(&trial.scope)
            {
                return Err(Error::ChangedChapter);
            }
        }
        Reply::Discussion {
            review,
            recommendation,
            run,
        } => {
            let review = EditorialReview::read(project, *review)?;
            if !review
                .discussions
                .iter()
                .any(|item| item.recommendation == *recommendation && item.execution.run_id == *run)
            {
                return Err(Error::InvalidTask(
                    "Recommendation discussion is unavailable.",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn read(project: &Project, id: Uuid) -> Result<(ContentHash, Conversation)> {
    let bytes = project.assistant_storage().read(id)?;
    let row: Conversation = serde_json::from_slice(&bytes)?;
    if row.project_id != project.config().project_id || row.id != id {
        return Err(Error::InvalidTask(
            "Conversation identity does not match the project.",
        ));
    }
    Ok((ContentHash::of(&bytes), row))
}

fn require_open(row: &Conversation) -> Result<()> {
    if row.deleted {
        return Err(ProjectError::UnknownWorkflow(row.id).into());
    }
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionReference {
    pub conversation_id: Uuid,
    pub turn_id: Uuid,
}

pub(super) fn previous_answer(
    project: &Project,
    prior: &QuestionReference,
    scope: &ReviewScope,
    simulation: bool,
) -> Result<Option<String>> {
    let (_, row) = read(project, prior.conversation_id)?;
    require_open(&row)?;
    let Some(turn) = row
        .turns
        .iter()
        .find(|turn| turn.id == prior.turn_id && turn.context.as_ref() == Some(scope))
    else {
        return Ok(None);
    };
    let Reply::Text {
        text,
        simulated,
        execution: Some(_),
        ..
    } = &turn.reply
    else {
        return Ok(None);
    };
    if *simulated != simulation {
        return Ok(None);
    }
    let previous = (&turn.text, text);
    let bounded = serde_json::to_string(&previous)?;
    Ok((bounded.len() <= 2048).then_some(bounded))
}

/// The latest opinions on versions of the same passage up to `prior`, oldest first.
pub(super) fn previous_opinions(
    project: &Project,
    prior: &QuestionReference,
    scope: &ReviewScope,
    simulation: bool,
) -> Result<Option<String>> {
    const MOST: usize = 3;
    const MAX_BYTES: usize = 8 * 1024;
    let (_, row) = read(project, prior.conversation_id)?;
    require_open(&row)?;
    let Some(last) = row.turns.iter().position(|turn| turn.id == prior.turn_id) else {
        return Ok(None);
    };
    let mut kept = Vec::new();
    let mut bytes = 0;
    for turn in row.turns[..=last].iter().rev() {
        let Reply::Opinion {
            opinion,
            request,
            simulated,
            ..
        } = &turn.reply
        else {
            continue;
        };
        if turn.context.as_ref() != Some(scope) || *simulated != simulation {
            break;
        }
        let texts: Vec<_> = opinion
            .versions
            .iter()
            .map(|version| &version.text)
            .collect();
        let exchange = json!({
            "author_message": request, "your_opinion": opinion.opinion, "your_versions": texts,
        });
        bytes += exchange.to_string().len();
        if kept.len() == MOST || bytes > MAX_BYTES {
            break;
        }
        kept.push(exchange);
    }
    kept.reverse();
    Ok((!kept.is_empty())
        .then(|| serde_json::to_string(&json!({ "earlier_exchanges": kept })))
        .transpose()?)
}

fn take_version(
    project: &Project,
    row: &mut Conversation,
    turn: Uuid,
    version: usize,
    chosen: Option<&ChosenPassage>,
) -> Result<()> {
    let unavailable = || Error::InvalidTask("This version is unavailable.");
    let turn = row.turns.iter_mut().find(|item| item.id == turn);
    let turn = turn.ok_or_else(unavailable)?;
    let (Some(source), Some(context)) = (&turn.source, &turn.context) else {
        return Err(unavailable());
    };
    let Reply::Opinion {
        opinion,
        request,
        taken,
        ..
    } = &mut turn.reply
    else {
        return Err(unavailable());
    };
    let text = &opinion.versions.get(version).ok_or_else(unavailable)?.text;
    // Never looked for by its words: the passage is the one the opinion was
    // about, or one the author selected.
    let selected = chosen
        .map(|chosen| {
            let chapter = project.chapter_by_id(chosen.binding.document_id)?;
            resolve(&chapter, &chosen.binding, &chosen.scope)
        })
        .transpose()?;
    let (source, context) = match (chosen, &selected) {
        (Some(chosen), Some(selected)) => (&chosen.binding, selected),
        _ => (source, context),
    };
    let Target::Selection { scene_id: view } = context.target else {
        return Err(unavailable());
    };
    let chapter = project.chapter_by_id(source.document_id)?;
    if context.source != source.revision() || chapter.revision().id != source.revision_id {
        return Err(Error::ChangedChapter);
    }
    // A version waiting for the author's decision keeps its proposal, as long
    // as it is about this same passage.
    let waiting = taken
        .iter()
        .find(|item| item.version == version && matches!(item.status, ProposalStatus::Ready));
    if let Some(TakenVersion {
        reference: ProposalReference::Passage { session_id, .. },
        ..
    }) = waiting
    {
        let session = authoring::inspect(project, *session_id)?.session;
        if let Some(EditTarget::Ranges { base, ranges }) =
            session.request.edit_scope.map(|scope| scope.target)
            && base.saved == context.source
            && matches!(ranges.as_slice(), [range] if range.byte_range == context.range)
        {
            return Ok(());
        }
    }
    let passage = context.range.slice(chapter.source());
    let passage = passage.ok_or(Error::ChangedChapter)?;
    if passage.trim().replace("\r\n", "\n") == text.trim() {
        return Err(Error::InvalidTask(
            "This version is identical to the passage.",
        ));
    }
    let scenes = &chapter.revision().scenes;
    let scene = scenes.iter().find(|scene| {
        scene.byte_range.start <= context.range.start && context.range.end <= scene.byte_range.end
    });
    let scene = SceneRef {
        source: source.revision(),
        scene_id: scene.ok_or(Error::ChangedScene)?.id,
    };
    let scope = project
        .pin_saved_view_range(&scene, view, context.range)?
        .scope_sha256;
    // The spaces around the passage are not part of what the author selected to change.
    let before = &passage[..passage.len() - passage.trim_start().len()];
    let after = &passage[passage.trim_end().len()..];
    let started = authoring::start(
        project,
        Prepare {
            target_read_sha256: Some(scope.clone()),
            scope,
            instruction: request.clone(),
            constraints: Vec::new(),
            read_scope: authoring::empty_read_scope(),
            references: Vec::new(),
            // Nothing is sent: the text is already written.
            budget: Budget {
                input_cap: 128 * 1024,
                context_window: 128 * 1024,
                output_reserve: 2 * MAX_VERSION_BYTES,
            },
        },
    )?;
    let id = started.session.id;
    let step = authoring::Turn {
        mode: Mode::Draft,
        instruction: Some(request.clone()),
    };
    let approval = authoring::preview(project, id, &step)?.approval_sha256;
    let staged = authoring::stage(
        project,
        id,
        &step,
        &approval,
        format!("{before}{text}{after}"),
        Some("Version of the author's passage".into()),
    )?;
    let candidate = staged.session.active_candidate.ok_or_else(unavailable)?;
    taken.retain(|item| item.version != version);
    taken.push(TakenVersion {
        version,
        reference: ProposalReference::Passage {
            session_id: id,
            sha256: candidate.sha256,
            scene_id: view,
        },
        status: ProposalStatus::Ready,
    });
    Ok(())
}

/// Leaves a tombstone: the conversation's title and turns are removed.
fn forget(row: &mut Conversation) -> Result<()> {
    row.deleted = true;
    row.title.clear();
    row.turns.clear();
    Ok(())
}

fn update(
    project: &Project,
    id: Uuid,
    edit: impl FnOnce(&mut Conversation) -> Result<()>,
) -> Result<Value> {
    let store = project.assistant_storage();
    let _lock = store.lock_execution(id)?;
    let (version, mut row) = read(project, id)?;
    require_open(&row)?;
    edit(&mut row)?;
    row.updated = timestamp();
    if !store.replace(id, &version, &serde_json::to_vec(&row)?)? {
        return Err(Error::InvalidTask(
            "The conversation changed. Reopen it to continue.",
        ));
    }
    Ok(serde_json::to_value(row)?)
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
