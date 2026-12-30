use super::{
    DecisionDependency, DecisionError, DecisionRevision, DecisionScope, DecisionStatus,
    DecisionVersion, REGISTRY, decode_registry, event,
};
use crate::{
    MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, Result,
    change_impact::{
        Node,
        repairs::{AuthorityPins, RepairError},
    },
    check_metadata_size, json_bytes, storage,
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRepairBinding {
    pub decision_id: Uuid,
    pub before: DecisionRevision,
    pub after: DecisionRevision,
    pub reviewed_candidate: Option<DecisionRevision>,
    pub rebound_evidence: usize,
    #[serde(
        default,
        skip_serializing_if = "crate::change_impact::repairs::no_rebounds"
    )]
    pub rebound_dependencies: usize,
}

pub(crate) struct DecisionRepairEdit {
    pub id: Uuid,
    pub before: DecisionRevision,
    pub definition: DecisionRevision,
    pub activate_candidate: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairDecisionRegistry {
    pub before: ContentHash,
    pub after: ContentHash,
    pub json: String,
}

impl Project {
    pub(crate) fn prepare_repair_decisions(
        &self,
        edits: Vec<DecisionRepairEdit>,
        pins: &mut AuthorityPins,
        author: &str,
        mut rebind: impl FnMut(&SourceRef) -> Result<SourceRef>,
    ) -> Result<(RepairDecisionRegistry, Vec<DecisionRepairBinding>)> {
        let path = self.repair_decision_registry_path()?;
        let raw = storage::read(&path, MAX_METADATA_BYTES)?;
        let mut registry = decode_registry(&raw)?;
        let before = ContentHash::of(&raw);
        let mut pending = Vec::new();
        for edit in edits {
            let id = edit.id;
            let history = registry.history(id)?;
            history.require_base(id, Some(&edit.before))?;
            let version = history.version(id, &edit.definition)?;
            if edit.activate_candidate {
                history.require_candidate(id, &edit.definition)?;
                history.require_base(id, version.base.as_ref())?;
            } else {
                history.require_no_candidate(id)?;
                if !version.was_approved() {
                    return Err(DecisionError::Stale(id).into());
                }
            }
            self.read_decision_definition(id, &edit.before)?;
            let (original, definition) = self.read_decision_definition(id, &edit.definition)?;
            if !matches!(
                definition.scope,
                DecisionScope::Book | DecisionScope::Universe { .. }
            ) {
                return Err(RepairError::DecisionActivationScope.into());
            }
            pending.push((edit, original, definition));
        }
        let mut bindings = Vec::new();
        while !pending.is_empty() {
            let ready = pending
                .iter()
                .position(|(_, _, definition)| {
                    definition
                        .dependencies
                        .iter()
                        .all(|edge| pins.ready(dependency_node(edge)))
                })
                .ok_or(RepairError::DependencyCycle)?;
            let (edit, original, mut definition) = pending.remove(ready);
            let id = edit.id;
            let mut rebound_dependencies = 0;
            for dependency in &mut definition.dependencies {
                let rebound = match dependency {
                    DecisionDependency::Entity {
                        entity_id,
                        revision,
                    } => pins.rebind_entity(Node::Entity(*entity_id), revision)?,
                    DecisionDependency::Decision {
                        decision_id,
                        revision,
                    } => pins.rebind(Node::Decision(*decision_id), revision)?,
                };
                if rebound {
                    rebound_dependencies += 1;
                } else {
                    self.check_decision_dependency(&registry, id, dependency, true)?;
                }
            }
            let mut rebound_evidence = 0;
            for reference in &mut definition.evidence {
                let rebound = rebind(reference)?;
                rebound_evidence += usize::from(rebound != *reference);
                *reference = rebound;
            }

            let history = registry.history_mut(id)?;
            let approval = event(DecisionStatus::Approved, author)?;
            let superseded = event(DecisionStatus::Superseded, author)?;
            history
                .version_mut(id, &edit.before)?
                .events
                .push(superseded.clone());
            let reviewed_candidate = edit.activate_candidate.then(|| edit.definition.clone());
            let unchanged = rebound_evidence == 0 && rebound_dependencies == 0;
            let after = if edit.activate_candidate && unchanged {
                history
                    .version_mut(id, &edit.definition)?
                    .events
                    .push(approval);
                edit.definition
            } else {
                let bytes = if unchanged {
                    original.into_bytes()
                } else {
                    json_bytes(&definition)?
                };
                let revision = DecisionRevision {
                    id: Uuid::new_v4(),
                    sha256: ContentHash::of(&bytes),
                };
                let path = self.decision_path(id, revision.id)?;
                if bytes.len() as u64 > MAX_SOURCE_BYTES {
                    return Err(crate::Error::TooLarge {
                        path,
                        max_bytes: MAX_SOURCE_BYTES,
                    });
                }
                storage::write(&path, &bytes, false)?;
                storage::sync_parent(&path)?;
                if edit.activate_candidate {
                    history
                        .version_mut(id, &edit.definition)?
                        .events
                        .push(superseded);
                }
                history.versions.push(DecisionVersion {
                    revision: revision.clone(),
                    base: Some(edit.before.clone()),
                    parent: Some(if edit.activate_candidate {
                        edit.definition
                    } else {
                        edit.before.clone()
                    }),
                    events: vec![event(DecisionStatus::Proposed, author)?, approval],
                });
                revision
            };
            history.validate(id)?;
            pins.record(Node::Decision(id), after.clone());
            bindings.push(DecisionRepairBinding {
                decision_id: id,
                before: edit.before,
                after,
                reviewed_candidate,
                rebound_evidence,
                rebound_dependencies,
            });
        }
        let json = serde_json::to_string_pretty(&registry)? + "\n";
        check_metadata_size(&path, json.as_bytes())?;
        let after = ContentHash::of(json.as_bytes());
        Ok((
            RepairDecisionRegistry {
                before,
                after,
                json,
            },
            bindings,
        ))
    }

    pub(crate) fn repair_decision_registry_path(&self) -> Result<PathBuf> {
        self.checked_file_path(REGISTRY)
    }

    pub(crate) fn repair_decision_evidence(
        &self,
        binding: &DecisionRepairBinding,
    ) -> Result<Vec<SourceRef>> {
        Ok(self
            .read_decision_definition(binding.decision_id, &binding.after)?
            .1
            .evidence)
    }

    /// Validate the prepared registry and all revisions named in the receipt. Return
    /// whether the active file is already published, or None for competing bytes.
    pub(crate) fn repair_decision_registry_phase(
        &self,
        prepared: &RepairDecisionRegistry,
        bindings: &[DecisionRepairBinding],
    ) -> Result<Option<bool>> {
        if prepared.before == prepared.after
            || ContentHash::of(prepared.json.as_bytes()) != prepared.after
            || bindings.is_empty()
        {
            return Err(RepairError::CorruptStage.into());
        }
        let result = decode_registry(prepared.json.as_bytes())?;
        for binding in bindings {
            let id = binding.decision_id;
            let history = result.history(id)?;
            history.require_base(id, Some(&binding.after))?;
            if !history.version(id, &binding.before)?.was_approved()
                || history.candidate().is_some()
            {
                return Err(RepairError::CorruptStage.into());
            }
            self.read_decision_definition(id, &binding.before)?;
            self.read_decision_definition(id, &binding.after)?;
            if let Some(reviewed) = &binding.reviewed_candidate {
                history.version(id, reviewed)?;
                self.read_decision_definition(id, reviewed)?;
            }
        }
        let path = self.repair_decision_registry_path()?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let hash = ContentHash::of(&storage::read(&path, MAX_METADATA_BYTES)?);
        if hash == prepared.before {
            Ok(Some(false))
        } else if hash == prepared.after {
            Ok(Some(true))
        } else {
            Ok(None)
        }
    }
}

fn dependency_node(dependency: &DecisionDependency) -> Node {
    match dependency {
        DecisionDependency::Entity { entity_id, .. } => Node::Entity(*entity_id),
        DecisionDependency::Decision { decision_id, .. } => Node::Decision(*decision_id),
    }
}
