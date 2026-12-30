//! Durable single-role reviews and author-controlled range repairs.

use crate::review::{Finding, RejectedFinding, RejectionReason, ground_quote, json_body};
use narrative_context::{
    authoring::Budget,
    specialist::{self, Audience, Packet, Spec},
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{
    BlockKind, FrozenChapter, PatchApplied, PatchReview, Project, RangeBuffer, RevisionBinding,
    adjacent_repetitions,
    authoring::{EditTarget, FormatVersion},
    canon::SceneRef,
    council::{Reliance, Severity},
    specialist::{
        Binding, ContextSource, Grants, LOCAL_STYLIST_ID, Permission, Permissions, Specialist, Task,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};
use thiserror::Error;
use uuid::Uuid;

const MAX_FINDINGS: usize = 32;
const MAX_REPLACEMENT_BYTES: usize = 64 * 1024;
const PROFILE: &str = "specialist-mock-v1";
const LOCAL_PROFILE: &str = "specialist-local-v1";
const ASSISTED_PROFILE: &str = "specialist-assisted-v1";
const EXTERNAL_PROFILE: &str = "specialist-external-mcp-v1";

fn mock_profile() -> String {
    PROFILE.into()
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Context(#[from] specialist::Error),
    #[error("specialist workflow JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("preview the specialist context and approve the exact request digest")]
    ApprovalRequired,
    #[error("the authorized context must provide exact prose and permission to report findings")]
    FindingsDenied,
    #[error("the specialist reply exceeds the allowed response size")]
    ReplyBudget,
    #[error("a specialist reply can contain at most {MAX_FINDINGS} findings")]
    TooManyFindings,
    #[error("every external finding must cite unique exact evidence in the authorized range")]
    UngroundedExternalReply,
    #[error("the specialist run is historical because its reviewed scope or context has changed")]
    HistoricalRun,
    #[error("the finding does not belong to this exact specialist run")]
    UnknownFinding,
    #[error("a review needs a nonempty single-line author and a reason within the byte limit")]
    InvalidDecision,
    #[error("a repair needs the author's current acceptance receipt for this exact finding")]
    AcceptanceRequired,
    #[error("use a different replacement within the supported byte limit")]
    InvalidReplacement,
    #[error("the repair or reviewed result digest does not match the saved proposal")]
    UnknownRepair,
    #[error("specialist run {0} has inconsistent bindings or changed during the operation")]
    InvalidRun(Uuid),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    schema_version: FormatVersion<1>,
    #[serde(default)]
    message: Option<String>,
    findings: Vec<MockFinding>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MockFinding {
    quote: String,
    comment: String,
    /// Any JSON value: a level the contract does not know is dropped rather
    /// than costing the author the whole review.
    #[serde(default)]
    severity: Option<serde_json::Value>,
    /// Whether the comment judges everything reviewed. Any JSON value too.
    #[serde(default)]
    whole_text: Option<serde_json::Value>,
    /// The characters whose other appearances the comment compares.
    #[serde(default)]
    characters: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedFinding {
    pub id: ContentHash,
    pub source: SourceRef,
    pub finding: Finding,
    /// How serious the reviewer judged the finding. Reviews saved before
    /// reviewers stated it, and replies that leave it out, have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// What the finding rests on besides its quote, as the reviewer stated
    /// it and as far as the reviewed text supports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relies_on: Option<Reliance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_replacement: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    schema_version: FormatVersion<1>,
    #[serde(default = "mock_profile")]
    profile: String,
    pub role: Binding,
    pub spec: Spec,
    pub reviewed_range: ByteRange,
    pub request_sha256: ContentHash,
    pub raw_reply_sha256: ContentHash,
    /// Full original request and response retained for local audit.
    request_json: String,
    raw_reply: String,
    effective_permissions: Permissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    execution: Option<ReviewExecution>,
    pub findings: Vec<ScopedFinding>,
    pub rejected_findings: Vec<RejectedFinding>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewExecution {
    pub run_id: Uuid,
    pub approval: ContentHash,
    pub route: serde_json::Value,
    pub model: String,
    pub attempt: serde_json::Value,
}

pub use narrative_project::specialist::Disposition;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorDecision {
    pub finding: ContentHash,
    pub disposition: Disposition,
    pub actor: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionReceipt {
    pub id: ContentHash,
    pub previous: Option<ContentHash>,
    pub decision: AuthorDecision,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Repair {
    pub finding: ContentHash,
    pub accepted_by: ContentHash,
    pub review: PatchReview,
}

#[derive(Debug, Serialize)]
pub struct RepairView {
    pub id: ContentHash,
    pub proposal: Repair,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Head {
    schema_version: FormatVersion<1>,
    run_id: Uuid,
    artifact_sha256: ContentHash,
    #[serde(default)]
    created_at_unix_ms: u64,
    decisions: Vec<DecisionReceipt>,
    repairs: Vec<ContentHash>,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub run_id: Uuid,
    pub route: String,
    pub current: bool,
    pub review_sha256: ContentHash,
    pub role: Binding,
    pub scene: SceneRef,
    pub reviewed_range: ByteRange,
    pub request_sha256: ContentHash,
    pub raw_reply_sha256: ContentHash,
    pub message: Option<String>,
    pub execution: Option<ReviewExecution>,
    pub findings: Vec<ScopedFinding>,
    pub rejected_findings: Vec<RejectedFinding>,
    pub pending_findings: Vec<ContentHash>,
    pub decisions: Vec<DecisionReceipt>,
    pub repairs: Vec<RepairView>,
    pub applied_repairs: Vec<ContentHash>,
}

#[derive(Debug, Serialize)]
pub struct SavedReview {
    pub run_id: Uuid,
    pub scene: SceneRef,
    pub role_id: String,
    pub findings: usize,
    pub created_at_unix_ms: u64,
}

pub fn run_mock(
    project: &Project,
    role: &str,
    spec: Spec,
    grants: Grants<'_>,
    approved: &ContentHash,
    raw_reply: &str,
) -> Result<View> {
    let role = project
        .load_specialist(role)
        .map_err(specialist::Error::from)?;
    let prepared = prepare_review(project, &role, spec, grants)?;
    if &prepared.packet().request_sha256 != approved {
        return Err(Error::ApprovalRequired);
    }
    prepared.submit(project, raw_reply, None)
}

pub struct PreparedReview {
    spec: Spec,
    packet: Packet,
}

pub fn prepare_review(
    project: &Project,
    role: &Specialist,
    spec: Spec,
    grants: Grants<'_>,
) -> Result<PreparedReview> {
    let packet = specialist::compile(project, role, &spec, grants)?;
    if !packet
        .request
        .effective_permissions
        .contains(&Permission::ReportFinding)
    {
        return Err(Error::FindingsDenied);
    }
    Ok(PreparedReview { spec, packet })
}

impl PreparedReview {
    pub fn packet(&self) -> &Packet {
        &self.packet
    }

    pub fn submit(
        self,
        project: &Project,
        raw_reply: &str,
        execution: Option<ReviewExecution>,
    ) -> Result<View> {
        let profile = if execution.is_some() {
            ASSISTED_PROFILE
        } else {
            PROFILE
        };
        self.submit_with_profile(project, raw_reply, execution, profile)
    }

    /// Validate external findings and save them pending local author disposition.
    pub fn submit_external(self, project: &Project, raw_reply: &str) -> Result<View> {
        self.submit_with_profile(project, raw_reply, None, EXTERNAL_PROFILE)
    }

    fn submit_with_profile(
        self,
        project: &Project,
        raw_reply: &str,
        execution: Option<ReviewExecution>,
        profile: &str,
    ) -> Result<View> {
        let Self { spec, packet } = self;
        let max_bytes = if execution.is_some() {
            crate::MAX_RESULT_BYTES
        } else {
            packet.request.max_output_units
        };
        if raw_reply.len() > max_bytes {
            return Err(Error::ReplyBudget);
        }
        let selected = packet
            .request
            .context
            .iter()
            .find(|group| group.source == ContextSource::ExactScope)
            .and_then(|group| group.items.first())
            .ok_or(Error::FindingsDenied)?;
        let range = packet.request.range;
        let chapter = current_chapter(project, &spec.scene)?;
        if range.slice(chapter.source()) != Some(selected.text.as_str()) {
            return Err(Error::HistoricalRun);
        }
        let Reply {
            schema_version: FormatVersion,
            message,
            findings,
        } = serde_json::from_str(json_body(raw_reply))?;
        if findings.len() > MAX_FINDINGS {
            return Err(Error::TooManyFindings);
        }
        let mut admitted = Vec::new();
        let mut rejected = Vec::new();
        let mut seen = HashSet::new();
        for (index, proposed) in findings.into_iter().enumerate() {
            match ground(
                &chapter,
                &spec.scene,
                spec.task == Task::ReviewChapter,
                &packet.request_sha256,
                range,
                &selected.text,
                proposed,
            )? {
                Ok(finding) if seen.insert(finding.id.clone()) => admitted.push(finding),
                Ok(_) => {}
                Err(reason) => rejected.push(RejectedFinding {
                    index: index + 1,
                    reason,
                }),
            }
        }
        if profile == EXTERNAL_PROFILE && !rejected.is_empty() {
            return Err(Error::UngroundedExternalReply);
        }
        publish(
            project,
            spec,
            packet,
            raw_reply.into(),
            profile,
            PublishedReview {
                message,
                execution,
                findings: admitted,
                rejected_findings: rejected,
            },
        )
    }
}

/// Deterministic prose suggestions for the desktop's offline Stylist check.
pub fn run_local(project: &Project, scene: SceneRef, selection: Option<ByteRange>) -> Result<View> {
    let chapter = current_chapter(project, &scene)?;
    let role = project
        .load_specialist(LOCAL_STYLIST_ID)
        .map_err(specialist::Error::from)?;
    let spec = Spec {
        schema_version: FormatVersion,
        project_id: project.config().project_id,
        task: if selection.is_some() {
            Task::ReviewSelection
        } else {
            Task::ReviewScene
        },
        audience: Audience::Author,
        scene,
        selection,
        instruction: "Check for adjacent repeated words.".into(),
        budget: Budget {
            input_cap: 65536,
            context_window: 100000,
            output_reserve: 32768,
        },
        intent: Vec::new(),
        voice_examples: Vec::new(),
    };
    let permissions = &role.definition().permissions;
    let grants = Grants {
        host: permissions,
        project: permissions,
        author: permissions,
    };
    let packet = specialist::compile(project, &role, &spec, grants)?;
    let scope = packet.request.range;
    let revision = chapter.revision();
    let mut admitted = Vec::new();
    for block in revision
        .scenes
        .iter()
        .filter(|scene| scene.id == spec.scene.scene_id)
        .flat_map(|scene| &scene.blocks)
        .filter(|block| {
            block.kind == BlockKind::Paragraph
                && block.byte_range.start < scope.end
                && block.byte_range.end > scope.start
        })
    {
        let text = block
            .byte_range
            .slice(chapter.source())
            .ok_or(Error::HistoricalRun)?;
        for (local, original) in adjacent_repetitions(text) {
            let range = ByteRange::from(
                block.byte_range.start + local.start..block.byte_range.start + local.end,
            );
            if scope.start <= range.start && range.end <= scope.end {
                let mut source = revision.source_ref(chapter.chapter().document_id, block);
                source.byte_range = range;
                let finding = Finding {
                    byte_range: range,
                    quote: range
                        .slice(chapter.source())
                        .ok_or(Error::HistoricalRun)?
                        .into(),
                    comment: "This word appears twice or more in a row.".into(),
                };
                let id = hash(&(LOCAL_PROFILE, &packet.request_sha256, &source, &finding))?;
                admitted.push(ScopedFinding {
                    id,
                    source,
                    finding,
                    severity: None,
                    relies_on: None,
                    suggested_replacement: Some(original.into()),
                });
                if admitted.len() == MAX_FINDINGS {
                    break;
                }
            }
        }
        if admitted.len() == MAX_FINDINGS {
            break;
        }
    }
    let reply = serde_json::to_string(&admitted)?;
    publish(
        project,
        spec,
        packet,
        reply,
        LOCAL_PROFILE,
        PublishedReview {
            message: None,
            execution: None,
            findings: admitted,
            rejected_findings: Vec::new(),
        },
    )
}

struct PublishedReview {
    message: Option<String>,
    execution: Option<ReviewExecution>,
    findings: Vec<ScopedFinding>,
    rejected_findings: Vec<RejectedFinding>,
}

fn publish(
    project: &Project,
    spec: Spec,
    packet: Packet,
    raw_reply: String,
    profile: &str,
    review: PublishedReview,
) -> Result<View> {
    if review.execution.is_none() && raw_reply.len() > packet.request.max_output_units {
        return Err(Error::ReplyBudget);
    }
    let raw_reply_sha256 = ContentHash::of(raw_reply.as_bytes());
    let id = run_id(
        profile,
        &packet.request_sha256,
        &raw_reply_sha256,
        review.execution.as_ref(),
    )?;
    match show(project, id) {
        Ok(view) => return matching_replay(view, &packet.request_sha256, &raw_reply_sha256),
        Err(Error::Project(narrative_project::Error::UnknownWorkflow(missing)))
            if missing == id => {}
        Err(error) => return Err(error),
    }
    let request_json = serde_json::to_string(&packet.request)?;
    let artifact = Artifact {
        schema_version: FormatVersion,
        profile: profile.into(),
        role: packet.request.role,
        spec,
        reviewed_range: packet.request.range,
        request_sha256: packet.request_sha256,
        raw_reply_sha256,
        request_json,
        raw_reply,
        effective_permissions: packet.request.effective_permissions,
        message: review.message.filter(|text| !text.trim().is_empty()),
        execution: review.execution,
        findings: review.findings,
        rejected_findings: review.rejected_findings,
    };
    let storage = project.specialist_storage();
    let digest = storage.put_artifact(&serde_json::to_vec(&artifact)?)?;
    let head = Head {
        schema_version: FormatVersion,
        run_id: id,
        artifact_sha256: digest,
        created_at_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        decisions: Vec::new(),
        repairs: Vec::new(),
    };
    artifact.require_current(project)?;
    storage.create_checked(id, &serde_json::to_vec(&head)?, || {
        current_chapter(project, &artifact.spec.scene).map(drop)
    })?;
    matching_replay(
        show(project, id)?,
        &artifact.request_sha256,
        &artifact.raw_reply_sha256,
    )
}

fn matching_replay(view: View, request: &ContentHash, reply: &ContentHash) -> Result<View> {
    if view.request_sha256 == *request && view.raw_reply_sha256 == *reply {
        Ok(view)
    } else {
        Err(Error::InvalidRun(view.run_id))
    }
}

fn ground(
    chapter: &FrozenChapter,
    scene: &SceneRef,
    chapter_wide: bool,
    request: &ContentHash,
    range: ByteRange,
    selected: &str,
    proposed: MockFinding,
) -> Result<std::result::Result<ScopedFinding, RejectionReason>> {
    if proposed.comment.trim().is_empty() {
        return Ok(Err(RejectionReason::EmptyComment));
    }
    let relative = match ground_quote(selected, &proposed.quote) {
        Ok(relative) => relative,
        Err(reason) => return Ok(Err(reason)),
    };
    let absolute = ByteRange::from(range.start + relative.start..range.start + relative.end);
    let revision = chapter.revision();
    let block = revision
        .scenes
        .iter()
        .filter(|entry| chapter_wide || entry.id == scene.scene_id)
        .flat_map(|entry| &entry.blocks)
        .find(|block| {
            block.byte_range.start <= absolute.start && absolute.end <= block.byte_range.end
        });
    let Some(block) = block else {
        return Ok(Err(RejectionReason::QuoteOutsideSelection));
    };
    let mut source = revision.source_ref(chapter.chapter().document_id, block);
    source.byte_range = absolute;
    let finding = Finding {
        byte_range: absolute,
        quote: selected[relative].into(),
        comment: proposed.comment.trim().into(),
    };
    let id = hash(&(request, scene, &source, &finding))?;
    Ok(Ok(ScopedFinding {
        id,
        source,
        finding,
        severity: proposed.severity.as_ref().and_then(severity),
        relies_on: Reliance::grounded(
            proposed.whole_text == Some(serde_json::Value::Bool(true)),
            &proposed
                .characters
                .iter()
                .filter_map(serde_json::Value::as_array)
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect::<Vec<_>>(),
            selected,
        ),
        suggested_replacement: None,
    }))
}

/// The severity a reply states, in the words the request asks for or the
/// portable contract's own.
fn severity(stated: &serde_json::Value) -> Option<Severity> {
    match stated.as_str()?.trim().to_ascii_lowercase().as_str() {
        "advisory" => Some(Severity::Advisory),
        "important" | "warning" => Some(Severity::Warning),
        "blocking" => Some(Severity::Blocking),
        _ => None,
    }
}

pub fn list(project: &Project) -> Result<Vec<Uuid>> {
    Ok(project.specialist_storage().ids()?)
}

pub fn saved_reviews(project: &Project, document: Uuid) -> Result<Vec<SavedReview>> {
    let mut reviews = Vec::new();
    for run_id in list(project)? {
        let (head, artifact, _) = load(project, run_id)?;
        if artifact.spec.scene.source.document_id == document {
            reviews.push(SavedReview {
                run_id,
                scene: artifact.spec.scene,
                role_id: artifact.role.id,
                findings: artifact.findings.len(),
                created_at_unix_ms: head.created_at_unix_ms,
            });
        }
    }
    reviews.sort_by(|left, right| {
        right
            .created_at_unix_ms
            .cmp(&left.created_at_unix_ms)
            .then_with(|| left.run_id.cmp(&right.run_id))
    });
    Ok(reviews)
}

pub fn show(project: &Project, id: Uuid) -> Result<View> {
    let (head, artifact, _) = load(project, id)?;
    let current = artifact.require_current(project).is_ok();
    let pending_findings = artifact
        .findings
        .iter()
        .filter(|entry| current && head.latest(&entry.id).is_none())
        .map(|entry| entry.id.clone())
        .collect();
    let repairs = head
        .repairs
        .iter()
        .map(|digest| read_repair(project, &head, &artifact, digest))
        .collect::<Result<Vec<_>>>()?;
    let mut applied_repairs = Vec::new();
    if !repairs.is_empty() {
        let manifest = project.manifest()?;
        if let Some(chapter) = manifest
            .chapters
            .iter()
            .chain(&manifest.archived_chapters)
            .find(|chapter| chapter.document_id == artifact.spec.scene.source.document_id)
        {
            for repair in &repairs {
                let review = &repair.proposal.review;
                if chapter.revisions.iter().any(|revision| {
                    revision.applied_patch_id.as_ref() == Some(&review.patch_id)
                        && revision.sha256 == review.result_sha256
                }) {
                    applied_repairs.push(repair.id.clone());
                }
            }
        }
    }
    Ok(View {
        run_id: id,
        route: artifact.profile,
        current,
        review_sha256: head.artifact_sha256,
        role: artifact.role,
        scene: artifact.spec.scene,
        reviewed_range: artifact.reviewed_range,
        request_sha256: artifact.request_sha256,
        raw_reply_sha256: artifact.raw_reply_sha256,
        message: artifact.message,
        execution: artifact.execution,
        findings: artifact.findings,
        rejected_findings: artifact.rejected_findings,
        pending_findings,
        decisions: head.decisions,
        repairs,
        applied_repairs,
    })
}

pub fn decide(project: &Project, id: Uuid, decision: AuthorDecision) -> Result<DecisionReceipt> {
    if !valid_decision(&decision) {
        return Err(Error::InvalidDecision);
    }
    let storage = project.specialist_storage();
    let _execution = storage.lock_execution(id)?;
    let (mut head, artifact, expected) = load(project, id)?;
    artifact.require_current(project)?;
    artifact.finding(&decision.finding)?;
    let count = head.decisions.len();
    let receipt = head.record(decision)?;
    if head.decisions.len() != count {
        save(project, &head, &artifact, &expected)?;
    }
    Ok(receipt)
}

pub fn propose_repair(
    project: &Project,
    id: Uuid,
    finding: &ContentHash,
    decision: &ContentHash,
    replacement: String,
) -> Result<RepairView> {
    let storage = project.specialist_storage();
    let _execution = storage.lock_execution(id)?;
    let (mut head, artifact, expected) = load(project, id)?;
    artifact.require_current(project)?;
    let proposal = stage_repair(
        project,
        &mut head,
        &artifact,
        finding,
        decision,
        replacement,
    )?;
    save(project, &head, &artifact, &expected)?;
    Ok(proposal)
}

/// Stage a repair from the writer's explicit action and publish its decision with the proposal.
pub fn prepare_author_repair(
    project: &Project,
    id: Uuid,
    finding: &ContentHash,
    replacement: String,
) -> Result<RepairView> {
    let storage = project.specialist_storage();
    let _execution = storage.lock_execution(id)?;
    let (mut head, artifact, expected) = load(project, id)?;
    artifact.require_current(project)?;
    artifact.finding(finding)?;
    let decision = match head.latest(finding) {
        Some(latest) if latest.decision.disposition == Disposition::Accept => latest.id.clone(),
        _ => {
            head.record(AuthorDecision {
                finding: finding.clone(),
                disposition: Disposition::Accept,
                actor: "author".into(),
                reason: None,
            })?
            .id
        }
    };
    let proposal = stage_repair(
        project,
        &mut head,
        &artifact,
        finding,
        &decision,
        replacement,
    )?;
    save(project, &head, &artifact, &expected)?;
    Ok(proposal)
}

fn stage_repair(
    project: &Project,
    head: &mut Head,
    artifact: &Artifact,
    finding: &ContentHash,
    decision: &ContentHash,
    replacement: String,
) -> Result<RepairView> {
    let selected = artifact.finding(finding)?;
    head.require_acceptance(finding, decision)?;
    if artifact.spec.audience != Audience::Author {
        return Err(Error::AcceptanceRequired);
    }
    if replacement == selected.finding.quote || replacement.len() > MAX_REPLACEMENT_BYTES {
        return Err(Error::InvalidReplacement);
    }
    for repair in &head.repairs {
        let saved = read_repair(project, head, artifact, repair)?;
        if saved.proposal.finding == *finding
            && saved.proposal.accepted_by == *decision
            && saved.proposal.review.hunks[0].after == replacement
        {
            return Ok(saved);
        }
    }
    let range = selected.source.byte_range;
    let pin = project.pin_saved_range(&finding_scene(project, artifact, selected)?, range)?;
    let EditTarget::Ranges { ranges, .. } = pin.scope.target else {
        return Err(Error::InvalidRun(head.run_id));
    };
    let [pinned] = ranges.as_slice() else {
        return Err(Error::InvalidRun(head.run_id));
    };
    if pinned.byte_range != range || pin.selected_text != selected.finding.quote {
        return Err(Error::HistoricalRun);
    }
    let staged = project.propose_range(&pin.scope_sha256, pinned.id, replacement)?;
    let repair = Repair {
        finding: finding.clone(),
        accepted_by: decision.clone(),
        review: staged.review,
    };
    verify_repair(head, artifact, &repair)?;
    let digest = project
        .specialist_storage()
        .put_artifact(&serde_json::to_vec(&repair)?)?;
    head.repairs.push(digest.clone());
    Ok(RepairView {
        id: digest,
        proposal: repair,
    })
}

pub fn apply_repair(
    project: &Project,
    id: Uuid,
    repair: &ContentHash,
    result: &ContentHash,
) -> Result<PatchApplied> {
    let storage = project.specialist_storage();
    let _execution = storage.lock_execution(id)?;
    let (head, artifact, _) = load(project, id)?;
    let proposal = read_repair(project, &head, &artifact, repair)?.proposal;
    if proposal.review.result_sha256 != *result {
        return Err(Error::UnknownRepair);
    }
    let saved = &artifact.spec.scene.source;
    let manifest = project.manifest()?;
    let revision = manifest
        .chapters
        .iter()
        .find(|chapter| chapter.document_id == saved.document_id)
        .and_then(|chapter| chapter.revision(saved.revision_id))
        .filter(|revision| revision.sha256 == saved.sha256)
        .ok_or(Error::HistoricalRun)?;
    let buffer = RangeBuffer {
        saved: saved.clone(),
        scene_id: None,
        text: project.load_snapshot(revision)?,
    };
    project.apply_range_checked(&proposal.review.patch_id, result, &buffer, || {
        artifact.require_current(project)?;
        head.require_acceptance(&proposal.finding, &proposal.accepted_by)
    })
}

impl Artifact {
    fn finding(&self, id: &ContentHash) -> Result<&ScopedFinding> {
        self.findings
            .iter()
            .find(|finding| finding.id == *id)
            .ok_or(Error::UnknownFinding)
    }

    fn require_current(&self, project: &Project) -> Result<()> {
        let role = project
            .load_specialist(&self.role.id)
            .map_err(|_| Error::HistoricalRun)?;
        let permissions = &self.effective_permissions;
        let grants = Grants {
            host: permissions,
            project: permissions,
            author: permissions,
        };
        let packet = specialist::compile(project, &role, &self.spec, grants)
            .map_err(|_| Error::HistoricalRun)?;
        if packet.request_sha256 != self.request_sha256 {
            return Err(Error::HistoricalRun);
        }
        Ok(())
    }
}

impl Head {
    fn record(&mut self, decision: AuthorDecision) -> Result<DecisionReceipt> {
        let previous = self.latest(&decision.finding);
        if let Some(previous) = previous.filter(|previous| previous.decision == decision) {
            return Ok(previous.clone());
        }
        let previous = previous.map(|previous| previous.id.clone());
        let receipt = DecisionReceipt {
            id: decision_id(self.run_id, &self.artifact_sha256, &previous, &decision)?,
            previous,
            decision,
        };
        self.decisions.push(receipt.clone());
        Ok(receipt)
    }
    fn latest(&self, finding: &ContentHash) -> Option<&DecisionReceipt> {
        self.decisions
            .iter()
            .rev()
            .find(|receipt| receipt.decision.finding == *finding)
    }

    fn require_acceptance(&self, finding: &ContentHash, receipt: &ContentHash) -> Result<()> {
        if self.latest(finding).is_some_and(|latest| {
            latest.decision.disposition == Disposition::Accept && latest.id == *receipt
        }) {
            Ok(())
        } else {
            Err(Error::AcceptanceRequired)
        }
    }
}

fn valid_decision(decision: &AuthorDecision) -> bool {
    !decision.actor.trim().is_empty()
        && decision.actor.len() <= 120
        && !decision.actor.chars().any(char::is_control)
        && decision
            .reason
            .as_ref()
            .is_none_or(|reason| !reason.trim().is_empty() && reason.len() <= 2048)
}

fn decision_id(
    run: Uuid,
    artifact: &ContentHash,
    previous: &Option<ContentHash>,
    decision: &AuthorDecision,
) -> Result<ContentHash> {
    hash(&(PROFILE, run, artifact, previous, decision))
}

/// The scene a saved finding lies in: the reviewed scene, or for a chapter
/// review the scene that holds the finding.
fn finding_scene(
    project: &Project,
    artifact: &Artifact,
    finding: &ScopedFinding,
) -> Result<SceneRef> {
    if artifact.spec.task != Task::ReviewChapter {
        return Ok(artifact.spec.scene.clone());
    }
    let chapter = current_chapter(project, &artifact.spec.scene)?;
    let range = finding.source.byte_range;
    chapter
        .revision()
        .scenes
        .iter()
        .find(|scene| scene.byte_range.start <= range.start && range.end <= scene.byte_range.end)
        .map(|scene| SceneRef {
            source: artifact.spec.scene.source.clone(),
            scene_id: scene.id,
        })
        .ok_or(Error::HistoricalRun)
}

fn current_chapter(
    project: &Project,
    scene: &SceneRef,
) -> narrative_project::Result<FrozenChapter> {
    let chapter = project.chapter_by_id(scene.source.document_id)?;
    let revision = chapter.revision();
    if scene.source != RevisionBinding::new(chapter.chapter().document_id, revision) {
        return Err(narrative_project::Error::StaleRevision {
            requested: scene.source.revision_id,
            current: revision.id,
        });
    }
    if !revision
        .scenes
        .iter()
        .any(|entry| entry.id == scene.scene_id)
    {
        return Err(narrative_project::Error::UnknownScene(scene.scene_id));
    }
    Ok(chapter)
}

fn load(project: &Project, id: Uuid) -> Result<(Head, Artifact, ContentHash)> {
    let storage = project.specialist_storage();
    let bytes = storage.read(id)?;
    let head: Head = serde_json::from_slice(&bytes)?;
    let artifact: Artifact = serde_json::from_slice(&storage.artifact(&head.artifact_sha256)?)?;
    if head.run_id != id
        || artifact.spec.project_id != project.config().project_id
        || ContentHash::of(artifact.request_json.as_bytes()) != artifact.request_sha256
        || ContentHash::of(artifact.raw_reply.as_bytes()) != artifact.raw_reply_sha256
        || !matches!(
            (artifact.profile.as_str(), artifact.execution.is_some()),
            (PROFILE | LOCAL_PROFILE | EXTERNAL_PROFILE, false) | (ASSISTED_PROFILE, true)
        )
        || run_id(
            &artifact.profile,
            &artifact.request_sha256,
            &artifact.raw_reply_sha256,
            artifact.execution.as_ref(),
        )? != id
    {
        return Err(Error::InvalidRun(id));
    }
    let mut latest = HashMap::new();
    for review in &head.decisions {
        let prior = latest.insert(&review.decision.finding, &review.id);
        if prior != review.previous.as_ref()
            || !valid_decision(&review.decision)
            || artifact.finding(&review.decision.finding).is_err()
            || decision_id(
                id,
                &head.artifact_sha256,
                &review.previous,
                &review.decision,
            )? != review.id
        {
            return Err(Error::InvalidRun(id));
        }
    }
    Ok((head, artifact, ContentHash::of(&bytes)))
}

fn save(project: &Project, head: &Head, artifact: &Artifact, expected: &ContentHash) -> Result<()> {
    let saved = project.specialist_storage().replace_checked(
        head.run_id,
        expected,
        &serde_json::to_vec(head)?,
        || current_chapter(project, &artifact.spec.scene).map(drop),
    )?;
    if !saved {
        return Err(Error::InvalidRun(head.run_id));
    }
    Ok(())
}

fn read_repair(
    project: &Project,
    head: &Head,
    artifact: &Artifact,
    digest: &ContentHash,
) -> Result<RepairView> {
    if !head.repairs.contains(digest) {
        return Err(Error::UnknownRepair);
    }
    let proposal: Repair = serde_json::from_slice(&project.specialist_storage().artifact(digest)?)?;
    verify_repair(head, artifact, &proposal)?;
    Ok(RepairView {
        id: digest.clone(),
        proposal,
    })
}

fn verify_repair(head: &Head, artifact: &Artifact, proposal: &Repair) -> Result<()> {
    let review = &proposal.review;
    let source = &artifact.spec.scene.source;
    let finding = artifact.finding(&proposal.finding)?;
    let [hunk] = review.hunks.as_slice() else {
        return Err(Error::UnknownRepair);
    };
    if !head.decisions.iter().any(|receipt| {
        receipt.id == proposal.accepted_by
            && receipt.decision.finding == proposal.finding
            && receipt.decision.disposition == Disposition::Accept
    }) || review.document_id != source.document_id
        || review.base_revision_id != source.revision_id
        || review.base_revision != source.sha256
        || review.scene_id.is_none()
        // A chapter review's finding lies in whichever scene holds it; the
        // exact base revision and byte range below pin it either way.
        || (artifact.spec.task != Task::ReviewChapter
            && review.scene_id != Some(artifact.spec.scene.scene_id))
        || hunk.operation != narrative_project::PatchOperation::ReplaceRange
        || hunk.byte_range != finding.source.byte_range
        || hunk.before != finding.finding.quote
        || artifact.spec.audience != Audience::Author
    {
        return Err(Error::UnknownRepair);
    }
    Ok(())
}

fn run_id(
    profile: &str,
    request: &ContentHash,
    reply: &ContentHash,
    execution: Option<&ReviewExecution>,
) -> Result<Uuid> {
    let digest = match execution {
        Some(execution) => hash(&(profile, request, reply, execution))?,
        None => hash(&(profile, request, reply))?,
    };
    Ok(Uuid::parse_str(&digest.as_str()[..32]).expect("a SHA-256 prefix has valid UUID digits"))
}

fn hash(value: &impl Serialize) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(value)?))
}
