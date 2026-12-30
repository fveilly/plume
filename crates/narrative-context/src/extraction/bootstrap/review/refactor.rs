use super::{ReviewIndex, Status, evidence, find, hash};
use crate::extraction::bootstrap::{Error, load};
use narrative_project::{
    Error as ProjectError, Project,
    canon::{
        Assertion, CanonRecord, CanonRevision, Definition, Disclosure, Entry, ExtractionReviewPin,
        StoryTime, Visibility,
    },
    extraction::{
        Attribution, ClaimValue, EntityLink, EpistemicStatus, Finding, FormatVersion, Identity,
        KnowledgeState,
    },
};
use serde::Deserialize;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(rename = "schema_version")]
    _schema_version: FormatVersion<1>,
    author: String,
    record_id: Uuid,
    base: CanonRevision,
    evidence: Vec<ExtractionReviewPin>,
    definition: Definition,
}

pub fn propose(project: &Project, run: Uuid, spec: Spec) -> Result<CanonRecord, Error> {
    let distinct: HashSet<_> = spec
        .evidence
        .iter()
        .map(|item| &item.candidate_sha256)
        .collect();
    if !(1..=super::MAX_GROUP).contains(&distinct.len()) || distinct.len() != spec.evidence.len() {
        return Err(Error::InvalidRefactor);
    }
    let base = project.canon_record(spec.record_id, Some(spec.base.id))?;
    if base.revision != spec.base {
        return Err(Error::InvalidRefactor);
    }
    check_support(project, run, &spec, &base.definition)?;
    Ok(project.propose_extraction_refactor(
        &spec.definition,
        (spec.record_id, spec.base.clone()),
        &spec.author,
        spec.evidence.clone(),
        || {
            check_support(project, run, &spec, &base.definition)
                .map_err(|_| ProjectError::StaleExtraction)
        },
    )?)
}

fn check_support(
    project: &Project,
    run: Uuid,
    spec: &Spec,
    base: &Definition,
) -> Result<(), Error> {
    let (_, head, _) = load(project, run)?;
    let reviews = ReviewIndex::load(project)?;
    let mut verified = Vec::new();
    let mut fact_supported = false;
    let mut disclosures: Vec<_> = character_disclosures(&spec.definition.visibility)
        .iter()
        .filter(|disclosure| !character_disclosures(&base.visibility).contains(disclosure))
        .collect();
    let changed_fact = (base.entry != spec.definition.entry
        || base.story_time != spec.definition.story_time)
        && matches!(
            spec.definition.entry,
            Entry::Claim {
                assertion: Assertion::Fact,
                ..
            }
        );
    for selected in &spec.evidence {
        let (artifact, current) = find(project, &head, &selected.candidate_sha256)?;
        let reference = artifact
            .result
            .candidates
            .iter()
            .find(|reference| reference.sha256 == selected.candidate_sha256)
            .filter(|_| current)
            .ok_or(Error::InvalidRefactor)?;
        let review = reviews
            .get(reference)
            .filter(|review| {
                review.receipt == selected.review_sha256
                    && review.decision.scene == artifact.scene
                    && review.decision.dependency_fingerprint
                        == artifact.result.dependency_fingerprint
            })
            .ok_or(Error::InvalidRefactor)?;
        let candidate = match review.decision.status {
            Status::Approved => review.decision.approved.as_ref(),
            Status::EditedAndApproved => review.decision.edited.as_ref(),
            _ => None,
        }
        .ok_or(Error::InvalidRefactor)?;
        let matches_review = match review.decision.status {
            Status::Approved => hash(candidate)? == reference.sha256,
            Status::EditedAndApproved => {
                candidate.derived_from.as_slice() == std::slice::from_ref(reference)
            }
            _ => false,
        };
        if candidate.id != reference.id || !matches_review {
            return Err(Error::InvalidRefactor);
        }
        let supports = evidence(project, &artifact.scene, &candidate.supports)?;
        if !supports
            .iter()
            .any(|span| spec.definition.evidence.contains(&span.source))
        {
            return Err(Error::InvalidRefactor);
        }
        if candidate.supports.iter().any(|support| {
            matches!(support.attribution, Attribution::Narrator)
                && spec.definition.evidence.contains(&support.source)
        }) && matches!(
            candidate.epistemic_status,
            EpistemicStatus::Observation | EpistemicStatus::Assertion
        ) {
            let finding = review
                .decision
                .resolved_finding
                .as_ref()
                .unwrap_or(&candidate.finding);
            fact_supported |= changed_fact
                && supports_fact(finding, &spec.definition.entry)
                && (base.story_time == spec.definition.story_time
                    || candidate.story_time == spec.definition.story_time);
            if let Finding::Knowledge {
                character:
                    Identity::Linked {
                        target: EntityLink::Catalog { entity },
                    },
                state: KnowledgeState::Learns | KnowledgeState::Knows,
                ..
            } = finding
            {
                disclosures.retain(|disclosure| {
                    disclosure.character != *entity
                        || disclosure.from != artifact.scene
                        || disclosure
                            .learned_at
                            .is_some_and(|tick| candidate.story_time != StoryTime::Exact { tick })
                });
            }
        }
        verified.extend(supports.into_iter().map(|span| span.source));
    }
    if changed_fact && !fact_supported
        || !disclosures.is_empty()
        || spec
            .definition
            .evidence
            .iter()
            .any(|span| !base.evidence.contains(span) && !verified.contains(span))
        || spec
            .definition
            .dependencies
            .iter()
            .any(|edge| !base.dependencies.contains(edge) && !verified.contains(&edge.evidence))
    {
        return Err(Error::InvalidRefactor);
    }
    Ok(())
}

fn character_disclosures(visibility: &Visibility) -> &[Disclosure] {
    match visibility {
        Visibility::Disclosed { characters, .. } => characters,
        _ => &[],
    }
}

fn supports_fact(finding: &Finding, entry: &Entry) -> bool {
    let Entry::Claim {
        subject,
        predicate,
        value,
        ..
    } = entry
    else {
        return false;
    };
    match finding {
        Finding::Claim {
            subject: identity,
            predicate: observed,
            object: ClaimValue::Text {
                text: observed_value,
            },
            negated: false,
            qualification: None,
        }
        | Finding::StateTransition {
            subject: identity,
            predicate: observed,
            after: observed_value,
            ..
        } => {
            observed == predicate
                && observed_value == value
                && matches!(identity, Identity::Linked { target: EntityLink::Catalog { entity } } if entity == subject)
        }
        _ => false,
    }
}
