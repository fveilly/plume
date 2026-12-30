//! Editorial council runs: several specialist roles review the same exact
//! scene or selection, each from its own packet, under one approved plan.
//!
//! Planning compiles every role's request on the chosen connection, pins
//! them in a portable plan and saves it under its fingerprint, which is
//! what the author approves. A plan drafted for a dialog stays in memory
//! and is saved only when the author approves it. Running admits each stage through the plan's
//! shared dispatch budget, at most `max_parallel` at a time, and keeps a
//! checkpoint after every stage, so a stop, an exhausted budget or plan, a
//! source edit or a crash leaves the completed reviews in place. Running
//! the plan again resumes only the stages whose request is still the one
//! approved; it never sends a request the author did not approve.

use crate::{
    ChapterBinding, Editor, Error, PassageConnection, Result,
    stylist::{Disclosure, Prepared, prepare_role, review_scope, simulate},
};
use narrative_context::specialist::{MAX_EXPLICIT_SOURCES, OmissionReason, shareable_decisions};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{
    DecisionDefinition, DecisionRef, DecisionRevision, DecisionScope, EditorialRules, Project,
    RevisionBinding,
    authoring::FormatVersion,
    canon::SceneRef,
    council::{
        Anchor, AuthorDecision, Billing, Carried, CouncilProposal, Finding, FindingKind, Model,
        Outcome, Plan, Purpose, Reliance, Run, SavedPlan, Scope, SettledFinding, Severity, Stage,
        Target, Visibility,
    },
    dispatch_budget::{
        AttemptId, BudgetError, DispatchBudget, Estimate, Limits, Observed, ReceiptLink, Status,
    },
    knowledge::{FactPin, OutdatedUse, SourceAnchor},
    specialist::{Audience, Binding, ContextSource, Disposition, Task},
};
use narrative_providers::Outcome as AttemptOutcome;
use narrative_workflows::specialist::{ReviewExecution, View};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    future::Future,
    num::NonZeroU8,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// Attempts each stage may use; the approved ceiling covers all of them.
const STAGE_ATTEMPTS: u8 = 2;
const MAX_ROLES: usize = 8;
/// Drafted plans kept for approval. A dialog approves only the last one it
/// showed; the others are choices the author moved on from.
const MAX_DRAFTS: usize = 8;

/// Built-in sets of roles for common reviews.
pub const PRESETS: [(&str, &[&str]); 2] = [
    (
        "scene-review",
        &[
            "editorial.stylist",
            "editorial.character_specialist",
            "editorial.literary_editor",
        ],
    ),
    (
        "world-review",
        &[
            "editorial.worldbuilding_specialist",
            "editorial.character_specialist",
        ],
    ),
];

/// What the author asks a council to review, and with whom.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CouncilRequest {
    /// The exact saved chapter revision.
    pub source: RevisionBinding,
    /// The scene to review; none to review the whole chapter.
    #[serde(default)]
    pub scene_id: Option<Uuid>,
    /// UTF-8 byte offsets within the chapter source, inside the scene.
    #[serde(default)]
    pub selection: Option<ByteRange>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub preset: Option<String>,
    /// A question every role answers; none for a review.
    #[serde(default)]
    pub instruction: Option<String>,
    /// Approved decisions the author shares with the roles that read as the
    /// author, such as a private plan. Roles that read as a reader get none
    /// that readers may not know.
    #[serde(default)]
    pub intent: Vec<DecisionRef>,
    /// How many roles may run at the same time.
    #[serde(default = "one")]
    pub max_parallel: u8,
    /// The earlier council on the same chapter that this one rechecks.
    #[serde(default)]
    pub follows: Option<ContentHash>,
}

fn one() -> u8 {
    1
}

/// A council as the desktop asks for it: the open chapter revision, the
/// open scene if any and an optional selection in the editor's UTF-16
/// offsets. Without a scene or a selection, the council reads the chapter.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CouncilTurn {
    pub binding: ChapterBinding,
    #[serde(default)]
    pub scene_id: Option<Uuid>,
    #[serde(default)]
    pub selection_utf16: Option<ByteRange>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub instruction: Option<String>,
    /// The approved decisions the author shares, as in `CouncilRequest`.
    #[serde(default)]
    pub intent: Vec<DecisionRef>,
    #[serde(default = "one")]
    pub max_parallel: u8,
}

/// The presets and roles an author can choose from.
#[derive(Debug, Serialize)]
pub struct CouncilOptions {
    pub presets: Vec<PresetOption>,
    pub roles: Vec<RoleOption>,
    pub max_roles: usize,
    /// The approved decisions a council can be told about.
    pub decisions: Vec<DecisionOption>,
}

#[derive(Debug, Serialize)]
pub struct DecisionOption {
    #[serde(flatten)]
    pub reference: DecisionRef,
    pub decision: String,
}

#[derive(Debug, Serialize)]
pub struct PresetOption {
    pub name: &'static str,
    pub roles: &'static [&'static str],
}

#[derive(Debug, Serialize)]
pub struct RoleOption {
    pub id: String,
    pub name: String,
}

/// A saved plan as the author approves it.
#[derive(Debug, Serialize)]
pub struct CouncilPreview {
    /// The plan fingerprint: approve it to run the council.
    pub plan_sha256: ContentHash,
    pub plan_id: Uuid,
    pub scope: Scope,
    pub preset: Option<String>,
    pub instruction: Option<String>,
    pub max_parallel: u8,
    /// The ceiling for every stage and retry together.
    pub limits: Limits,
    pub stages: Vec<StagePreview>,
    /// Decisions the earlier council was told about that this recheck sends
    /// in the revision approved since.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub updated_decisions: Vec<String>,
    /// Those it cannot send again: no longer approved, or resting on text
    /// that was edited.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withheld_decisions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct StagePreview {
    pub stage_id: Uuid,
    pub role: Binding,
    pub task: Task,
    pub connection: String,
    pub model: String,
    pub billing: Billing,
    pub input_units: u64,
    pub output_limit: u64,
    pub max_attempts: u8,
    /// The role's own earlier findings the author kept or dismissed, as its
    /// request tells it not to repeat them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled: Option<String>,
    /// What this role's request discloses.
    pub context: Vec<Disclosure>,
}

/// A council run as it stands: every stage, its findings and the budget.
#[derive(Debug, Serialize)]
pub struct CouncilReport {
    pub plan_sha256: ContentHash,
    pub plan_id: Uuid,
    /// Whether the reviewed source is still the current saved revision.
    pub current: bool,
    /// Every stage completed.
    pub complete: bool,
    pub stopped: bool,
    /// The shared budget or the connection's allowance admitted no more.
    pub exhausted: bool,
    pub stages: Vec<StageReport>,
    /// The findings of every role, grouped by the passage they cite. A
    /// group keeps each role's own finding, so disagreement stays visible.
    pub groups: Vec<FindingGroup>,
    /// Findings the author has not settled whose cited passage was edited
    /// or removed since.
    pub changed: Vec<GroupedFinding>,
    /// Findings the author settled whose cited passage was edited or
    /// removed since: corrected, kept or dismissed.
    pub resolved: Vec<GroupedFinding>,
    /// Passages of the chapter's latest text that the author linked to a
    /// fact and that still rest on what it said before. They come from the
    /// author's own reviewed links, not from a role.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outdated_facts: Vec<OutdatedUse>,
    /// The earlier council this one rechecks.
    pub follows: Option<ContentHash>,
    /// Whether the text the council read has changed since.
    pub scope_changed: bool,
    /// The roles worth running again on the latest text: those with a
    /// finding on an edited passage or without a review, else every role
    /// when the text it read changed. A recheck reads only the edited
    /// passages, or all the council read when a finding relies on more.
    pub recheck_roles: Vec<String>,
    /// The author's decision in force for each decided finding.
    pub decisions: Vec<DecisionView>,
    pub coverage: Coverage,
    pub budget: Status,
}

/// Findings whose cited passages overlap, from one or more roles.
#[derive(Debug, Serialize)]
pub struct FindingGroup {
    /// The bytes every finding of the group cites, together.
    pub byte_range: ByteRange,
    /// The highest severity a role gave the passage.
    pub severity: Severity,
    /// How many different roles commented on the passage.
    pub roles: usize,
    pub findings: Vec<GroupedFinding>,
}

#[derive(Debug, Serialize)]
pub struct GroupedFinding {
    /// The council the finding belongs to: this one, or the earlier one a
    /// recheck follows.
    pub plan_sha256: ContentHash,
    pub stage_id: Uuid,
    pub role: String,
    pub finding_id: Uuid,
    pub summary: String,
    pub severity: Severity,
    pub quote: String,
    /// The cited span in the latest saved text, or as reviewed when the
    /// passage has changed since.
    pub source: SourceRef,
    /// current when the council reviewed the latest text, moved when the
    /// cited passage is unchanged in newer text, changed when it was edited
    /// or removed, resolved when it was edited or removed after the author
    /// settled the finding, affected when it is unchanged while other text
    /// the finding relies on, or a decision or the style rules its role was
    /// sent, or a fact the passage rests on, changed, unless the author kept or dismissed it.
    pub state: &'static str,
    /// Which of what its role was sent besides the text has changed since:
    /// `decisions` or `style`; or `facts` when a fact the passage rests on
    /// says something else, or a passage that establishes it was edited, in
    /// this chapter or another.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<&'static str>,
    /// What the finding relies on besides the cited passage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relies_on: Option<Reliance>,
    /// What the author decided on an earlier finding by the same role on
    /// exactly this passage. The role was told of it, so this finding is
    /// either a different problem or a repeat: the author judges which.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled_before: Option<Disposition>,
}

#[derive(Debug, Serialize)]
pub struct DecisionView {
    pub plan_sha256: ContentHash,
    pub stage_id: Uuid,
    pub finding_id: Uuid,
    pub disposition: Disposition,
    pub reason: Option<String>,
    /// The canon change proposed in answer to the finding, if any.
    pub proposal: Option<CouncilProposal>,
}

/// What the council read and who answered.
#[derive(Debug, Serialize)]
pub struct Coverage {
    /// chapter, scene or selection.
    pub target: &'static str,
    /// The scene reviewed, or the scene of the selection.
    pub scene_id: Option<Uuid>,
    pub reviewed: Option<ByteRange>,
    pub answered: usize,
    pub roles: usize,
    /// The context each role's approved request included.
    pub context: Vec<RoleContext>,
}

#[derive(Debug, Serialize)]
pub struct RoleContext {
    pub role: String,
    pub sources: Vec<ContextSource>,
}

/// An author's decision on one council finding.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CouncilDecision {
    pub stage_id: Uuid,
    pub finding_id: Uuid,
    pub disposition: Disposition,
    #[serde(default)]
    pub reason: Option<String>,
}

/// A decision the author drafts from a finding, for the decision registry.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CouncilDecisionProposal {
    pub stage_id: Uuid,
    pub finding_id: Uuid,
    /// The decision, in the author's words.
    pub decision: String,
    /// Why; the finding's rationale when left blank.
    #[serde(default)]
    pub rationale: Option<String>,
    /// An approved decision to revise, instead of proposing a new one.
    #[serde(default)]
    pub revises: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct StageReport {
    /// The council that ran the stage.
    pub plan_sha256: ContentHash,
    /// A role of the earlier council that this recheck did not run again.
    pub inherited: bool,
    pub stage_id: Uuid,
    pub role: String,
    /// pending, interrupted, failed, completed, or stale when its request
    /// is no longer the approved one.
    pub status: &'static str,
    pub attempts: u8,
    /// How the last attempt of a stage that has not completed ended, as
    /// its provider receipt records it: `incomplete` for a reply cut at
    /// the output limit, `completed` for a reply Plume could not use.
    pub last_attempt: Option<String>,
    /// How many of its findings the author has not settled cite a passage
    /// edited since.
    pub changed: usize,
    /// How many of its settled findings cite a passage edited since.
    pub resolved: usize,
    /// How many of its findings rely on other text, a decision or style
    /// rules changed since.
    pub affected: usize,
    /// What the role was sent besides the text that has changed since, as
    /// for its findings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<&'static str>,
    pub findings: Vec<Finding>,
    /// The specialist review the stage saved, by run ID.
    pub review: Option<Uuid>,
}

impl Editor {
    /// The built-in presets and every role the project can use.
    pub fn council_options(&self) -> Result<CouncilOptions> {
        let catalog = self
            .project()
            .specialist_catalog()
            .map_err(narrative_context::specialist::Error::from)
            .map_err(narrative_workflows::specialist::Error::from)?;
        Ok(CouncilOptions {
            presets: PRESETS
                .iter()
                .map(|(name, roles)| PresetOption { name, roles })
                .collect(),
            roles: catalog
                .roles
                .into_iter()
                .map(|role| RoleOption {
                    id: role.binding.id,
                    name: role.name,
                })
                .collect(),
            max_roles: MAX_ROLES,
            decisions: shared_decisions(&self.project())?
                .into_iter()
                .map(|(reference, definition)| DecisionOption {
                    reference,
                    decision: definition.decision,
                })
                .collect(),
        })
    }

    /// Drafts a council on the selection, scene or chapter the author has
    /// open. Nothing is written until the draft is run.
    pub fn draft_council_turn(
        &self,
        turn: CouncilTurn,
        connection: &PassageConnection,
    ) -> Result<CouncilPreview> {
        const SCOPE: &str = "Choose a scene or a passage within one scene for the council.";
        let project = self.project().reopen()?;
        let selection_utf16 = turn
            .selection_utf16
            .filter(|range| range.start != range.end);
        let (source, scene_id, selection) = if turn.scene_id.is_none() && selection_utf16.is_none()
        {
            (turn.binding.revision(), None, None)
        } else {
            let (scene, selection) = review_scope(
                &project,
                &turn.binding,
                turn.scene_id,
                selection_utf16.unwrap_or(ByteRange::from(0..0)),
                SCOPE,
            )?;
            (scene.source, Some(scene.scene_id), selection)
        };
        self.draft(self.compile_council(
            &CouncilRequest {
                source,
                scene_id,
                selection,
                roles: turn.roles,
                preset: turn.preset,
                instruction: turn.instruction,
                intent: turn.intent,
                max_parallel: turn.max_parallel,
                follows: None,
            },
            connection,
        )?)
    }

    /// Compiles each role's request on `connection`, saves the plan and
    /// returns what it would send. Nothing is sent.
    pub fn plan_council(
        &self,
        request: &CouncilRequest,
        connection: &PassageConnection,
    ) -> Result<CouncilPreview> {
        let (saved, preview) = self.compile_council(request, connection)?;
        self.project().reopen()?.save_council_plan(&saved)?;
        Ok(preview)
    }

    /// Keeps a compiled plan in memory for the author to approve.
    fn draft(&self, (saved, preview): (SavedPlan, CouncilPreview)) -> Result<CouncilPreview> {
        self.council_drafts
            .add(preview.plan_sha256.clone(), Arc::new(saved));
        Ok(preview)
    }

    fn compile_council(
        &self,
        request: &CouncilRequest,
        connection: &PassageConnection,
    ) -> Result<(SavedPlan, CouncilPreview)> {
        let project = self.project().reopen()?;
        let (label, billing) = route(connection)?;
        let roles = roles(request)?;
        let frozen = project.chapter_by_id(request.source.document_id)?;
        if RevisionBinding::new(request.source.document_id, frozen.revision()) != request.source {
            return Err(Error::InvalidTask(
                "The chapter changed. Plan the council on its current saved revision.",
            ));
        }
        let (target, anchor) = match (request.scene_id, request.selection) {
            (Some(scene_id), Some(range)) => (Target::Selection { scene_id, range }, scene_id),
            (Some(scene_id), None) => (Target::Scene { scene_id }, scene_id),
            (None, None) => (Target::Chapter, last_scene(&project, &request.source)?),
            (None, Some(_)) => {
                return Err(Error::InvalidTask(
                    "Name the scene that holds the selection.",
                ));
            }
        };
        if let Some(earlier) = &request.follows
            && project.council_plan(earlier)?.plan.scope.source.document_id
                != request.source.document_id
        {
            return Err(Error::InvalidTask(
                "A recheck follows a council on the same chapter.",
            ));
        }
        if request.intent.len() > MAX_EXPLICIT_SOURCES {
            return Err(Error::InvalidTask(
                "Share fewer decisions with the council.",
            ));
        }
        let chapter = target == Target::Chapter;
        let instruction = request
            .instruction
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        let scene = SceneRef {
            source: request.source.clone(),
            scene_id: anchor,
        };
        // Each role hears of its own findings the author already settled on
        // the text it is about to read, and of no other role's.
        let mut settled = project.settled_council_findings(&request.source)?;
        let read = target.resolve_range(frozen.revision(), frozen.source());
        settled.retain(|item| {
            roles.contains(&item.role)
                && read.is_some_and(|range| {
                    range.start <= item.source.byte_range.start
                        && item.source.byte_range.end <= range.end
                })
        });
        for role in &roles {
            let mut told = 0;
            settled.retain(|item| {
                told += usize::from(item.role == *role);
                item.role != *role || told <= MAX_SETTLED
            });
        }
        let mut stages = Vec::new();
        let mut previews = Vec::new();
        for role in roles {
            let binding = project
                .load_specialist(&role)
                .map_err(narrative_context::specialist::Error::from)
                .map_err(narrative_workflows::specialist::Error::from)?
                .binding()
                .clone();
            let id = Uuid::new_v4();
            let prepare = |settled: Option<&str>| {
                prepare_role(
                    &project,
                    scene.clone(),
                    request.selection,
                    chapter,
                    &binding,
                    instruction.as_deref().unwrap_or(""),
                    settled,
                    &request.intent,
                    connection,
                    id,
                )
            };
            let mut told = settled_text(&settled, &role);
            let prepared = match prepare(told.as_deref()) {
                // Reading the passage matters more than the reminder: a
                // role whose request has no room for it goes without.
                Err(_) if told.is_some() => {
                    settled.retain(|item| item.role != role);
                    told = None;
                    prepare(None)?
                }
                prepared => prepared?,
            };
            let task = task(&target, instruction.is_some());
            let packet = prepared.review.packet();
            let reader = packet.request.audience == Audience::Reader;
            // What the author chose to share is sent or refused, not
            // dropped in silence.
            if !reader
                && packet.omitted.iter().any(|omission| {
                    omission.source == ContextSource::ApprovedEditorialIntent
                        && !request.intent.is_empty()
                        && !matches!(
                            omission.reason,
                            OmissionReason::RoleExclusion | OmissionReason::PermissionDenied
                        )
                })
            {
                return Err(Error::InvalidTask(
                    "A decision to share with the council is not approved, has changed or cannot be sent. Choose the decisions again.",
                ));
            }
            // A reader may see what a role said only if nothing private was
            // in its request: the author's question and the reasons behind
            // earlier decisions may name what the text does not tell yet.
            let visibility = if reader && instruction.is_none() && told.is_none() {
                Visibility::ReaderAtScope
            } else {
                Visibility::AuthorOnly
            };
            let required_context: BTreeSet<ContextSource> = packet
                .request
                .context
                .iter()
                .map(|group| group.source)
                .collect();
            let estimate = Estimate {
                input_tokens: prepared.preview.input_units as u64,
                output_tokens: prepared.preview.output_limit as u64,
                cost_micros: None,
            };
            previews.push(StagePreview {
                stage_id: id,
                role: binding.clone(),
                task,
                connection: label.to_owned(),
                model: prepared.preview.model.clone(),
                billing,
                input_units: estimate.input_tokens,
                output_limit: estimate.output_tokens,
                max_attempts: STAGE_ATTEMPTS,
                settled: told,
                context: prepared.preview.context.clone(),
            });
            stages.push(Stage {
                id,
                purpose: Purpose::Specialist {
                    role: binding.clone(),
                    task,
                    permissions: packet.request.effective_permissions.clone(),
                    required_context,
                },
                visibility,
                context_manifest_sha256: packet.request_sha256.clone(),
                dependency_sha256: ContentHash::of(&serde_json::to_vec(&(
                    &request.source,
                    request.scene_id,
                    request.selection,
                    &binding,
                ))?),
                request_sha256: ContentHash::of(&prepared.wire),
                model: Model {
                    connection: label.to_owned(),
                    model_id: prepared.preview.model.clone(),
                    billing,
                },
                estimate,
                reasoning_reserve: 0,
                max_attempts: NonZeroU8::new(STAGE_ATTEMPTS).expect("two attempts"),
            });
        }
        let attempts = u64::from(STAGE_ATTEMPTS);
        let limits = Limits {
            calls: stages.len() as u64 * attempts,
            input_tokens: stages
                .iter()
                .map(|stage| stage.estimate.input_tokens)
                .sum::<u64>()
                * attempts,
            output_tokens: stages
                .iter()
                .map(|stage| stage.estimate.output_tokens)
                .sum::<u64>()
                * attempts,
            cost_micros: None,
        };
        let max_parallel = request.max_parallel.clamp(1, stages.len() as u8);
        let preset = request.preset.clone();
        let plan = Plan {
            schema_version: FormatVersion,
            id: Uuid::new_v4(),
            project_id: project.config().project_id,
            scope: Scope {
                source: request.source.clone(),
                target,
            },
            preset_sha256: preset
                .as_ref()
                .map(|name| ContentHash::of(format!("council-preset:{name}").as_bytes())),
            stages,
            limits,
            max_parallel: NonZeroU8::new(max_parallel).expect("at least one"),
            follows: request.follows.clone(),
        };
        let style_sha256 = plan
            .stages
            .iter()
            .any(|stage| stage.received(ContextSource::ApplicableStyle))
            .then(|| style(&project))
            .transpose()?
            .flatten();
        let saved = SavedPlan {
            plan,
            instruction: instruction.clone(),
            settled,
            intent: request.intent.clone(),
            style_sha256,
            facts: project.approved_facts()?.pins(&request.source)?,
        };
        let preview = CouncilPreview {
            plan_sha256: saved.plan.fingerprint()?,
            plan_id: saved.plan.id,
            scope: saved.plan.scope.clone(),
            preset,
            instruction,
            max_parallel,
            limits,
            stages: previews,
            updated_decisions: Vec::new(),
            withheld_decisions: Vec::new(),
        };
        Ok((saved, preview))
    }

    /// Plans a recheck of a council on the chapter's latest saved text: the
    /// roles its report names, on the same chapter, scene or carried-over
    /// selection, with the same question. The new plan follows the earlier
    /// one, whose other roles keep the findings that still hold. It shares
    /// the same decisions, each in the revision approved now, and the
    /// preview names those that changed or can no longer be sent. Nothing
    /// is sent.
    pub fn plan_council_recheck(
        &self,
        plan_sha256: &ContentHash,
        connection: &PassageConnection,
    ) -> Result<CouncilPreview> {
        let (saved, preview) = self.compile_recheck(plan_sha256, connection)?;
        self.project().reopen()?.save_council_plan(&saved)?;
        Ok(preview)
    }

    /// Drafts the same recheck. Nothing is written until the draft is run.
    pub fn draft_council_recheck(
        &self,
        plan_sha256: &ContentHash,
        connection: &PassageConnection,
    ) -> Result<CouncilPreview> {
        self.draft(self.compile_recheck(plan_sha256, connection)?)
    }

    fn compile_recheck(
        &self,
        plan_sha256: &ContentHash,
        connection: &PassageConnection,
    ) -> Result<(SavedPlan, CouncilPreview)> {
        let project = self.project().reopen()?;
        let saved = project.council_plan(plan_sha256)?;
        let report = council_report(&project, plan_sha256)?;
        if report.recheck_roles.is_empty() {
            return Err(Error::InvalidTask(
                "Every finding of this council still holds on the current text.",
            ));
        }
        // A finding of an earlier council in the chain may be the one to
        // check again: the recheck then reads what that council read.
        let doubtful = report
            .groups
            .iter()
            .flat_map(|group| &group.findings)
            .filter(|item| item.state == "affected")
            .chain(&report.changed)
            .chain(&report.resolved)
            .map(|item| &item.plan_sha256)
            .collect::<HashSet<_>>();
        let mut owner = project.council_plan(plan_sha256)?;
        let mut next = owner.plan.follows.clone();
        for _ in 0..MAX_FOLLOWS {
            let Some(sha256) = next else { break };
            let earlier = project.council_plan(&sha256)?;
            next = earlier.plan.follows.clone();
            if doubtful.contains(&sha256) {
                owner = earlier;
            }
        }
        let run = match project.council_run(&owner.plan)? {
            Some(run) => run,
            None => Run::pending(&owner.plan)?,
        };
        let reconciled = run.validate(&owner.plan, &project)?.reconcile(&project)?;
        let now = shared_decisions(&project)?;
        let (mut intent, mut updated, mut withheld) = (Vec::new(), Vec::new(), Vec::new());
        for shared in saved.intent {
            match now.iter().find(|(reference, _)| reference.id == shared.id) {
                Some((reference, definition)) => {
                    if *reference != shared {
                        updated.push(definition.decision.clone());
                    }
                    intent.push(reference.clone());
                }
                None => withheld.push(
                    project
                        .decision(shared.id, Some(shared.revision.id))?
                        .definition
                        .decision,
                ),
            }
        }
        // Only the passages edited since are read again, where the council's
        // target still exists. A finding that relies on more than its
        // passage can be judged again only on the whole, and so can a role
        // that is no longer told the same.
        let whole = !withheld.is_empty()
            || report
                .stages
                .iter()
                .any(|stage| stage.affected > 0 || !stage.guidance.is_empty());
        let target = reconciled
            .target
            .as_ref()
            .and(reconciled.edited.filter(|_| !whole))
            .or(reconciled.target);
        let (scene_id, selection) = match target {
            Some(Target::Chapter) => (None, None),
            Some(Target::Scene { scene_id }) => (Some(scene_id), None),
            Some(Target::Selection { scene_id, range }) => (Some(scene_id), Some(range)),
            None => {
                return Err(Error::InvalidTask(
                    "The scene this council reviewed no longer exists.",
                ));
            }
        };
        let (saved, mut preview) = self.compile_council(
            &CouncilRequest {
                source: reconciled.latest,
                scene_id,
                selection,
                roles: report.recheck_roles,
                preset: None,
                instruction: saved.instruction,
                intent,
                max_parallel: saved.plan.max_parallel.get(),
                follows: Some(plan_sha256.clone()),
            },
            connection,
        )?;
        preview.updated_decisions = updated;
        preview.withheld_decisions = withheld;
        Ok((saved, preview))
    }

    /// Records the author's decision on one finding of a council that has
    /// run, while its source is still the reviewed revision.
    pub fn decide_council(
        &self,
        plan_sha256: &ContentHash,
        decision: CouncilDecision,
    ) -> Result<CouncilReport> {
        let project = self.project().reopen()?;
        let (saved, run) = ran_council(&project, plan_sha256)?;
        let finding = council_finding(&run, decision.stage_id, decision.finding_id)?;
        let reason = decision
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned);
        let decision = author_decision(
            &project,
            &saved.plan,
            plan_sha256,
            decision.stage_id,
            finding,
            decision.disposition,
            reason,
        )?;
        project.record_council_decision(&saved.plan, &run, decision)?;
        self.council_status(plan_sha256)
    }

    /// Drafts a decision from a finding that still holds and proposes it to
    /// the decision registry, with the finding's cited passages as
    /// evidence, then records on the finding that the author accepted it
    /// with that proposal. The decision stays proposed until the author
    /// reviews it in the registry: a council approves no canon.
    pub fn propose_council_decision(
        &self,
        plan_sha256: &ContentHash,
        proposal: CouncilDecisionProposal,
    ) -> Result<CouncilReport> {
        let decision_text = proposal.decision.trim();
        if decision_text.is_empty() {
            return Err(Error::InvalidTask("Write the decision to propose."));
        }
        let project = self.project().reopen()?;
        let (saved, run) = ran_council(&project, plan_sha256)?;
        let finding = council_finding(&run, proposal.stage_id, proposal.finding_id)?;
        let mut accepted = author_decision(
            &project,
            &saved.plan,
            plan_sha256,
            proposal.stage_id,
            finding,
            Disposition::Accept,
            None,
        )?;
        let validated = run.validate(&saved.plan, &project)?;
        validated.check_decision(&project, &accepted)?;
        let evidence = match validated.reconcile(&project)?.findings.remove(&finding.id) {
            Some(Carried::Current) => finding
                .evidence
                .iter()
                .map(|anchor| anchor.anchor.source.clone())
                .collect(),
            Some(Carried::Moved { sources }) => sources,
            _ => return Err(narrative_project::council::Error::Historical.into()),
        };
        let rationale = proposal
            .rationale
            .as_deref()
            .map(str::trim)
            .filter(|rationale| !rationale.is_empty())
            .unwrap_or(&finding.rationale)
            .to_owned();
        let (definition, update) = match proposal.revises {
            Some(id) => {
                let active = project.decision(id, None)?.summary.active_revision.ok_or(
                    Error::InvalidTask("Only an approved decision can be revised from a finding."),
                )?;
                let mut definition = project.decision(id, Some(active.id))?.definition;
                definition.decision = decision_text.to_owned();
                definition.rationale = rationale;
                for source in evidence {
                    if !definition.evidence.contains(&source) {
                        definition.evidence.push(source);
                    }
                }
                (definition, Some((id, Some(active))))
            }
            None => (
                DecisionDefinition {
                    schema_version: narrative_core::SCHEMA_VERSION,
                    scope: DecisionScope::Book,
                    decision: decision_text.to_owned(),
                    rationale,
                    visibility: Default::default(),
                    constraints: Vec::new(),
                    alternatives: Vec::new(),
                    evidence: dedup(evidence),
                    dependencies: Vec::new(),
                },
                None,
            ),
        };
        let proposed = project.propose_decision_definition(&definition, update, "author")?;
        accepted.proposal = Some(CouncilProposal::Decision {
            decision_id: proposed.summary.id,
            revision: proposed.version.revision,
            base: proposed.version.base,
        });
        project.record_council_decision(&saved.plan, &run, accepted)?;
        self.council_status(plan_sha256)
    }

    /// The saved run of a plan, checked against the project, without
    /// sending anything.
    pub fn council_status(&self, plan_sha256: &ContentHash) -> Result<CouncilReport> {
        council_report(&self.project().reopen()?, plan_sha256)
    }

    /// Runs, or resumes, the approved plan, saving it first when it is a
    /// draft. Completed stages are kept; a stage runs again only while its
    /// request is the approved one and it has attempts left.
    pub async fn run_council(
        &self,
        plan_sha256: &ContentHash,
        approval: &ContentHash,
        connection: &PassageConnection,
    ) -> Result<CouncilReport> {
        if approval != plan_sha256 {
            return Err(Error::InvalidTask(
                "Approve the exact council plan before running it.",
            ));
        }
        let project = self.project().reopen()?;
        let draft = self.council_drafts.get(plan_sha256);
        let saved = match &draft {
            Some(draft) => draft.clone(),
            None => Arc::new(project.council_plan(plan_sha256)?),
        };
        let plan = &saved.plan;
        let (label, _) = route(connection)?;
        if plan
            .stages
            .iter()
            .any(|stage| stage.model.connection != label)
        {
            return Err(Error::InvalidTask(
                "The council plan was approved for another connection. Plan it again.",
            ));
        }
        let gate = self.composer_runs.begin(plan.id)?;
        if draft.is_some() {
            project.save_council_plan(&saved)?;
            self.council_drafts.remove(plan_sha256);
        }
        let budget = plan.open_budget(&project, plan_sha256)?;
        let run = match project.council_run(plan)? {
            Some(run) => run,
            None => Run::pending(plan)?,
        };
        let context = Context {
            project: &project,
            saved: &saved,
            plan_sha256,
            connection,
            budget: &budget,
            gate: Mutex::new(gate),
            run: Mutex::new(run),
            reviews: Mutex::new(project.council_reviews(plan)?),
            flags: Flags::default(),
            semaphore: Semaphore::new(usize::from(plan.max_parallel.get())),
            error: Mutex::new(None),
        };
        if plan.require_current(&project).is_err() {
            context.flags.stale.store(true, Ordering::Relaxed);
        } else {
            join_all(
                (0..plan.stages.len())
                    .map(|index| self.run_stage(&context, index))
                    .collect(),
            )
            .await;
        }
        let run = context
            .run
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        project.save_council_run(plan, &run)?;
        if let Some(error) = context
            .error
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
        {
            return Err(error);
        }
        report(&project, plan, &run, &context.flags, budget.status()?)
    }

    async fn run_stage(&self, context: &Context<'_>, index: usize) {
        if let Err(error) = self.try_stage(context, index).await {
            context
                .error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert(error);
        }
    }

    async fn try_stage(&self, context: &Context<'_>, index: usize) -> Result<()> {
        let plan = &context.saved.plan;
        let stage = &plan.stages[index];
        let Purpose::Specialist { role, .. } = &stage.purpose else {
            return Ok(());
        };
        if context.stage(index, |stage| {
            matches!(stage.outcome, Outcome::Completed { .. })
        }) {
            return Ok(());
        }
        let _permit = context
            .semaphore
            .acquire()
            .await
            .map_err(|_| Error::InvalidTask("The council run ended."))?;
        if context.halted() {
            return Ok(());
        }
        let project = context.project;
        let anchor = match plan.scope.target {
            Target::Scene { scene_id } | Target::Selection { scene_id, .. } => Some(scene_id),
            Target::Chapter => last_scene(project, &plan.scope.source).ok(),
        };
        let Some(scene_id) = anchor else {
            context.flags.stale.store(true, Ordering::Relaxed);
            context.mark_stale(stage.id);
            return Ok(());
        };
        let selection = match plan.scope.target {
            Target::Selection { range, .. } => Some(range),
            _ => None,
        };
        // A stage sends only the request the author approved.
        let prepared = match prepare_role(
            project,
            SceneRef {
                source: plan.scope.source.clone(),
                scene_id,
            },
            selection,
            plan.scope.target == Target::Chapter,
            role,
            context.saved.instruction.as_deref().unwrap_or(""),
            settled_text(&context.saved.settled, &role.id).as_deref(),
            &context.saved.intent,
            context.connection,
            stage.id,
        ) {
            Ok(prepared)
                if ContentHash::of(&prepared.wire) == stage.request_sha256
                    && prepared.preview.model == stage.model.model_id =>
            {
                prepared
            }
            _ => {
                context.flags.stale.store(true, Ordering::Relaxed);
                context.mark_stale(stage.id);
                return Ok(());
            }
        };
        let request_sha256 = &stage.request_sha256;
        let mut number = context.stage(index, |run| run.attempts);
        let id = loop {
            number += 1;
            if number > stage.max_attempts.get() {
                context.update(index, |run| run.outcome = Outcome::Failed)?;
                return Ok(());
            }
            let id = AttemptId {
                run_id: stage.id,
                number,
            };
            match context.budget.hold(id, request_sha256, stage.estimate) {
                Ok(()) => break id,
                Err(narrative_project::Error::DispatchBudget(BudgetError::Exhausted)) => {
                    context.flags.exhausted.store(true, Ordering::Relaxed);
                    return Ok(());
                }
                // An attempt held or started before an interruption keeps
                // its number: release it if it never started, then use the
                // next one.
                Err(narrative_project::Error::DispatchBudget(BudgetError::Attempt(_))) => {
                    let _ = context.budget.release_unstarted(id, request_sha256);
                    context.update(index, |run| {
                        run.attempts = number;
                        run.outcome = Outcome::Interrupted;
                    })?;
                }
                Err(error) => return Err(error.into()),
            }
        };
        context.update(index, |run| {
            run.attempts = number;
            run.outcome = Outcome::Interrupted;
        })?;
        if context.halted() {
            context.budget.release_unstarted(id, request_sha256)?;
            return Ok(());
        }
        if let Err(error) = context.budget.start(id, request_sha256) {
            if matches!(
                error,
                narrative_project::Error::DispatchBudget(BudgetError::Exhausted)
            ) {
                context.budget.release_unstarted(id, request_sha256)?;
                context.flags.exhausted.store(true, Ordering::Relaxed);
                return Ok(());
            }
            return Err(error.into());
        }
        let Prepared {
            preview,
            review,
            wire,
        } = prepared;
        let route = serde_json::to_value(&preview.route)?;
        let record = |state: &str, result: Option<&Value>, observed: Observed| {
            json!({
                "schema_version": 1, "id": stage.id, "attempt": number, "state": state,
                "request_sha256": request_sha256, "approval_sha256": context.plan_sha256,
                "route": route, "requested_model": preview.model, "result": result,
                "dispatch_budget": ReceiptLink { budget_id: plan.id, observed },
            })
        };
        project.record_provider_attempt(
            stage.id,
            number,
            &record("started", None, Observed::default()),
            false,
        )?;
        let run = self.composer_runs.begin_in(stage.id, Some(plan.id))?;
        let progress = run.sends(usize::try_from(stage.estimate.input_tokens).unwrap_or(0));
        let sent = run
            .receive(
                context
                    .connection
                    .send_observed(&wire, &progress, || simulate(&review)),
            )
            .await;
        let attempt = match sent {
            Ok(attempt) => attempt,
            Err(_) => {
                project.record_provider_attempt(
                    stage.id,
                    number,
                    &record("finished", None, Observed::default()),
                    true,
                )?;
                return Ok(());
            }
        };
        let observed = match &attempt.metadata.usage {
            Some(usage) => Observed {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cost_micros: None,
            },
            None if matches!(context.connection, PassageConnection::Simulation) => Observed {
                input_tokens: Some(0),
                output_tokens: Some(0),
                cost_micros: None,
            },
            None => Observed::default(),
        };
        let metadata = serde_json::to_value(&attempt.metadata)?;
        project.record_provider_attempt(
            stage.id,
            number,
            &record("finished", Some(&metadata), observed),
            true,
        )?;
        if attempt.metadata.outcome == AttemptOutcome::Cancelled {
            context.flags.stopped.store(true, Ordering::Relaxed);
            return Ok(());
        }
        if crate::passage_revision::paused(&attempt).is_some() {
            context.flags.exhausted.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let Some(reply) = attempt
            .output
            .filter(|_| attempt.metadata.outcome == AttemptOutcome::Completed)
        else {
            return Ok(());
        };
        let submitted = review.submit(
            project,
            &reply,
            Some(ReviewExecution {
                run_id: stage.id,
                approval: context.plan_sha256.clone(),
                route,
                model: preview.model.clone(),
                attempt: metadata,
            }),
        );
        match submitted {
            Ok(view) => {
                let outcome = Outcome::Completed {
                    result_sha256: view.review_sha256.clone(),
                    findings: findings(&view, stage.visibility),
                };
                context.complete(index, view.run_id, outcome)?;
            }
            // The source changed while the role was reading it.
            Err(_) if plan.require_current(project).is_err() => {
                context.flags.stale.store(true, Ordering::Relaxed);
                context.mark_stale(stage.id);
            }
            Err(_) => {}
        }
        Ok(())
    }
}

/// Plans shown to the author and not approved yet, oldest first.
#[derive(Default)]
pub(crate) struct Drafts(Mutex<Vec<(ContentHash, Arc<SavedPlan>)>>);

impl Drafts {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(ContentHash, Arc<SavedPlan>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, plan_sha256: ContentHash, saved: Arc<SavedPlan>) {
        let mut drafts = self.lock();
        drafts.push((plan_sha256, saved));
        let extra = drafts.len().saturating_sub(MAX_DRAFTS);
        drafts.drain(..extra);
    }

    fn get(&self, plan_sha256: &ContentHash) -> Option<Arc<SavedPlan>> {
        self.lock()
            .iter()
            .find(|(sha256, _)| sha256 == plan_sha256)
            .map(|(_, saved)| saved.clone())
    }

    fn remove(&self, plan_sha256: &ContentHash) {
        self.lock().retain(|(sha256, _)| sha256 != plan_sha256);
    }
}

#[derive(Default)]
struct Flags {
    stopped: AtomicBool,
    exhausted: AtomicBool,
    stale: AtomicBool,
    stale_stages: Mutex<Vec<Uuid>>,
}

struct Context<'a> {
    project: &'a Project,
    saved: &'a SavedPlan,
    plan_sha256: &'a ContentHash,
    connection: &'a PassageConnection,
    budget: &'a DispatchBudget<'a>,
    gate: Mutex<crate::composer_runs::ComposerRun<'a>>,
    run: Mutex<Run>,
    flags: Flags,
    semaphore: Semaphore,
    /// The saved specialist review of each completed stage.
    reviews: Mutex<BTreeMap<Uuid, Uuid>>,
    error: Mutex<Option<Error>>,
}

impl Context<'_> {
    /// Whether no further stage may start: the author stopped the council,
    /// the budget is spent, the source changed or a stage failed hard.
    fn halted(&self) -> bool {
        let stopped = self
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stopped();
        if stopped {
            self.flags.stopped.store(true, Ordering::Relaxed);
        }
        stopped
            || self.flags.stopped.load(Ordering::Relaxed)
            || self.flags.exhausted.load(Ordering::Relaxed)
            || self.flags.stale.load(Ordering::Relaxed)
            || self
                .error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
    }

    fn stage<T>(
        &self,
        index: usize,
        read: impl FnOnce(&narrative_project::council::StageRun) -> T,
    ) -> T {
        read(
            &self
                .run
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stages[index],
        )
    }

    /// Changes one stage and saves the checkpoint at once.
    fn update(
        &self,
        index: usize,
        change: impl FnOnce(&mut narrative_project::council::StageRun),
    ) -> Result<()> {
        let mut run = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut run.stages[index]);
        Ok(self.project.save_council_run(&self.saved.plan, &run)?)
    }

    /// Completes a stage: its saved review is recorded before the
    /// checkpoint, so a completed stage always names its review.
    fn complete(&self, index: usize, review: Uuid, outcome: Outcome) -> Result<()> {
        let plan = &self.saved.plan;
        let mut run = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        let mut reviews = self.reviews.lock().unwrap_or_else(PoisonError::into_inner);
        reviews.insert(plan.stages[index].id, review);
        self.project.save_council_reviews(plan, &reviews)?;
        run.stages[index].outcome = outcome;
        Ok(self.project.save_council_run(plan, &run)?)
    }

    fn mark_stale(&self, stage: Uuid) {
        self.flags
            .stale_stages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(stage);
    }
}

/// Polls every stage together; the semaphore bounds how many send at once.
async fn join_all<F: Future<Output = ()>>(futures: Vec<F>) {
    let mut futures: Vec<_> = futures
        .into_iter()
        .map(|future| Some(Box::pin(future)))
        .collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for slot in &mut futures {
            if let Some(future) = slot {
                if future.as_mut().poll(cx).is_ready() {
                    *slot = None;
                } else {
                    pending = true;
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
}

/// How many settled findings one role is told about.
const MAX_SETTLED: usize = 40;

/// What a role is told of its own findings the author already settled, or
/// nothing when it has none.
fn settled_text(settled: &[SettledFinding], role: &str) -> Option<String> {
    let lines = settled
        .iter()
        .filter(|item| item.role == role)
        .map(|item| {
            let decision = match item.disposition {
                Disposition::Intentional => "The author keeps this as intentional.",
                _ => "The author dismissed this finding.",
            };
            let reason = item
                .reason
                .as_deref()
                .map(|reason| format!(" Reason: {}", reason.trim()))
                .unwrap_or_default();
            format!(
                "- On \"{}\": {} {decision}{reason}",
                item.quote,
                item.summary.trim()
            )
        })
        .collect::<Vec<_>>();
    (!lines.is_empty()).then(|| {
        format!(
            "You already made these findings on this text and the author settled them. Do not repeat them, in the same or other words. Report a substantially different problem on the same passage if you see one, and review everything else as usual: these decisions are not general preferences.\n{}",
            lines.join("\n")
        )
    })
}

/// How deep a chain of rechecks the report follows.
const MAX_FOLLOWS: usize = 8;

fn report(
    project: &Project,
    plan: &Plan,
    run: &Run,
    flags: &Flags,
    budget: Status,
) -> Result<CouncilReport> {
    report_at(project, plan, run, flags, budget, 0)
}

fn report_at(
    project: &Project,
    plan: &Plan,
    run: &Run,
    flags: &Flags,
    budget: Status,
    depth: usize,
) -> Result<CouncilReport> {
    let current = plan.require_current(project).is_ok();
    let reviews = project.council_reviews(plan)?;
    // Where each finding stands in the latest saved text. A run whose
    // evidence no longer checks gives none, and its findings count as
    // changed.
    let reconciled = run
        .validate(plan, project)
        .ok()
        .and_then(|checked| checked.reconcile(project).ok());
    let stale_stages = flags
        .stale_stages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    // The decision in force on each finding. A settled finding whose
    // passage changed is resolved: the author corrected, kept or dismissed
    // it, so it asks for no recheck of its own.
    let mut decided = BTreeMap::new();
    for decision in project.council_decisions(plan)? {
        decided.insert((decision.stage_id, decision.finding_id), decision);
    }
    let settled = |stage: Uuid, finding: Uuid| {
        decided
            .get(&(stage, finding))
            .is_some_and(|decision| decision.disposition != Disposition::Defer)
    };
    // What the author kept or dismissed stays so while its passage does.
    let closed = |stage: Uuid, finding: Uuid| {
        decided.get(&(stage, finding)).is_some_and(|decision| {
            matches!(
                decision.disposition,
                Disposition::Intentional | Disposition::Dismiss
            )
        })
    };
    let saved = project.council_plan(&run.plan_sha256)?;
    let settled_before = &saved.settled;
    let now = Guidance::current(project)?;
    let facts = project.approved_facts()?;
    let changed_facts = saved
        .facts
        .iter()
        .filter(|pin| facts.changed_since(pin))
        .collect::<Vec<_>>();
    let mut cited = Vec::new();
    let mut stages = plan
        .stages
        .iter()
        .zip(&run.stages)
        .map(|(stage, result)| {
            let role = match &stage.purpose {
                Purpose::Specialist { role, .. } => role.id.clone(),
                Purpose::Synthesis => "synthesis".into(),
            };
            let guidance = now.changed(&saved, stage);
            let (status, findings, review) = match &result.outcome {
                Outcome::Completed { findings, .. } => (
                    "completed",
                    findings.iter().map(clone_finding).collect(),
                    reviews.get(&stage.id).copied(),
                ),
                _ if !current || !guidance.is_empty() || stale_stages.contains(&stage.id) => {
                    ("stale", Vec::new(), None)
                }
                Outcome::Pending => ("pending", Vec::new(), None),
                Outcome::Interrupted => ("interrupted", Vec::new(), None),
                Outcome::Failed => ("failed", Vec::new(), None),
            };
            let last_attempt = match &result.outcome {
                Outcome::Completed { .. } => None,
                _ if result.attempts > 0 => project
                    .provider_attempt(stage.id, result.attempts)
                    .ok()
                    .flatten()
                    .and_then(|receipt| receipt["result"]["outcome"].as_str().map(str::to_owned)),
                _ => None,
            };
            let (mut changed, mut resolved, mut affected) = (0, 0, 0);
            for finding in &findings {
                let Some(anchor) = finding.evidence.first().map(|item| &item.anchor) else {
                    continue;
                };
                let carried = reconciled
                    .as_ref()
                    .and_then(|reconciled| reconciled.findings.get(&finding.id));
                let mut guidance = guidance.clone();
                if changed_facts.iter().any(|pin| rests_on(finding, pin)) {
                    guidance.push("facts");
                }
                let doubtful = !guidance.is_empty() && !closed(stage.id, finding.id);
                let (state, source) = match carried {
                    Some(Carried::Current) => (
                        if doubtful { "affected" } else { "current" },
                        anchor.source.clone(),
                    ),
                    Some(Carried::Moved { sources }) => (
                        if doubtful
                            || (!closed(stage.id, finding.id)
                                && reconciled
                                    .as_ref()
                                    .is_some_and(|known| known.affected.contains(&finding.id)))
                        {
                            "affected"
                        } else {
                            "moved"
                        },
                        sources[0].clone(),
                    ),
                    _ if settled(stage.id, finding.id) => ("resolved", anchor.source.clone()),
                    _ => ("changed", anchor.source.clone()),
                };
                changed += usize::from(state == "changed");
                resolved += usize::from(state == "resolved");
                affected += usize::from(state == "affected");
                cited.push(GroupedFinding {
                    plan_sha256: run.plan_sha256.clone(),
                    stage_id: stage.id,
                    role: role.clone(),
                    finding_id: finding.id,
                    summary: finding.summary.clone(),
                    severity: finding.severity,
                    quote: anchor.quote.clone(),
                    source,
                    state,
                    guidance,
                    relies_on: finding.relies_on.clone(),
                    settled_before: settled_before
                        .iter()
                        .find(|item| item.role == role && item.source == anchor.source)
                        .map(|item| item.disposition),
                });
            }
            StageReport {
                plan_sha256: run.plan_sha256.clone(),
                inherited: false,
                stage_id: stage.id,
                role,
                status,
                attempts: result.attempts,
                last_attempt,
                changed,
                resolved,
                affected,
                guidance,
                findings,
                review,
            }
        })
        .collect::<Vec<_>>();
    let mut decisions = decided
        .into_values()
        .map(|decision| DecisionView {
            plan_sha256: run.plan_sha256.clone(),
            stage_id: decision.stage_id,
            finding_id: decision.finding_id,
            disposition: decision.disposition,
            reason: decision.reason,
            proposal: decision.proposal,
        })
        .collect::<Vec<_>>();
    let own_roles = stages
        .iter()
        .map(|stage| stage.role.clone())
        .collect::<BTreeSet<_>>();
    let mut recheck = stages
        .iter()
        .filter(|stage| {
            stage.changed + stage.resolved + stage.affected > 0
                || ((!current || !stage.guidance.is_empty()) && stage.status != "completed")
        })
        .map(|stage| stage.role.clone())
        .collect::<BTreeSet<_>>();
    // A recheck keeps the earlier council's other roles, with the findings
    // that still hold on the latest text.
    if let Some(earlier) = plan.follows.as_ref().filter(|_| depth < MAX_FOLLOWS)
        && let Ok(before) = project.council_plan(earlier)
        && let Some(earlier_run) = project.council_run(&before.plan)?
    {
        let before = report_at(
            project,
            &before.plan,
            &earlier_run,
            &Flags::default(),
            before.plan.budget_status(project, earlier)?,
            depth + 1,
        )?;
        let kept = |role: &String| !own_roles.contains(role);
        // A role run again keeps its earlier findings that held on the text
        // it read again, unless it made a new one on the same passage. What
        // no longer held then is replaced by its new review. A later edit
        // applies to the findings kept as to its new ones.
        let earlier_items = before
            .groups
            .into_iter()
            .flat_map(|group| group.findings)
            .chain(before.changed)
            .chain(before.resolved)
            .collect::<Vec<_>>();
        let closed_before = before
            .decisions
            .iter()
            .filter(|decision| {
                matches!(
                    decision.disposition,
                    Disposition::Intentional | Disposition::Dismiss
                )
            })
            .map(|decision| (decision.stage_id, decision.finding_id))
            .collect::<BTreeSet<_>>();
        let standing = standing(project, &earlier_items, &closed_before, &saved);
        let renewed = plan
            .stages
            .iter()
            .zip(&run.stages)
            .filter_map(|(stage, result)| match (&stage.purpose, &result.outcome) {
                (Purpose::Specialist { role, .. }, Outcome::Completed { findings, .. }) => {
                    Some((role.id.as_str(), findings))
                }
                _ => None,
            })
            .flat_map(|(role, findings)| {
                findings
                    .iter()
                    .flat_map(|finding| &finding.evidence)
                    .map(move |item| (role, item.anchor.source.byte_range))
            })
            .collect::<Vec<_>>();
        let holds = |item: &GroupedFinding| {
            standing
                .get(&(item.stage_id, item.finding_id))
                .is_some_and(|range| {
                    !renewed.iter().any(|(role, new)| {
                        *role == item.role && new.start < range.end && range.start < new.end
                    })
                })
        };
        let carried = earlier_items
            .into_iter()
            .filter(|item| kept(&item.role) || holds(item))
            .collect::<Vec<_>>();
        // The rechecked roles whose kept findings a later edit reached.
        recheck.extend(
            carried
                .iter()
                .filter(|item| matches!(item.state, "changed" | "resolved" | "affected"))
                .filter(|item| own_roles.contains(&item.role))
                .map(|item| item.role.clone()),
        );
        for stage in &mut stages {
            let count = |state| {
                carried
                    .iter()
                    .filter(|item| item.role == stage.role && item.state == state)
                    .count()
            };
            stage.changed += count("changed");
            stage.resolved += count("resolved");
            stage.affected += count("affected");
        }
        let carried_keys = carried
            .iter()
            .map(|item| (item.stage_id, item.finding_id))
            .collect::<BTreeSet<_>>();
        cited.extend(carried);
        let inherited = before
            .stages
            .into_iter()
            .filter(|stage| kept(&stage.role) && stage.status == "completed")
            .map(|mut stage| {
                stage.inherited = true;
                stage
            })
            .collect::<Vec<_>>();
        decisions.extend(before.decisions.into_iter().filter(|decision| {
            carried_keys.contains(&(decision.stage_id, decision.finding_id))
                || inherited
                    .iter()
                    .any(|stage| stage.stage_id == decision.stage_id)
        }));
        recheck.extend(
            inherited
                .iter()
                .filter(|stage| stage.changed + stage.resolved + stage.affected > 0)
                .map(|stage| stage.role.clone()),
        );
        stages.extend(inherited);
    }
    let scope_changed = reconciled
        .as_ref()
        .is_none_or(|reconciled| reconciled.scope_changed);
    if recheck.is_empty() && scope_changed {
        recheck.extend(own_roles.iter().cloned());
    }
    // A role with nothing to report may have something to say under other
    // decisions or style rules.
    recheck.extend(
        stages
            .iter()
            .filter(|stage| !stage.guidance.is_empty())
            .map(|stage| stage.role.clone()),
    );
    let (resolved, cited): (Vec<_>, Vec<_>) =
        cited.into_iter().partition(|item| item.state == "resolved");
    let (changed, kept): (Vec<_>, Vec<_>) =
        cited.into_iter().partition(|item| item.state == "changed");
    let coverage = Coverage {
        target: match plan.scope.target {
            Target::Chapter => "chapter",
            Target::Scene { .. } => "scene",
            Target::Selection { .. } => "selection",
        },
        scene_id: match plan.scope.target {
            Target::Chapter => None,
            Target::Scene { scene_id } | Target::Selection { scene_id, .. } => Some(scene_id),
        },
        reviewed: match plan.scope.target {
            Target::Selection { range, .. } => Some(range),
            _ => None,
        },
        answered: stages
            .iter()
            .filter(|stage| stage.status == "completed")
            .count(),
        roles: stages.len(),
        context: plan
            .stages
            .iter()
            .filter_map(|stage| match &stage.purpose {
                Purpose::Specialist {
                    role,
                    required_context,
                    ..
                } => Some(RoleContext {
                    role: role.id.clone(),
                    sources: required_context.iter().copied().collect(),
                }),
                Purpose::Synthesis => None,
            })
            .collect(),
    };
    Ok(CouncilReport {
        plan_sha256: run.plan_sha256.clone(),
        plan_id: plan.id,
        current,
        complete: stages
            .iter()
            .filter(|stage| !stage.inherited)
            .all(|stage| stage.status == "completed"),
        stopped: flags.stopped.load(Ordering::Relaxed),
        exhausted: flags.exhausted.load(Ordering::Relaxed),
        follows: plan.follows.clone(),
        scope_changed,
        recheck_roles: recheck.into_iter().collect(),
        groups: groups(kept),
        changed,
        resolved,
        outdated_facts: facts
            .outdated()
            .into_iter()
            .filter(|passage| passage.source.document_id == plan.scope.source.document_id)
            .collect(),
        decisions,
        coverage,
        stages,
        budget,
    })
}

/// The decisions that can be sent to a council now.
fn shared_decisions(project: &Project) -> Result<Vec<(DecisionRef, DecisionDefinition)>> {
    Ok(shareable_decisions(project).map_err(narrative_workflows::specialist::Error::from)?)
}

/// The style rules as they are now, by checksum; none when there are none.
fn style(project: &Project) -> Result<Option<ContentHash>> {
    Ok(project
        .editorial_rules(EditorialRules::Style)?
        .filter(|style| !style.trim().is_empty())
        .map(|style| ContentHash::of(style.as_bytes())))
}

/// What roles are sent besides the text, as it is now.
struct Guidance {
    decisions: BTreeMap<Uuid, DecisionRevision>,
    style: Option<ContentHash>,
}

impl Guidance {
    fn current(project: &Project) -> Result<Self> {
        Ok(Self {
            decisions: project
                .decisions(false)?
                .into_iter()
                .filter_map(|decision| Some((decision.id, decision.active_revision?)))
                .collect(),
            style: style(project)?,
        })
    }

    /// Which of what the stage was sent is no longer so.
    fn changed(&self, saved: &SavedPlan, stage: &Stage) -> Vec<&'static str> {
        let decisions = stage.received(ContextSource::ApprovedEditorialIntent)
            && saved
                .intent
                .iter()
                .any(|shared| self.decisions.get(&shared.id) != Some(&shared.revision));
        let style = stage.received(ContextSource::ApplicableStyle)
            && saved.style_sha256.is_some()
            && saved.style_sha256 != self.style;
        [("decisions", decisions), ("style", style)]
            .into_iter()
            .filter_map(|(name, changed)| changed.then_some(name))
            .collect()
    }
}

/// Whether a finding judges a passage that establishes or uses a fact, or
/// the whole text, which does.
fn rests_on(finding: &Finding, fact: &FactPin) -> bool {
    finding
        .relies_on
        .as_ref()
        .is_some_and(|reliance| reliance.whole_text)
        || finding
            .evidence
            .iter()
            .any(|item| fact.blocks.contains(&item.anchor.source.block_id))
}

/// Whether a role of an earlier council was told the same decisions and
/// style rules in a later one.
fn told_the_same(earlier: &SavedPlan, later: &SavedPlan, role: &str) -> bool {
    let stage = |saved: &SavedPlan| {
        saved.plan.stages.iter().position(
            |stage| matches!(&stage.purpose, Purpose::Specialist { role: own, .. } if own.id == role),
        )
    };
    let (Some(before), Some(after)) = (stage(earlier), stage(later)) else {
        return true;
    };
    let (before, after) = (&earlier.plan.stages[before], &later.plan.stages[after]);
    let decisions = |saved: &SavedPlan, stage: &Stage| {
        if stage.received(ContextSource::ApprovedEditorialIntent) {
            saved
                .intent
                .iter()
                .map(|shared| (shared.id, shared.revision.id))
                .collect()
        } else {
            BTreeSet::new()
        }
    };
    // A plan saved before the style was recorded cannot tell.
    let style = |saved: &SavedPlan, stage: &Stage| {
        if stage.received(ContextSource::ApplicableStyle) {
            saved.style_sha256.clone().map(Some)
        } else {
            Some(None)
        }
    };
    decisions(earlier, before) == decisions(later, after)
        && match (style(earlier, before), style(later, after)) {
            (Some(before), Some(after)) => before == after,
            _ => true,
        }
}

/// Where each of these findings stood when a later council read its text,
/// by stage and finding, for those that still held there: their passage
/// unchanged, nothing else they rely on edited and their role told the
/// same, unless the author had closed them.
fn standing(
    project: &Project,
    items: &[GroupedFinding],
    closed: &BTreeSet<(Uuid, Uuid)>,
    later: &SavedPlan,
) -> BTreeMap<(Uuid, Uuid), ByteRange> {
    let plans = items
        .iter()
        .map(|item| &item.plan_sha256)
        .collect::<HashSet<_>>();
    let mut standing = BTreeMap::new();
    for sha256 in plans {
        let Ok((saved, run)) = ran_council(project, sha256) else {
            continue;
        };
        let Ok(reconciled) = run
            .validate(&saved.plan, project)
            .and_then(|checked| checked.reconcile_at(project, &later.plan.scope.source))
        else {
            continue;
        };
        for item in items.iter().filter(|item| item.plan_sha256 == *sha256) {
            let key = (item.stage_id, item.finding_id);
            if !closed.contains(&key) && !told_the_same(&saved, later, &item.role) {
                continue;
            }
            let Ok(finding) = council_finding(&run, item.stage_id, item.finding_id) else {
                continue;
            };
            let same_facts = saved
                .facts
                .iter()
                .filter(|fact| rests_on(finding, fact))
                .all(|fact| {
                    later
                        .facts
                        .iter()
                        .any(|now| now.assertion == fact.assertion && now.evidence == fact.evidence)
                });
            if !closed.contains(&key) && !same_facts {
                continue;
            }
            let range = match reconciled.findings.get(&item.finding_id) {
                Some(Carried::Current) => finding
                    .evidence
                    .first()
                    .map(|item| item.anchor.source.byte_range),
                Some(Carried::Moved { sources })
                    if closed.contains(&key) || !reconciled.affected.contains(&item.finding_id) =>
                {
                    sources.first().map(|source| source.byte_range)
                }
                _ => None,
            };
            if let Some(range) = range {
                standing.insert(key, range);
            }
        }
    }
    standing
}

/// The saved report of a council, read from its checkpoint without sending
/// or recovering anything. Its stored evidence is checked against the exact
/// reviewed revision first.
fn ran_council(project: &Project, plan_sha256: &ContentHash) -> Result<(SavedPlan, Run)> {
    let saved = project.council_plan(plan_sha256)?;
    let run = project
        .council_run(&saved.plan)?
        .ok_or(Error::InvalidTask("The council has not run yet."))?;
    Ok((saved, run))
}

fn council_finding(run: &Run, stage_id: Uuid, finding_id: Uuid) -> Result<&Finding> {
    run.stages
        .iter()
        .filter(|stage| stage.stage_id == stage_id)
        .find_map(|stage| match &stage.outcome {
            Outcome::Completed { findings, .. } => {
                findings.iter().find(|finding| finding.id == finding_id)
            }
            _ => None,
        })
        .ok_or(Error::InvalidTask("The council has no such finding."))
}

fn author_decision(
    project: &Project,
    plan: &Plan,
    plan_sha256: &ContentHash,
    stage_id: Uuid,
    finding: &Finding,
    disposition: Disposition,
    reason: Option<String>,
) -> Result<AuthorDecision> {
    Ok(AuthorDecision {
        schema_version: FormatVersion,
        plan_sha256: plan_sha256.clone(),
        stage_id,
        finding_id: finding.id,
        finding_sha256: finding.fingerprint()?,
        disposition,
        actor: "author".into(),
        reason,
        source: project
            .chapter_by_id(plan.scope.source.document_id)
            .ok()
            .map(|chapter| RevisionBinding::new(chapter.chapter().document_id, chapter.revision()))
            .filter(|latest| *latest != plan.scope.source),
        proposal: None,
    })
}

fn dedup(sources: Vec<SourceRef>) -> Vec<SourceRef> {
    let mut unique = Vec::with_capacity(sources.len());
    for source in sources {
        if !unique.contains(&source) {
            unique.push(source);
        }
    }
    unique
}

pub fn council_report(project: &Project, plan_sha256: &ContentHash) -> Result<CouncilReport> {
    let saved = project.council_plan(plan_sha256)?;
    let run = match project.council_run(&saved.plan)? {
        Some(run) => run,
        None => Run::pending(&saved.plan)?,
    };
    run.validate(&saved.plan, project)?;
    let budget = saved.plan.budget_status(project, plan_sha256)?;
    report(project, &saved.plan, &run, &Flags::default(), budget)
}

/// The findings of a council that still hold on the revision a review
/// reads, within the reviewed range, as evidence for that review, with the
/// author's decisions on them. Findings on passages edited since, those that
/// rely on other text edited since, and those of a council on another
/// chapter, are left out.
pub(crate) fn review_evidence(
    project: &Project,
    plan_sha256: &ContentHash,
    source: &RevisionBinding,
    range: ByteRange,
) -> Result<String> {
    let report = council_report(project, plan_sha256)?;
    let decided = report
        .decisions
        .iter()
        .map(|decision| {
            (
                (decision.stage_id, decision.finding_id),
                decision.disposition,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut lines = Vec::new();
    for item in report.groups.iter().flat_map(|group| &group.findings) {
        let cited = item.source.byte_range;
        if item.state == "affected"
            || item.source.document_id != source.document_id
            || item.source.revision_id != source.revision_id
            || item.source.revision_sha256 != source.sha256
            || cited.start < range.start
            || cited.end > range.end
        {
            continue;
        }
        let decision = match decided.get(&(item.stage_id, item.finding_id)) {
            Some(Disposition::Accept) => " The author accepted this finding.",
            Some(Disposition::Intentional) => {
                " The author keeps this as intentional: do not recommend changing it."
            }
            Some(Disposition::Dismiss) => {
                " The author dismissed this finding: do not raise it again."
            }
            Some(Disposition::Defer) => " The author left this for later.",
            None => match item.settled_before {
                Some(Disposition::Intentional) => {
                    " The author kept this passage as intentional after an earlier finding by this role."
                }
                Some(_) => " The author dismissed an earlier finding by this role on this passage.",
                None => "",
            },
        };
        let severity = match item.severity {
            Severity::Blocking => "blocking",
            Severity::Warning => "important",
            Severity::Advisory => "advisory",
        };
        lines.push(format!(
            "- {} ({severity}) on \"{}\": {}{decision}",
            item.role,
            item.quote,
            item.summary.trim()
        ));
    }
    if lines.is_empty() {
        return Err(Error::InvalidTask(
            "This council has no finding that still holds in the reviewed text.",
        ));
    }
    Ok(format!(
        "An editorial council of specialist roles already reviewed this text. Each line is one role's finding, an opinion to weigh rather than a fact. Turn them into a short list of actions, most important first: merge findings that agree, leave out those the author kept or dismissed, keep material disagreements between roles visible, and respect the author's decisions. Quote only the reviewed text.\n{}",
        lines.join("\n")
    ))
}

/// Groups findings by overlapping cited passages, each finding whole and
/// attributed. Groups overlapping passages, most severe first, then the passages more
/// roles commented on, then in manuscript order.
fn groups(mut cited: Vec<GroupedFinding>) -> Vec<FindingGroup> {
    cited.sort_by_key(|item| (item.source.byte_range.start, item.source.byte_range.end));
    let mut groups: Vec<FindingGroup> = Vec::new();
    for item in cited {
        let range = item.source.byte_range;
        match groups.last_mut() {
            Some(group) if range.start < group.byte_range.end => {
                group.byte_range.end = group.byte_range.end.max(range.end);
                if rank(item.severity) > rank(group.severity) {
                    group.severity = item.severity;
                }
                group.findings.push(item);
            }
            _ => groups.push(FindingGroup {
                byte_range: range,
                severity: item.severity,
                roles: 0,
                findings: vec![item],
            }),
        }
    }
    for group in &mut groups {
        group.roles = group
            .findings
            .iter()
            .map(|item| &item.role)
            .collect::<BTreeSet<_>>()
            .len();
        group
            .findings
            .sort_by_key(|item| std::cmp::Reverse(rank(item.severity)));
    }
    groups.sort_by_key(|group| {
        (
            std::cmp::Reverse(rank(group.severity)),
            std::cmp::Reverse(group.roles),
            group.byte_range.start,
        )
    });
    groups
}

fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Advisory => 0,
        Severity::Warning => 1,
        Severity::Blocking => 2,
    }
}

fn clone_finding(finding: &Finding) -> Finding {
    serde_json::from_value(serde_json::to_value(finding).expect("finding serializes"))
        .expect("finding round-trips")
}

/// The council findings of a saved specialist review: each grounded quote,
/// with its exact source, as visible as the stage that made it.
fn findings(view: &View, visibility: Visibility) -> Vec<Finding> {
    view.findings
        .iter()
        .map(|scoped| {
            let quote = scoped.finding.quote.clone();
            let source: SourceRef = scoped.source.clone();
            Finding {
                id: uuid_of(&scoped.id),
                kind: FindingKind::LiteraryJudgement,
                category: view.role.id.clone(),
                severity: scoped.severity.unwrap_or(Severity::Advisory),
                summary: scoped.finding.comment.clone(),
                rationale: scoped.finding.comment.clone(),
                visibility,
                evidence: vec![Anchor {
                    anchor: SourceAnchor {
                        source,
                        span_sha256: ContentHash::of(quote.as_bytes()),
                        quote,
                    },
                    visibility,
                }],
                relies_on: scoped.relies_on.clone(),
            }
        })
        .collect()
}

fn uuid_of(hash: &ContentHash) -> Uuid {
    let hex = &hash.as_str()[..32];
    Uuid::from_u128(u128::from_str_radix(hex, 16).unwrap_or_default())
}

/// The specialist task for a target. A chapter review answers the
/// author's question, if any, as its instruction.
fn task(target: &Target, question: bool) -> Task {
    match (target, question) {
        (Target::Chapter, _) => Task::ReviewChapter,
        (_, true) => Task::Consult,
        (Target::Selection { .. }, false) => Task::ReviewSelection,
        (Target::Scene { .. }, false) => Task::ReviewScene,
    }
}

/// The last scene of the saved revision, which anchors a chapter review.
fn last_scene(project: &Project, source: &RevisionBinding) -> Result<Uuid> {
    let chapter = project.chapter_by_id(source.document_id)?;
    if RevisionBinding::new(source.document_id, chapter.revision()) != *source {
        return Err(Error::InvalidTask(
            "The chapter changed. Plan the council on its current saved revision.",
        ));
    }
    chapter
        .revision()
        .scenes
        .last()
        .map(|scene| scene.id)
        .ok_or(Error::InvalidTask("The chapter has no scene to review."))
}

/// The connection a plan names, and how it bills.
fn route(connection: &PassageConnection) -> Result<(&'static str, Billing)> {
    Ok(match connection {
        PassageConnection::Simulation => ("simulation", Billing::Local),
        PassageConnection::Local(_) => ("local", Billing::Local),
        PassageConnection::Subscription(_) => ("subscription", Billing::SubscriptionAllowance),
        PassageConnection::OpenAi(_) => {
            return Err(Error::InvalidTask(
                "A council on the metered API needs a cost ceiling, which Plume cannot estimate yet. Use a local or plan connection.",
            ));
        }
    })
}

fn roles(request: &CouncilRequest) -> Result<Vec<String>> {
    let mut roles = request.roles.clone();
    if let Some(name) = &request.preset {
        let (_, preset) = PRESETS
            .iter()
            .find(|(preset, _)| preset == name)
            .ok_or(Error::InvalidTask("Unknown council preset."))?;
        roles.extend(preset.iter().map(|role| (*role).to_owned()));
    }
    let mut seen = BTreeSet::new();
    roles.retain(|role| seen.insert(role.clone()));
    if roles.is_empty() || roles.len() > MAX_ROLES {
        return Err(Error::InvalidTask(
            "Choose between one and eight roles, or a preset.",
        ));
    }
    Ok(roles)
}
