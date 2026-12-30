use super::{ApprovedRecords, Classification, Head, Limits, Node, entity_revision, facts};
use crate::{
    DecisionDependency, Project, ReferenceState, Result,
    canon::{Assertion, Endpoint, EntityRef, Entry, Relation, Visibility},
    evidence::Evidence,
    knowledge::{
        ApprovedFacts, EpistemicStatus, FactRole, LiteraryRelation, StoryScope, SupportRelation,
        Value, overlaps,
    },
};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Debug, Deserialize, Serialize)]
pub struct DependencyImpact {
    pub records: Vec<DependencyReview>,
    pub edges: Vec<ReviewedEdge>,
}

/// Each record appears once. Its path indexes edges in traversal order from the changed root.
#[derive(Debug, Deserialize, Serialize)]
pub struct DependencyReview {
    pub affected: Head,
    pub classification: Classification,
    pub root: Node,
    pub path: Vec<usize>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ReviewedEdge {
    pub dependent: Head,
    pub pinned_reference: Head,
    pub link: Link,
    pub reference_state: ReferenceState,
    pub evidence: Option<SourceRef>,
    pub evidence_state: Option<ReferenceState>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", content = "relation", rename_all = "snake_case")]
pub enum Link {
    DecisionDependency,
    Canon(Relation),
    ClaimSubject,
    StatementSpeaker,
    BeliefHolder,
    EventParticipant,
    EventLocation,
    CharacterDisclosure,
    FactSubject,
    FactValue,
    FactEvent,
    /// A reviewed passage that depends on the target also establishes the dependent.
    SharedPassage,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct TraversalCoverage {
    pub active_objects: usize,
    pub recorded_edges: usize,
    pub traversed_edges: usize,
    pub stale_or_unresolved_references: usize,
    pub missing_or_stale_evidence: usize,
    pub depth_limit_reached: bool,
    pub edge_limit_reached: bool,
    pub cycle_detected: bool,
}

struct Edge {
    dependent: Node,
    pinned_reference: Head,
    link: Link,
    evidence: Option<SourceRef>,
}

pub(super) fn review(
    project: &Project,
    records: &ApprovedRecords,
    approved: &ApprovedFacts,
    roots: impl IntoIterator<Item = Node>,
    limits: Limits,
) -> Result<(DependencyImpact, TraversalCoverage)> {
    let mut graph = reverse_index(records);
    let mut heads = records.heads();
    for fact in approved.all_active() {
        heads.push(facts::head(fact)?);
    }
    let heads: BTreeMap<_, _> = heads.iter().map(|head| (head.node, head)).collect();
    index_facts(records, approved, &heads, &mut graph)?;
    let mut coverage = TraversalCoverage {
        active_objects: heads.len(),
        recorded_edges: graph.values().map(Vec::len).sum(),
        ..TraversalCoverage::default()
    };
    let mut impact = DependencyImpact {
        records: Vec::new(),
        edges: Vec::new(),
    };
    let mut evidence = Evidence::new(project)?;
    let mut visited = HashMap::new();
    let mut queue = VecDeque::new();
    for root in roots {
        visited.insert(root, (root, Vec::new()));
        queue.push_back(root);
    }
    'traversal: while let Some(node) = queue.pop_front() {
        let Some(edges) = graph.get(&node) else {
            continue;
        };
        let (root, path) = visited[&node].clone();
        if path.len() == limits.dependency_depth {
            coverage.depth_limit_reached = true;
            continue;
        }
        for edge in edges {
            if impact.edges.len() == limits.dependency_edges {
                coverage.edge_limit_reached = true;
                break 'traversal;
            }
            let dependent = (*heads[&edge.dependent]).clone();
            let reference_state = match heads.get(&node) {
                Some(active) if active.revision == edge.pinned_reference.revision => {
                    ReferenceState::Current
                }
                Some(_) => ReferenceState::Stale,
                None => ReferenceState::Unresolved,
            };
            let evidence_state = edge
                .evidence
                .as_ref()
                .map(|reference| evidence.state(reference))
                .transpose()?;
            coverage.stale_or_unresolved_references +=
                usize::from(reference_state != ReferenceState::Current);
            coverage.missing_or_stale_evidence +=
                usize::from(evidence_state != Some(ReferenceState::Current));
            let index = impact.edges.len();
            impact.edges.push(ReviewedEdge {
                dependent: dependent.clone(),
                pinned_reference: edge.pinned_reference.clone(),
                link: edge.link,
                reference_state,
                evidence: edge.evidence.clone(),
                evidence_state,
            });
            if let std::collections::hash_map::Entry::Vacant(entry) = visited.entry(edge.dependent)
            {
                let mut path = path.clone();
                path.push(index);
                entry.insert((root, path.clone()));
                queue.push_back(edge.dependent);
                impact.records.push(DependencyReview {
                    affected: dependent,
                    classification: Classification::ReviewOnly,
                    root,
                    path,
                });
            }
        }
    }
    coverage.traversed_edges = impact.edges.len();
    coverage.cycle_detected = contains_cycle(&impact.edges);
    Ok((impact, coverage))
}

fn reverse_index(records: &ApprovedRecords) -> BTreeMap<Node, Vec<Edge>> {
    let mut graph: BTreeMap<Node, Vec<Edge>> = BTreeMap::new();
    for decision in &records.decisions {
        let dependent = Node::Decision(decision.summary.id);
        for dependency in &decision.definition.dependencies {
            let (node, revision) = match dependency {
                DecisionDependency::Entity {
                    entity_id,
                    revision,
                } => (Node::Entity(*entity_id), entity_revision(revision)),
                DecisionDependency::Decision {
                    decision_id,
                    revision,
                } => (Node::Decision(*decision_id), revision.clone()),
            };
            graph.entry(node).or_default().push(Edge {
                dependent,
                pinned_reference: Head { node, revision },
                link: Link::DecisionDependency,
                evidence: decision.definition.evidence.first().cloned(),
            });
        }
    }
    for record in &records.canon {
        let definition = &record.definition;
        let dependent = Node::Record(record.id);
        for dependency in &definition.dependencies {
            let (node, revision) = match &dependency.target {
                Endpoint::Entity {
                    entity_id,
                    revision,
                } => (Node::Entity(*entity_id), entity_revision(revision)),
                Endpoint::Decision {
                    decision_id,
                    revision,
                } => (Node::Decision(*decision_id), revision.clone()),
                Endpoint::Record {
                    record_id,
                    revision,
                } => (Node::Record(*record_id), revision.clone()),
            };
            graph.entry(node).or_default().push(Edge {
                dependent,
                pinned_reference: Head { node, revision },
                link: Link::Canon(dependency.relation),
                evidence: Some(dependency.evidence.clone()),
            });
        }
        let mut add_entity = |reference: &EntityRef, link| {
            let node = Node::Entity(reference.entity_id);
            graph.entry(node).or_default().push(Edge {
                dependent,
                pinned_reference: Head {
                    node,
                    revision: entity_revision(&reference.revision),
                },
                link,
                evidence: definition.evidence.first().cloned(),
            });
        };
        match &definition.entry {
            Entry::Claim {
                subject, assertion, ..
            } => {
                add_entity(subject, Link::ClaimSubject);
                match assertion {
                    Assertion::Statement { speaker } => add_entity(speaker, Link::StatementSpeaker),
                    Assertion::Belief { holder } => add_entity(holder, Link::BeliefHolder),
                    Assertion::Fact | Assertion::Rumour => {}
                }
            }
            Entry::Event {
                participants,
                location,
                ..
            } => {
                for participant in participants {
                    add_entity(participant, Link::EventParticipant);
                }
                if let Some(location) = location {
                    add_entity(location, Link::EventLocation);
                }
            }
        }
        if let Visibility::Disclosed { characters, .. } = &definition.visibility {
            for disclosure in characters {
                add_entity(&disclosure.character, Link::CharacterDisclosure);
            }
        }
    }
    graph
}

/// Facts depend on their subject, the entities and events they name, and any fact that a passage
/// establishing them depends on. Only links the author reviewed carry a dependency.
fn index_facts(
    records: &ApprovedRecords,
    approved: &ApprovedFacts,
    heads: &BTreeMap<Node, &Head>,
    graph: &mut BTreeMap<Node, Vec<Edge>>,
) -> Result<()> {
    let carried = |sources: &mut dyn Iterator<Item = &SourceRef>| {
        sources
            .filter_map(|source| approved.carry(source))
            .collect::<Vec<_>>()
    };
    let mut established = Vec::new();
    for fact in approved.all_active() {
        established.push((
            Node::Fact(fact.id),
            approved
                .passages(fact, &mut 0)
                .iter()
                .filter(|passage| {
                    matches!(
                        passage.role,
                        FactRole::Evidence(
                            SupportRelation::Establishes | SupportRelation::Supports
                        ) | FactRole::LiteraryUsage(LiteraryRelation::Establishes)
                    ) && passage.reviewed
                })
                .filter_map(|passage| approved.carry(&passage.anchor.source))
                .collect::<Vec<_>>(),
        ));
    }
    for decision in &records.decisions {
        established.push((
            Node::Decision(decision.summary.id),
            carried(&mut decision.definition.evidence.iter()),
        ));
    }
    for record in &records.canon {
        established.push((
            Node::Record(record.id),
            carried(&mut record.definition.evidence.iter()),
        ));
    }
    for fact in approved.all_active() {
        let dependent = Node::Fact(fact.id);
        let passages = approved.passages(fact, &mut 0);
        let evidence = passages
            .iter()
            .find(|passage| matches!(passage.role, FactRole::Evidence(_)))
            .map(|passage| passage.anchor.source.clone());
        let mut add = |pinned_reference: Head, link| {
            graph.entry(pinned_reference.node).or_default().push(Edge {
                dependent,
                pinned_reference,
                link,
                evidence: evidence.clone(),
            });
        };
        // A property names its subject, and a scope its event, by identity alone.
        if let Some(subject) = approved
            .property(fact.property_id)
            .and_then(|property| heads.get(&Node::Entity(property.subject_id)))
        {
            add((*subject).clone(), Link::FactSubject);
        }
        if let StoryScope::ObservedAt { event_id } | StoryScope::Since { event_id } =
            fact.story_scope
            && let Some(event) = heads.get(&Node::Record(event_id))
        {
            add((*event).clone(), Link::FactEvent);
        }
        let entity = |reference: &EntityRef| Head {
            node: Node::Entity(reference.entity_id),
            revision: entity_revision(&reference.revision),
        };
        if let Value::Entity { entity: value } = &fact.value {
            add(entity(value), Link::FactValue);
        }
        if let EpistemicStatus::Belief {
            holder: Some(holder),
        } = &fact.epistemic_status
        {
            add(entity(holder), Link::BeliefHolder);
        }
        let own = facts::head(fact)?;
        for passage in &passages {
            if passage.role != FactRole::LiteraryUsage(LiteraryRelation::DependsOn)
                || !passage.reviewed
            {
                continue;
            }
            let Some(source) = approved.carry(&passage.anchor.source) else {
                continue;
            };
            for (dependent, places) in &established {
                if *dependent == own.node || !places.iter().any(|place| overlaps(place, &source)) {
                    continue;
                }
                graph.entry(own.node).or_default().push(Edge {
                    dependent: *dependent,
                    pinned_reference: match passage.pinned {
                        Some(pinned) => facts::head(pinned)?,
                        None => own.clone(),
                    },
                    link: Link::SharedPassage,
                    evidence: Some(source.clone()),
                });
            }
        }
    }
    Ok(())
}

// Kahn's algorithm over examined edges detects directed cycles even when several roots
// share dependents. Coverage flags still apply to edges beyond the traversal budget.
fn contains_cycle(edges: &[ReviewedEdge]) -> bool {
    let mut incoming = HashMap::new();
    let mut outgoing: HashMap<_, Vec<_>> = HashMap::new();
    for edge in edges {
        let from = edge.pinned_reference.node;
        let to = edge.dependent.node;
        incoming.entry(from).or_insert(0usize);
        *incoming.entry(to).or_default() += 1;
        outgoing.entry(from).or_default().push(to);
    }
    let mut ready: Vec<_> = incoming
        .iter()
        .filter_map(|(&node, &count)| (count == 0).then_some(node))
        .collect();
    let mut removed = 0;
    while let Some(node) = ready.pop() {
        removed += 1;
        for next in outgoing.get(&node).into_iter().flatten() {
            let count = incoming
                .get_mut(next)
                .expect("every edge target was counted");
            *count -= 1;
            if *count == 0 {
                ready.push(*next);
            }
        }
    }
    removed < incoming.len()
}
