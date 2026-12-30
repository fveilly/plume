//! Saved range authoring sessions. All manuscript changes go through the checked patch writer.
mod references;
mod translation;

use narrative_context::authoring::{
    self as context, Budget, ContextSpec, Grant, Profile, Refinement,
};
use narrative_core::ContentHash;
use narrative_project::{
    ChapterWrite, PatchApplied, PatchReview, Project, RangeBuffer, RevisionBinding,
    authoring::{
        Action, ArtifactRef, AuthoringRequest, AuthoringSession, AuthoringTurn, DraftContent,
        DraftDisposition, DraftProposal, DraftReview, EditTarget, FormatVersion, ReadScope,
    },
    canon::{Audience, SceneRef},
};
use references::Projection;
pub use references::Reference;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use thiserror::Error;
pub use translation::{TargetApplied, apply_target, pin_target, start_target};
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Context(#[from] context::Error),
    #[error(transparent)]
    Translation(#[from] narrative_translation::authoring::Error),
    #[error(transparent)]
    PostEdit(#[from] crate::post_edit::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("use a nonempty instruction and an exact selection or caret grant")]
    InvalidSession,
    #[error("grant read access to this exact selection or caret separately")]
    TargetReadRequired,
    #[error("the session already committed a patch; pin a new target for further edits")]
    Closed,
    #[error("the session changed; reopen it and preview again")]
    Changed,
    #[error("select an eligible draft by its exact proposal checksum")]
    InvalidCandidate,
    #[error("choose the exact draft for refinement or regeneration")]
    MissingBase,
    #[error("preview this exact authoring turn again")]
    ApprovalRequired,
    #[error("the replacement exceeds the preview's output reserve")]
    OutputBudget,
    #[error("reference {0} is unavailable in this read scope or its approved revision changed")]
    ReferenceUnavailable(String),
    #[error("reference {token} is ambiguous; use an explicit entity ID from {entity_ids:?}")]
    AmbiguousReference {
        token: String,
        entity_ids: Vec<Uuid>,
    },
    #[error("undo requires the accepted revision and its exact, clean working buffer")]
    CannotUndo,
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub scope: ContentHash,
    pub target_read_sha256: Option<ContentHash>,
    pub instruction: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default = "empty_read_scope")]
    pub read_scope: ReadScope,
    #[serde(default)]
    pub references: Vec<String>,
    pub budget: Budget,
}

pub fn empty_read_scope() -> ReadScope {
    ReadScope {
        scenes: vec![],
        audience: Audience::Reader,
        cutoff: None,
        story_time: None,
        references: vec![],
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Draft,
    Refine,
    Regenerate,
    Manual,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub mode: Mode,
    pub instruction: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub approval_sha256: ContentHash,
    pub mode: Mode,
    pub base: Option<ArtifactRef>,
    pub context: context::Packet,
    pub input_cap: usize,
    pub input_units: usize,
    pub references: Vec<Projection>,
}

#[derive(Debug, Serialize)]
pub struct SessionView {
    pub session: AuthoringSession,
    pub candidates: Vec<CandidateView>,
    pub references: BTreeMap<String, Reference>,
    pub undone_revision: Option<RevisionBinding>,
}

#[derive(Debug, Serialize)]
pub struct CandidateView {
    pub reference: ArtifactRef,
    pub proposal: DraftProposal,
    pub diff: PatchReview,
}

#[derive(Debug, Serialize)]
pub struct Submission {
    pub proposal: ArtifactRef,
    pub result_sha256: ContentHash,
}

#[derive(Debug, Serialize)]
pub struct SessionSummary {
    pub id: Uuid,
    pub instruction: String,
    pub candidates: usize,
    pub accepted: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredCandidate {
    reference: ArtifactRef,
    review_sha256: ContentHash,
    approved_preview_sha256: ContentHash,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema_version: FormatVersion<1>,
    scope: ContentHash,
    budget: Budget,
    references: BTreeMap<String, Reference>,
    session: AuthoringSession,
    candidates: Vec<StoredCandidate>,
    undone_revision: Option<RevisionBinding>,
}

fn validate_prepare(prepare: &Prepare) -> Result<()> {
    if prepare.target_read_sha256.as_ref() != Some(&prepare.scope) {
        return Err(Error::TargetReadRequired);
    }
    if prepare.instruction.trim().is_empty() || prepare.references.len() > 32 {
        return Err(Error::InvalidSession);
    }
    Ok(())
}

pub fn start(project: &Project, mut prepare: Prepare) -> Result<SessionView> {
    validate_prepare(&prepare)?;
    let target = project.authoring_range_context(&prepare.scope, None)?;
    let EditTarget::Ranges { base, .. } = &target.scope.target else {
        return Err(Error::InvalidSession);
    };
    let scene = SceneRef {
        source: base.saved.clone(),
        scene_id: target.scene_id,
    };
    let references = std::mem::take(&mut prepare.references)
        .into_iter()
        .map(|token| {
            let binding =
                references::resolve(project, &token, &prepare.read_scope, &scene, &prepare.scope)?;
            Ok((token, binding))
        })
        .collect::<Result<_>>()?;
    create_session(project, prepare, target.scope, references)
}

fn create_session(
    project: &Project,
    prepare: Prepare,
    scope: narrative_project::authoring::EditScope,
    references: BTreeMap<String, Reference>,
) -> Result<SessionView> {
    let range = match &scope.target {
        EditTarget::Ranges { ranges, .. } => ranges.first().ok_or(Error::InvalidSession)?,
        EditTarget::TranslationRange { range, .. } => range,
        _ => return Err(Error::InvalidSession),
    };
    let action = if range.byte_range.start == range.byte_range.end {
        Action::Continue
    } else {
        Action::Rewrite
    };
    let row = Record {
        schema_version: FormatVersion,
        scope: prepare.scope,
        budget: prepare.budget,
        references,
        session: AuthoringSession {
            schema_version: FormatVersion,
            id: Uuid::new_v4(),
            request: AuthoringRequest {
                schema_version: FormatVersion,
                project_id: project.config().project_id,
                action,
                instruction: prepare.instruction,
                read_scope: prepare.read_scope,
                edit_scope: Some(scope),
                refine_from: None,
            },
            effective_constraints: prepare.constraints,
            turns: Vec::new(),
            active_candidate: None,
            working_revision: None,
            reviews: Vec::new(),
        },
        candidates: Vec::new(),
        undone_revision: None,
    };
    build_preview(
        project,
        &row,
        &Turn {
            mode: Mode::Draft,
            instruction: None,
        },
    )?;
    project
        .authoring_session_storage()
        .create(row.session.id, &serde_json::to_vec(&row)?)?;
    view(project, row)
}

pub fn inspect(project: &Project, id: Uuid) -> Result<SessionView> {
    view(project, load(project, id)?.0)
}

pub fn range_context(
    project: &Project,
    id: Uuid,
) -> Result<narrative_project::AuthoringRangeContext> {
    let (row, _) = load(project, id)?;
    Ok(project.authoring_range_context(&row.scope, None)?)
}

pub fn accepted_edit(project: &Project, id: Uuid) -> Result<crate::post_edit::AcceptedEdit> {
    let (row, _) = load(project, id)?;
    let (Some(EditTarget::Ranges { base, .. }), Some(after)) = (
        row.session
            .request
            .edit_scope
            .as_ref()
            .map(|scope| &scope.target),
        row.session.working_revision,
    ) else {
        return Err(crate::post_edit::Error::NotAccepted.into());
    };
    Ok(crate::post_edit::AcceptedEdit {
        before: Some(base.saved.clone()),
        after,
    })
}

pub fn list(project: &Project, document_id: Uuid) -> Result<Vec<SessionSummary>> {
    let mut result = Vec::new();
    for id in project.authoring_session_storage().ids()? {
        let (row, _) = load(project, id)?;
        if binding(&row)?.document_id == document_id {
            result.push(SessionSummary {
                id,
                instruction: row.session.request.instruction,
                candidates: row.candidates.len(),
                accepted: row.session.working_revision.is_some(),
            });
        }
    }
    Ok(result)
}

pub fn preview(project: &Project, id: Uuid, turn: &Turn) -> Result<Preview> {
    let (row, _) = load(project, id)?;
    build_preview(project, &row, turn)
}

pub fn stage(
    project: &Project,
    id: Uuid,
    turn: &Turn,
    approval: &ContentHash,
    replacement: String,
    label: Option<String>,
) -> Result<SessionView> {
    let (row, _) = store_candidate(project, id, turn, approval, replacement, label, true)?;
    view(project, row)
}

/// Record an external candidate without changing the author's chosen draft.
pub fn submit_external(
    project: &Project,
    id: Uuid,
    turn: &Turn,
    approval: &ContentHash,
    replacement: String,
) -> Result<Submission> {
    let (_, receipt) = store_candidate(
        project,
        id,
        turn,
        approval,
        replacement,
        Some("External draft".into()),
        false,
    )?;
    Ok(receipt)
}

fn store_candidate(
    project: &Project,
    id: Uuid,
    turn: &Turn,
    approval: &ContentHash,
    replacement: String,
    label: Option<String>,
    choose: bool,
) -> Result<(Record, Submission)> {
    let _lock = project.authoring_session_storage().lock_execution(id)?;
    let (mut row, expected) = load(project, id)?;
    let packet = build_preview(project, &row, turn)?;
    if packet.approval_sha256 != *approval {
        return Err(Error::ApprovalRequired);
    }
    if replacement.len() > packet.context.output_reserve {
        return Err(Error::OutputBudget);
    }
    let scope = row
        .session
        .request
        .edit_scope
        .as_ref()
        .ok_or(Error::InvalidSession)?;
    let (patch, diff) = match &scope.target {
        EditTarget::Ranges { ranges, .. } => {
            let [range] = ranges.as_slice() else {
                return Err(Error::InvalidSession);
            };
            let result = project.propose_range(&row.scope, range.id, replacement)?;
            (hash(&result.patch)?, result.review)
        }
        EditTarget::TranslationRange { .. } if choose => {
            translation::review_replacement(project, &row, scope, &replacement)?
        }
        _ => return Err(Error::InvalidSession),
    };
    let run_id = Uuid::new_v4();
    let proposal = DraftProposal {
        schema_version: FormatVersion,
        id: Uuid::new_v4(),
        scope_id: scope.id,
        session_id: id,
        label,
        parents: packet.base.iter().cloned().collect(),
        run_id,
        dependencies: row.session.request.read_scope.references.clone(),
        content: DraftContent::RangePatch { sha256: patch },
    };
    let reference = ArtifactRef {
        id: proposal.id,
        sha256: store(project, &proposal)?,
    };
    row.session.turns.push(AuthoringTurn {
        instruction: packet.context.request.author_instruction.clone(),
        base: packet.base.clone(),
        run_id,
        result: Some(reference.clone()),
    });
    row.candidates.push(StoredCandidate {
        reference: reference.clone(),
        review_sha256: store(project, &diff)?,
        approved_preview_sha256: store(project, &packet)?,
    });
    if choose {
        row.session.active_candidate = Some(reference.clone());
    }
    save(project, &row, &expected)?;
    Ok((
        row,
        Submission {
            proposal: reference,
            result_sha256: diff.result_sha256,
        },
    ))
}

pub fn select(project: &Project, id: Uuid, sha256: &ContentHash) -> Result<SessionView> {
    change(project, id, |row| {
        let selected = eligible(row, sha256)?.reference.clone();
        row.session.active_candidate = Some(selected);
        Ok(())
    })
}

pub fn reject(project: &Project, id: Uuid, sha256: &ContentHash) -> Result<SessionView> {
    change(project, id, |row| {
        let proposal = eligible(row, sha256)?.reference.clone();
        if row.session.active_candidate.as_ref() == Some(&proposal) {
            row.session.active_candidate = None;
        }
        row.session.reviews.push(DraftReview {
            proposal,
            actor: "author".into(),
            disposition: DraftDisposition::Rejected,
        });
        Ok(())
    })
}

pub fn set_constraints(
    project: &Project,
    id: Uuid,
    constraints: Vec<String>,
) -> Result<SessionView> {
    change(project, id, |row| {
        row.session.effective_constraints = constraints;
        build_preview(
            project,
            row,
            &Turn {
                mode: Mode::Draft,
                instruction: None,
            },
        )?;
        Ok(())
    })
}

pub fn apply(
    project: &Project,
    id: Uuid,
    sha256: &ContentHash,
    reviewed_result: &ContentHash,
    buffer: &RangeBuffer,
) -> Result<PatchApplied> {
    let _lock = project.authoring_session_storage().lock_execution(id)?;
    let (mut row, expected) = load(project, id)?;
    if !matches!(
        row.session
            .request
            .edit_scope
            .as_ref()
            .map(|scope| &scope.target),
        Some(EditTarget::Ranges { .. })
    ) {
        return Err(Error::InvalidSession);
    }
    let candidate = candidate_view(project, &row, eligible(&row, sha256)?)?;
    if candidate.diff.result_sha256 != *reviewed_result
        || row.session.active_candidate.as_ref() != Some(&candidate.reference)
    {
        return Err(Error::InvalidCandidate);
    }
    let applied =
        project.apply_range_checked(&candidate.diff.patch_id, reviewed_result, buffer, || {
            build_preview(
                project,
                &row,
                &Turn {
                    mode: Mode::Draft,
                    instruction: None,
                },
            )
            .map(|_| ())
        })?;
    record_acceptance(
        project,
        &mut row,
        &expected,
        candidate.reference,
        RevisionBinding {
            document_id: applied.document_id,
            revision_id: applied.revision_id,
            sha256: applied.revision_sha256.clone(),
        },
    )?;
    Ok(applied)
}

fn record_acceptance(
    project: &Project,
    row: &mut Record,
    expected: &ContentHash,
    candidate: ArtifactRef,
    revision: RevisionBinding,
) -> Result<()> {
    if row.session.working_revision.is_none() {
        row.session.working_revision = Some(revision.clone());
        row.session.reviews.push(DraftReview {
            proposal: candidate,
            actor: "author".into(),
            disposition: DraftDisposition::Accepted { revision },
        });
        save(project, row, expected)?;
    }
    Ok(())
}

pub fn undo(project: &Project, id: Uuid, buffer: &RangeBuffer) -> Result<ChapterWrite> {
    let _lock = project.authoring_session_storage().lock_execution(id)?;
    let (mut row, expected) = load(project, id)?;
    if !matches!(
        row.session
            .request
            .edit_scope
            .as_ref()
            .map(|scope| &scope.target),
        Some(EditTarget::Ranges { .. })
    ) {
        return Err(Error::CannotUndo);
    }
    let accepted = row
        .session
        .working_revision
        .as_ref()
        .filter(|binding| *binding == &buffer.saved)
        .ok_or(Error::CannotUndo)?;
    let frozen = project.chapter_by_id(accepted.document_id)?;
    if row.undone_revision.is_some()
        || RevisionBinding::new(accepted.document_id, frozen.revision()) != *accepted
    {
        return Err(Error::CannotUndo);
    }
    let current = if let Some(scene_id) = buffer.scene_id {
        frozen
            .revision()
            .scenes
            .iter()
            .find(|scene| scene.id == scene_id)
            .and_then(|scene| scene.byte_range.slice(frozen.source()))
            .ok_or(Error::CannotUndo)?
    } else {
        frozen.source()
    };
    if current != buffer.text {
        return Err(Error::CannotUndo);
    }
    let result = project.undo_chapter_bound(accepted)?;
    row.undone_revision = Some(RevisionBinding {
        document_id: result.document_id,
        revision_id: result.revision_id,
        sha256: result.revision_sha256.clone(),
    });
    save(project, &row, &expected)?;
    Ok(result)
}

fn build_preview(project: &Project, row: &Record, turn: &Turn) -> Result<Preview> {
    require_open(row)?;
    let mut session = row.session.clone();
    let active = || -> Result<CandidateView> {
        let candidate = row
            .session
            .active_candidate
            .as_ref()
            .ok_or(Error::MissingBase)?;
        candidate_view(project, row, eligible(row, &candidate.sha256)?)
    };
    let (base, original_instruction) = match turn.mode {
        Mode::Draft => (None, None),
        Mode::Manual if session.active_candidate.is_none() => (None, None),
        Mode::Refine | Mode::Manual => (Some(active()?.reference), None),
        Mode::Regenerate => {
            let current = active()?;
            let instruction = session
                .turns
                .iter()
                .find(|prior| prior.result.as_ref() == Some(&current.reference))
                .map(|prior| prior.instruction.clone())
                .ok_or(Error::InvalidCandidate)?;
            (current.proposal.parents.first().cloned(), Some(instruction))
        }
    };
    let parent = base
        .as_ref()
        .map(|reference| candidate_view(project, row, eligible(row, &reference.sha256)?))
        .transpose()?;
    session.active_candidate = base.clone();
    let profile = if parent.is_some() {
        Profile::Refine
    } else if session.request.action == Action::Continue {
        Profile::Continue
    } else {
        Profile::Selection
    };
    let instruction = turn
        .instruction
        .clone()
        .or(original_instruction)
        .unwrap_or_else(|| session.request.instruction.clone());
    if instruction.trim().is_empty() {
        return Err(Error::InvalidSession);
    }
    let references = row
        .references
        .iter()
        .map(|(token, reference)| {
            references::project_reference(
                project,
                token,
                reference,
                &session.request.read_scope,
                &row.scope,
            )
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let envelope = serde_json::to_vec(&((), &references))?.len() - "null".len();
    let mut budget = row.budget.clone();
    budget.input_cap = budget.input_cap.saturating_sub(envelope);
    budget.context_window = budget.context_window.saturating_sub(envelope);
    let context = if row
        .session
        .request
        .edit_scope
        .as_ref()
        .is_some_and(|scope| matches!(&scope.target, EditTarget::TranslationRange { .. }))
    {
        translation::compile(project, row, profile, instruction, parent.as_ref(), budget)?
    } else {
        let refinement = parent.map(|parent| Refinement {
            proposal: parent.proposal,
            staged_sha256: parent.diff.patch_id,
        });
        context::compile(
            project,
            &ContextSpec {
                schema_version: FormatVersion,
                project_id: session.request.project_id,
                profile,
                instruction,
                grant: Grant::Range {
                    sha256: row.scope.clone(),
                },
                read_scope: session.request.read_scope.clone(),
                target_read_sha256: Some(row.scope.clone()),
                session: Some(session),
                refinement,
                budget,
            },
        )?
    };
    let wire = serde_json::to_vec(&(&context.request, &references))?;
    let approval_sha256 = hash(&(
        hash(row)?,
        turn.mode,
        &base,
        &context.evidence,
        ContentHash::of(&wire),
    ))?;
    Ok(Preview {
        approval_sha256,
        mode: turn.mode,
        base,
        input_cap: context.input_cap + envelope,
        input_units: wire.len(),
        context,
        references,
    })
}

fn require_open(row: &Record) -> Result<()> {
    if row.session.working_revision.is_some() {
        Err(Error::Closed)
    } else {
        Ok(())
    }
}

fn eligible<'a>(row: &'a Record, sha256: &ContentHash) -> Result<&'a StoredCandidate> {
    row.candidates
        .iter()
        .find(|candidate| {
            &candidate.reference.sha256 == sha256
                && !row.session.reviews.iter().any(|review| {
                    review.proposal == candidate.reference
                        && matches!(
                            review.disposition,
                            DraftDisposition::Rejected | DraftDisposition::Deferred
                        )
                })
        })
        .ok_or(Error::InvalidCandidate)
}

fn candidate_view(
    project: &Project,
    row: &Record,
    candidate: &StoredCandidate,
) -> Result<CandidateView> {
    let proposal: DraftProposal = artifact(project, &candidate.reference.sha256)?;
    let diff: PatchReview = artifact(project, &candidate.review_sha256)?;
    let scope = row
        .session
        .request
        .edit_scope
        .as_ref()
        .ok_or(Error::InvalidSession)?;
    if proposal.id != candidate.reference.id
        || proposal.session_id != row.session.id
        || proposal.scope_id != scope.id
        || diff.document_id != binding(row)?.document_id
    {
        return Err(Error::InvalidCandidate);
    }
    Ok(CandidateView {
        reference: candidate.reference.clone(),
        proposal,
        diff,
    })
}

fn change(
    project: &Project,
    id: Uuid,
    mutate: impl FnOnce(&mut Record) -> Result<()>,
) -> Result<SessionView> {
    let _lock = project.authoring_session_storage().lock_execution(id)?;
    let (mut row, expected) = load(project, id)?;
    require_open(&row)?;
    mutate(&mut row)?;
    save(project, &row, &expected)?;
    view(project, row)
}

fn view(project: &Project, row: Record) -> Result<SessionView> {
    let candidates = row
        .candidates
        .iter()
        .map(|candidate| candidate_view(project, &row, candidate))
        .collect::<Result<_>>()?;
    Ok(SessionView {
        session: row.session,
        candidates,
        references: row.references,
        undone_revision: row.undone_revision,
    })
}

fn binding(row: &Record) -> Result<&RevisionBinding> {
    match row
        .session
        .request
        .edit_scope
        .as_ref()
        .map(|scope| &scope.target)
    {
        Some(EditTarget::Ranges { base, .. }) => Ok(&base.saved),
        Some(EditTarget::TranslationRange { target, .. }) => Ok(target),
        _ => Err(Error::InvalidSession),
    }
}

fn load(project: &Project, id: Uuid) -> Result<(Record, ContentHash)> {
    let bytes = project.authoring_session_storage().read(id)?;
    let row: Record = serde_json::from_slice(&bytes)?;
    if row.session.id != id || row.session.request.project_id != project.config().project_id {
        return Err(Error::InvalidSession);
    }
    Ok((row, ContentHash::of(&bytes)))
}

fn save(project: &Project, row: &Record, expected: &ContentHash) -> Result<()> {
    if !project.authoring_session_storage().replace(
        row.session.id,
        expected,
        &serde_json::to_vec(row)?,
    )? {
        return Err(Error::Changed);
    }
    Ok(())
}

fn store(project: &Project, value: &impl Serialize) -> Result<ContentHash> {
    Ok(project
        .authoring_session_storage()
        .put_artifact(&serde_json::to_vec(value)?)?)
}

fn artifact<T: DeserializeOwned>(project: &Project, sha256: &ContentHash) -> Result<T> {
    Ok(serde_json::from_slice(
        &project.authoring_session_storage().artifact(sha256)?,
    )?)
}

fn hash(value: &impl Serialize) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(value)?))
}
