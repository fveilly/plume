//! Revision-bound generation plans, checkpoints and explicit creation review.
mod stream;

pub use stream::{run_mock, submit_external};

use narrative_context::authoring::{self, Budget, ContextSpec, Grant, Profile};
use narrative_core::ContentHash;
use narrative_project::{
    CreationApplied, CreationPlacement, CreationReview, EditorialRules, Project, RevisionBinding,
    authoring::{
        ArtifactRef, DraftContent, DraftProposal, EditScope, EditTarget, FormatVersion,
        GenerationCheckpoint, GenerationPlan, GenerationStage, GenerationStrategy,
        GenerationTarget, PlannedScene, ReadScope, StageProgress,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::ops::Range;
use thiserror::Error;
use uuid::Uuid;

const PROFILE: &str = "mock_stream_v1";
const MAX_STAGES: usize = 32;
const MAX_STAGE_BYTES: usize = 256 * 1024;
const EXCERPT_BYTES: usize = 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneBrief {
    pub brief: String,
    pub target_words: Option<u32>,
}

pub struct Prepare {
    pub grant: ContentHash,
    pub brief: String,
    pub strategy: GenerationStrategy,
    pub outline: Vec<SceneBrief>,
    pub read_scope: ReadScope,
    pub budget: Budget,
    pub total_output_units: u64,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Context(#[from] authoring::Error),
    #[error(transparent)]
    PostEdit(#[from] crate::post_edit::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("use a nonempty brief and a valid outline for the reserved chapter or scene")]
    InvalidPlan,
    #[error(
        "generation requires a positive total budget and an output cap of 1–262144 bytes per stage"
    )]
    InvalidBudget,
    #[error(
        "the frozen generation inputs changed; inspect the saved candidates and prepare a fresh plan for further work"
    )]
    StaleInputs,
    #[error("the generation checkpoint changed; reopen it and preview again")]
    Changed,
    #[error("generation artifacts do not match this session")]
    InvalidArtifact,
    #[error(
        "a stage is already active; cancel it before starting another or resuming an interrupted process"
    )]
    Active,
    #[error("all generation stages are complete")]
    Complete,
    #[error("the stage has no remaining output budget")]
    Exhausted,
    #[error("only an incomplete stage can be restarted")]
    NotIncomplete,
    #[error("preview the current generation stage and approve its exact digest")]
    ApprovalRequired,
    #[error("a stream event exceeds the maximum encoded event size")]
    EventTooLarge,
    #[error("a mock run may contain at most 256 stream events")]
    TooManyEvents,
    #[error("an output chunk is empty or would exceed the approved output reserve")]
    InvalidChunk,
    #[error("only completed, unaccepted stages can be staged for acceptance")]
    Incomplete,
    #[error("apply the exact creation proposal staged for this session")]
    InvalidAcceptance,
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize)]
pub struct View {
    pub id: Uuid,
    pub plan: GenerationPlan,
    pub checkpoint: GenerationCheckpoint,
    pub active_run: Option<Uuid>,
    pub staged: Vec<Option<String>>,
    pub pending_creation_sha256: Option<ContentHash>,
    pub accepted: Vec<CreationApplied>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub id: Uuid,
    pub stage: usize,
    pub target: GenerationTarget,
    pub checkpoint: ArtifactRef,
    pub approval_sha256: ContentHash,
    pub input_units: usize,
    pub input_cap: usize,
    pub max_new_output_units: usize,
    pub context: authoring::Packet,
    pub inherited_rules: Rules,
    pub preceding_draft_excerpt: Option<String>,
    pub incomplete_draft_excerpt: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Rules {
    book: Option<String>,
    style: Option<String>,
}

#[derive(Serialize)]
struct StageRequest<'a, T> {
    context: T,
    inherited_rules: &'a Rules,
    preceding_draft_excerpt: Option<&'a str>,
    incomplete_draft_excerpt: Option<&'a str>,
}

impl<'a, T> StageRequest<'a, T> {
    fn with_context<U>(self, context: U) -> StageRequest<'a, U> {
        StageRequest {
            context,
            inherited_rules: self.inherited_rules,
            preceding_draft_excerpt: self.preceding_draft_excerpt,
            incomplete_draft_excerpt: self.incomplete_draft_excerpt,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    schema_version: FormatVersion<1>,
    id: Uuid,
    project_id: Uuid,
    plan: ArtifactRef,
    checkpoint: ArtifactRef,
    current_grant: Option<ContentHash>,
    active_run: Option<Uuid>,
    pending: Option<PendingAcceptance>,
    accepted: Vec<CreationApplied>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    profile: String,
    initial_grant: ContentHash,
    read_scope: ReadScope,
    budget: Budget,
    rules_sha256: ContentHash,
    total_output_units: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingAcceptance {
    stages: Range<usize>,
    proposal: ContentHash,
}

struct State {
    expected: ContentHash,
    head: Head,
    plan: GenerationPlan,
    settings: Settings,
    checkpoint: GenerationCheckpoint,
}

pub fn prepare(project: &Project, options: Prepare) -> Result<View> {
    let (scope, _) = project.authoring_creation_context(&options.grant, None)?;
    let direct = options.strategy == GenerationStrategy::Direct;
    let new_chapter = matches!(scope.target, EditTarget::NewChapter { .. });
    if options.brief.trim().is_empty()
        || options
            .outline
            .iter()
            .any(|scene| scene.brief.trim().is_empty() || scene.target_words == Some(0))
        || (direct && !options.outline.is_empty())
        || (!direct && (options.outline.is_empty() || options.outline.len() > MAX_STAGES))
        || (!new_chapter && options.outline.len() > 1)
    {
        return Err(Error::InvalidPlan);
    }
    if !(1..=MAX_STAGE_BYTES).contains(&options.budget.output_reserve)
        || options.total_output_units == 0
    {
        return Err(Error::InvalidBudget);
    }
    let scene_id = match scope.target {
        EditTarget::NewScene { scene_id, .. } => Some(scene_id),
        _ => None,
    };
    let scenes: Vec<_> = options
        .outline
        .into_iter()
        .map(|scene| PlannedScene {
            scene_id: scene_id.unwrap_or_else(Uuid::new_v4),
            brief: scene.brief,
            target_words: scene.target_words,
        })
        .collect();
    let settings = Settings {
        profile: PROFILE.to_owned(),
        initial_grant: options.grant.clone(),
        read_scope: options.read_scope,
        budget: options.budget,
        rules_sha256: hash(&rules(project)?)?,
        total_output_units: options.total_output_units,
    };
    let id = Uuid::new_v4();
    let brief = ArtifactRef {
        id: Uuid::new_v4(),
        sha256: project
            .generation_storage()
            .put_artifact(options.brief.as_bytes())?,
    };
    let plan = GenerationPlan {
        schema_version: FormatVersion,
        id: Uuid::new_v4(),
        session_id: id,
        scope_id: scope.id,
        brief,
        strategy: options.strategy,
        scenes,
        dependencies: settings.read_scope.references.clone(),
        execution_plan_sha256: store(project, &settings)?,
    };
    let plan_ref = ArtifactRef {
        id: plan.id,
        sha256: store(project, &plan)?,
    };
    let targets = if direct {
        vec![match scope.target {
            EditTarget::NewChapter { document_id, .. } => GenerationTarget::Chapter { document_id },
            EditTarget::NewScene { scene_id, .. } => GenerationTarget::Scene { scene_id },
            EditTarget::Ranges { .. } | EditTarget::TranslationRange { .. } => {
                return Err(Error::InvalidPlan);
            }
        }]
    } else {
        plan.scenes
            .iter()
            .map(|scene| GenerationTarget::Scene {
                scene_id: scene.scene_id,
            })
            .collect()
    };
    let checkpoint = GenerationCheckpoint {
        schema_version: FormatVersion,
        id: Uuid::new_v4(),
        plan: plan_ref.clone(),
        previous: None,
        stages: targets
            .into_iter()
            .map(|target| GenerationStage {
                target,
                dependencies: plan.dependencies.clone(),
                progress: StageProgress::Pending,
            })
            .collect(),
        usage_run_ids: Vec::new(),
        remaining_tokens: Some(options.total_output_units),
    };
    let head = Head {
        schema_version: FormatVersion,
        id,
        project_id: project.config().project_id,
        plan: plan_ref,
        checkpoint: ArtifactRef {
            id: checkpoint.id,
            sha256: store(project, &checkpoint)?,
        },
        current_grant: Some(options.grant),
        active_run: None,
        pending: None,
        accepted: Vec::new(),
    };
    let state = State {
        expected: hash(&head)?,
        head,
        plan,
        settings,
        checkpoint,
    };
    let initial = build_preview(project, &state)?;
    let envelope_bytes = serde_json::to_vec(&StageRequest {
        context: (),
        inherited_rules: &initial.inherited_rules,
        preceding_draft_excerpt: None,
        incomplete_draft_excerpt: None,
    })?
    .len()
        - "null".len();
    for (index, _) in state.plan.scenes.iter().enumerate().skip(1) {
        compile_stage(
            project,
            &state,
            index,
            initial.max_new_output_units,
            envelope_bytes,
        )?;
    }
    project
        .generation_storage()
        .create(id, &serde_json::to_vec(&state.head)?)?;
    view(project, state)
}

pub fn inspect(project: &Project, id: Uuid) -> Result<View> {
    view(project, load(project, id)?)
}

pub fn preview(project: &Project, id: Uuid) -> Result<Preview> {
    let _lock = project.generation_storage().lock_execution(id)?;
    let mut state = load(project, id)?;
    require_idle(&state)?;
    ensure_grant(project, &mut state)?;
    build_preview(project, &state)
}

/// Open the exact saved target for an external client without reserving another placement.
pub fn preview_saved(project: &Project, id: Uuid) -> Result<Preview> {
    let state = load(project, id)?;
    require_idle(&state)?;
    build_preview(project, &state)
}

pub fn cancel(project: &Project, id: Uuid) -> Result<View> {
    loop {
        let mut state = load(project, id)?;
        if state.head.active_run.take().is_none() {
            return view(project, state);
        }
        match save_head(project, &mut state) {
            Ok(()) => return view(project, state),
            Err(Error::Changed) => continue,
            Err(error) => return Err(error),
        }
    }
}

pub fn restart(project: &Project, id: Uuid) -> Result<View> {
    let _lock = project.generation_storage().lock_execution(id)?;
    let mut state = load(project, id)?;
    require_idle(&state)?;
    let index = next_stage(&state).ok_or(Error::Complete)?;
    if !matches!(
        state.checkpoint.stages[index].progress,
        StageProgress::Incomplete { .. }
    ) {
        return Err(Error::NotIncomplete);
    }
    check_inputs(project, &state)?;
    state.checkpoint.stages[index].progress = StageProgress::Pending;
    save_checkpoint(project, &mut state)?;
    view(project, state)
}

pub fn review(project: &Project, id: Uuid, whole_chapter: bool) -> Result<CreationReview> {
    let _lock = project.generation_storage().lock_execution(id)?;
    let mut state = load(project, id)?;
    require_idle(&state)?;
    ensure_grant(project, &mut state)?;
    let first = first_unaccepted(&state).ok_or(Error::Incomplete)?;
    let grant = state
        .head
        .current_grant
        .as_ref()
        .ok_or(Error::InvalidArtifact)?;
    let scope = check_inputs(project, &state)?;
    let stages = if whole_chapter {
        if first != 0 || !matches!(scope.target, EditTarget::NewChapter { .. }) {
            return Err(Error::InvalidAcceptance);
        }
        0..state.checkpoint.stages.len()
    } else {
        first..first + 1
    };
    let bodies = stages
        .clone()
        .map(|index| {
            if !matches!(
                state.checkpoint.stages[index].progress,
                StageProgress::Completed { .. }
            ) {
                return Err(Error::Incomplete);
            }
            staged_text(project, &state, index)?.ok_or(Error::InvalidArtifact)
        })
        .collect::<Result<Vec<_>>>()?;
    let separator = format!("\n\n{}\n\n", project.config().scene_separator);
    let markdown = bodies.join(&separator);
    let scene_count = match state.plan.strategy {
        GenerationStrategy::PlanFirst => Some(stages.len()),
        GenerationStrategy::Direct => None,
    };
    project.validate_generated_unit(&markdown, scene_count)?;
    let review = project.propose_creation(grant, &markdown)?;
    state.head.pending = Some(PendingAcceptance {
        stages,
        proposal: review.proposal_sha256.clone(),
    });
    save_head(project, &mut state)?;
    Ok(review)
}

pub fn apply(project: &Project, id: Uuid, proposal: &ContentHash) -> Result<CreationApplied> {
    let _lock = project.generation_storage().lock_execution(id)?;
    let mut state = load(project, id)?;
    require_idle(&state)?;
    if let Some(receipt) = state
        .head
        .accepted
        .iter()
        .find(|receipt| &receipt.proposal_sha256 == proposal)
    {
        return Ok(receipt.clone());
    }
    let pending = state
        .head
        .pending
        .take()
        .filter(|pending| &pending.proposal == proposal)
        .ok_or(Error::InvalidAcceptance)?;
    if Some(pending.stages.start) != first_unaccepted(&state)
        || pending.stages.is_empty()
        || state
            .checkpoint
            .stages
            .get(pending.stages.clone())
            .is_none_or(|stages| {
                stages.iter().any(|stage| {
                    !matches!(
                        stage.progress,
                        StageProgress::Completed {
                            accepted_revision: None,
                            ..
                        }
                    )
                })
            })
    {
        return Err(Error::InvalidArtifact);
    }
    let receipt =
        project.apply_creation_checked(proposal, || check_inputs(project, &state).map(|_| ()))?;
    let binding = RevisionBinding {
        document_id: receipt.document_id,
        revision_id: receipt.revision_id,
        sha256: receipt.revision_sha256.clone(),
    };
    for stage in &mut state.checkpoint.stages[pending.stages] {
        let StageProgress::Completed {
            accepted_revision, ..
        } = &mut stage.progress
        else {
            return Err(Error::InvalidArtifact);
        };
        *accepted_revision = Some(binding.clone());
    }
    state.head.accepted.push(receipt.clone());
    state.head.current_grant = None;
    save_checkpoint(project, &mut state)?;
    Ok(receipt)
}

pub fn accepted_edit(
    project: &Project,
    id: Uuid,
    proposal: &ContentHash,
) -> Result<crate::post_edit::AcceptedEdit> {
    let state = load(project, id)?;
    let receipt = state
        .head
        .accepted
        .iter()
        .find(|receipt| &receipt.proposal_sha256 == proposal)
        .ok_or(crate::post_edit::Error::NotAccepted)?;
    let manifest = project.manifest()?;
    let chapter = manifest
        .chapters
        .iter()
        .find(|chapter| chapter.document_id == receipt.document_id)
        .ok_or(narrative_project::Error::UnknownDocument(
            receipt.document_id,
        ))?;
    let revision = chapter
        .revision(receipt.revision_id)
        .filter(|revision| revision.sha256 == receipt.revision_sha256)
        .ok_or(Error::InvalidArtifact)?;
    let before = revision
        .parent_revision_id
        .map(|id| {
            chapter
                .revision(id)
                .map(|base| RevisionBinding::new(chapter.document_id, base))
                .ok_or(Error::InvalidArtifact)
        })
        .transpose()?;
    Ok(crate::post_edit::AcceptedEdit {
        before,
        after: RevisionBinding::new(chapter.document_id, revision),
    })
}

fn build_preview(project: &Project, state: &State) -> Result<Preview> {
    let index = next_stage(state).ok_or(Error::Complete)?;
    let partial = staged_text(project, state, index)?;
    let preceding = index
        .checked_sub(1)
        .map(|previous| staged_text(project, state, previous))
        .transpose()?
        .flatten();
    let remaining = state
        .checkpoint
        .remaining_tokens
        .ok_or(Error::InvalidArtifact)?;
    let max_new_output_units = state
        .settings
        .budget
        .output_reserve
        .saturating_sub(partial.as_ref().map_or(0, String::len))
        .min(usize::try_from(remaining).unwrap_or(usize::MAX));
    if max_new_output_units == 0 {
        return Err(Error::Exhausted);
    }
    let inherited_rules = pinned_rules(project, state)?;
    let preceding_draft_excerpt = preceding.as_deref().map(tail);
    let incomplete_draft_excerpt = partial.as_deref().map(tail);
    let envelope = StageRequest {
        context: (),
        inherited_rules: &inherited_rules,
        preceding_draft_excerpt: preceding_draft_excerpt.as_deref(),
        incomplete_draft_excerpt: incomplete_draft_excerpt.as_deref(),
    };
    let extra_bytes = serde_json::to_vec(&envelope)?.len() - "null".len();
    let context = compile_stage(project, state, index, max_new_output_units, extra_bytes)?;
    let input_cap = context.input_cap + extra_bytes;
    let request = envelope.with_context(&context.request);
    let bytes = serde_json::to_vec(&request)?;
    let approval_sha256 = hash(&(
        PROFILE,
        state.head.project_id,
        &state.head.plan,
        &state.head.checkpoint,
        &state.head.current_grant,
        index,
        &context.evidence,
        ContentHash::of(&bytes),
    ))?;
    Ok(Preview {
        id: state.head.id,
        stage: index + 1,
        target: state.checkpoint.stages[index].target.clone(),
        checkpoint: state.head.checkpoint.clone(),
        approval_sha256,
        input_units: bytes.len(),
        input_cap,
        max_new_output_units,
        context,
        inherited_rules,
        preceding_draft_excerpt,
        incomplete_draft_excerpt,
    })
}

fn compile_stage(
    project: &Project,
    state: &State,
    index: usize,
    output_reserve: usize,
    extra_bytes: usize,
) -> Result<authoring::Packet> {
    let grant = state
        .head
        .current_grant
        .clone()
        .ok_or(Error::InvalidArtifact)?;
    let mut instruction = text_blob(project, &state.plan.brief.sha256)?;
    if let Some(scene) = state.plan.scenes.get(index) {
        instruction.push_str("\n\nWrite only this planned scene.\n");
        instruction.push_str(&scene.brief);
        if let Some(words) = scene.target_words {
            instruction.push_str(&format!("\nTarget approximately {words} words."));
        }
    }
    let budget = &state.settings.budget;
    Ok(authoring::compile(
        project,
        &ContextSpec {
            schema_version: FormatVersion,
            project_id: state.head.project_id,
            profile: Profile::Generate,
            instruction,
            grant: Grant::Creation { sha256: grant },
            read_scope: state.settings.read_scope.clone(),
            target_read_sha256: None,
            session: None,
            refinement: None,
            budget: Budget {
                output_reserve,
                input_cap: budget.input_cap.saturating_sub(extra_bytes),
                context_window: budget.context_window.saturating_sub(extra_bytes),
            },
        },
    )?)
}

fn check_inputs(project: &Project, state: &State) -> Result<EditScope> {
    let pending = first_unaccepted(state).ok_or(Error::Complete)?;
    pinned_rules(project, state)?;
    Ok(compile_stage(project, state, pending, 1, 0)?.edit_scope)
}

fn rules(project: &Project) -> Result<Rules> {
    Ok(Rules {
        book: project.editorial_rules(EditorialRules::Book)?,
        style: project.editorial_rules(EditorialRules::Style)?,
    })
}

fn pinned_rules(project: &Project, state: &State) -> Result<Rules> {
    let current = rules(project)?;
    if hash(&current)? != state.settings.rules_sha256 {
        return Err(Error::StaleInputs);
    }
    Ok(current)
}

fn ensure_grant(project: &Project, state: &mut State) -> Result<()> {
    if state.head.current_grant.is_some() {
        return Ok(());
    }
    if first_unaccepted(state).is_none() {
        return Err(Error::Complete);
    }
    let receipt = state.head.accepted.last().ok_or(Error::InvalidArtifact)?;
    let chapter = project.chapter_by_id(receipt.document_id)?;
    let base = RevisionBinding::new(receipt.document_id, chapter.revision());
    if base.revision_id != receipt.revision_id || base.sha256 != receipt.revision_sha256 {
        return Err(Error::StaleInputs);
    }
    pinned_rules(project, state)?;
    let after_scene_id = receipt
        .scene_id
        .or_else(|| chapter.revision().scenes.last().map(|scene| scene.id));
    let grant = project.reserve_creation(CreationPlacement::Scene {
        base,
        after_scene_id,
    })?;
    state.head.current_grant = Some(grant.grant_sha256);
    save_head(project, state)
}

fn next_stage(state: &State) -> Option<usize> {
    state
        .checkpoint
        .stages
        .iter()
        .position(|stage| !matches!(stage.progress, StageProgress::Completed { .. }))
}

fn first_unaccepted(state: &State) -> Option<usize> {
    state.checkpoint.stages.iter().position(|stage| {
        !matches!(
            stage.progress,
            StageProgress::Completed {
                accepted_revision: Some(_),
                ..
            }
        )
    })
}

fn require_idle(state: &State) -> Result<()> {
    if state.head.active_run.is_some() {
        Err(Error::Active)
    } else {
        Ok(())
    }
}

fn staged_text(project: &Project, state: &State, index: usize) -> Result<Option<String>> {
    let role = &state.checkpoint.stages[index].progress;
    let sha256 = match role {
        StageProgress::Pending => return Ok(None),
        StageProgress::Incomplete { partial_sha256 } => {
            return partial_sha256
                .as_ref()
                .map(|hash| text_blob(project, hash))
                .transpose();
        }
        StageProgress::Completed { candidate, .. } | StageProgress::Stale { candidate } => {
            let proposal: DraftProposal = artifact(project, &candidate.sha256)?;
            if proposal.id != candidate.id
                || proposal.session_id != state.head.id
                || proposal.scope_id != state.plan.scope_id
            {
                return Err(Error::InvalidArtifact);
            }
            match proposal.content {
                DraftContent::CreateChapter { markdown_sha256 }
                | DraftContent::CreateScene { markdown_sha256 } => markdown_sha256,
                DraftContent::RangePatch { .. } => return Err(Error::InvalidArtifact),
            }
        }
    };
    Ok(Some(text_blob(project, &sha256)?))
}

fn view(project: &Project, state: State) -> Result<View> {
    let staged = (0..state.checkpoint.stages.len())
        .map(|index| staged_text(project, &state, index))
        .collect::<Result<_>>()?;
    Ok(View {
        id: state.head.id,
        plan: state.plan,
        checkpoint: state.checkpoint,
        active_run: state.head.active_run,
        staged,
        pending_creation_sha256: state.head.pending.map(|pending| pending.proposal),
        accepted: state.head.accepted,
    })
}

fn load(project: &Project, id: Uuid) -> Result<State> {
    let bytes = project.generation_storage().read(id)?;
    let head: Head = serde_json::from_slice(&bytes)?;
    let plan: GenerationPlan = artifact(project, &head.plan.sha256)?;
    let settings: Settings = artifact(project, &plan.execution_plan_sha256)?;
    let checkpoint: GenerationCheckpoint = artifact(project, &head.checkpoint.sha256)?;
    if head.id != id
        || head.project_id != project.config().project_id
        || plan.session_id != id
        || plan.id != head.plan.id
        || checkpoint.plan != head.plan
        || checkpoint.id != head.checkpoint.id
        || settings.profile != PROFILE
        || checkpoint.stages.is_empty()
        || (head.accepted.is_empty()
            && head.current_grant.as_ref() != Some(&settings.initial_grant))
    {
        return Err(Error::InvalidArtifact);
    }
    Ok(State {
        expected: ContentHash::of(&bytes),
        head,
        plan,
        settings,
        checkpoint,
    })
}

fn save_checkpoint(project: &Project, state: &mut State) -> Result<()> {
    state.checkpoint.id = Uuid::new_v4();
    state.checkpoint.previous = Some(state.head.checkpoint.clone());
    state.head.checkpoint = ArtifactRef {
        id: state.checkpoint.id,
        sha256: store(project, &state.checkpoint)?,
    };
    save_head(project, state)
}

fn save_head(project: &Project, state: &mut State) -> Result<()> {
    let bytes = serde_json::to_vec(&state.head)?;
    if !project
        .generation_storage()
        .replace(state.head.id, &state.expected, &bytes)?
    {
        return Err(Error::Changed);
    }
    state.expected = ContentHash::of(&bytes);
    Ok(())
}

fn store(project: &Project, record: &impl Serialize) -> Result<ContentHash> {
    Ok(project
        .generation_storage()
        .put_artifact(&serde_json::to_vec(record)?)?)
}

fn artifact<T: DeserializeOwned>(project: &Project, checksum: &ContentHash) -> Result<T> {
    Ok(serde_json::from_slice(
        &project.generation_storage().artifact(checksum)?,
    )?)
}

fn text_blob(project: &Project, checksum: &ContentHash) -> Result<String> {
    String::from_utf8(project.generation_storage().artifact(checksum)?)
        .map_err(|_| Error::InvalidArtifact)
}

fn hash(value: &impl Serialize) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(value)?))
}

fn tail(text: &str) -> String {
    let mut offset = text.len().saturating_sub(EXCERPT_BYTES);
    while !text.is_char_boundary(offset) {
        offset += 1;
    }
    text[offset..].to_owned()
}
