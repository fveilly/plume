use super::{
    Error, ReviewBinding, ReviewState, Stored, actor,
    audit::{self, Severity},
    current_review, verify_binding,
};
use narrative_core::ContentHash;
use narrative_project::{Project, TranslationArtifact, TranslationTrack};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub binding: ReviewBinding,
    pub audit_sha256s: Vec<ContentHash>,
    pub nonblocking_findings: Vec<Uuid>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChapterApproval {
    pub candidate_sha256: ContentHash,
    pub binding: ReviewBinding,
    pub approved_by: String,
    pub waived_findings: Vec<Uuid>,
    pub waiver_rationale: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub approval_sha256: ContentHash,
    pub binding: ReviewBinding,
    pub output: PathBuf,
}

pub fn finalize(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
    audit_sha256s: Vec<ContentHash>,
) -> Result<Stored<Candidate>, Error> {
    record(project, track, TranslationArtifact::Candidate, || {
        let state = current_review(project, track, alignment)?;
        evaluate(project, track, &state, audit_sha256s)
    })
}

pub fn approve(
    project: &Project,
    track: &TranslationTrack,
    candidate_sha256: ContentHash,
    author: &str,
    waived_findings: Vec<Uuid>,
    waiver_rationale: Option<String>,
) -> Result<Stored<ChapterApproval>, Error> {
    record(project, track, TranslationArtifact::Approval, || {
        let candidate = load_candidate(project, track, &candidate_sha256)?;
        require_current_candidate(project, track, &candidate)?;
        let approval = ChapterApproval {
            candidate_sha256,
            binding: candidate.binding.clone(),
            approved_by: actor(author)?,
            waived_findings: normalize_waivers(waived_findings),
            waiver_rationale: waiver_rationale.map(|note| note.trim().to_owned()),
        };
        validate_waivers(&candidate, &approval)?;
        Ok(approval)
    })
}

pub fn publish(
    project: &Project,
    track: &TranslationTrack,
    approval_sha256: ContentHash,
    destination: &Path,
) -> Result<Stored<Publication>, Error> {
    if !destination
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        return Err(Error::InvalidDestination);
    }
    record(project, track, TranslationArtifact::Publication, || {
        let (approval, candidate) = load_approval(project, track, &approval_sha256)?;
        let state = require_current_candidate(project, track, &candidate)?;
        let output = project.write_translation_output(destination, &state.pair.target_text)?;
        Ok(Publication {
            approval_sha256,
            binding: approval.binding,
            output,
        })
    })
}

fn record<T: Serialize>(
    project: &Project,
    track: &TranslationTrack,
    kind: TranslationArtifact,
    build: impl FnOnce() -> Result<T, Error>,
) -> Result<Stored<T>, Error> {
    let (path, sha256, artifact) = project.store_translation_release(track, kind, build)?;
    Ok(Stored {
        path,
        sha256,
        artifact,
    })
}

/// The approvals recorded for one alignment, whether or not they can still be published.
pub(crate) fn approvals(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
) -> Result<Vec<ContentHash>, Error> {
    let mut found = Vec::new();
    for id in project.translation_artifact_ids(track, TranslationArtifact::Approval)? {
        let (approval, _) = load_approval(project, track, &id)?;
        if approval.binding.alignment_sha256 == *alignment {
            found.push(id);
        }
    }
    Ok(found)
}

pub(super) fn load_approval(
    project: &Project,
    track: &TranslationTrack,
    approval_sha256: &ContentHash,
) -> Result<(ChapterApproval, Candidate), Error> {
    let approval: ChapterApproval =
        project.load_translation_artifact(track, TranslationArtifact::Approval, approval_sha256)?;
    verify_binding(project, track, &approval.binding, "chapter approval")?;
    let candidate = load_candidate(project, track, &approval.candidate_sha256)?;
    if approval.binding != candidate.binding {
        return Err(Error::InvalidArtifact("chapter approval"));
    }
    actor(&approval.approved_by)?;
    validate_waivers(&candidate, &approval)?;
    Ok((approval, candidate))
}

fn load_candidate(
    project: &Project,
    track: &TranslationTrack,
    sha256: &ContentHash,
) -> Result<Candidate, Error> {
    let candidate: Candidate =
        project.load_translation_artifact(track, TranslationArtifact::Candidate, sha256)?;
    verify_binding(project, track, &candidate.binding, "publication candidate")?;
    Ok(candidate)
}

pub(super) fn require_current_candidate(
    project: &Project,
    track: &TranslationTrack,
    candidate: &Candidate,
) -> Result<ReviewState, Error> {
    let state =
        current_review(project, track, &candidate.binding.alignment_sha256).map_err(|error| {
            match error {
                Error::StalePair => Error::StaleCandidate,
                error => error,
            }
        })?;
    if state.binding != candidate.binding {
        return Err(Error::StaleCandidate);
    }
    let verified =
        evaluate(project, track, &state, candidate.audit_sha256s.clone()).map_err(|error| {
            match error {
                Error::InactiveAudit | Error::StaleAudit => Error::StaleCandidate,
                error => error,
            }
        })?;
    if verified != *candidate {
        return Err(Error::InvalidArtifact("publication candidate"));
    }
    Ok(state)
}

pub(super) fn evaluate(
    project: &Project,
    track: &TranslationTrack,
    state: &ReviewState,
    mut audit_sha256s: Vec<ContentHash>,
) -> Result<Candidate, Error> {
    if !state.intake.blockers.is_empty() {
        return Err(Error::IntakeBlocked(state.intake.blockers.len()));
    }
    if super::continuity_blocks(project, track, state)? {
        return Err(Error::CanonContinuityConflict);
    }
    let missing = state.missing_terms()?;
    if !missing.is_empty() {
        return Err(Error::MissingTargetTerms(missing.len()));
    }
    let mut roles = HashSet::new();
    let mut findings = HashSet::new();
    for sha256 in &audit_sha256s {
        let audit = audit::load_current(project, track, state, sha256)?;
        if !roles.insert(audit.report.role) {
            return Err(Error::MissingAuditRoles);
        }
        for finding in audit.report.findings {
            if matches!(finding.severity, Severity::Blocker | Severity::Major) {
                return Err(Error::BlockingFinding(finding.id));
            }
            if !findings.insert(finding.id) {
                return Err(Error::DuplicateFinding(finding.id));
            }
        }
    }
    if state
        .required_roles()
        .iter()
        .any(|role| !roles.contains(role))
    {
        return Err(Error::MissingAuditRoles);
    }
    let selected: HashSet<_> = audit_sha256s.iter().cloned().collect();
    let active = audit::active_audits(project, track, state)?
        .into_iter()
        .map(|audit| audit.sha256)
        .collect();
    if selected != active {
        return Err(Error::InactiveAudit);
    }
    audit_sha256s.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
    Ok(Candidate {
        binding: state.binding.clone(),
        audit_sha256s,
        nonblocking_findings: normalize_waivers(findings.into_iter().collect()),
    })
}

fn normalize_waivers(mut waivers: Vec<Uuid>) -> Vec<Uuid> {
    waivers.sort_unstable();
    waivers
}

fn validate_waivers(candidate: &Candidate, approval: &ChapterApproval) -> Result<(), Error> {
    if approval.waived_findings != candidate.nonblocking_findings
        || (!approval.waived_findings.is_empty()
            && approval
                .waiver_rationale
                .as_ref()
                .is_none_or(|note| note.trim().is_empty()))
    {
        return Err(Error::MissingWaivers);
    }
    Ok(())
}
