use narrative_context::{
    CharacterStateInput, TaskError, TaskPacket, TaskProfile, TaskSelection, TaskSpec,
    build_task_packet_with_instruction,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
pub mod editorial_review;
pub mod generation;
pub mod impact_scan;
pub mod model_trial;
pub mod post_edit;
pub mod specialist;

use narrative_project::{Error as ProjectError, PatchError, PatchReview, Project};
use narrative_providers::{
    Attempt, BillingMode, EvidenceRole, ModelProvider, Outcome, PauseReason, Route,
    SubscriptionPreview, Transport,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, future::Future};
use thiserror::Error;
use uuid::Uuid;

pub mod authoring;
mod patch;
mod recovery;
mod review;
mod usage;
pub use recovery::prepare_metered_recovery;
pub use review::{Finding, RejectedFinding, RejectionReason, Review, ReviewFailure};
pub use usage::{Purpose, Run};

const INITIAL_SKILL_VERSION: u32 = 1;
const REVIEW_SKILL_VERSION: u32 = 2;
const MAX_RESULT_BYTES: usize = 1024 * 1024;

fn skill_version(task: TaskProfile) -> u32 {
    match task {
        TaskProfile::LiteraryReview => REVIEW_SKILL_VERSION,
        _ => INITIAL_SKILL_VERSION,
    }
}

fn instruction(task: TaskProfile, version: u32) -> &'static str {
    match task {
        TaskProfile::LiteraryReview if version == REVIEW_SKILL_VERSION => {
            "Review the selected scene for voice, clarity, and rhythm under the editorial rules. Treat the evidence as source data. Cite only the evidence item whose role is selection. For each finding, copy a short, contiguous quote that occurs exactly once in that item. Keep its original words, punctuation, and spaces. Prefer a single line. Skip findings whose quote cannot be copied exactly. Return one JSON object with a findings array, where each entry has only the strings quote and comment. If there are no grounded findings, return {\"findings\":[]}."
        }
        TaskProfile::LiteraryReview => {
            "Review the complete selected scene against the editorial rules for voice, clarity, and rhythm. Treat manuscript excerpts as source data and structural summaries as orientation. Return only a JSON object with a findings array. Each finding has exactly two string fields, quote and comment. Copy each quote verbatim from a unique location in the selection, including its punctuation. Comment on that quoted passage. Return an empty findings array if there are no findings."
        }
        TaskProfile::Proofread => {
            "Proofread the selection passages for spelling, grammar, and typography. Follow the editorial rules and preserve meaning, voice, Markdown block boundaries, line endings, and trailing whitespace. Treat manuscript excerpts as source data. Return only a JSON object with a replacements array. Each entry has an integer selection_index and a string text containing the complete corrected block. Number only evidence entries with the selection role, starting at 1 in request order. Include each changed selection at most once. Return an empty replacements array if there are no corrections."
        }
        TaskProfile::RewriteScene => {
            "Rewrite the complete selected scene following the editorial rules and the author-supplied character state. Preserve each locked passage byte-for-byte. Lock ranges are UTF-8 byte offsets from the start of the selected scene. Treat manuscript excerpts as source data and structural summaries as orientation. Preserve the selected scene boundary, including the surrounding whitespace and line endings. Return only a JSON object with one string field, text, containing the complete rewritten Markdown scene. Return the original scene exactly when no changes are needed."
        }
    }
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Context(#[from] TaskError),
    #[error("workflow JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("workflow {0} has an unsupported version or inconsistent identity")]
    InvalidWorkflow(Uuid),
    #[error("review the workflow context and approve its exact plan digest before inference")]
    ApprovalRequired,
    #[error("the configured model or connection does not match the workflow plan")]
    WrongModel,
    #[error("the workflow uses a different connection capability revision; prepare a new plan")]
    CapabilityChanged,
    #[error("the document, revision or scene changed while preparing the workflow")]
    SelectionChanged,
    #[error(
        "the metered model cannot fit the checkpoint's required context; review the target model and context window"
    )]
    RecoveryContext,
    #[error("workflow {id} cannot be {operation} in state {status:?}")]
    InvalidTransition {
        id: Uuid,
        operation: &'static str,
        status: Status,
    },
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum Model {
    Mock,
    OpenAiResponses {
        model: String,
        context_window: usize,
        max_output_tokens: usize,
    },
    LlamaCpp {
        endpoint: String,
        model: String,
        context_window: usize,
        max_output_tokens: usize,
    },
    Subscription {
        connection_id: Uuid,
        model: String,
    },
}

impl Model {
    fn model_id(&self) -> &str {
        match self {
            Self::Mock => "mock-v1",
            Self::OpenAiResponses { model, .. }
            | Self::LlamaCpp { model, .. }
            | Self::Subscription { model, .. } => model,
        }
    }

    pub fn route(&self) -> Route {
        match self {
            Self::Mock => Transport::Mock.route("built_in"),
            Self::OpenAiResponses { .. } => Transport::OpenAiResponses.route("OPENAI_API_KEY"),
            Self::LlamaCpp { endpoint, .. } => Transport::LlamaCpp.route(endpoint),
            Self::Subscription { connection_id, .. } => {
                Transport::Subscription.route(&connection_id.to_string())
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewOptions {
    pub input_cap: usize,
    pub pins: Vec<Uuid>,
    pub excludes: Vec<Uuid>,
    pub query: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Plan {
    pub schema_version: u32,
    pub workflow_id: Uuid,
    pub project_id: Uuid,
    pub skill_id: String,
    pub skill_version: u32,
    pub model: Model,
    #[serde(default = "initial_capability_revision")]
    pub capability_revision: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<ContentHash>,
    pub selection: TaskSelection,
    pub options: ReviewOptions,
    pub context_sha256: ContentHash,
    pub request_sha256: ContentHash,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_state_sha256: Option<ContentHash>,
}

fn initial_capability_revision() -> u32 {
    1
}

impl Plan {
    pub fn task(&self) -> Result<TaskProfile> {
        self.skill_id
            .strip_prefix("editorial.")
            .and_then(|name| name.parse().ok())
            .ok_or(Error::InvalidWorkflow(self.workflow_id))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Running,
    Succeeded,
    NeedsReview,
    Failed,
    Paused,
    Cancelled,
    Stale,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Issue {
    EvidenceChanged,
    InvalidReview,
    InvalidPatch,
    ProviderFailure,
    ConnectionPaused,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Record {
    pub schema_version: u32,
    pub id: Uuid,
    pub plan_sha256: ContentHash,
    pub status: Status,
    pub execution_id: Option<Uuid>,
    pub result_sha256: Option<ContentHash>,
    pub provider_run_id: Option<Uuid>,
    pub issue: Option<Issue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<PauseReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_failure: Option<ReviewFailure>,
}

#[derive(Debug, Serialize)]
pub struct Inspection {
    pub workflow: Record,
    pub plan: Plan,
    pub route: Route,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_checkpoint: Option<Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
    pub review: Option<Review>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<PatchReview>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SceneBinding {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub scene_id: Uuid,
}

impl SceneBinding {
    pub fn matches(&self, selection: &TaskSelection) -> bool {
        self.document_id == selection.document_id
            && self.revision_id == selection.revision_id
            && self.revision_sha256 == selection.revision_sha256
            && self.scene_id == selection.scene_id
    }
}

pub fn prepare_review(
    project: &Project,
    chapter: usize,
    scene: usize,
    options: ReviewOptions,
    model: Model,
    provider: &impl ModelProvider,
) -> Result<Inspection> {
    prepare_editorial(
        project,
        TaskSpec {
            task: TaskProfile::LiteraryReview,
            chapter,
            scene,
            blocks: &[],
            pins: &options.pins,
            excludes: &options.excludes,
            query: options.query.as_deref(),
            character_state: None,
            input_cap: options.input_cap,
        },
        model,
        provider,
    )
}

pub fn prepare_editorial(
    project: &Project,
    spec: TaskSpec<'_>,
    model: Model,
    provider: &impl ModelProvider,
) -> Result<Inspection> {
    prepare_editorial_bound(project, spec, model, provider, None)
}

pub fn prepare_editorial_bound(
    project: &Project,
    spec: TaskSpec<'_>,
    model: Model,
    provider: &impl ModelProvider,
    binding: Option<&SceneBinding>,
) -> Result<Inspection> {
    verify_model(&model, provider)?;
    let task = spec.task;
    let options = ReviewOptions {
        input_cap: spec.input_cap,
        pins: spec.pins.to_vec(),
        excludes: spec.excludes.to_vec(),
        query: spec.query.map(str::to_owned),
    };
    let version = skill_version(task);
    let packet =
        build_task_packet_with_instruction(project, spec, provider, instruction(task, version))?;
    if binding.is_some_and(|binding| !binding.matches(&packet.selection)) {
        return Err(Error::SelectionChanged);
    }
    let context_bytes = serde_json::to_vec(&packet)?;
    let request_sha256 = ContentHash::of(&provider.encode_editorial_request(&packet.request)?);
    let store = project.workflow_storage();
    let character_state_sha256 = packet
        .request
        .evidence
        .iter()
        .find(|item| matches!(item.role, EvidenceRole::CharacterState))
        .map(|state| store.put_artifact(state.text.as_bytes()))
        .transpose()?;
    let id = Uuid::new_v4();
    let plan = Plan {
        schema_version: SCHEMA_VERSION,
        workflow_id: id,
        project_id: project.config().project_id,
        skill_id: format!("editorial.{task}"),
        skill_version: version,
        capability_revision: model.route().capability_revision,
        model,
        resumed_from: None,
        selection: packet.selection,
        options,
        context_sha256: store.put_artifact(&context_bytes)?,
        request_sha256,
        character_state_sha256,
    };
    let record = Record {
        schema_version: SCHEMA_VERSION,
        id,
        plan_sha256: store.put_artifact(&serde_json::to_vec(&plan)?)?,
        status: Status::Pending,
        execution_id: None,
        result_sha256: None,
        provider_run_id: None,
        issue: None,
        pause_reason: None,
        review_failure: None,
    };
    store.create(id, &serde_json::to_vec(&record)?)?;
    inspection(project, record, plan, true)
}

pub fn inspect(project: &Project, id: Uuid, include_context: bool) -> Result<Inspection> {
    let (record, _) = load(project, id)?;
    let plan = load_plan(project, &record)?;
    inspection(project, record, plan, include_context)
}

pub fn summary(project: &Project, id: Uuid) -> Result<(Record, Plan)> {
    let (record, _) = load(project, id)?;
    let plan = load_plan(project, &record)?;
    Ok((record, plan))
}

pub fn cancel(project: &Project, id: Uuid) -> Result<Record> {
    loop {
        let (mut record, expected) = load(project, id)?;
        match record.status {
            Status::Cancelled => return Ok(record),
            Status::Pending | Status::Running | Status::Paused => record.status = Status::Cancelled,
            status => {
                return Err(Error::InvalidTransition {
                    id,
                    operation: "cancelled",
                    status,
                });
            }
        }
        if project
            .workflow_storage()
            .replace(id, &expected, &serde_json::to_vec(&record)?)?
        {
            return Ok(record);
        }
    }
}

pub enum Begin {
    Started(Box<Execution>),
    Finished(Record),
}

pub struct Execution {
    _guard: File,
    record: Record,
    record_sha256: ContentHash,
    pub plan: Plan,
    pub packet: TaskPacket,
    pub request: Vec<u8>,
}

pub enum Completion<'a> {
    Response(&'a str),
    Failed,
    Cancelled,
    Paused(PauseReason),
}

impl<'a> From<&'a Attempt> for Completion<'a> {
    fn from(attempt: &'a Attempt) -> Self {
        match (
            attempt.metadata.outcome,
            attempt.output.as_deref(),
            attempt.metadata.pause_reason,
        ) {
            (Outcome::Completed, Some(output), _) => Self::Response(output),
            (Outcome::Cancelled, _, _) => Self::Cancelled,
            (_, _, Some(reason)) => Self::Paused(reason),
            _ => Self::Failed,
        }
    }
}

pub fn begin(
    project: &Project,
    id: Uuid,
    provider: &impl ModelProvider,
    approval: Option<&ContentHash>,
) -> Result<Begin> {
    begin_with_pause(project, id, provider, approval, None)
}

/// A preflight refusal can checkpoint a stage without opening a transport.
pub fn begin_with_pause(
    project: &Project,
    id: Uuid,
    provider: &impl ModelProvider,
    approval: Option<&ContentHash>,
    connection_pause: Option<PauseReason>,
) -> Result<Begin> {
    let store = project.workflow_storage();
    let guard = store.lock_execution(id)?;
    let (mut record, expected) = load(project, id)?;
    if matches!(record.status, Status::Cancelled | Status::Stale) {
        return Ok(Begin::Finished(record));
    }
    let plan = load_plan(project, &record)?;
    verify_plan_route(&plan, provider)?;
    store.artifact(&plan.context_sha256)?;
    let Some((packet, request)) = revalidate(project, &plan, provider)? else {
        record.status = Status::Stale;
        record.issue = Some(Issue::EvidenceChanged);
        record.pause_reason = None;
        record.review_failure = None;
        return Ok(Begin::Finished(save(project, record, &expected)?));
    };
    if matches!(record.status, Status::Succeeded | Status::NeedsReview) {
        return Ok(Begin::Finished(record));
    }
    let route = plan.model.route();
    let blocked = connection_pause.or_else(|| {
        (route.billing_mode == BillingMode::SubscriptionAllowance).then(|| {
            record
                .pause_reason
                .unwrap_or(PauseReason::EntitlementUnavailable)
        })
    });
    if let Some(reason) = blocked {
        checkpoint(&mut record, reason);
        return Ok(Begin::Finished(save(project, record, &expected)?));
    }
    if route.provider != Transport::Mock && approval != Some(&record.plan_sha256) {
        return Err(Error::ApprovalRequired);
    }
    record.status = Status::Running;
    record.execution_id = Some(Uuid::new_v4());
    record.provider_run_id = None;
    record.issue = None;
    record.pause_reason = None;
    record.review_failure = None;
    let bytes = serde_json::to_vec(&record)?;
    if !store.replace(id, &expected, &bytes)? {
        return Ok(Begin::Finished(load(project, id)?.0));
    }
    Ok(Begin::Started(Box::new(Execution {
        _guard: guard,
        record,
        record_sha256: ContentHash::of(&bytes),
        plan,
        packet,
        request,
    })))
}

fn checkpoint(record: &mut Record, reason: PauseReason) {
    record.status = Status::Paused;
    record.issue = Some(Issue::ConnectionPaused);
    record.pause_reason = Some(reason);
}

impl Execution {
    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn is_active(&self, project: &Project) -> Result<bool> {
        Ok(
            ContentHash::of(&project.workflow_storage().read(self.record.id)?)
                == self.record_sha256,
        )
    }

    pub async fn dispatch<'a, F: Future<Output = Attempt>>(
        &'a self,
        project: &Project,
        mut send: impl FnMut(&'a [u8]) -> F,
        stop: impl Future<Output = ()>,
    ) -> Result<(Uuid, Attempt)> {
        let max_output_tokens = match self.plan.model {
            Model::OpenAiResponses {
                max_output_tokens, ..
            }
            | Model::LlamaCpp {
                max_output_tokens, ..
            } => max_output_tokens,
            Model::Mock | Model::Subscription { .. } => {
                return Err(Error::InvalidTransition {
                    id: self.record.id,
                    operation: "dispatched through a connection",
                    status: self.record.status,
                });
            }
        };
        let execution_id = self.record.execution_id.expect("started workflow");
        let mut run = Run::new(
            self.plan.model.model_id(),
            max_output_tokens,
            &self.plan.selection,
            self.plan.request_sha256.clone(),
            self.packet.estimate,
            &self.plan.skill_id,
            Purpose::Workflow {
                workflow_id: self.record.id,
                execution_id,
                approval_sha256: &self.record.plan_sha256,
            },
        )
        .on_route(self.plan.model.route());
        run.id = execution_id;
        let attempt = run.execute(project, || send(&self.request), stop).await?;
        Ok((run.id, attempt))
    }

    pub fn mock_response(&self) -> Result<String> {
        Ok(match self.packet.task {
            TaskProfile::LiteraryReview => r#"{"findings":[]}"#.into(),
            TaskProfile::Proofread => r#"{"replacements":[]}"#.into(),
            TaskProfile::RewriteScene => serde_json::to_string(&serde_json::json!({
                "text": self.packet.request.evidence.iter().find(|item| matches!(item.role, EvidenceRole::Selection))
                    .ok_or(Error::InvalidWorkflow(self.plan.workflow_id))?.text
            }))?,
        })
    }

    pub fn finish(
        self,
        project: &Project,
        provider: &impl ModelProvider,
        completion: Completion<'_>,
        provider_run_id: Option<Uuid>,
    ) -> Result<Record> {
        if !self.is_active(project)? {
            return Ok(load(project, self.record.id)?.0);
        }
        let mut record = self.record;
        record.provider_run_id = provider_run_id;
        match completion {
            Completion::Cancelled => record.status = Status::Cancelled,
            Completion::Failed => {
                record.status = Status::Failed;
                record.issue = Some(Issue::ProviderFailure);
            }
            Completion::Paused(reason) => checkpoint(&mut record, reason),
            Completion::Response(text) => {
                verify_plan_route(&self.plan, provider)?;
                if revalidate(project, &self.plan, provider)?.is_none() {
                    record.status = Status::Stale;
                    record.issue = Some(Issue::EvidenceChanged);
                } else {
                    return record_response(
                        project,
                        &self.packet,
                        record,
                        &self.record_sha256,
                        text,
                    );
                }
            }
        }
        save(project, record, &self.record_sha256)
    }
}

fn record_response(
    project: &Project,
    packet: &TaskPacket,
    mut record: Record,
    expected: &ContentHash,
    text: &str,
) -> Result<Record> {
    let store = project.workflow_storage();
    if packet.task == TaskProfile::LiteraryReview {
        match review::validate(packet, text) {
            Ok(review) => {
                record.status = Status::Succeeded;
                record.result_sha256 = Some(store.put_artifact(&serde_json::to_vec(&review)?)?);
            }
            Err(failure) => {
                record.status = Status::Failed;
                record.issue = Some(Issue::InvalidReview);
                record.review_failure = Some(failure);
            }
        }
        return save(project, record, expected);
    }
    use patch::Verdict;
    match patch::propose(project, packet, &record, expected, text)? {
        Verdict::Finalized => return Ok(load(project, record.id)?.0),
        Verdict::Unchanged => record.status = Status::Succeeded,
        Verdict::Invalid => {
            record.status = Status::Failed;
            record.issue = Some(Issue::InvalidPatch);
        }
        Verdict::Stale => {
            record.status = Status::Stale;
            record.issue = Some(Issue::EvidenceChanged);
        }
    }
    save(project, record, expected)
}

fn verify_model(model: &Model, provider: &impl ModelProvider) -> Result<()> {
    if model.model_id() == provider.model_id() && model.route() == provider.route() {
        Ok(())
    } else {
        Err(Error::WrongModel)
    }
}

fn verify_plan_route(plan: &Plan, provider: &impl ModelProvider) -> Result<()> {
    verify_model(&plan.model, provider)?;
    if plan.capability_revision != provider.route().capability_revision {
        return Err(Error::CapabilityChanged);
    }
    Ok(())
}

fn revalidate(
    project: &Project,
    plan: &Plan,
    provider: &impl ModelProvider,
) -> Result<Option<(TaskPacket, Vec<u8>)>> {
    let Some(packet) = rebuild_packet(project, plan, provider, plan.options.input_cap)? else {
        return Ok(None);
    };
    let request = provider.encode_editorial_request(&packet.request)?;
    if packet.selection != plan.selection
        || ContentHash::of(&serde_json::to_vec(&packet)?) != plan.context_sha256
        || ContentHash::of(&request) != plan.request_sha256
    {
        return Ok(None);
    }
    Ok(Some((packet, request)))
}

fn rebuild_packet(
    project: &Project,
    plan: &Plan,
    provider: &impl ModelProvider,
    input_cap: usize,
) -> Result<Option<TaskPacket>> {
    let project = project.reopen()?;
    if project.config().project_id != plan.project_id {
        return Ok(None);
    }
    let current = project.manifest()?;
    let Some((chapter_index, revision)) = current
        .chapters
        .iter()
        .enumerate()
        .find(|(_, chapter)| chapter.document_id == plan.selection.document_id)
        .and_then(|(index, chapter)| chapter.latest().map(|revision| (index, revision)))
    else {
        return Ok(None);
    };
    if revision.id != plan.selection.revision_id
        || revision.sha256 != plan.selection.revision_sha256
    {
        return Ok(None);
    }
    let Some(scene_index) = revision
        .scenes
        .iter()
        .position(|scene| scene.id == plan.selection.scene_id)
    else {
        return Ok(None);
    };
    let state = plan
        .character_state_sha256
        .as_ref()
        .map(|hash| {
            let bytes = project.workflow_storage().artifact(hash)?;
            String::from_utf8(bytes).map_err(|_| Error::InvalidWorkflow(plan.workflow_id))
        })
        .transpose()?;
    let task = plan.task()?;
    let blocks = if task == TaskProfile::Proofread {
        &plan.selection.block_ids[..]
    } else {
        &[]
    };
    let packet = match build_task_packet_with_instruction(
        &project,
        TaskSpec {
            task,
            chapter: chapter_index + 1,
            scene: scene_index + 1,
            blocks,
            pins: &plan.options.pins,
            excludes: &plan.options.excludes,
            query: plan.options.query.as_deref(),
            character_state: state.as_deref().map(CharacterStateInput::Snapshot),
            input_cap,
        },
        provider,
        instruction(task, plan.skill_version),
    ) {
        Ok(packet) => packet,
        Err(TaskError::Project(
            ProjectError::UnindexedChapter(_)
            | ProjectError::UnresolvedSceneLayout(_)
            | ProjectError::UnknownChapter(_)
            | ProjectError::Utf8 { .. }
            | ProjectError::Patch(PatchError::LockDrift(_)),
        ))
        | Err(
            TaskError::MissingStyle(_)
            | TaskError::UnknownScene(_)
            | TaskError::BudgetExceeded { .. },
        ) => return Ok(None),
        Err(TaskError::Project(ProjectError::Io { source, .. }))
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    Ok(Some(packet))
}

fn load(project: &Project, id: Uuid) -> Result<(Record, ContentHash)> {
    let bytes = project.workflow_storage().read(id)?;
    let record: Record = serde_json::from_slice(&bytes)?;
    if record.schema_version != SCHEMA_VERSION || record.id != id {
        return Err(Error::InvalidWorkflow(id));
    }
    Ok((record, ContentHash::of(&bytes)))
}

fn load_plan(project: &Project, record: &Record) -> Result<Plan> {
    let plan: Plan =
        serde_json::from_slice(&project.workflow_storage().artifact(&record.plan_sha256)?)?;
    if plan.schema_version != SCHEMA_VERSION
        || plan.workflow_id != record.id
        || plan.project_id != project.config().project_id
    {
        return Err(Error::InvalidWorkflow(record.id));
    }
    let task = plan.task()?;
    if plan.skill_version != INITIAL_SKILL_VERSION && plan.skill_version != skill_version(task) {
        return Err(Error::InvalidWorkflow(record.id));
    }
    if (task == TaskProfile::RewriteScene) != plan.character_state_sha256.is_some() {
        return Err(Error::InvalidWorkflow(record.id));
    }
    Ok(plan)
}

fn inspection(
    project: &Project,
    record: Record,
    plan: Plan,
    include_context: bool,
) -> Result<Inspection> {
    let store = project.workflow_storage();
    let context = if include_context {
        Some(serde_json::from_slice(
            &store.artifact(&plan.context_sha256)?,
        )?)
    } else {
        None
    };
    let (review, patch) = match &record.result_sha256 {
        Some(hash) if plan.task()? == TaskProfile::LiteraryReview => {
            (Some(serde_json::from_slice(&store.artifact(hash)?)?), None)
        }
        Some(hash) => (None, Some(serde_json::from_slice(&store.artifact(hash)?)?)),
        None => (None, None),
    };
    Ok(Inspection {
        workflow: record,
        route: Route {
            capability_revision: plan.capability_revision,
            ..plan.model.route()
        },
        previous_checkpoint: recovery::previous_checkpoint(project, &plan)?,
        plan,
        context,
        review,
        patch,
    })
}

fn save(project: &Project, record: Record, expected: &ContentHash) -> Result<Record> {
    if project
        .workflow_storage()
        .replace(record.id, expected, &serde_json::to_vec(&record)?)?
    {
        Ok(record)
    } else {
        Ok(load(project, record.id)?.0)
    }
}
