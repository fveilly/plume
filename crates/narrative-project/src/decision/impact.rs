use super::{DecisionDefinition, DecisionDependency, DecisionError, DecisionRevision, Registry};
use crate::{CatalogError, Error, Project, ReferenceState, Result, evidence::Evidence};
use narrative_core::{SCHEMA_VERSION, SourceRef};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct DecisionImpact {
    pub schema_version: u32,
    pub decision_id: Uuid,
    pub active_revision: Option<DecisionRevision>,
    pub candidate_revision: DecisionRevision,
    pub before: Option<DecisionDefinition>,
    pub after: DecisionDefinition,
    pub evidence: Vec<ImpactEvidence>,
    pub dependencies: Vec<ImpactDependency>,
    pub dependents: Vec<ImpactDependent>,
    pub coverage: ImpactCoverage,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSide {
    Active,
    Candidate,
}

#[derive(Debug, Serialize)]
pub struct ImpactEvidence {
    pub side: ImpactSide,
    pub reference: SourceRef,
    pub state: ReferenceState,
}

#[derive(Debug, Serialize)]
pub struct ImpactDependency {
    pub side: ImpactSide,
    pub reference: DecisionDependency,
    pub state: ReferenceState,
}

#[derive(Debug, Serialize)]
pub struct ImpactDependent {
    pub decision_id: Uuid,
    pub revision: DecisionRevision,
    pub pinned_target: DecisionRevision,
    pub state: ReferenceState,
    pub classification: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ImpactCoverage {
    pub scope: &'static str,
    pub active_decisions_checked: usize,
    pub manuscript_references_checked: usize,
    pub dependency_references_checked: usize,
}

impl Project {
    pub fn preview_decision_impact(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
    ) -> Result<DecisionImpact> {
        let _lock = self.lock()?;
        let registry = self.read_decisions()?;
        let history = registry.history(id)?;
        let candidate = history.require_candidate(id, expected)?;
        history.require_base(id, candidate.base.as_ref())?;
        let active_revision = candidate.base.clone();
        let before = active_revision
            .as_ref()
            .map(|revision| {
                self.read_decision_definition(id, revision)
                    .map(|(_, definition)| definition)
            })
            .transpose()?;
        let (_, after) = self.read_decision_definition(id, expected)?;
        let mut sources = Evidence::new(self)?;
        let mut evidence = Vec::new();
        let mut dependencies = Vec::new();
        for (side, definition) in [
            (ImpactSide::Active, before.as_ref()),
            (ImpactSide::Candidate, Some(&after)),
        ] {
            if let Some(definition) = definition {
                for reference in &definition.evidence {
                    evidence.push(ImpactEvidence {
                        side,
                        reference: reference.clone(),
                        state: sources.state(reference)?,
                    });
                }
                for reference in &definition.dependencies {
                    dependencies.push(ImpactDependency {
                        side,
                        reference: reference.clone(),
                        state: dependency_state(self, &registry, reference)?,
                    });
                }
            }
        }
        let mut dependents = Vec::new();
        let mut active_decisions_checked = 0;
        for (&dependent, history) in &registry.decisions {
            if dependent == id {
                continue;
            }
            let Some(active) = history.active() else {
                continue;
            };
            active_decisions_checked += 1;
            let (_, definition) = self.read_decision_definition(dependent, &active.revision)?;
            for reference in &definition.dependencies {
                if let DecisionDependency::Decision {
                    decision_id,
                    revision,
                } = reference
                    && *decision_id == id
                {
                    dependents.push(ImpactDependent {
                        decision_id: dependent,
                        revision: active.revision.clone(),
                        pinned_target: revision.clone(),
                        state: decision_dependency_state(self, &registry, id, revision)?,
                        classification: "review_only",
                    });
                }
            }
        }
        let coverage = ImpactCoverage {
            scope: "direct_explicit_references",
            active_decisions_checked,
            manuscript_references_checked: evidence.len(),
            dependency_references_checked: dependencies.len() + dependents.len(),
        };
        Ok(DecisionImpact {
            schema_version: SCHEMA_VERSION,
            decision_id: id,
            active_revision,
            candidate_revision: expected.clone(),
            before,
            after,
            evidence,
            dependencies,
            dependents,
            coverage,
        })
    }

    pub(super) fn check_decision_links(
        &self,
        registry: &Registry,
        id: Uuid,
        definition: &DecisionDefinition,
        current_only: bool,
    ) -> Result<()> {
        let sufficient = |state| {
            state != ReferenceState::Unresolved
                && (!current_only || state == ReferenceState::Current)
        };
        if !definition.evidence.is_empty() {
            let mut evidence = Evidence::new(self)?;
            for reference in &definition.evidence {
                if !sufficient(evidence.state(reference)?) {
                    return Err(DecisionError::InvalidEvidence(reference.block_id).into());
                }
            }
        }
        self.check_decision_dependencies(registry, id, definition, current_only)
    }

    pub(super) fn check_decision_dependencies(
        &self,
        registry: &Registry,
        id: Uuid,
        definition: &DecisionDefinition,
        current_only: bool,
    ) -> Result<()> {
        for dependency in &definition.dependencies {
            self.check_decision_dependency(registry, id, dependency, current_only)?;
        }
        Ok(())
    }

    pub(super) fn check_decision_dependency(
        &self,
        registry: &Registry,
        id: Uuid,
        dependency: &DecisionDependency,
        current_only: bool,
    ) -> Result<()> {
        let target = match dependency {
            DecisionDependency::Entity { entity_id, .. } => *entity_id,
            DecisionDependency::Decision { decision_id, .. } => {
                if *decision_id == id {
                    return Err(DecisionError::SelfDependency(id).into());
                }
                *decision_id
            }
        };
        let state = dependency_state(self, registry, dependency)?;
        if state == ReferenceState::Unresolved || (current_only && state != ReferenceState::Current)
        {
            return Err(DecisionError::InvalidDependency(target).into());
        }
        Ok(())
    }
}

fn dependency_state(
    project: &Project,
    registry: &Registry,
    dependency: &DecisionDependency,
) -> Result<ReferenceState> {
    match dependency {
        DecisionDependency::Decision {
            decision_id,
            revision,
        } => decision_dependency_state(project, registry, *decision_id, revision),
        DecisionDependency::Entity {
            entity_id,
            revision,
        } => match project.catalog_entity(*entity_id, Some(revision.id)) {
            Ok(record) if record.revision == *revision => {
                Ok(if record.history.last() == Some(revision) {
                    ReferenceState::Current
                } else {
                    ReferenceState::Stale
                })
            }
            Ok(_)
            | Err(Error::Catalog(
                CatalogError::UnknownEntity(_) | CatalogError::UnknownRevision { .. },
            )) => Ok(ReferenceState::Unresolved),
            Err(error) => Err(error),
        },
    }
}

fn decision_dependency_state(
    project: &Project,
    registry: &Registry,
    id: Uuid,
    revision: &DecisionRevision,
) -> Result<ReferenceState> {
    let Some(history) = registry.decisions.get(&id) else {
        return Ok(ReferenceState::Unresolved);
    };
    let Some(version) = history
        .versions
        .iter()
        .find(|version| version.revision == *revision && version.was_approved())
    else {
        return Ok(ReferenceState::Unresolved);
    };
    project.read_decision_definition(id, revision)?;
    Ok(if version.status() == super::DecisionStatus::Approved {
        ReferenceState::Current
    } else {
        ReferenceState::Stale
    })
}
