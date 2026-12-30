//! The passages that establish or use the facts a change set reaches.

use super::{Classification, DependencyImpact, Head, Limits, Node};
use crate::{
    Result,
    knowledge::{ApprovedFacts, AssertionRevision, Discovery, FactRole, FactStatement, StoreError},
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The knowledge an impact report was made from. Earlier reports have none and compare without it.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FactBase {
    pub records_sha256: Option<ContentHash>,
    pub reviews_sha256: ContentHash,
    pub heads: Vec<Head>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct FactImpact {
    pub uses: Vec<FactUse>,
    pub coverage: FactCoverage,
}

/// A recorded passage that establishes or uses a fact in the set.
#[derive(Debug, Deserialize, Serialize)]
pub struct FactUse {
    pub id: Uuid,
    /// The changed fact, or a fact reached from the change.
    pub fact: Node,
    pub root: Node,
    /// Indexes into the dependency edges from the root to the fact. Empty for a changed fact.
    pub path: Vec<usize>,
    pub role: FactRole,
    /// `review_only` for a link the author reviewed, `possible_impact` for any other.
    pub classification: Classification,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<Discovery>,
    pub names: NamedRevision,
    /// The passage as recorded, in the revision it was recorded from.
    pub source: SourceRef,
    /// The same passage in the indexed text. None when its paragraph was edited or removed.
    pub current: Option<SourceRef>,
    pub quote: String,
}

/// What a recorded passage names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedRevision {
    Active,
    Earlier,
    PropertyOnly,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct FactCoverage {
    pub approved_facts: usize,
    pub facts_reached: usize,
    pub reviewed_links: usize,
    pub unreviewed_links: usize,
    /// Links that name the property at another moment of the story.
    pub outside_validity: usize,
    /// Links whose paragraph was edited or removed since they were recorded.
    pub edited_passages: usize,
    pub limit_reached: bool,
}

impl FactUse {
    pub(super) fn uncertain(&self) -> bool {
        matches!(self.classification, Classification::PossibleImpact)
    }
}

pub(super) fn base(facts: &ApprovedFacts) -> Result<FactBase> {
    Ok(FactBase {
        records_sha256: facts.records_sha256.clone(),
        reviews_sha256: facts.reviews_sha256.clone(),
        heads: facts.all_active().map(head).collect::<Result<_>>()?,
    })
}

pub(super) fn head(record: &AssertionRevision) -> Result<Head> {
    let reference = record.reference().map_err(StoreError::from)?;
    Ok(Head {
        node: Node::Fact(record.id),
        revision: crate::DecisionRevision {
            id: reference.revision.id,
            sha256: reference.revision.sha256,
        },
    })
}

pub(super) fn change(
    active: &AssertionRevision,
    candidate: &AssertionRevision,
) -> Option<super::Change> {
    let (before, after) = (FactStatement::from(active), FactStatement::from(candidate));
    (before != after).then(|| super::Change::Fact {
        before: Box::new(before),
        after: Box::new(after),
    })
}

pub(super) fn review(
    facts: &ApprovedFacts,
    changed: impl Iterator<Item = Node>,
    dependencies: &DependencyImpact,
    limits: Limits,
) -> FactImpact {
    let mut impact = FactImpact::default();
    impact.coverage.approved_facts = facts.all_active().count();
    let reached = changed.map(|node| (node, node, Vec::new())).chain(
        dependencies
            .records
            .iter()
            .map(|record| (record.affected.node, record.root, record.path.clone())),
    );
    let mut seen = std::collections::HashSet::new();
    for (node, root, path) in reached {
        let Node::Fact(id) = node else {
            continue;
        };
        let Some(active) = facts.active(id).filter(|_| seen.insert(id)) else {
            continue;
        };
        impact.coverage.facts_reached += 1;
        for passage in facts.passages(active, &mut impact.coverage.outside_validity) {
            if impact.uses.len() == limits.mentions {
                impact.coverage.limit_reached = true;
                return impact;
            }
            let current = facts.carry(&passage.anchor.source);
            impact.coverage.edited_passages += usize::from(current.is_none());
            if passage.reviewed {
                impact.coverage.reviewed_links += 1;
            } else {
                impact.coverage.unreviewed_links += 1;
            }
            impact.uses.push(FactUse {
                id: passage.id,
                fact: node,
                root,
                path: path.clone(),
                role: passage.role,
                classification: if passage.reviewed {
                    Classification::ReviewOnly
                } else {
                    Classification::PossibleImpact
                },
                discovery: passage.discovery.cloned(),
                names: match passage.pinned {
                    None => NamedRevision::PropertyOnly,
                    Some(pinned) if pinned.revision_id == active.revision_id => {
                        NamedRevision::Active
                    }
                    Some(_) => NamedRevision::Earlier,
                },
                source: passage.anchor.source.clone(),
                current,
                quote: passage.anchor.quote.clone(),
            });
        }
    }
    impact
}
