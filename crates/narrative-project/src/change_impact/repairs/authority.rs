use super::{Node, RepairError};
use crate::{CatalogRevision, DecisionRevision, Result, change_impact::entity_revision};
use std::collections::BTreeMap;

/// Expected definition pins and the successors already prepared in this transaction.
pub(crate) struct AuthorityPins {
    expected: BTreeMap<Node, DecisionRevision>,
    prepared: BTreeMap<Node, DecisionRevision>,
}

impl AuthorityPins {
    pub(crate) fn new(expected: BTreeMap<Node, DecisionRevision>) -> Self {
        Self {
            expected,
            prepared: BTreeMap::new(),
        }
    }

    pub(crate) fn contains(&self, node: Node) -> bool {
        self.expected.contains_key(&node)
    }

    pub(crate) fn ready(&self, node: Node) -> bool {
        !self.contains(node) || self.prepared.contains_key(&node)
    }

    pub(crate) fn record(&mut self, node: Node, revision: DecisionRevision) {
        self.prepared.insert(node, revision);
    }

    pub(crate) fn rebind(&self, node: Node, revision: &mut DecisionRevision) -> Result<bool> {
        let Some(expected) = self.expected.get(&node) else {
            return Ok(false);
        };
        if expected != revision {
            return Err(RepairError::DependencyRebind(node).into());
        }
        *revision = self
            .prepared
            .get(&node)
            .ok_or(RepairError::DependencyCycle)?
            .clone();
        Ok(true)
    }

    pub(crate) fn rebind_entity(&self, node: Node, revision: &mut CatalogRevision) -> Result<bool> {
        let mut pin = entity_revision(revision);
        if !self.rebind(node, &mut pin)? {
            return Ok(false);
        }
        *revision = CatalogRevision {
            id: pin.id,
            sha256: pin.sha256,
        };
        Ok(true)
    }

    pub(crate) fn verifies(&self, node: Node, revision: &DecisionRevision) -> bool {
        self.prepared.get(&node) == Some(revision)
    }
}
