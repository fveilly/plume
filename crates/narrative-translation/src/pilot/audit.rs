use super::{
    Error, ReviewBinding, ReviewState, Stored, actor, current_review, require_schema, store,
    verify_binding,
};
use crate::{
    alignment::Passages,
    context::{self, Mode, Replay, Scope},
};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Project, TranslationArtifact, TranslationTrack,
    specialist::{BILINGUAL_REVIEWER_ID, Binding},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewRole {
    Bilingual,
    PrivateContinuity,
    NativeLiterary,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Blocker,
    Major,
    Minor,
    Advisory,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Omission,
    Addition,
    Accuracy,
    Terminology,
    LiteraryQuality,
    Ambiguity,
    Continuity,
    LanguagePresentation,
    Structure,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub id: Uuid,
    pub group_id: Uuid,
    pub category: Category,
    pub severity: Severity,
    pub source: Option<SourceRef>,
    pub target: Option<SourceRef>,
    pub rationale: String,
    pub suggested_repair: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuditSubmission {
    pub schema_version: u32,
    pub review_sha256: ContentHash,
    pub role: ReviewRole,
    pub reviewed_groups: Vec<Uuid>,
    pub findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supersedes: Vec<ContentHash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_reason: Option<String>,
    /// The specialist requests this report answers, when a role produced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_run: Option<RoleRun>,
}

/// Ties a report to the exact independent requests its role was sent, one for
/// each group with source and target text, in alignment order.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRun {
    pub role: Binding,
    pub requests: Vec<RoleRequest>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRequest {
    pub request_sha256: ContentHash,
    pub replay: Replay,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuditRecord {
    pub binding: ReviewBinding,
    pub reviewer: String,
    pub report: AuditSubmission,
}

#[derive(Debug, Serialize)]
pub struct AuditReference {
    pub sha256: ContentHash,
    pub role: ReviewRole,
}

pub fn audit(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
    report: AuditSubmission,
    reviewer: &str,
) -> Result<Stored<AuditRecord>, Error> {
    let state = current_review(project, track, alignment)?;
    validate(&state, &report)?;
    // Later additions such as a new calibration example do not undo a review,
    // so the requests are rebuilt only when the report is recorded.
    for request in report.role_run.iter().flat_map(|run| &run.requests) {
        let current = context::rebuild(project, track, &request.replay)?;
        if current.request_sha256 != request.request_sha256 || current.replay != request.replay {
            return Err(Error::StaleRoleRun);
        }
    }
    let mut previous = HashSet::new();
    for sha256 in &report.supersedes {
        let prior = load_current(project, track, &state, sha256)?;
        if !previous.insert(sha256) || prior.report.role != report.role {
            return Err(Error::InvalidAuditSupersession);
        }
    }
    let record = AuditRecord {
        binding: state.binding,
        reviewer: actor(reviewer)?,
        report,
    };
    store(project, track, TranslationArtifact::Audit, record)
}

pub(super) fn active_audits(
    project: &Project,
    track: &TranslationTrack,
    state: &ReviewState,
) -> Result<Vec<AuditReference>, Error> {
    let mut all = Vec::new();
    let mut superseded = HashSet::new();
    for id in project.translation_artifact_ids(track, TranslationArtifact::Audit)? {
        let record = load(project, track, &id)?;
        if record.binding == state.binding {
            ensure_current(state, &record)?;
            all.push(AuditReference {
                sha256: id,
                role: record.report.role,
            });
            superseded.extend(record.report.supersedes);
        }
    }
    all.retain(|audit| !superseded.contains(&audit.sha256));
    Ok(all)
}

pub(super) fn load_current(
    project: &Project,
    track: &TranslationTrack,
    state: &ReviewState,
    sha256: &ContentHash,
) -> Result<AuditRecord, Error> {
    let audit = load(project, track, sha256)?;
    ensure_current(state, &audit)?;
    Ok(audit)
}

pub fn load(
    project: &Project,
    track: &TranslationTrack,
    sha256: &ContentHash,
) -> Result<AuditRecord, Error> {
    let audit: AuditRecord =
        project.load_translation_artifact(track, TranslationArtifact::Audit, sha256)?;
    verify_binding(project, track, &audit.binding, "audit")?;
    actor(&audit.reviewer)?;
    Ok(audit)
}

pub(super) fn ensure_current(state: &ReviewState, audit: &AuditRecord) -> Result<(), Error> {
    if audit.binding != state.binding {
        return Err(Error::StaleAudit);
    }
    validate(state, &audit.report)
}

fn validate(state: &ReviewState, report: &AuditSubmission) -> Result<(), Error> {
    require_schema("audit", report.schema_version)?;
    if report.review_sha256 != state.review_sha256 {
        return Err(Error::StaleAudit);
    }
    if !report.supersedes.is_empty()
        && report
            .revision_reason
            .as_ref()
            .is_none_or(|reason| reason.trim().is_empty())
    {
        return Err(Error::InvalidAuditSupersession);
    }
    let groups = &state.alignment.plan.groups;
    if !report
        .reviewed_groups
        .iter()
        .copied()
        .eq(groups.iter().map(|group| group.group_id))
    {
        return Err(Error::IncompleteAudit);
    }
    if let Some(run) = &report.role_run {
        let audited = run.requests.iter().map(|request| match &request.replay {
            Replay {
                mode: Mode::BilingualAudit,
                role: Some(role),
                scope:
                    Scope::AlignedGroup {
                        alignment_sha256,
                        group_id,
                    },
                ..
            } if *role == run.role && *alignment_sha256 == state.binding.alignment_sha256 => {
                Some(*group_id)
            }
            _ => None,
        });
        if report.role != ReviewRole::Bilingual
            || run.role.id != BILINGUAL_REVIEWER_ID
            || !audited.eq(state.bilingual_groups().map(Some))
        {
            return Err(Error::InvalidRoleRun);
        }
    }
    let groups: HashMap<_, _> = groups.iter().map(|group| (group.group_id, group)).collect();
    let mut ids = HashSet::new();
    let source = state.source_passages();
    let target = state.target_passages();
    for finding in &report.findings {
        let group = groups
            .get(&finding.group_id)
            .ok_or(Error::InvalidFinding(finding.id))?;
        if finding.id.is_nil()
            || !ids.insert(finding.id)
            || finding.rationale.trim().is_empty()
            || (finding.source.is_none() && finding.target.is_none())
            || (finding.category == Category::Omission && finding.source.is_none())
            || finding
                .source
                .as_ref()
                .is_some_and(|r| !contains_reference(&source, &group.source_blocks, r))
            || finding
                .target
                .as_ref()
                .is_some_and(|r| !contains_reference(&target, &group.target_blocks, r))
        {
            return Err(Error::InvalidFinding(finding.id));
        }
    }
    Ok(())
}

pub(crate) fn contains_reference(
    passages: &Passages<'_>,
    group_blocks: &[Uuid],
    reference: &SourceRef,
) -> bool {
    let range = reference.byte_range;
    if range.start >= range.end || !group_blocks.contains(&reference.block_id) {
        return false;
    }
    let Ok((block, text)) = passages.get(reference.block_id) else {
        return false;
    };
    let all = block.byte_range;
    block.document_id == reference.document_id
        && block.revision_id == reference.revision_id
        && block.revision_sha256 == reference.revision_sha256
        && range.start >= all.start
        && range.end <= all.end
        && text.is_char_boundary(range.start - all.start)
        && text.is_char_boundary(range.end - all.start)
}
