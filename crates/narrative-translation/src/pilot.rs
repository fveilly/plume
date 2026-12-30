mod audit;
pub mod memory;
mod plan;
mod release;
mod repair;
mod status;

pub(crate) use audit::contains_reference;
pub use audit::{AuditSubmission, RoleRequest, RoleRun, audit, load as open_audit};
pub use plan::{PlannedRequest, PlannedStage, RequestedBy, Stage, StagePlan, stage_plan};
pub(crate) use release::approvals;
pub use release::{approve, finalize, publish};
pub use repair::{RepairPlan, apply_repair, preview_repair};
pub use status::{AuditView, ReviewProgress, ReviewStage, review_progress};

use crate::{
    Blocker, ChapterPacket, Recognition,
    alignment::{self, AlignmentRecord, Pair, Passage, Passages},
    build_intake, facts, terms,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::{
    Project, RevisionBinding, TermStatus, TranslationArtifact, TranslationReference,
    TranslationTrack,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewBinding {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub track_reference: String,
    pub alignment_sha256: ContentHash,
    pub intake_sha256: ContentHash,
    pub source: RevisionBinding,
    pub target: RevisionBinding,
}

#[derive(Debug, Serialize)]
pub struct PreparedReview {
    pub review_sha256: ContentHash,
    pub binding: ReviewBinding,
    pub intake_path: PathBuf,
    pub blockers: Vec<Blocker>,
    pub missing_target_terms: Vec<MissingTargetTerm>,
    pub required_roles: Vec<audit::ReviewRole>,
    pub continuity_review_required: bool,
    pub active_audits: Vec<audit::AuditReference>,
    pub groups: Vec<ReviewGroup>,
}

#[derive(Debug, Serialize)]
pub struct ReviewGroup {
    pub group_id: Uuid,
    pub source: Vec<Passage>,
    pub target: Vec<Passage>,
}

#[derive(Debug, Serialize)]
pub struct MissingTargetTerm {
    pub group_id: Uuid,
    pub entry_id: Uuid,
    pub allowed_forms: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Stored<T> {
    pub path: PathBuf,
    pub sha256: ContentHash,
    pub artifact: T,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Intake(#[from] crate::Error),
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error(transparent)]
    Context(#[from] crate::context::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("a nonempty author or reviewer label is required")]
    MissingActor,
    #[error("source or target revision is stale; prepare the current alignment")]
    StalePair,
    #[error("audit is stale; review the current exact pair and track inputs")]
    StaleAudit,
    #[error("audit must account for every alignment group in its recorded order")]
    IncompleteAudit,
    #[error(
        "a role report must come from the bilingual reviewer and list one audit request for each group with source and target text, in order"
    )]
    InvalidRoleRun,
    #[error("the bilingual reviewer's requests have changed; prepare them and review again")]
    StaleRoleRun,
    #[error(
        "{0} is not a translation role; choose translation.translator or translation.bilingual_reviewer"
    )]
    UnknownRole(String),
    #[error("finding {0} has invalid identity, evidence or explanation")]
    InvalidFinding(Uuid),
    #[error("unsupported {kind} schema version {found}")]
    Unsupported { kind: &'static str, found: u32 },
    #[error("intake has {0} blockers; use translation pilot prepare for details")]
    IntakeBlocked(usize),
    #[error(
        "{0} approved target term matches are missing; use translation pilot prepare for details"
    )]
    MissingTargetTerms(usize),
    #[error(
        "provide exactly one current audit for each required role and at most one for each optional role"
    )]
    MissingAuditRoles,
    #[error(
        "candidate audits must match all active reports for the reviewed pair; explicitly supersede competing reports"
    )]
    InactiveAudit,
    #[error(
        "audit supersession requires distinct prior reports for the same role and review, with a rationale"
    )]
    InvalidAuditSupersession,
    #[error("unresolved blocking or major finding {0} requires repair and a fresh audit")]
    BlockingFinding(Uuid),
    #[error(
        "resolve the confirmed canon continuity conflict in local review before approving this translation"
    )]
    CanonContinuityConflict,
    #[error("duplicate finding identity {0} across selected audits")]
    DuplicateFinding(Uuid),
    #[error(
        "repair must cite an audit finding and an exact target range within its alignment group"
    )]
    InvalidRepair,
    #[error("repair produces identical target bytes")]
    NoRepairChange,
    #[error("repair approval does not match the reviewed SHA-256")]
    StaleRepair,
    #[error("publication candidate is stale; prepare and approve a new candidate")]
    StaleCandidate,
    #[error("explicitly waive every remaining nonblocking finding with a rationale")]
    MissingWaivers,
    #[error("stored {0} has inconsistent project, track or review provenance")]
    InvalidArtifact(&'static str),
    #[error("publication requires a Markdown output filename")]
    InvalidDestination,
    #[error(transparent)]
    Facts(#[from] facts::Error),
    #[error("the previewed change is out of date; preview it again")]
    StaleChange,
    #[error("translation memory query must contain at least one source word")]
    EmptyMemoryQuery,
}

struct ReviewState {
    binding: ReviewBinding,
    review_sha256: ContentHash,
    alignment: AlignmentRecord,
    pair: Pair,
    intake: ChapterPacket,
}

pub fn prepare(
    project: &Project,
    track: &TranslationTrack,
    alignment_sha256: &ContentHash,
) -> Result<PreparedReview, Error> {
    let state = current_review(project, track, alignment_sha256)?;
    let intake_path = project.save_translation_packet(track, &state.intake)?;
    let source = state.source_passages();
    let target = state.target_passages();
    let groups = state
        .alignment
        .plan
        .groups
        .iter()
        .map(|group| {
            Ok::<_, alignment::Error>(ReviewGroup {
                group_id: group.group_id,
                source: source.collect(&group.source_blocks)?,
                target: target.collect(&group.target_blocks)?,
            })
        })
        .collect::<Result<_, _>>()?;
    let missing_target_terms = state.missing_terms()?;
    let required_roles = state.required_roles();
    let active_audits = audit::active_audits(project, track, &state)?;
    let continuity_review_required = continuity_blocks(project, track, &state)?;
    Ok(PreparedReview {
        review_sha256: state.review_sha256,
        binding: state.binding,
        intake_path,
        blockers: state.intake.blockers,
        missing_target_terms,
        required_roles,
        continuity_review_required,
        active_audits,
        groups,
    })
}

fn current_review(
    project: &Project,
    track: &TranslationTrack,
    alignment_sha256: &ContentHash,
) -> Result<ReviewState, Error> {
    let alignment = alignment::load(project, track, alignment_sha256)?;
    let pair = alignment::load_pair(project, track, &alignment.plan)?;
    if !pair.source_current || !pair.target_current {
        return Err(Error::StalePair);
    }
    let review = alignment::validate(project, track, &alignment.plan, &pair)?;
    if !review.issues.is_empty() {
        return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
    }
    let frozen = project.chapter_by_id(alignment.plan.source.document_id)?;
    if RevisionBinding::new(frozen.chapter().document_id, frozen.revision())
        != alignment.plan.source
    {
        return Err(Error::StalePair);
    }
    let intake = build_intake(project, track, &frozen)?;
    let mut packet_bytes = serde_json::to_vec_pretty(&intake)?;
    packet_bytes.push(b'\n');
    let binding = ReviewBinding {
        schema_version: SCHEMA_VERSION,
        project_id: project.config().project_id,
        track_reference: alignment.track_reference.clone(),
        alignment_sha256: alignment_sha256.clone(),
        intake_sha256: ContentHash::of(&packet_bytes),
        source: alignment.plan.source.clone(),
        target: alignment.plan.target.clone(),
    };
    Ok(ReviewState {
        review_sha256: digest(&binding)?,
        binding,
        alignment,
        pair,
        intake,
    })
}

impl ReviewState {
    fn source_passages(&self) -> Passages<'_> {
        Passages::new(
            &self.pair.source,
            &self.pair.source_text,
            self.binding.source.document_id,
        )
    }

    fn target_passages(&self) -> Passages<'_> {
        Passages::new(
            &self.pair.target,
            &self.pair.target_text,
            self.binding.target.document_id,
        )
    }

    /// The groups a bilingual audit can compare, in alignment order.
    fn bilingual_groups(&self) -> impl Iterator<Item = Uuid> {
        self.alignment
            .plan
            .groups
            .iter()
            .filter(|group| !group.source_blocks.is_empty() && !group.target_blocks.is_empty())
            .map(|group| group.group_id)
    }

    fn required_roles(&self) -> Vec<audit::ReviewRole> {
        let mut roles = vec![
            audit::ReviewRole::Bilingual,
            audit::ReviewRole::PrivateContinuity,
        ];
        if self
            .intake
            .track_rules
            .as_ref()
            .is_some_and(|rules| rules.require_native_review)
        {
            roles.push(audit::ReviewRole::NativeLiterary);
        }
        roles
    }

    fn missing_terms(&self) -> Result<Vec<MissingTargetTerm>, Error> {
        let inventory = &self.intake.term_inventory;
        let entries: HashMap<_, _> = inventory
            .entries
            .iter()
            .filter(|term| term.status == TermStatus::Approved)
            .map(|term| (term.definition.entry_id, &term.definition))
            .collect();
        let groups: HashMap<_, _> = self
            .alignment
            .plan
            .groups
            .iter()
            .flat_map(|group| group.source_blocks.iter().map(move |block| (*block, group)))
            .collect();
        let target = self.target_passages();
        let mut checked = HashSet::new();
        let mut missing = Vec::new();
        for occurrence in &inventory.occurrences {
            let Recognition::Glossary { entry_ids } = &occurrence.recognition else {
                continue;
            };
            let [entry_id] = entry_ids.as_slice() else {
                continue;
            };
            let Some(entry) = entries.get(entry_id) else {
                continue;
            };
            let group = groups[&occurrence.source_ref.block_id];
            if !checked.insert((group.group_id, *entry_id)) {
                continue;
            }
            let mut found = false;
            for block_id in &group.target_blocks {
                let (_, text) = target.get(*block_id)?;
                if entry
                    .target_forms
                    .iter()
                    .any(|form| terms::contains_form(text, form))
                {
                    found = true;
                    break;
                }
            }
            if !found {
                missing.push(MissingTargetTerm {
                    group_id: group.group_id,
                    entry_id: *entry_id,
                    allowed_forms: entry.target_forms.clone(),
                });
            }
        }
        Ok(missing)
    }
}

/// Whether the source or this edition's own text still rests on something the author replaced.
fn continuity_blocks(
    project: &Project,
    track: &TranslationTrack,
    state: &ReviewState,
) -> Result<bool, Error> {
    Ok(project.canon_blocks_translation(&state.binding.source)?
        || facts::outdated_link(project, track, state.binding.source.document_id)?)
}

fn store<T: Serialize>(
    project: &Project,
    track: &TranslationTrack,
    kind: TranslationArtifact,
    artifact: T,
) -> Result<Stored<T>, Error> {
    let (path, sha256) = project.store_translation_artifact(track, kind, &artifact)?;
    Ok(Stored {
        path,
        sha256,
        artifact,
    })
}

fn digest(value: &impl Serialize) -> Result<ContentHash, Error> {
    Ok(ContentHash::of(&serde_json::to_vec(value)?))
}

fn require_schema(kind: &'static str, version: u32) -> Result<(), Error> {
    if version != SCHEMA_VERSION {
        return Err(Error::Unsupported {
            kind,
            found: version,
        });
    }
    Ok(())
}

fn actor(label: &str) -> Result<String, Error> {
    let label = label.trim();
    if label.is_empty() {
        return Err(Error::MissingActor);
    }
    Ok(label.to_owned())
}

fn verify_binding(
    project: &Project,
    track: &TranslationTrack,
    binding: &ReviewBinding,
    kind: &'static str,
) -> Result<(), Error> {
    if binding.schema_version != SCHEMA_VERSION
        || binding.project_id != project.config().project_id
        || binding.track_reference != track.reference_path(TranslationReference::TrackRules)
    {
        return Err(Error::InvalidArtifact(kind));
    }
    Ok(())
}
