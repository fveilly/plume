use super::{ApprovedRecords, Change, DependencyImpact, Head, Link, Node, Overlay, record_head};
use crate::{
    Project, ReferenceState, Result,
    canon::{
        Audience, CanonRecord, Endpoint, EntityRef, Entry, Relation, ScenePositions, SceneRef,
        StoryTime, Visibility,
    },
    chronology,
    evidence::Evidence,
};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
pub struct Continuity {
    pub audiences: Vec<AudienceShift>,
    pub links: Vec<ContinuityLink>,
    /// Set when the change gives an event another time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chronology: Option<chronology::Shift>,
    pub audience_limit_reached: bool,
    pub link_limit_reached: bool,
}

impl Continuity {
    pub(super) fn label_nodes(&self) -> impl Iterator<Item = Node> + '_ {
        self.links
            .iter()
            .flat_map(|link| [link.declaring.node, link.target.node])
            .chain(self.chronology.iter().flat_map(|shift| {
                shift
                    .settled
                    .iter()
                    .chain(&shift.introduced)
                    .flat_map(|conflict| conflict.events().into_iter().map(Node::Record))
            }))
            .chain(
                self.audiences
                    .iter()
                    .filter_map(|shift| match shift.audience {
                        Audience::Character { entity_id } => Some(Node::Entity(entity_id)),
                        _ => None,
                    }),
            )
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct AudienceShift {
    pub record_id: Uuid,
    pub audience: Audience,
    pub manuscript_order: Shift,
    pub story_time: Option<Shift>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shift {
    Added,
    Removed,
    Earlier,
    Later,
    Same,
    Unresolved,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Assessment {
    Consistent,
    ConfirmedConflict,
    Unresolved,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ContinuityLink {
    pub relation: Relation,
    pub declaring: Head,
    pub target: Head,
    pub evidence: SourceRef,
    pub reference_state: ReferenceState,
    pub evidence_state: ReferenceState,
    pub before: Assessment,
    pub after: Assessment,
}

pub(crate) fn changes(active: &CanonRecord, candidate: &CanonRecord) -> Vec<Change> {
    let before = &active.definition;
    let after = &candidate.definition;
    if before.authority != after.authority {
        return Vec::new();
    }
    let mut changes = Vec::new();
    let reviewed = !candidate.extraction_reviews.is_empty();
    let support_changed = before.evidence != after.evidence;
    let dependencies_changed = before.dependencies != after.dependencies;
    if support_changed || dependencies_changed {
        if !reviewed {
            return Vec::new();
        }
        changes.push(Change::CanonEvidence {
            before: before.evidence.len(),
            after: after.evidence.len(),
            dependencies_changed,
        });
    }
    let time_changed = before.story_time != after.story_time;
    match (&before.entry, &after.entry) {
        (
            Entry::Claim {
                subject,
                predicate,
                value,
                assertion,
                single_value,
            },
            Entry::Claim {
                subject: next_subject,
                predicate: next_predicate,
                value: next_value,
                assertion: next_assertion,
                single_value: next_single_value,
            },
        ) if reviewed
            && subject == next_subject
            && predicate == next_predicate
            && assertion == next_assertion
            && single_value == next_single_value =>
        {
            if value != next_value || time_changed {
                changes.push(Change::Claim {
                    before: value.clone(),
                    after: next_value.clone(),
                    before_time: before.story_time,
                    after_time: after.story_time,
                });
            }
        }
        (Entry::Event { .. }, Entry::Event { .. }) if before.entry == after.entry => {
            if time_changed {
                changes.push(Change::EventTiming {
                    before: before.story_time,
                    after: after.story_time,
                });
            }
        }
        _ if before.entry == after.entry && !time_changed => {}
        _ => return Vec::new(),
    }
    if before.visibility != after.visibility {
        changes.push(Change::Revelation {
            before: Box::new(before.visibility.clone()),
            after: Box::new(after.visibility.clone()),
        });
    }
    changes
}

#[derive(Default)]
struct Overrides<'a> {
    time: Option<StoryTime>,
    visibility: Option<&'a Visibility>,
}

pub(super) fn review(
    project: &Project,
    records: &ApprovedRecords,
    overlays: &[Overlay],
    dependency_impact: &DependencyImpact,
    limit: usize,
) -> Result<Option<Continuity>> {
    let overrides: BTreeMap<_, _> = overlays
        .iter()
        .filter_map(|overlay| {
            let Node::Record(id) = overlay.active.node else {
                return None;
            };
            let mut overrides = Overrides::default();
            for change in &overlay.changes {
                match change {
                    Change::EventTiming { after, .. } => overrides.time = Some(*after),
                    Change::Claim { after_time, .. } => overrides.time = Some(*after_time),
                    Change::Revelation { after, .. } => overrides.visibility = Some(after.as_ref()),
                    _ => {}
                }
            }
            Some((id, overrides))
        })
        .collect();
    if overrides.is_empty() {
        return Ok(None);
    }

    let canon: BTreeMap<_, _> = records
        .canon
        .iter()
        .map(|record| (record.id, record))
        .collect();
    let entities: BTreeMap<_, _> = records
        .entities
        .iter()
        .map(|entity| (entity.id, &entity.revision))
        .collect();
    let mut positions = ScenePositions::new(project)?;
    let mut continuity = Continuity {
        audiences: Vec::new(),
        links: Vec::new(),
        chronology: None,
        audience_limit_reached: false,
        link_limit_reached: false,
    };
    'audiences: for (&id, change) in &overrides {
        let Some(after) = change.visibility else {
            continue;
        };
        let before = &canon[&id].definition.visibility;
        let before_anchors = audience_anchors(before);
        let after_anchors = audience_anchors(after);
        let audiences: std::collections::BTreeSet<_> = before_anchors
            .keys()
            .chain(after_anchors.keys())
            .copied()
            .chain([Audience::Reader, Audience::Narrator])
            .collect();
        for audience in audiences {
            let old = before_anchors.get(&audience);
            let new = after_anchors.get(&audience);
            let unknown_before = matches!(before, Visibility::Unknown);
            let unknown_after = matches!(after, Visibility::Unknown);
            if old == new && unknown_before == unknown_after {
                continue;
            }
            if continuity.audiences.len() == limit {
                continuity.audience_limit_reached = true;
                break 'audiences;
            }
            let old = observe_anchor(old, unknown_before, &entities, &mut positions)?;
            let new = observe_anchor(new, unknown_after, &entities, &mut positions)?;
            let manuscript_order = movement(old.0, new.0);
            let story_time =
                matches!(audience, Audience::Character { .. }).then(|| movement(old.1, new.1));
            continuity.audiences.push(AudienceShift {
                record_id: id,
                audience,
                manuscript_order,
                story_time,
            });
        }
    }

    let mut evidence = Evidence::new(project)?;
    if overrides.values().any(|change| change.time.is_some()) {
        let mut check = |changed: bool| {
            let time = |id: Uuid| {
                overrides
                    .get(&id)
                    .and_then(|change| change.time)
                    .filter(|_| changed)
            };
            Ok::<_, crate::Error>(
                chronology::Records::read(&records.canon, time, &mut evidence)?.conflicts(),
            )
        };
        continuity.chronology = Some(chronology::Shift::new(check(false)?, check(true)?));
    }
    for link in changed_links(&overrides, &canon, dependency_impact, limit + 1) {
        if continuity.links.len() == limit {
            continuity.link_limit_reached = true;
            break;
        }
        let source = canon[&link.declaring];
        let target = canon.get(&link.target);
        let reference_state = match target {
            Some(target) if target.answers(link.relation, link.target_revision) => {
                ReferenceState::Current
            }
            Some(_) => ReferenceState::Stale,
            None => ReferenceState::Unresolved,
        };
        let evidence_state = evidence.state(link.evidence)?;
        let mut before = Assessment::Unresolved;
        let mut after = Assessment::Unresolved;
        if let Some(target) = target
            && reference_state == ReferenceState::Current
            && evidence_state == ReferenceState::Current
            && source.definition.established()
            && target.definition.established()
        {
            let source_override = overrides.get(&source.id);
            let target_override = overrides.get(&target.id);
            match link.relation {
                Relation::Precedes | Relation::Follows => {
                    let old_source = source.definition.story_time;
                    let old_target = target.definition.story_time;
                    let new_source = source_override
                        .and_then(|change| change.time)
                        .unwrap_or(old_source);
                    let new_target = target_override
                        .and_then(|change| change.time)
                        .unwrap_or(old_target);
                    let assess = |source, target| {
                        link.relation
                            .in_order(source, target)
                            .map_or(Assessment::Unresolved, |(first, second)| {
                                precedence(first, second)
                            })
                    };
                    before = assess(old_source, old_target);
                    after = assess(new_source, new_target);
                }
                Relation::Foreshadows => {
                    let old_visibility = &target.definition.visibility;
                    let scene = positions.evidence_scene(link.evidence)?;
                    before = foreshadowing(scene, old_visibility, &mut positions)?;
                    after = foreshadowing(
                        scene,
                        target_override
                            .and_then(|change| change.visibility)
                            .unwrap_or(old_visibility),
                        &mut positions,
                    )?;
                }
                _ => unreachable!("only continuity relations enter the review"),
            }
        }
        continuity.links.push(ContinuityLink {
            relation: link.relation,
            declaring: record_head(source),
            target: Head {
                node: Node::Record(link.target),
                revision: link.target_revision.clone(),
            },
            evidence: link.evidence.clone(),
            reference_state,
            evidence_state,
            before,
            after,
        });
    }
    Ok(Some(continuity))
}

struct PinnedLink<'a> {
    declaring: Uuid,
    target: Uuid,
    target_revision: &'a crate::canon::CanonRevision,
    evidence: &'a SourceRef,
    relation: Relation,
}

fn changed_links<'a>(
    overrides: &BTreeMap<Uuid, Overrides<'_>>,
    canon: &BTreeMap<Uuid, &'a CanonRecord>,
    dependency_impact: &'a DependencyImpact,
    count: usize,
) -> Vec<PinnedLink<'a>> {
    let outgoing = overrides.keys().flat_map(|id| {
        canon[id].definition.dependencies.iter().filter_map(|edge| {
            let Endpoint::Record {
                record_id,
                revision,
            } = &edge.target
            else {
                return None;
            };
            Some(PinnedLink {
                declaring: *id,
                target: *record_id,
                target_revision: revision,
                evidence: &edge.evidence,
                relation: edge.relation,
            })
        })
    });
    let incoming =
        dependency_impact.edges.iter().filter_map(|edge| {
            let (
                Node::Record(declaring),
                Node::Record(target),
                Link::Canon(relation),
                Some(evidence),
            ) = (
                edge.dependent.node,
                edge.pinned_reference.node,
                edge.link,
                &edge.evidence,
            )
            else {
                return None;
            };
            Some(PinnedLink {
                declaring,
                target,
                target_revision: &edge.pinned_reference.revision,
                evidence,
                relation,
            })
        });
    let mut seen = HashSet::new();
    outgoing
        .chain(incoming)
        .filter(|link| {
            let source = overrides.get(&link.declaring);
            let target = overrides.get(&link.target);
            let relevant = match link.relation {
                Relation::Precedes | Relation::Follows => {
                    source.and_then(|value| value.time).is_some()
                        || target.and_then(|value| value.time).is_some()
                }
                Relation::Foreshadows => target.and_then(|value| value.visibility).is_some(),
                _ => false,
            };
            relevant && seen.insert((link.declaring, link.target, link.relation))
        })
        .take(count)
        .collect()
}

fn precedence(before: StoryTime, after: StoryTime) -> Assessment {
    if before.violates_precedence(after) {
        Assessment::ConfirmedConflict
    } else if before
        .bounds()
        .zip(after.bounds())
        .is_some_and(|((_, end), (start, _))| end < start)
    {
        Assessment::Consistent
    } else {
        Assessment::Unresolved
    }
}

fn foreshadowing(
    scene: Option<(usize, usize)>,
    visibility: &Visibility,
    positions: &mut ScenePositions<'_>,
) -> Result<Assessment> {
    let Visibility::Disclosed {
        reader_from: Some(disclosure),
        ..
    } = visibility
    else {
        return Ok(Assessment::Unresolved);
    };
    Ok(
        match scene
            .zip(positions.scene(disclosure)?)
            .map(|(evidence, reveal)| evidence.cmp(&reveal))
        {
            Some(Ordering::Less) => Assessment::Consistent,
            Some(Ordering::Greater) => Assessment::ConfirmedConflict,
            _ => Assessment::Unresolved,
        },
    )
}

#[derive(PartialEq)]
struct Anchor<'a> {
    scene: &'a SceneRef,
    character: Option<&'a EntityRef>,
    learned_at: Option<i64>,
}

fn audience_anchors(visibility: &Visibility) -> BTreeMap<Audience, Anchor<'_>> {
    let Visibility::Disclosed {
        reader_from,
        narrator_from,
        characters,
    } = visibility
    else {
        return BTreeMap::new();
    };
    [
        (Audience::Reader, reader_from.as_ref()),
        (Audience::Narrator, narrator_from.as_ref()),
    ]
    .into_iter()
    .filter_map(|(key, anchor)| {
        anchor.map(|scene| {
            (
                key,
                Anchor {
                    scene,
                    character: None,
                    learned_at: None,
                },
            )
        })
    })
    .chain(characters.iter().map(|disclosure| {
        (
            Audience::Character {
                entity_id: disclosure.character.entity_id,
            },
            Anchor {
                scene: &disclosure.from,
                character: Some(&disclosure.character),
                learned_at: disclosure.learned_at,
            },
        )
    }))
    .collect()
}

enum Observed<T> {
    Absent,
    Unresolved,
    At(T),
}

type ObservedDisclosure = (Observed<(usize, usize)>, Observed<i64>);

fn observe_anchor(
    anchor: Option<&Anchor<'_>>,
    unknown: bool,
    entities: &BTreeMap<Uuid, &crate::CatalogRevision>,
    positions: &mut ScenePositions<'_>,
) -> Result<ObservedDisclosure> {
    let Some(anchor) = anchor else {
        return Ok(if unknown {
            (Observed::Unresolved, Observed::Unresolved)
        } else {
            (Observed::Absent, Observed::Absent)
        });
    };
    if anchor.character.is_some_and(|reference| {
        entities.get(&reference.entity_id).copied() != Some(&reference.revision)
    }) {
        return Ok((Observed::Unresolved, Observed::Unresolved));
    }
    Ok((
        positions
            .scene(anchor.scene)?
            .map_or(Observed::Unresolved, Observed::At),
        anchor.learned_at.map_or(Observed::Unresolved, Observed::At),
    ))
}

fn movement<T: Ord>(before: Observed<T>, after: Observed<T>) -> Shift {
    match (before, after) {
        (Observed::Absent, Observed::At(_)) => Shift::Added,
        (Observed::At(_), Observed::Absent) => Shift::Removed,
        (Observed::At(before), Observed::At(after)) => match after.cmp(&before) {
            Ordering::Less => Shift::Earlier,
            Ordering::Greater => Shift::Later,
            Ordering::Equal => Shift::Same,
        },
        (Observed::Absent, Observed::Absent) => Shift::Same,
        _ => Shift::Unresolved,
    }
}
