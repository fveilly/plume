use super::{
    ApprovedRecords, Change, Mutation, Node, ROOT, continuity, entity_changes, facts, record_title,
    rule_change,
};
use crate::{CandidateStatus, Project, Result, at, storage};
use narrative_core::ContentHash;
use serde::Serialize;
use std::{collections::BTreeMap, fs, time::UNIX_EPOCH};

#[derive(Debug, Serialize)]
pub struct CandidateOption {
    pub node: Node,
    pub title: String,
    pub mutation: Mutation,
    pub changes: Vec<ChangeKind>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Rename,
    Attributes,
    Rule,
    EventTiming,
    Revelation,
    Claim,
    CanonEvidence,
    Fact,
}

impl From<Change> for ChangeKind {
    fn from(change: Change) -> Self {
        match change {
            Change::Rename { .. } => Self::Rename,
            Change::Attributes { .. } => Self::Attributes,
            Change::Rule { .. } => Self::Rule,
            Change::EventTiming { .. } => Self::EventTiming,
            Change::Revelation { .. } => Self::Revelation,
            Change::Claim { .. } => Self::Claim,
            Change::CanonEvidence { .. } => Self::CanonEvidence,
            Change::Fact { .. } => Self::Fact,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SavedPreview {
    pub sha256: ContentHash,
    pub modified_at_unix_ms: Option<u64>,
}

impl Project {
    pub fn change_impact_candidates(&self) -> Result<Vec<CandidateOption>> {
        let _lock = self.lock()?;
        let entities: BTreeMap<_, _> = self
            .catalog_entities(None)?
            .into_iter()
            .map(|entity| (entity.id, entity))
            .collect();
        let decisions: BTreeMap<_, _> = self
            .active_decisions()?
            .into_iter()
            .map(|decision| (decision.summary.id, decision))
            .collect();
        let mut options = Vec::new();
        for candidate in self.catalog_candidates()? {
            if !matches!(
                candidate.status,
                CandidateStatus::Pending | CandidateStatus::Deferred
            ) {
                continue;
            }
            let Some(active) = entities
                .get(&candidate.entity_id)
                .filter(|active| Some(&active.revision) == candidate.base.as_ref())
            else {
                continue;
            };
            let changes = entity_changes(active, &candidate)?;
            if !changes.is_empty() {
                options.push(CandidateOption {
                    node: Node::Entity(active.id),
                    title: record_title(&candidate.metadata.name),
                    mutation: Mutation::Entity {
                        candidate_id: candidate.id,
                        revision: candidate.revision,
                    },
                    changes: changes.into_iter().map(ChangeKind::from).collect(),
                });
            }
        }
        for candidate in self.open_decisions()? {
            let id = candidate.summary.id;
            let Some(active) = decisions
                .get(&id)
                .filter(|active| Some(&active.version.revision) == candidate.version.base.as_ref())
            else {
                continue;
            };
            if let Some(change) = rule_change(active, &candidate) {
                options.push(CandidateOption {
                    node: Node::Decision(id),
                    title: record_title(&candidate.definition.decision),
                    mutation: Mutation::Decision {
                        decision_id: id,
                        revision: candidate.version.revision,
                    },
                    changes: vec![change.into()],
                });
            }
        }
        for (active, candidate) in self.canon_successors()? {
            let changes = continuity::changes(&active, &candidate);
            if changes.is_empty() {
                continue;
            }
            let title = match &active.definition.entry {
                crate::canon::Entry::Event { title, .. } => title,
                crate::canon::Entry::Claim { predicate, .. } => predicate,
            };
            options.push(CandidateOption {
                node: Node::Record(active.id),
                title: record_title(title),
                mutation: Mutation::Canon {
                    record_id: active.id,
                    revision: candidate.revision,
                },
                changes: changes.into_iter().map(ChangeKind::from).collect(),
            });
        }
        let approved = self.approved_facts()?;
        let records = ApprovedRecords::read(self)?;
        for (active, candidate) in approved.proposals() {
            if let Some(change) = facts::change(active, candidate) {
                options.push(CandidateOption {
                    node: Node::Fact(active.id),
                    title: record_title(&records.fact_title(&approved, active.property_id)),
                    mutation: Mutation::Fact {
                        assertion_id: active.id,
                        revision: facts::head(candidate)?.revision,
                    },
                    changes: vec![change.into()],
                });
            }
        }
        Ok(options)
    }

    pub fn recent_change_impact_previews(&self) -> Result<Vec<SavedPreview>> {
        let root = self.path(ROOT)?;
        if storage::metadata(&root)?.is_none() {
            return Ok(Vec::new());
        }
        let mut previews = Vec::new();
        for entry in at(&root, fs::read_dir(&root))? {
            let entry = at(&root, entry)?;
            let Some(sha256) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse().ok())
            else {
                continue;
            };
            if !at(&root, entry.file_type())?.is_file() {
                continue;
            }
            let Some(metadata) = storage::metadata(&entry.path())? else {
                continue;
            };
            let modified_at_unix_ms = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .and_then(|duration| duration.as_millis().try_into().ok());
            previews.push(SavedPreview {
                sha256,
                modified_at_unix_ms,
            });
        }
        previews.sort_unstable_by(|a, b| {
            b.modified_at_unix_ms
                .cmp(&a.modified_at_unix_ms)
                .then_with(|| a.sha256.as_str().cmp(b.sha256.as_str()))
        });
        previews.truncate(12);
        Ok(previews)
    }
}
