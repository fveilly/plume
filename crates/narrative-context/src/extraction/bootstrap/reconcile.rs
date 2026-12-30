use super::{Error, hash, review};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Project,
    canon::{Assertion, Endpoint, EntityRef, Entry, SceneRef, StoryTime},
    extraction::{
        ArtifactRef, Candidate, Category, ClaimValue, EntityLink, EpistemicStatus, Finding,
        Identity, SceneArtifact, Support,
    },
    normalize_catalog_name,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Reconciliation {
    groups: Vec<Group>,
    possible_canon_conflicts: Vec<PossibleConflict>,
    source_conflicts: Vec<SourceConflict>,
    source_conflict_limit_reached: bool,
}

#[derive(Debug, Serialize)]
struct Group {
    key_sha256: ContentHash,
    kind: GroupKind,
    category: Category,
    label: String,
    members: Vec<Member>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum GroupKind {
    CatalogMention,
    IdentityReview,
    EquivalentClaim,
    EquivalentTransition,
    EquivalentKnowledge,
    Candidate,
}

#[derive(Debug, Serialize)]
struct Member {
    candidate: ArtifactRef,
    scene: SceneRef,
    current: bool,
    finding: Finding,
    epistemic_status: EpistemicStatus,
    story_time: StoryTime,
    time_qualification: Option<String>,
    supports: Vec<Support>,
    identity_reviews: Vec<IdentityReview>,
    review_status: review::Status,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IdentityReview {
    pub candidate: ArtifactRef,
    scene: SceneRef,
    resolution: Resolution,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Resolution {
    KeepSeparate,
    Link { entity: EntityRef },
}

impl Reconciliation {
    pub(super) fn review_identity(
        &self,
        candidate: &ContentHash,
        link_to: Option<Uuid>,
    ) -> Result<IdentityReview, Error> {
        let member = self
            .groups
            .iter()
            .filter(|group| matches!(group.kind, GroupKind::IdentityReview))
            .flat_map(|group| &group.members)
            .find(|member| {
                member.current
                    && member.review_status.open()
                    && &member.candidate.sha256 == candidate
            })
            .ok_or(Error::InvalidIdentityReview)?;
        let resolution = if let Some(id) = link_to {
            let Finding::Mention {
                identity: Identity::Ambiguous { possibilities },
                ..
            } = &member.finding
            else {
                return Err(Error::InvalidIdentityReview);
            };
            let entity = possibilities
                .iter()
                .find_map(|option| match option {
                    EntityLink::Catalog { entity } if entity.entity_id == id => {
                        Some(entity.clone())
                    }
                    _ => None,
                })
                .ok_or(Error::InvalidIdentityReview)?;
            Resolution::Link { entity }
        } else {
            Resolution::KeepSeparate
        };
        Ok(IdentityReview {
            candidate: member.candidate.clone(),
            scene: member.scene.clone(),
            resolution,
        })
    }
}

#[derive(Debug, Serialize)]
struct PossibleConflict {
    candidate: ArtifactRef,
    approved: Endpoint,
    kind: ConflictKind,
    time_uncertain: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum ConflictKind {
    OppositePolarity,
    CompetingSingleValue,
}

#[derive(Debug, Serialize)]
struct SourceConflict {
    asserted: ContentHash,
    denied: ContentHash,
    kind: ConflictKind,
    time_uncertain: bool,
}

pub(super) fn collect(
    project: &Project,
    evidence: &[(&SceneArtifact, bool)],
    reviews: &BTreeMap<Uuid, Vec<IdentityReview>>,
    dispositions: &review::ReviewIndex,
) -> Result<Reconciliation, Error> {
    let active = project
        .canon_records()?
        .into_iter()
        .filter_map(|summary| {
            summary
                .active
                .map(|revision| project.canon_record(summary.id, Some(revision.id)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut groups = BTreeMap::<String, Group>::new();
    let mut possible_canon_conflicts = Vec::new();
    let mut seen = BTreeSet::new();
    for (artifact, current) in evidence {
        if artifact.candidates.len() != artifact.result.candidates.len() {
            return Err(Error::InvalidCheckpoint);
        }
        let choices = occurrence_choices(artifact, reviews, dispositions);
        for (candidate, reference) in artifact.candidates.iter().zip(&artifact.result.candidates) {
            if candidate.id != reference.id || hash(candidate)? != reference.sha256 {
                return Err(Error::InvalidCheckpoint);
            }
            if !seen.insert(reference.id) {
                continue;
            }
            let candidate = dispositions.approved_edit(reference).unwrap_or(candidate);
            let finding = dispositions
                .approved_finding(reference)
                .cloned()
                .unwrap_or_else(|| resolved_finding(candidate, &choices));
            let (kind, key, label) = group_key(candidate, &finding)?;
            let key_sha256 = ContentHash::of(key.as_bytes());
            let group = groups.entry(key).or_insert_with(|| Group {
                key_sha256,
                kind,
                category: candidate.category,
                label: label.clone(),
                members: Vec::new(),
            });
            group.label = std::cmp::min(std::mem::take(&mut group.label), label);
            let identity_reviews = identity_history(artifact, reference, reviews, dispositions);
            let review_status = dispositions.status(reference);
            if *current
                && eligible(review_status)
                && let Some(claim) =
                    grounded_claim(candidate.epistemic_status, &finding, &candidate.supports)
            {
                for record in active.iter().filter(|record| {
                    record.definition.authority != narrative_project::canon::Authority::Draft
                }) {
                    if let Some(kind) = possible_conflict(&claim, &record.definition.entry)
                        && candidate
                            .story_time
                            .may_overlap(record.definition.story_time)
                    {
                        possible_canon_conflicts.push(PossibleConflict {
                            candidate: reference.clone(),
                            approved: Endpoint::Record {
                                record_id: record.id,
                                revision: record.revision.clone(),
                            },
                            kind,
                            time_uncertain: uncertain_time(
                                candidate.story_time,
                                record.definition.story_time,
                            ),
                        });
                    }
                }
            }
            group.members.push(Member {
                candidate: reference.clone(),
                scene: artifact.scene.clone(),
                current: *current,
                finding,
                epistemic_status: candidate.epistemic_status,
                story_time: candidate.story_time,
                time_qualification: candidate.time_qualification.clone(),
                supports: candidate.supports.clone(),
                review_status,
                identity_reviews,
            });
        }
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    for group in &mut groups {
        group.members.sort_by_key(|member| member.candidate.id);
    }
    possible_canon_conflicts.sort_by_key(|conflict| conflict.candidate.id);
    let (source_conflicts, source_conflict_limit_reached) = source_conflicts(&groups)?;
    Ok(Reconciliation {
        groups,
        possible_canon_conflicts,
        source_conflicts,
        source_conflict_limit_reached,
    })
}

fn identity_history(
    artifact: &SceneArtifact,
    reference: &ArtifactRef,
    reviews: &BTreeMap<Uuid, Vec<IdentityReview>>,
    dispositions: &review::ReviewIndex,
) -> Vec<IdentityReview> {
    let mut history: Vec<_> = reviews
        .get(&reference.id)
        .into_iter()
        .flatten()
        .filter(|review| review.candidate == *reference && review.scene == artifact.scene)
        .cloned()
        .collect();
    if let Some(review) = dispositions
        .identity(reference)
        .filter(|review| review.scene == artifact.scene)
        && history.last() != Some(review)
    {
        history.push(review.clone());
    }
    history
}

type Occurrence = (Uuid, usize, usize);

fn occurrence(source: &SourceRef) -> Occurrence {
    (
        source.block_id,
        source.byte_range.start,
        source.byte_range.end,
    )
}

fn occurrence_choices(
    artifact: &SceneArtifact,
    reviews: &BTreeMap<Uuid, Vec<IdentityReview>>,
    dispositions: &review::ReviewIndex,
) -> BTreeMap<Occurrence, EntityRef> {
    let mut choices = BTreeMap::new();
    for (candidate, reference) in artifact.candidates.iter().zip(&artifact.result.candidates) {
        if !matches!(candidate.finding, Finding::Mention { .. })
            || !candidate.properties.contains_key("catalog_matches")
            || !eligible(dispositions.status(reference))
        {
            continue;
        }
        if let [support] = candidate.supports.as_slice()
            && let Some(IdentityReview {
                resolution: Resolution::Link { entity },
                ..
            }) = identity_history(artifact, reference, reviews, dispositions).pop()
        {
            choices.insert(occurrence(&support.source), entity);
        }
    }
    choices
}

fn resolved_finding(candidate: &Candidate, choices: &BTreeMap<Occurrence, EntityRef>) -> Finding {
    let mut finding = candidate.finding.clone();
    let resolve = |identity: &mut Identity, anchor: Option<&SourceRef>| {
        if let Identity::Ambiguous { possibilities } = identity
            && let Some(entity) = anchor.and_then(|source| choices.get(&occurrence(source)))
        {
            let target = EntityLink::Catalog {
                entity: entity.clone(),
            };
            if possibilities.contains(&target) {
                *identity = Identity::Linked { target };
            }
        }
    };
    let subject = candidate.identity_anchors.subject.as_ref();
    match &mut finding {
        Finding::Claim {
            subject: identity,
            object,
            ..
        } => {
            resolve(identity, subject);
            if let ClaimValue::Entity { identity } = object {
                resolve(identity, candidate.identity_anchors.object.as_ref());
            }
        }
        Finding::StateTransition {
            subject: identity, ..
        }
        | Finding::Knowledge {
            character: identity,
            ..
        } => resolve(identity, subject),
        Finding::Mention { .. } | Finding::Event { .. } => {}
    }
    finding
}

pub(super) fn reviewed_finding(
    candidate: &Candidate,
    artifact: &SceneArtifact,
    reviews: &BTreeMap<Uuid, Vec<IdentityReview>>,
    dispositions: &review::ReviewIndex,
) -> Finding {
    resolved_finding(
        candidate,
        &occurrence_choices(artifact, reviews, dispositions),
    )
}

fn eligible(status: review::Status) -> bool {
    !matches!(
        status,
        review::Status::Rejected | review::Status::ConflictingReviews
    )
}

fn uncertain_time(left: StoryTime, right: StoryTime) -> bool {
    [left, right]
        .into_iter()
        .any(|time| matches!(time, StoryTime::Unknown | StoryTime::Approximate { .. }))
}

fn source_conflicts(groups: &[Group]) -> Result<(Vec<SourceConflict>, bool), Error> {
    const LIMIT: usize = 256;
    let mut claims = BTreeMap::<_, [Vec<_>; 2]>::new();
    for group in groups {
        let Some((member, claim)) = group
            .members
            .iter()
            .filter(|member| member.current && eligible(member.review_status))
            .find_map(|member| {
                grounded_claim(member.epistemic_status, &member.finding, &member.supports)
                    .map(|claim| (member, claim))
            })
        else {
            continue;
        };
        if matches!(claim.object, ClaimValue::Entity { identity } if !matches!(identity, Identity::Linked { target: EntityLink::Catalog { .. } }))
        {
            continue;
        }
        let key = serde_json::to_string(&(claim.entity, claim.predicate, claim.object))?;
        claims.entry(key).or_default()[usize::from(claim.negated)]
            .push((&group.key_sha256, member.story_time));
    }
    let mut conflicts = Vec::new();
    for [assertions, denials] in claims.values() {
        for &(asserted, left) in assertions {
            for &(denied, right) in denials.iter().filter(|(_, right)| left.may_overlap(*right)) {
                if conflicts.len() == LIMIT {
                    return Ok((conflicts, true));
                }
                conflicts.push(SourceConflict {
                    asserted: asserted.clone(),
                    denied: denied.clone(),
                    kind: ConflictKind::OppositePolarity,
                    time_uncertain: uncertain_time(left, right),
                });
            }
        }
    }
    Ok((conflicts, false))
}

fn group_key(
    candidate: &Candidate,
    finding: &Finding,
) -> Result<(GroupKind, String, String), Error> {
    let category = candidate.category;
    let (kind, key, label) = match finding {
        Finding::Mention {
            surface,
            identity:
                Identity::Linked {
                    target: EntityLink::Catalog { entity },
                },
        } => {
            let kind = GroupKind::CatalogMention;
            (
                kind,
                serde_json::to_string(&(kind, category, entity))?,
                surface.clone().unwrap_or_default(),
            )
        }
        Finding::Mention {
            surface: Some(surface),
            ..
        } => {
            let kind = GroupKind::IdentityReview;
            let name = normalize_catalog_name(surface);
            (kind, serde_json::to_string(&(kind, category, &name))?, name)
        }
        Finding::Claim {
            subject:
                Identity::Linked {
                    target: EntityLink::Catalog { .. },
                },
            object,
            predicate,
            ..
        } if !matches!(object, ClaimValue::Entity { identity }
                if !matches!(identity, Identity::Linked { target: EntityLink::Catalog { .. } })) =>
        {
            return equivalent(GroupKind::EquivalentClaim, candidate, finding, predicate);
        }
        Finding::StateTransition {
            subject:
                Identity::Linked {
                    target: EntityLink::Catalog { .. },
                },
            predicate,
            ..
        } => {
            return equivalent(
                GroupKind::EquivalentTransition,
                candidate,
                finding,
                predicate,
            );
        }
        Finding::Knowledge {
            character:
                Identity::Linked {
                    target: EntityLink::Catalog { .. },
                },
            proposition,
            ..
        } => {
            return equivalent(
                GroupKind::EquivalentKnowledge,
                candidate,
                finding,
                proposition,
            );
        }
        _ => {
            let label = match finding {
                Finding::Claim { predicate, .. } | Finding::StateTransition { predicate, .. } => {
                    predicate.clone()
                }
                Finding::Knowledge { proposition, .. } => proposition.clone(),
                Finding::Event { title, .. } => title.clone(),
                Finding::Mention { .. } => String::new(),
            };
            (GroupKind::Candidate, candidate.id.to_string(), label)
        }
    };
    Ok((kind, key, label))
}

fn equivalent(
    kind: GroupKind,
    candidate: &Candidate,
    finding: &Finding,
    label: &str,
) -> Result<(GroupKind, String, String), Error> {
    Ok((
        kind,
        serde_json::to_string(&(
            kind,
            candidate.category,
            finding,
            candidate.epistemic_status,
            candidate.story_time,
            &candidate.time_qualification,
            &candidate.visibility,
        ))?,
        label.into(),
    ))
}

struct GroundedClaim<'a> {
    entity: &'a EntityRef,
    predicate: &'a str,
    object: &'a ClaimValue,
    negated: bool,
}

fn grounded_claim<'a>(
    status: EpistemicStatus,
    finding: &'a Finding,
    supports: &[Support],
) -> Option<GroundedClaim<'a>> {
    let Finding::Claim {
        subject: Identity::Linked {
            target: EntityLink::Catalog { entity },
        },
        predicate,
        object,
        negated,
        qualification: None,
    } = finding
    else {
        return None;
    };
    (matches!(
        status,
        EpistemicStatus::Observation | EpistemicStatus::Assertion
    ) && supports.iter().any(|support| {
        matches!(
            support.attribution,
            narrative_project::extraction::Attribution::Narrator
        )
    }))
    .then_some(GroundedClaim {
        entity,
        predicate,
        object,
        negated: *negated,
    })
}

fn possible_conflict(claim: &GroundedClaim<'_>, approved: &Entry) -> Option<ConflictKind> {
    let ClaimValue::Text { text } = claim.object else {
        return None;
    };
    let Entry::Claim {
        subject,
        predicate: approved_predicate,
        value,
        assertion: Assertion::Fact,
        single_value: true,
    } = approved
    else {
        return None;
    };
    (claim.entity == subject
        && claim.predicate == approved_predicate
        && (text == value) == claim.negated)
        .then_some(if claim.negated {
            ConflictKind::OppositePolarity
        } else {
            ConflictKind::CompetingSingleValue
        })
}
