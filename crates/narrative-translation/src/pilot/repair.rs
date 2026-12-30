use super::{
    Error, ReviewBinding, ReviewState, actor, audit, current_review, digest, require_schema, store,
};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{DraftRevision, Project, TranslationArtifact, TranslationTrack};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairPlan {
    pub schema_version: u32,
    pub audit_sha256: ContentHash,
    pub finding_id: Uuid,
    pub target: SourceRef,
    pub replacement: String,
}

#[derive(Debug, Serialize)]
pub struct RepairPreview {
    pub review_sha256: ContentHash,
    pub binding: ReviewBinding,
    pub before: String,
    pub plan: RepairPlan,
}

#[derive(Debug, Serialize)]
pub struct AppliedRepair {
    pub repair_sha256: ContentHash,
    pub draft: DraftRevision,
}

#[derive(Debug, Serialize)]
struct RepairRecord {
    review: RepairPreview,
    accepted_by: String,
}

pub fn preview_repair(
    project: &Project,
    track: &TranslationTrack,
    plan: RepairPlan,
) -> Result<RepairPreview, Error> {
    review_repair(project, track, plan).map(|(preview, _)| preview)
}

pub fn apply_repair(
    project: &Project,
    track: &TranslationTrack,
    plan: RepairPlan,
    expected: &ContentHash,
    author: &str,
) -> Result<AppliedRepair, Error> {
    let (review, mut state) = review_repair(project, track, plan)?;
    if review.review_sha256 != *expected {
        return Err(Error::StaleRepair);
    }
    let range = review.plan.target.byte_range;
    state
        .pair
        .target_text
        .replace_range(range.start..range.end, &review.plan.replacement);
    let record = store(
        project,
        track,
        TranslationArtifact::Repair,
        RepairRecord {
            review,
            accepted_by: actor(author)?,
        },
    )?;
    let binding = state.binding;
    let draft = project.save_repaired_translation_draft(
        track,
        binding.source,
        (binding.target.revision_id, binding.target.sha256),
        &state.pair.target_text,
        record.sha256.clone(),
    )?;
    Ok(AppliedRepair {
        repair_sha256: record.sha256,
        draft,
    })
}

fn review_repair(
    project: &Project,
    track: &TranslationTrack,
    plan: RepairPlan,
) -> Result<(RepairPreview, ReviewState), Error> {
    require_schema("repair", plan.schema_version)?;
    let audit = audit::load(project, track, &plan.audit_sha256)?;
    let state = current_review(project, track, &audit.binding.alignment_sha256)?;
    audit::ensure_current(&state, &audit)?;
    if !audit::active_audits(project, track, &state)?
        .iter()
        .any(|audit| audit.sha256 == plan.audit_sha256)
    {
        return Err(Error::StaleAudit);
    }
    let finding = audit
        .report
        .findings
        .iter()
        .find(|finding| finding.id == plan.finding_id)
        .ok_or(Error::InvalidRepair)?;
    let group = state
        .alignment
        .plan
        .groups
        .iter()
        .find(|group| group.group_id == finding.group_id)
        .ok_or(Error::InvalidRepair)?;
    if !audit::contains_reference(&state.target_passages(), &group.target_blocks, &plan.target) {
        return Err(Error::InvalidRepair);
    }
    let before = plan
        .target
        .byte_range
        .slice(&state.pair.target_text)
        .ok_or(Error::InvalidRepair)?;
    if before == plan.replacement {
        return Err(Error::NoRepairChange);
    }
    let preview = RepairPreview {
        review_sha256: digest(&(&state.binding, &plan))?,
        binding: state.binding.clone(),
        before: before.to_owned(),
        plan,
    };
    Ok((preview, state))
}
