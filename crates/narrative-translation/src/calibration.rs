pub use crate::alignment::Passage;
use crate::alignment::{self, AlignmentGroup, AlignmentRecord, Pair, Passages};
use crate::lexical::Query;
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::{
    Project, RevisionBinding, TranslationArtifact, TranslationReference, TranslationTrack,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Curation {
    pub provenance: String,
    pub rights: String,
    pub tags: Vec<String>,
    pub approved_by: String,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyBinding {
    pub policy_sha256: Option<ContentHash>,
    pub track_rules_sha256: Option<ContentHash>,
    pub style_sha256: Option<ContentHash>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationApproval {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub track_reference: String,
    pub alignment_sha256: ContentHash,
    pub group_id: Uuid,
    pub source: RevisionBinding,
    pub target: RevisionBinding,
    pub policy: PolicyBinding,
    pub curation: Curation,
}

#[derive(Debug, Serialize)]
pub struct StoredCalibration {
    pub path: PathBuf,
    pub sha256: ContentHash,
    pub approval: CalibrationApproval,
}

#[derive(Debug, Serialize)]
pub struct CalibrationExample {
    pub sha256: ContentHash,
    pub approval: CalibrationApproval,
    pub stale_reasons: Vec<StaleReason>,
    pub source_passages: Vec<Passage>,
    pub target_passages: Vec<Passage>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StaleReason {
    SourceChanged,
    TargetChanged,
    PolicyChanged,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error(
        "calibration requires a nonempty author label, source provenance and rights description"
    )]
    MissingCuration,
    #[error("calibration approval requires a current source and target pair")]
    StalePair,
    #[error(
        "calibration group {0} must belong to the recorded alignment and have source and target passages"
    )]
    InvalidGroup(Uuid),
    #[error("stored calibration approval has inconsistent project, track, or alignment provenance")]
    InvalidApproval,
}

pub fn approve(
    project: &Project,
    track: &TranslationTrack,
    alignment_sha256: ContentHash,
    group_id: Uuid,
    mut curation: Curation,
) -> Result<StoredCalibration, Error> {
    curation.provenance = curation.provenance.trim().to_owned();
    curation.rights = curation.rights.trim().to_owned();
    curation.approved_by = curation.approved_by.trim().to_owned();
    for tag in &mut curation.tags {
        *tag = tag.trim().to_lowercase();
    }
    curation.tags.retain(|tag| !tag.is_empty());
    curation.tags.sort_unstable();
    curation.tags.dedup();
    if !curation.complete() {
        return Err(Error::MissingCuration);
    }

    let record = alignment::load(project, track, &alignment_sha256)?;
    let pair = alignment::load_pair(project, track, &record.plan)?;
    if !pair.source_current || !pair.target_current {
        return Err(Error::StalePair);
    }
    bilingual_group(&record, group_id)?;
    let review = alignment::validate(project, track, &record.plan, &pair)?;
    if !review.issues.is_empty() {
        return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
    }
    let approval = CalibrationApproval {
        schema_version: SCHEMA_VERSION,
        project_id: project.config().project_id,
        track_reference: track.reference_path(TranslationReference::TrackRules),
        alignment_sha256,
        group_id,
        source: record.plan.source,
        target: record.plan.target,
        policy: policy_binding(project, track)?,
        curation,
    };
    let (path, sha256) =
        project.store_translation_artifact(track, TranslationArtifact::Calibration, &approval)?;
    Ok(StoredCalibration {
        path,
        sha256,
        approval,
    })
}

pub fn examples(
    project: &Project,
    track: &TranslationTrack,
    tag: Option<&str>,
    include_stale: bool,
) -> Result<Vec<CalibrationExample>, Error> {
    let tag = tag.map(|value| value.trim().to_lowercase());
    let policy = policy_binding(project, track)?;
    let track_reference = track.reference_path(TranslationReference::TrackRules);
    let mut examples = Vec::new();
    let mut pairs = HashMap::<ContentHash, (AlignmentRecord, Pair)>::new();
    for sha256 in project.translation_artifact_ids(track, TranslationArtifact::Calibration)? {
        let approval: CalibrationApproval =
            project.load_translation_artifact(track, TranslationArtifact::Calibration, &sha256)?;
        if approval.schema_version != SCHEMA_VERSION
            || approval.project_id != project.config().project_id
            || approval.track_reference != track_reference
            || !approval.curation.complete()
        {
            return Err(Error::InvalidApproval);
        }
        if tag
            .as_ref()
            .is_some_and(|tag| !approval.curation.tags.contains(tag))
        {
            continue;
        }
        if !include_stale && approval.policy != policy {
            continue;
        }
        let (record, pair) = match pairs.entry(approval.alignment_sha256.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let record = alignment::load(project, track, &approval.alignment_sha256)?;
                let pair = alignment::load_pair(project, track, &record.plan)?;
                entry.insert((record, pair))
            }
        };
        if approval.source != record.plan.source || approval.target != record.plan.target {
            return Err(Error::InvalidApproval);
        }
        let mut stale_reasons = Vec::new();
        if !pair.source_current {
            stale_reasons.push(StaleReason::SourceChanged);
        }
        if !pair.target_current {
            stale_reasons.push(StaleReason::TargetChanged);
        }
        if approval.policy != policy {
            stale_reasons.push(StaleReason::PolicyChanged);
        }
        if !include_stale && !stale_reasons.is_empty() {
            continue;
        }
        let group = bilingual_group(record, approval.group_id)?;
        examples.push(CalibrationExample {
            sha256,
            source_passages: Passages::new(
                &pair.source,
                &pair.source_text,
                approval.source.document_id,
            )
            .collect(&group.source_blocks)?,
            target_passages: Passages::new(
                &pair.target,
                &pair.target_text,
                approval.target.document_id,
            )
            .collect(&group.target_blocks)?,
            approval,
            stale_reasons,
        });
    }
    Ok(examples)
}

pub fn ranked(
    examples: impl IntoIterator<Item = CalibrationExample>,
    query: &str,
) -> Vec<CalibrationExample> {
    let Some(query) = Query::new(query) else {
        return Vec::new();
    };
    let mut ranked: Vec<_> = examples
        .into_iter()
        .filter_map(|example| {
            let score = query.score(
                example
                    .source_passages
                    .iter()
                    .map(|passage| passage.text.as_str()),
                false,
            )?;
            Some((score, example))
        })
        .collect();
    ranked.sort_unstable_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.sha256.as_str().cmp(right.sha256.as_str()))
    });
    ranked.into_iter().map(|(_, example)| example).collect()
}

impl Curation {
    fn complete(&self) -> bool {
        !self.provenance.trim().is_empty()
            && !self.rights.trim().is_empty()
            && !self.approved_by.trim().is_empty()
    }
}

fn policy_binding(
    project: &Project,
    track: &TranslationTrack,
) -> narrative_project::Result<PolicyBinding> {
    let hash = |kind| {
        project
            .read_translation_reference(track, kind)
            .map(|text| text.map(|text| ContentHash::of(text.as_bytes())))
    };
    Ok(PolicyBinding {
        policy_sha256: hash(TranslationReference::Policy)?,
        track_rules_sha256: hash(TranslationReference::TrackRules)?,
        style_sha256: hash(TranslationReference::Style)?,
    })
}

fn bilingual_group(record: &AlignmentRecord, group: Uuid) -> Result<&AlignmentGroup, Error> {
    record
        .plan
        .groups
        .iter()
        .find(|candidate| {
            candidate.group_id == group
                && !candidate.source_blocks.is_empty()
                && !candidate.target_blocks.is_empty()
        })
        .ok_or(Error::InvalidGroup(group))
}
