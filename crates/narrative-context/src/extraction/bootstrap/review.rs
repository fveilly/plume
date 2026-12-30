use super::{Error, Head, Plan, hash, load, load_artifact};
use crate::extraction::{ProposedCandidate, Quote, evidence_block, materialize, prepare};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Error as ProjectError, Project,
    canon::{EntityRef, SceneRef},
    extraction::{
        ArtifactRef, Candidate, EntityLink, Finding, FormatVersion, Identity, SceneArtifact,
        Support,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

pub mod refactor;

const MAX_GROUP: usize = 32;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    schema_version: FormatVersion<1>,
    author: String,
    actions: Vec<Action>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    candidate_sha256: ContentHash,
    reason: Option<String>,
    disposition: Disposition,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Disposition {
    Approve,
    EditAndApprove {
        replacement: Box<ProposedCandidate<Quote>>,
    },
    Reject,
    Defer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Pending,
    Approved,
    EditedAndApproved,
    Rejected,
    Deferred,
    ConflictingReviews,
}

impl Status {
    pub(super) fn open(self) -> bool {
        matches!(self, Self::Pending | Self::Deferred)
    }

    pub(super) fn pending(self) -> bool {
        matches!(self, Self::Pending)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    schema_version: FormatVersion<1>,
    plan_sha256: ContentHash,
    pub approval_sha256: ContentHash,
    spec_sha256: ContentHash,
    author: String,
    #[serde(default)]
    review_sequence: u64,
    decisions: Vec<Decision>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    candidate: ArtifactRef,
    scene: SceneRef,
    dependency_fingerprint: ContentHash,
    status: Status,
    reason: Option<String>,
    approved: Option<Candidate>,
    edited: Option<Candidate>,
    identity_review: Option<super::reconcile::IdentityReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved_finding: Option<Finding>,
    #[serde(default)]
    previous_review_sha256: Option<ContentHash>,
}

#[derive(Default)]
pub(super) struct ReviewIndex {
    by_candidate: HashMap<ContentHash, EffectiveReview>,
    conflicts: HashSet<ContentHash>,
    sequence: u64,
}

struct EffectiveReview {
    receipt: ContentHash,
    sequence: u64,
    decision: Decision,
}

impl ReviewIndex {
    pub(super) fn load(project: &Project) -> Result<Self, Error> {
        let mut index = Self::default();
        let mut seen = HashSet::new();
        for id in project.extraction_bootstrap_storage().ids()? {
            let (_, head, _) = load(project, id)?;
            for receipt in head.progress.reviews {
                if !seen.insert(receipt.approval_sha256.clone()) {
                    continue;
                }
                index.sequence = index.sequence.max(receipt.review_sequence);
                for decision in receipt.decisions {
                    let sha = decision.candidate.sha256.clone();
                    let candidate = EffectiveReview {
                        receipt: receipt.approval_sha256.clone(),
                        sequence: receipt.review_sequence,
                        decision,
                    };
                    if let Some(saved) = index.by_candidate.get(&sha) {
                        if !saved.decision.status.open() && !candidate.decision.status.open() {
                            index.conflicts.insert(sha);
                            continue;
                        }
                        if !saved.decision.status.open()
                            || (candidate.decision.status.open()
                                && (saved.sequence, saved.receipt.as_str())
                                    >= (candidate.sequence, candidate.receipt.as_str()))
                        {
                            continue;
                        }
                    }
                    index.by_candidate.insert(sha, candidate);
                }
            }
        }
        Ok(index)
    }

    fn get(&self, reference: &ArtifactRef) -> Option<&EffectiveReview> {
        if self.conflicts.contains(&reference.sha256) {
            return None;
        }
        self.by_candidate
            .get(&reference.sha256)
            .filter(|review| &review.decision.candidate == reference)
    }

    pub(super) fn status(&self, reference: &ArtifactRef) -> Status {
        if self.conflicts.contains(&reference.sha256) {
            return Status::ConflictingReviews;
        }
        self.get(reference)
            .map(|review| review.decision.status)
            .unwrap_or_default()
    }

    pub(super) fn identity(
        &self,
        reference: &ArtifactRef,
    ) -> Option<&super::reconcile::IdentityReview> {
        self.get(reference)
            .and_then(|review| review.decision.identity_review.as_ref())
    }

    pub(super) fn approved_edit(&self, reference: &ArtifactRef) -> Option<&Candidate> {
        self.get(reference)
            .and_then(|review| review.decision.edited.as_ref())
    }

    pub(super) fn approved_finding(&self, reference: &ArtifactRef) -> Option<&Finding> {
        let decision = &self.get(reference)?.decision;
        let candidate = decision.edited.as_ref().or(decision.approved.as_ref())?;
        Some(
            decision
                .resolved_finding
                .as_ref()
                .unwrap_or(&candidate.finding),
        )
    }
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub approval_sha256: ContentHash,
    author: String,
    changes: Vec<Change>,
}

#[derive(Debug, Serialize)]
struct Change {
    before: CandidateView,
    after: Decision,
    replacement_evidence: Vec<Evidence>,
}

#[derive(Debug, Serialize)]
pub struct CandidateView {
    reference: ArtifactRef,
    scene: SceneRef,
    current: bool,
    review_status: Status,
    candidate: Value,
    evidence: Vec<Evidence>,
    approved_edit: Option<Value>,
    approved_edit_evidence: Vec<Evidence>,
    identity_choices: Vec<IdentityChoice>,
    identity_review: Option<super::reconcile::IdentityReview>,
    review_reason: Option<String>,
    review_sha256: Option<ContentHash>,
}

#[derive(Debug, Serialize)]
struct IdentityChoice {
    entity: EntityRef,
    name: String,
}

#[derive(Debug, Serialize)]
struct Evidence {
    source: SourceRef,
    file_name: String,
    block_number: usize,
    span_sha256: ContentHash,
    text: String,
}

#[derive(Debug, Serialize)]
pub struct Validation {
    pub current_candidates: usize,
    pub historical_candidates: usize,
    pub verified_supports: usize,
}

pub fn show(project: &Project, run: Uuid, sha: &ContentHash) -> Result<CandidateView, Error> {
    let project = project.reopen()?;
    let (_, head, _) = load(&project, run)?;
    let (artifact, current) = find(&project, &head, sha)?;
    let reviews = ReviewIndex::load(&project)?;
    describe(&project, &head, &reviews, &artifact, current, sha)
}

pub fn history(project: &Project, run: Uuid) -> Result<Vec<Receipt>, Error> {
    let project = project.reopen()?;
    let (_, head, _) = load(&project, run)?;
    Ok(head.progress.reviews)
}

pub fn validate(project: &Project, run: Uuid) -> Result<Validation, Error> {
    let project = project.reopen()?;
    let (_, head, _) = load(&project, run)?;
    let reviews = ReviewIndex::load(&project)?;
    let mut report = Validation {
        current_candidates: 0,
        historical_candidates: 0,
        verified_supports: 0,
    };
    for (scene, checkpoint, latest) in checkpoints(&head) {
        let artifact = load_artifact(&project, scene, checkpoint)?;
        let current = latest && is_current(&project, &artifact)?;
        for reference in &artifact.result.candidates {
            let candidate = describe(
                &project,
                &head,
                &reviews,
                &artifact,
                current,
                &reference.sha256,
            )?;
            report.verified_supports += candidate.evidence.len();
            if candidate.current {
                report.current_candidates += 1;
            } else {
                report.historical_candidates += 1;
            }
        }
    }
    for receipt in &head.progress.reviews {
        for entry in &receipt.decisions {
            if let Some(approved) = &entry.approved
                && (approved.id != entry.candidate.id || hash(approved)? != entry.candidate.sha256)
            {
                return Err(Error::InvalidCheckpoint);
            }
            if let Some(edited) = &entry.edited {
                report.verified_supports +=
                    evidence(&project, &entry.scene, &edited.supports)?.len();
            }
        }
    }
    Ok(report)
}

pub fn preview(project: &Project, run: Uuid, spec: Spec) -> Result<Preview, Error> {
    let project = project.reopen()?;
    let (plan, head, _) = load(&project, run)?;
    let reviews = ReviewIndex::load(&project)?;
    build_preview(&project, &plan, &head, &reviews, spec)
}

pub fn apply(
    project: &Project,
    run: Uuid,
    expected: &ContentHash,
    spec: Spec,
) -> Result<Receipt, Error> {
    let project = project.reopen()?;
    let storage = project.extraction_bootstrap_storage();
    let spec_sha256 = hash(&spec)?;
    let _execution = storage.lock_execution(run)?;
    let (plan, mut head, previous) = load(&project, run)?;
    if let Some(existing) = head
        .progress
        .reviews
        .iter()
        .position(|receipt| &receipt.approval_sha256 == expected)
    {
        if head.progress.reviews[existing].spec_sha256 != spec_sha256 {
            return Err(Error::ApprovalRequired);
        }
        return Ok(head.progress.reviews.remove(existing));
    }
    let reviews = ReviewIndex::load(&project)?;
    let preview = build_preview(&project, &plan, &head, &reviews, spec)?;
    if &preview.approval_sha256 != expected {
        return Err(Error::ApprovalRequired);
    }
    head.progress.reviews.push(Receipt {
        schema_version: FormatVersion,
        plan_sha256: head.plan_sha256.clone(),
        approval_sha256: preview.approval_sha256,
        spec_sha256,
        author: preview.author,
        review_sequence: reviews
            .sequence
            .checked_add(1)
            .ok_or(Error::InvalidCheckpoint)?,
        decisions: preview
            .changes
            .into_iter()
            .map(|change| change.after)
            .collect(),
    });
    let entries = &head
        .progress
        .reviews
        .last()
        .ok_or(Error::InvalidReview)?
        .decisions;
    let saved = storage.replace_checked(run, &previous, &serde_json::to_vec(&head)?, || {
        let current_reviews =
            ReviewIndex::load(&project).map_err(|_| ProjectError::StaleExtraction)?;
        for entry in entries {
            if !current_reviews.status(&entry.candidate).open()
                || current_reviews
                    .get(&entry.candidate)
                    .map(|review| &review.receipt)
                    != entry.previous_review_sha256.as_ref()
            {
                return Err(ProjectError::StaleExtraction);
            }
            let status =
                project.scene_extraction_status(&entry.scene, &entry.dependency_fingerprint)?;
            if status.evidence_pending {
                return Err(ProjectError::StaleExtraction);
            }
            if let Some(candidate) = entry.edited.as_ref().or(entry.approved.as_ref()) {
                let (artifact, current) = find(&project, &head, &entry.candidate.sha256)
                    .map_err(|_| ProjectError::StaleExtraction)?;
                if !current
                    || super::reconcile::reviewed_finding(
                        candidate,
                        &artifact,
                        &head.progress.identity_reviews,
                        &current_reviews,
                    ) != *entry
                        .resolved_finding
                        .as_ref()
                        .unwrap_or(&candidate.finding)
                {
                    return Err(ProjectError::StaleExtraction);
                }
            }
        }
        Ok(())
    })?;
    if !saved {
        return Err(Error::InvalidCheckpoint);
    }
    head.progress.reviews.pop().ok_or(Error::InvalidReview)
}

fn build_preview(
    project: &Project,
    plan: &Plan,
    head: &Head,
    reviews: &ReviewIndex,
    spec: Spec,
) -> Result<Preview, Error> {
    let spec_sha256 = hash(&spec)?;
    let author = spec.author.trim().to_owned();
    let mut selected = BTreeSet::new();
    if author.is_empty()
        || author.len() > 200
        || spec.actions.is_empty()
        || spec.actions.len() > MAX_GROUP
    {
        return Err(Error::InvalidReviewSpec);
    }
    let mut changes = Vec::new();
    for action in spec.actions {
        let sha = action.candidate_sha256;
        if !selected.insert(sha.to_string())
            || action
                .reason
                .as_ref()
                .is_some_and(|reason| reason.len() > 1000)
        {
            return Err(Error::InvalidReviewSpec);
        }
        let (artifact, current) = find(project, head, &sha)?;
        let before = describe(project, head, reviews, &artifact, current, &sha)?;
        if !before.current || !before.review_status.open() {
            return Err(Error::InvalidReview);
        }
        let original = artifact
            .candidates
            .iter()
            .find(|candidate| candidate.id == before.reference.id)
            .ok_or(Error::InvalidReview)?;
        let mut edited = None;
        let status = match action.disposition {
            Disposition::Approve => Status::Approved,
            Disposition::EditAndApprove { replacement } => {
                let packet = prepare(project, &artifact.scene, plan.limits)?;
                let mut candidate = materialize(&packet, original.run_id, *replacement)
                    .ok_or(Error::InvalidReview)?;
                candidate.id = original.id;
                candidate.derived_from = vec![before.reference.clone()];
                edited = Some(candidate);
                Status::EditedAndApproved
            }
            Disposition::Reject => Status::Rejected,
            Disposition::Defer => Status::Deferred,
        };
        let finding = &edited.as_ref().unwrap_or(original).finding;
        if matches!(status, Status::Approved | Status::EditedAndApproved)
            && matches!(
                finding,
                Finding::Mention {
                    identity: Identity::Ambiguous { .. },
                    ..
                }
            )
            && before.identity_review.is_none()
        {
            return Err(Error::InvalidIdentityReview);
        }
        let replacement_evidence = match &edited {
            Some(candidate) => evidence(project, &artifact.scene, &candidate.supports)?,
            None => Vec::new(),
        };
        let candidate = edited.as_ref().unwrap_or(original);
        let resolved_finding = matches!(status, Status::Approved | Status::EditedAndApproved)
            .then(|| {
                super::reconcile::reviewed_finding(
                    candidate,
                    &artifact,
                    &head.progress.identity_reviews,
                    reviews,
                )
            })
            .filter(|finding| finding != &candidate.finding);
        let after = Decision {
            candidate: before.reference.clone(),
            scene: before.scene.clone(),
            dependency_fingerprint: artifact.result.dependency_fingerprint,
            status,
            reason: action.reason,
            approved: if status == Status::Approved {
                Some(serde_json::from_value(before.candidate.clone())?)
            } else {
                None
            },
            edited,
            identity_review: before.identity_review.clone(),
            resolved_finding,
            previous_review_sha256: before.review_sha256.clone(),
        };
        changes.push(Change {
            before,
            after,
            replacement_evidence,
        });
    }
    let approval_sha256 = hash(&(&head.plan_sha256, spec_sha256, &author, &changes))?;
    Ok(Preview {
        approval_sha256,
        author,
        changes,
    })
}

fn checkpoints(head: &Head) -> impl Iterator<Item = (Uuid, &super::Checkpoint, bool)> {
    head.progress
        .completed
        .iter()
        .map(|(&id, checkpoint)| (id, checkpoint, true))
        .chain(head.progress.archived.iter().flat_map(|(&id, history)| {
            history
                .iter()
                .map(move |checkpoint| (id, checkpoint, false))
        }))
}

pub(super) fn find(
    project: &Project,
    head: &Head,
    sha: &ContentHash,
) -> Result<(SceneArtifact, bool), Error> {
    for (scene, checkpoint, latest) in checkpoints(head) {
        let artifact = load_artifact(project, scene, checkpoint)?;
        if artifact
            .result
            .candidates
            .iter()
            .any(|reference| &reference.sha256 == sha)
        {
            let current = latest && is_current(project, &artifact)?;
            return Ok((artifact, current));
        }
    }
    Err(Error::InvalidReview)
}

fn is_current(project: &Project, artifact: &SceneArtifact) -> Result<bool, Error> {
    match project.scene_extraction_status(&artifact.scene, &artifact.result.dependency_fingerprint)
    {
        Ok(status) => Ok(!status.evidence_pending),
        Err(ProjectError::StaleExtraction | ProjectError::UnknownDocument(_)) => Ok(false),
        Err(error) if super::unavailable(&error) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn describe(
    project: &Project,
    head: &Head,
    reviews: &ReviewIndex,
    artifact: &SceneArtifact,
    current: bool,
    sha: &ContentHash,
) -> Result<CandidateView, Error> {
    let reference = artifact
        .result
        .candidates
        .iter()
        .find(|reference| &reference.sha256 == sha)
        .ok_or(Error::InvalidReview)?;
    let candidate = artifact
        .candidates
        .iter()
        .find(|candidate| candidate.id == reference.id)
        .ok_or(Error::InvalidReview)?;
    if &hash(candidate)? != sha {
        return Err(Error::InvalidCheckpoint);
    }
    let effective = reviews.get(reference);
    let decision = effective.map(|review| &review.decision);
    let edited = decision.and_then(|entry| entry.edited.as_ref());
    let identity_review = head
        .progress
        .identity_reviews
        .get(&reference.id)
        .and_then(|history| {
            history
                .iter()
                .rev()
                .find(|review| review.candidate == *reference)
        })
        .or_else(|| reviews.identity(reference))
        .cloned();
    let mut identity_choices = Vec::new();
    if let Finding::Mention {
        identity: Identity::Ambiguous { possibilities },
        ..
    } = &candidate.finding
    {
        for choice in possibilities {
            if let EntityLink::Catalog { entity } = choice {
                let record = project.catalog_entity(entity.entity_id, Some(entity.revision.id))?;
                if record.revision != entity.revision {
                    return Err(Error::InvalidReview);
                }
                identity_choices.push(IdentityChoice {
                    entity: entity.clone(),
                    name: record.metadata.name,
                });
            }
        }
    }
    Ok(CandidateView {
        reference: reference.clone(),
        scene: artifact.scene.clone(),
        current,
        review_status: reviews.status(reference),
        candidate: serde_json::to_value(candidate)?,
        evidence: evidence(project, &artifact.scene, &candidate.supports)?,
        approved_edit: edited.map(serde_json::to_value).transpose()?,
        approved_edit_evidence: edited
            .map(|entry| evidence(project, &artifact.scene, &entry.supports))
            .transpose()?
            .unwrap_or_default(),
        identity_choices,
        identity_review,
        review_reason: decision.and_then(|entry| entry.reason.clone()),
        review_sha256: effective.map(|review| review.receipt.clone()),
    })
}

fn evidence(
    project: &Project,
    scene: &SceneRef,
    supports: &[Support],
) -> Result<Vec<Evidence>, Error> {
    let chapter = project
        .manifest()?
        .chapters
        .into_iter()
        .find(|chapter| chapter.document_id == scene.source.document_id)
        .ok_or(Error::InvalidReview)?;
    let revision = chapter
        .revisions
        .iter()
        .find(|revision| {
            revision.id == scene.source.revision_id && revision.sha256 == scene.source.sha256
        })
        .ok_or(Error::InvalidReview)?;
    let scene_layout = revision
        .scenes
        .iter()
        .find(|entry| entry.id == scene.scene_id)
        .ok_or(Error::InvalidReview)?;
    let text = project.load_snapshot(revision)?;
    supports
        .iter()
        .map(|support| {
            let source = &support.source;
            if source.document_id != chapter.document_id
                || source.revision_id != revision.id
                || source.revision_sha256 != revision.sha256
            {
                return Err(Error::InvalidReview);
            }
            let block_number = scene_layout
                .blocks
                .iter()
                .filter(|block| evidence_block(block.kind))
                .position(|block| {
                    block.id == source.block_id
                        && block.byte_range.start <= source.byte_range.start
                        && source.byte_range.end <= block.byte_range.end
                })
                .map(|index| index + 1)
                .ok_or(Error::InvalidReview)?;
            let span = source
                .byte_range
                .slice(&text)
                .filter(|span| !span.is_empty())
                .ok_or(Error::InvalidReview)?;
            if ContentHash::of(span.as_bytes()) != support.span_sha256 {
                return Err(Error::InvalidReview);
            }
            Ok(Evidence {
                source: source.clone(),
                file_name: chapter.file_name.clone(),
                block_number,
                span_sha256: support.span_sha256.clone(),
                text: span.to_owned(),
            })
        })
        .collect()
}
