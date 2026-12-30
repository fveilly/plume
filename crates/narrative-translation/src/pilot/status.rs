use super::{
    Blocker, Error, MissingTargetTerm,
    audit::{self, Finding, ReviewRole},
    current_review, release,
};
use crate::TermInventory;
use narrative_core::ContentHash;
use narrative_project::{Project, TranslationArtifact, TranslationTrack};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStage {
    Translated,
    Audited,
    ApprovalReady,
    Approved,
}

#[derive(Debug, Serialize)]
pub struct AuditView {
    pub sha256: ContentHash,
    pub role: ReviewRole,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Serialize)]
pub struct ReviewProgress {
    pub stage: ReviewStage,
    pub required_roles: Vec<ReviewRole>,
    pub audits: Vec<AuditView>,
    pub blockers: Vec<Blocker>,
    pub missing_target_terms: Vec<MissingTargetTerm>,
    pub term_inventory: TermInventory,
    pub approval_blocker: Option<String>,
}

pub fn review_progress(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
) -> Result<ReviewProgress, Error> {
    let state = current_review(project, track, alignment)?;
    let active = audit::active_audits(project, track, &state)?;
    let required_roles = state.required_roles();
    let mut stage = if required_roles
        .iter()
        .all(|role| active.iter().any(|audit| audit.role == *role))
    {
        ReviewStage::Audited
    } else {
        ReviewStage::Translated
    };
    let approval_blocker = match release::evaluate(
        project,
        track,
        &state,
        active.iter().map(|audit| audit.sha256.clone()).collect(),
    ) {
        Ok(candidate) => {
            stage = ReviewStage::ApprovalReady;
            let expected = Project::translation_artifact_hash(&candidate)?;
            for id in project.translation_artifact_ids(track, TranslationArtifact::Approval)? {
                let (approval, _) = release::load_approval(project, track, &id)?;
                if approval.candidate_sha256 == expected && approval.binding == candidate.binding {
                    stage = ReviewStage::Approved;
                    break;
                }
            }
            None
        }
        Err(
            error @ (Error::IntakeBlocked(_)
            | Error::MissingTargetTerms(_)
            | Error::MissingAuditRoles
            | Error::InactiveAudit
            | Error::BlockingFinding(_)
            | Error::CanonContinuityConflict
            | Error::DuplicateFinding(_)),
        ) => Some(error.to_string()),
        Err(error) => return Err(error),
    };
    let audits = active
        .into_iter()
        .map(|audit| {
            let record = audit::load_current(project, track, &state, &audit.sha256)?;
            let mut findings = record.report.findings;
            if audit.role == ReviewRole::PrivateContinuity {
                for finding in &mut findings {
                    finding.rationale =
                        "Review the private continuity report before revising this passage.".into();
                    finding.suggested_repair = None;
                    finding.source = None;
                    finding.target = None;
                }
            }
            Ok(AuditView {
                sha256: audit.sha256,
                role: audit.role,
                findings,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(ReviewProgress {
        stage,
        required_roles,
        audits,
        missing_target_terms: state.missing_terms()?,
        approval_blocker,
        blockers: state.intake.blockers,
        term_inventory: state.intake.term_inventory,
    })
}
