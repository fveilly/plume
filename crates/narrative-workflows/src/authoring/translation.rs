use super::{
    CandidateView, Error, Prepare, Record, Result, SessionView, artifact, candidate_view,
    create_session, eligible, empty_read_scope, hash, load, record_acceptance, store,
    validate_prepare,
};
use narrative_context::authoring::{Budget, Item, Packet, Profile, Provenance, Request, Role};
use narrative_core::ContentHash;
use narrative_project::{
    DraftRevision, PatchReview, PinnedRange, Project,
    authoring::{ArtifactRef, DraftContent, EditScope, EditTarget, FormatVersion},
};
use narrative_providers::TokenEstimate;
use narrative_translation::authoring::{self as target, Buffer, Pin, Reconciliation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PinnedTarget {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    scope: EditScope,
}

#[derive(Serialize)]
struct TargetAcceptance {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    session_id: Uuid,
    scope_sha256: ContentHash,
    candidate: ArtifactRef,
    result_sha256: ContentHash,
}

#[derive(Debug, Serialize)]
pub struct TargetApplied {
    pub draft: DraftRevision,
    pub reconciliation: Reconciliation,
}

pub fn pin_target(project: &Project, options: Pin) -> Result<PinnedRange> {
    let (scope, selected_text) = target::pin(project, options)?;
    let record = PinnedTarget {
        schema_version: FormatVersion,
        project_id: project.config().project_id,
        scope: scope.clone(),
    };
    Ok(PinnedRange {
        scope_sha256: store(project, &record)?,
        scope,
        selected_text,
    })
}

pub fn start_target(project: &Project, options: Prepare) -> Result<SessionView> {
    validate_prepare(&options)?;
    if !options.references.is_empty() || options.read_scope != empty_read_scope() {
        return Err(Error::InvalidSession);
    }
    let pinned = pinned(project, &options.scope)?;
    create_session(project, options, pinned.scope, BTreeMap::new())
}

fn pinned(project: &Project, sha: &ContentHash) -> Result<PinnedTarget> {
    let pin: PinnedTarget = artifact(project, sha)?;
    if pin.project_id != project.config().project_id
        || !matches!(&pin.scope.target, EditTarget::TranslationRange { .. })
    {
        return Err(Error::InvalidSession);
    }
    Ok(pin)
}

fn scope<'a>(project: &Project, row: &'a Record) -> Result<&'a EditScope> {
    let selected = row
        .session
        .request
        .edit_scope
        .as_ref()
        .ok_or(Error::InvalidSession)?;
    if pinned(project, &row.scope)?.scope != *selected {
        return Err(Error::InvalidSession);
    }
    Ok(selected)
}

pub(super) fn compile(
    project: &Project,
    row: &Record,
    profile: Profile,
    instruction: String,
    parent: Option<&CandidateView>,
    budget: Budget,
) -> Result<Packet> {
    let scope = scope(project, row)?;
    let EditTarget::TranslationRange {
        track,
        target: revision,
        alignment,
        group_id,
        range,
        ..
    } = &scope.target
    else {
        return Err(Error::InvalidSession);
    };
    let (selection, source) = target::evidence(project, scope)?;
    let mut items = vec![Item {
        role: Role::SelectedText,
        text: selection,
    }];
    let mut evidence = vec![Provenance::TargetRange {
        target: revision.clone(),
        alignment: alignment.clone(),
        group_id: *group_id,
        byte_range: range.byte_range,
    }];
    for passage in source {
        items.push(Item {
            role: Role::AlignedSource,
            text: passage.text,
        });
        evidence.push(Provenance::AlignedSource {
            reference: passage.reference,
        });
    }
    if let Some(parent) = parent {
        let [hunk] = parent.diff.hunks.as_slice() else {
            return Err(Error::InvalidCandidate);
        };
        items.push(Item {
            role: Role::DraftCandidate,
            text: hunk.after.clone(),
        });
        evidence.push(Provenance::StagedCandidate {
            proposal: parent.reference.clone(),
            staged_sha256: parent.diff.patch_id.clone(),
        });
    }
    let request = Request {
        profile,
        instructions: "Return only the replacement Markdown for this target-language selection or caret. Use the frozen aligned source as reference and retain its meaning.",
        source_locale: project.config().source_locale.as_str().to_owned(),
        target_locale: Some(track.target.as_str().to_owned()),
        author_instruction: instruction,
        effective_constraints: row.session.effective_constraints.clone(),
        target_id: range.id,
        max_output_units: budget.output_reserve,
        evidence: items,
    };
    let input_cap = budget.input_cap_after_reserve()?;
    let bytes = serde_json::to_vec(&request)?;
    if bytes.len() > input_cap {
        return Err(narrative_context::authoring::Error::BudgetExceeded {
            required: bytes.len(),
            cap: input_cap,
        }
        .into());
    }
    Ok(Packet {
        schema_version: FormatVersion,
        project_id: project.config().project_id,
        dry_run: true,
        edit_scope: scope.clone(),
        read_scope: row.session.request.read_scope.clone(),
        target_read_sha256: Some(row.scope.clone()),
        input_cap,
        output_reserve: budget.output_reserve,
        overhead_reserve: budget.overhead_reserve(),
        estimate: TokenEstimate {
            input_tokens: bytes.len(),
            method: "one_per_serialized_utf8_byte",
        },
        request_sha256: ContentHash::of(&bytes),
        session_state_sha256: Some(hash(&row.session)?),
        evidence,
        omitted_for_budget: Vec::new(),
        request,
    })
}

pub(super) fn review_replacement(
    project: &Project,
    row: &Record,
    selected: &EditScope,
    replacement: &str,
) -> Result<(ContentHash, PatchReview)> {
    if scope(project, row)? != selected {
        return Err(Error::InvalidSession);
    }
    let patch = hash(&(&row.scope, replacement))?;
    let diff = target::review(project, selected, patch.clone(), replacement)?;
    Ok((patch, diff))
}

pub fn apply_target(
    project: &Project,
    id: Uuid,
    proposal: &ContentHash,
    result: &ContentHash,
    buffer: &Buffer,
) -> Result<TargetApplied> {
    let _lock = project.authoring_session_storage().lock_execution(id)?;
    let (mut row, expected) = load(project, id)?;
    let scope = scope(project, &row)?;
    let EditTarget::TranslationRange { range, .. } = &scope.target else {
        return Err(Error::InvalidSession);
    };
    let candidate = candidate_view(project, &row, eligible(&row, proposal)?)?;
    let [hunk] = candidate.diff.hunks.as_slice() else {
        return Err(Error::InvalidCandidate);
    };
    let patch = hash(&(&row.scope, &hunk.after))?;
    if row.session.active_candidate.as_ref() != Some(&candidate.reference)
        || &candidate.diff.result_sha256 != result
        || candidate.diff.patch_id != patch
        || range.byte_range != hunk.byte_range
        || !matches!(&candidate.proposal.content, DraftContent::RangePatch { sha256 } if *sha256 == patch)
    {
        return Err(Error::InvalidCandidate);
    }
    let acceptance = TargetAcceptance {
        schema_version: FormatVersion,
        project_id: project.config().project_id,
        session_id: id,
        scope_sha256: row.scope.clone(),
        candidate: candidate.reference.clone(),
        result_sha256: result.clone(),
    };
    let draft = target::save(project, scope, buffer, &hunk.after, result, &acceptance)?;
    let reconciliation = target::reconcile(project, scope, &draft, hunk.after.len())?;
    record_acceptance(
        project,
        &mut row,
        &expected,
        candidate.reference,
        draft.target.clone(),
    )?;
    Ok(TargetApplied {
        draft,
        reconciliation,
    })
}
