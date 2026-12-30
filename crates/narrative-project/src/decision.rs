mod impact;
mod repairs;

pub use repairs::DecisionRepairBinding;
pub(crate) use repairs::{DecisionRepairEdit, RepairDecisionRegistry};

pub use impact::{
    DecisionImpact, ImpactCoverage, ImpactDependency, ImpactDependent, ImpactEvidence, ImpactSide,
};

use crate::{
    MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, Result, check_version, storage, utf8, write_json,
};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const BIBLE: &str = "bible";
const DECISIONS: &str = "bible/decisions";
const REGISTRY: &str = "bible/decisions/index.json";

pub(super) fn decision_revision_path(id: Uuid, revision: Uuid) -> String {
    format!("{DECISIONS}/{id}/{revision}.json")
}

#[derive(Debug, thiserror::Error)]
pub enum DecisionError {
    #[error("decision {0} does not exist")]
    Unknown(Uuid),
    #[error("decision {decision} has no revision {revision}")]
    UnknownRevision { decision: Uuid, revision: Uuid },
    #[error("decision {0} has no open candidate")]
    NoCandidate(Uuid),
    #[error("decision {0} already has an open candidate")]
    CandidateExists(Uuid),
    #[error("decision {0} changed since review; inspect the current revision and checksum")]
    Stale(Uuid),
    #[error("decision {0} has inconsistent revision history")]
    InvalidHistory(Uuid),
    #[error("decision revision {0} does not match its stored checksum")]
    CorruptRevision(Uuid),
    #[error("{0} is required")]
    MissingField(&'static str),
    #[error("a decision cannot depend on itself ({0})")]
    SelfDependency(Uuid),
    #[error("decision repeats the dependency on {0}")]
    DuplicateDependency(Uuid),
    #[error("decision repeats exact evidence for block {0}")]
    DuplicateEvidence(Uuid),
    #[error("decision evidence for block {0} cannot be verified in the current revision")]
    InvalidEvidence(Uuid),
    #[error("dependency on {0} cannot be verified as the current approved revision")]
    InvalidDependency(Uuid),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRevision {
    pub id: Uuid,
    pub sha256: ContentHash,
}

/// One exact revision of a decision.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRef {
    pub id: Uuid,
    pub revision: DecisionRevision,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionScope {
    Universe { name: String },
    Book,
    Edition { name: String },
    Locale { locale: Locale },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionVisibility {
    #[default]
    AuthorOnly,
    ReaderVisible,
    Planned,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionDependency {
    Entity {
        entity_id: Uuid,
        revision: crate::CatalogRevision,
    },
    Decision {
        decision_id: Uuid,
        revision: DecisionRevision,
    },
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionDefinition {
    pub schema_version: u32,
    pub scope: DecisionScope,
    pub decision: String,
    pub rationale: String,
    #[serde(default)]
    pub visibility: DecisionVisibility,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub alternatives: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<SourceRef>,
    #[serde(default)]
    pub dependencies: Vec<DecisionDependency>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    Proposed,
    Provisional,
    Approved,
    Rejected,
    Superseded,
    Reopened,
}

impl DecisionStatus {
    fn pending(self) -> bool {
        matches!(self, Self::Proposed | Self::Provisional | Self::Reopened)
    }

    fn permits(self, next: Self) -> bool {
        match self {
            Self::Proposed | Self::Reopened => matches!(
                next,
                Self::Provisional | Self::Approved | Self::Rejected | Self::Superseded
            ),
            Self::Provisional => matches!(next, Self::Approved | Self::Rejected | Self::Superseded),
            Self::Approved => next == Self::Superseded,
            Self::Rejected | Self::Superseded => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DecisionEvent {
    pub status: DecisionStatus,
    pub actor: String,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DecisionVersion {
    pub revision: DecisionRevision,
    pub base: Option<DecisionRevision>,
    pub parent: Option<DecisionRevision>,
    pub events: Vec<DecisionEvent>,
}

impl DecisionVersion {
    fn status(&self) -> DecisionStatus {
        self.events
            .last()
            .expect("validated decision history")
            .status
    }

    fn was_approved(&self) -> bool {
        self.events
            .iter()
            .any(|event| event.status == DecisionStatus::Approved)
    }
}

#[derive(Debug, Serialize)]
pub struct DecisionSummary {
    pub id: Uuid,
    pub active_revision: Option<DecisionRevision>,
    pub candidate_revision: Option<DecisionRevision>,
    pub history: Vec<DecisionVersion>,
}

#[derive(Debug, Serialize)]
pub struct Decision {
    #[serde(flatten)]
    pub summary: DecisionSummary,
    pub version: DecisionVersion,
    pub status: DecisionStatus,
    pub definition: DecisionDefinition,
    pub json: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema_version: u32,
    decisions: BTreeMap<Uuid, History>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct History {
    versions: Vec<DecisionVersion>,
}

impl Project {
    pub fn decisions(&self, include_inactive: bool) -> Result<Vec<DecisionSummary>> {
        Ok(self
            .read_decisions()?
            .decisions
            .iter()
            .filter(|(_, history)| include_inactive || history.active().is_some())
            .map(|(&id, history)| history.summary(id))
            .collect())
    }

    pub fn decision_entries(&self) -> Result<Vec<Decision>> {
        self.read_decisions()?
            .decisions
            .iter()
            .map(|(&id, history)| self.read_decision(id, history, history.display_revision()))
            .collect()
    }

    pub(crate) fn active_decisions(&self) -> Result<Vec<Decision>> {
        self.read_decision_registry()?
            .decisions
            .iter()
            .filter_map(|(&id, history)| history.active().map(|version| (id, history, version)))
            .map(|(id, history, version)| self.read_decision(id, history, version))
            .collect()
    }

    pub(crate) fn open_decisions(&self) -> Result<Vec<Decision>> {
        self.read_decisions()?
            .decisions
            .iter()
            .filter_map(|(&id, history)| history.candidate().map(|version| (id, history, version)))
            .map(|(id, history, version)| self.read_decision(id, history, version))
            .collect()
    }

    pub fn decision(&self, id: Uuid, revision: Option<Uuid>) -> Result<Decision> {
        self.require_no_repair_transaction()?;
        let decision = self.decision_for_repair(id, revision)?;
        self.require_no_repair_transaction()?;
        Ok(decision)
    }

    pub(crate) fn decision_for_repair(&self, id: Uuid, revision: Option<Uuid>) -> Result<Decision> {
        let registry = self.read_decision_registry()?;
        let history = registry.history(id)?;
        let version = match revision {
            Some(revision) => history
                .versions
                .iter()
                .find(|version| version.revision.id == revision)
                .ok_or(DecisionError::UnknownRevision {
                    decision: id,
                    revision,
                })?,
            None => history.display_revision(),
        };
        self.read_decision(id, history, version)
    }

    pub fn propose_decision(
        &self,
        path: &Path,
        update: Option<(Uuid, Option<DecisionRevision>)>,
        actor: &str,
    ) -> Result<Decision> {
        let (json, definition) = read_proposal(path)?;
        self.propose_decision_json(json, definition, update, actor)
    }

    /// Proposes a definition built in memory, such as one drafted from an
    /// editorial finding, exactly as if it had been read from a file.
    pub fn propose_decision_definition(
        &self,
        definition: &DecisionDefinition,
        update: Option<(Uuid, Option<DecisionRevision>)>,
        actor: &str,
    ) -> Result<Decision> {
        let json = format!("{}\n", serde_json::to_string_pretty(definition)?);
        let definition = parse_definition(&json)?;
        self.propose_decision_json(json, definition, update, actor)
    }

    fn propose_decision_json(
        &self,
        json: String,
        definition: DecisionDefinition,
        update: Option<(Uuid, Option<DecisionRevision>)>,
        actor: &str,
    ) -> Result<Decision> {
        let event = event(DecisionStatus::Proposed, actor)?;
        let _lock = self.lock()?;
        let mut registry = self.read_decisions()?;
        let is_update = update.is_some();
        let (id, base) = update.unwrap_or_else(|| (Uuid::new_v4(), None));
        if let Some(history) = registry.decisions.get(&id) {
            history.require_base(id, base.as_ref())?;
            history.require_no_candidate(id)?;
            if let Some(active) = history.active() {
                self.read_decision_definition(id, &active.revision)?;
            }
        } else if is_update {
            return Err(DecisionError::Unknown(id).into());
        }
        self.check_decision_links(&registry, id, &definition, false)?;
        let history = registry.decisions.entry(id).or_default();
        let parent = history
            .versions
            .last()
            .map(|version| version.revision.clone());
        self.commit_decision_version(registry, id, base, parent, json, event)
    }

    pub fn reopen_decision(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        actor: &str,
    ) -> Result<Decision> {
        let event = event(DecisionStatus::Reopened, actor)?;
        let _lock = self.lock()?;
        let registry = self.read_decisions()?;
        let history = registry.history(id)?;
        history.require_base(id, Some(expected))?;
        history.require_no_candidate(id)?;
        let (json, _) = self.read_decision_definition(id, expected)?;
        self.commit_decision_version(
            registry,
            id,
            Some(expected.clone()),
            Some(expected.clone()),
            json,
            event,
        )
    }

    pub fn revise_decision(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        path: &Path,
        actor: &str,
    ) -> Result<Decision> {
        let (json, definition) = read_proposal(path)?;
        let replaced = event(DecisionStatus::Superseded, actor)?;
        let _lock = self.lock()?;
        let mut registry = self.read_decisions()?;
        let history = registry.history(id)?;
        let candidate = history.require_candidate(id, expected)?;
        if ContentHash::of(json.as_bytes()) == expected.sha256 {
            return self.read_decision(id, history, candidate);
        }
        self.check_decision_links(&registry, id, &definition, false)?;
        self.read_decision_definition(id, expected)?;
        let base = candidate.base.clone();
        let status = if candidate.status() == DecisionStatus::Reopened {
            DecisionStatus::Reopened
        } else {
            DecisionStatus::Proposed
        };
        let history = registry.history_mut(id)?;
        history.version_mut(id, expected)?.events.push(replaced);
        self.commit_decision_version(
            registry,
            id,
            base,
            Some(expected.clone()),
            json,
            event(status, actor)?,
        )
    }

    pub fn approve_decision(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        actor: &str,
    ) -> Result<Decision> {
        let approval = event(DecisionStatus::Approved, actor)?;
        let superseded = event(DecisionStatus::Superseded, actor)?;
        let _lock = self.lock()?;
        let mut registry = self.read_decisions()?;
        let history = registry.history(id)?;
        let version = history.version(id, expected)?;
        if version.was_approved() {
            return self.read_decision(id, history, version);
        }
        history.require_candidate(id, expected)?;
        history.require_base(id, version.base.as_ref())?;
        let (_, definition) = self.read_decision_definition(id, expected)?;
        self.check_decision_links(&registry, id, &definition, true)?;
        let previous = version.base.clone();
        if let Some(previous) = &previous {
            self.read_decision_definition(id, previous)?;
        }
        let history = registry.history_mut(id)?;
        if let Some(previous) = &previous {
            history.version_mut(id, previous)?.events.push(superseded);
        }
        history.version_mut(id, expected)?.events.push(approval);
        self.write_decisions(&registry)?;
        let history = registry.history(id)?;
        self.read_decision(id, history, history.version(id, expected)?)
    }

    pub fn mark_decision_provisional(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        actor: &str,
    ) -> Result<Decision> {
        self.set_decision_status(id, expected, event(DecisionStatus::Provisional, actor)?)
    }

    pub fn reject_decision(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        actor: &str,
    ) -> Result<Decision> {
        self.set_decision_status(id, expected, event(DecisionStatus::Rejected, actor)?)
    }

    fn set_decision_status(
        &self,
        id: Uuid,
        expected: &DecisionRevision,
        action: DecisionEvent,
    ) -> Result<Decision> {
        let _lock = self.lock()?;
        let mut registry = self.read_decisions()?;
        let history = registry.history_mut(id)?;
        let version = history.version(id, expected)?;
        if version.status() == action.status {
            return self.read_decision(id, history, version);
        }
        history.require_candidate(id, expected)?;
        self.read_decision_definition(id, expected)?;
        history.version_mut(id, expected)?.events.push(action);
        self.write_decisions(&registry)?;
        let history = registry.history(id)?;
        self.read_decision(id, history, history.version(id, expected)?)
    }

    fn read_decisions(&self) -> Result<Registry> {
        self.require_no_repair_transaction()?;
        let registry = self.read_decision_registry()?;
        self.require_no_repair_transaction()?;
        Ok(registry)
    }

    fn read_decision_registry(&self) -> Result<Registry> {
        let path = self.checked_file_path(REGISTRY)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Registry {
                schema_version: SCHEMA_VERSION,
                decisions: BTreeMap::new(),
            });
        }
        decode_registry(&storage::read(&path, MAX_METADATA_BYTES)?)
    }

    fn write_decisions(&self, registry: &Registry) -> Result<()> {
        let path = self.checked_file_path(REGISTRY)?;
        write_json(&path, registry, true)?;
        storage::sync_parent(&path)
    }
    fn decision_path(&self, id: Uuid, revision: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&decision_revision_path(id, revision))
    }

    fn commit_decision_version(
        &self,
        mut registry: Registry,
        id: Uuid,
        base: Option<DecisionRevision>,
        parent: Option<DecisionRevision>,
        json: String,
        event: DecisionEvent,
    ) -> Result<Decision> {
        storage::mkdir(&self.path(BIBLE)?)?;
        storage::mkdir(&self.path(DECISIONS)?)?;
        storage::mkdir(&self.path(&format!("{DECISIONS}/{id}"))?)?;
        let revision = DecisionRevision {
            id: Uuid::new_v4(),
            sha256: ContentHash::of(json.as_bytes()),
        };
        let path = self.decision_path(id, revision.id)?;
        storage::write(&path, json.as_bytes(), false)?;
        storage::sync_parent(&path)?;
        let version = DecisionVersion {
            revision,
            base,
            parent,
            events: vec![event],
        };
        let history = registry.history_mut(id)?;
        history.versions.push(version.clone());
        let view = self.read_decision(id, history, &version)?;
        self.write_decisions(&registry)?;
        Ok(view)
    }

    fn read_decision_definition(
        &self,
        id: Uuid,
        revision: &DecisionRevision,
    ) -> Result<(String, DecisionDefinition)> {
        let path = self.decision_path(id, revision.id)?;
        let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
        if ContentHash::of(&bytes) != revision.sha256 {
            return Err(DecisionError::CorruptRevision(revision.id).into());
        }
        let json = utf8(&path, &bytes)?;
        Ok((json.to_owned(), parse_definition(json)?))
    }

    fn read_decision(
        &self,
        id: Uuid,
        history: &History,
        version: &DecisionVersion,
    ) -> Result<Decision> {
        let (json, definition) = self.read_decision_definition(id, &version.revision)?;
        Ok(Decision {
            summary: history.summary(id),
            version: version.clone(),
            status: version.status(),
            definition,
            json,
        })
    }
}

impl Registry {
    fn history(&self, id: Uuid) -> Result<&History> {
        Ok(self.decisions.get(&id).ok_or(DecisionError::Unknown(id))?)
    }

    fn history_mut(&mut self, id: Uuid) -> Result<&mut History> {
        Ok(self
            .decisions
            .get_mut(&id)
            .ok_or(DecisionError::Unknown(id))?)
    }
}

impl History {
    fn display_revision(&self) -> &DecisionVersion {
        self.active()
            .or_else(|| self.candidate())
            .unwrap_or_else(|| self.versions.last().expect("validated decision history"))
    }

    fn validate(&self, id: Uuid) -> Result<()> {
        let mut seen = BTreeMap::new();
        let mut active = 0;
        let mut candidates = 0;
        for version in &self.versions {
            if !version.events.first().is_some_and(|event| {
                matches!(
                    event.status,
                    DecisionStatus::Proposed | DecisionStatus::Reopened
                )
            }) || version
                .events
                .windows(2)
                .any(|events| !events[0].status.permits(events[1].status))
                || seen.contains_key(&version.revision.id)
                || version.parent.as_ref().is_some_and(|parent| {
                    !seen
                        .get(&parent.id)
                        .is_some_and(|(sha256, _)| sha256 == &parent.sha256)
                })
                || version
                    .base
                    .as_ref()
                    .is_some_and(|base| seen.get(&base.id) != Some(&(base.sha256.clone(), true)))
            {
                return Err(DecisionError::InvalidHistory(id).into());
            }
            seen.insert(
                version.revision.id,
                (version.revision.sha256.clone(), version.was_approved()),
            );
            active += usize::from(version.status() == DecisionStatus::Approved);
            candidates += usize::from(version.status().pending());
        }
        if seen.is_empty() || active > 1 || candidates > 1 {
            return Err(DecisionError::InvalidHistory(id).into());
        }
        Ok(())
    }

    fn summary(&self, id: Uuid) -> DecisionSummary {
        DecisionSummary {
            id,
            active_revision: self.active().map(|version| version.revision.clone()),
            candidate_revision: self.candidate().map(|version| version.revision.clone()),
            history: self.versions.clone(),
        }
    }

    fn active(&self) -> Option<&DecisionVersion> {
        self.versions
            .iter()
            .find(|version| version.status() == DecisionStatus::Approved)
    }

    fn candidate(&self) -> Option<&DecisionVersion> {
        self.versions
            .iter()
            .find(|version| version.status().pending())
    }

    fn version(&self, id: Uuid, expected: &DecisionRevision) -> Result<&DecisionVersion> {
        Ok(self
            .versions
            .iter()
            .find(|version| &version.revision == expected)
            .ok_or(DecisionError::Stale(id))?)
    }

    fn version_mut(
        &mut self,
        id: Uuid,
        expected: &DecisionRevision,
    ) -> Result<&mut DecisionVersion> {
        Ok(self
            .versions
            .iter_mut()
            .find(|version| &version.revision == expected)
            .ok_or(DecisionError::Stale(id))?)
    }

    fn require_candidate(&self, id: Uuid, expected: &DecisionRevision) -> Result<&DecisionVersion> {
        let candidate = self.candidate().ok_or(DecisionError::NoCandidate(id))?;
        if &candidate.revision != expected {
            return Err(DecisionError::Stale(id).into());
        }
        Ok(candidate)
    }

    fn require_no_candidate(&self, id: Uuid) -> Result<()> {
        if self.candidate().is_some() {
            return Err(DecisionError::CandidateExists(id).into());
        }
        Ok(())
    }

    fn require_base(&self, id: Uuid, expected: Option<&DecisionRevision>) -> Result<()> {
        if self.active().map(|version| &version.revision) != expected {
            return Err(DecisionError::Stale(id).into());
        }
        Ok(())
    }
}

fn decode_registry(bytes: &[u8]) -> Result<Registry> {
    let registry: Registry = serde_json::from_slice(bytes)?;
    check_version("decision registry", registry.schema_version)?;
    for (&id, history) in &registry.decisions {
        history.validate(id)?;
    }
    Ok(registry)
}

fn read_proposal(path: &Path) -> Result<(String, DecisionDefinition)> {
    let bytes = storage::read(path, MAX_SOURCE_BYTES)?;
    let json = utf8(path, &bytes)?;
    Ok((json.to_owned(), parse_definition(json)?))
}

fn parse_definition(json: &str) -> Result<DecisionDefinition> {
    let definition: DecisionDefinition =
        serde_json::from_str(json.strip_prefix('\u{feff}').unwrap_or(json))?;
    check_version("decision definition", definition.schema_version)?;
    require_text(&definition.decision, "decision text")?;
    require_text(&definition.rationale, "rationale")?;
    match &definition.scope {
        DecisionScope::Universe { name } | DecisionScope::Edition { name } => {
            require_text(name, "scope name")?
        }
        DecisionScope::Book | DecisionScope::Locale { .. } => {}
    }
    for constraint in &definition.constraints {
        require_text(constraint, "constraint text")?;
    }
    for alternative in &definition.alternatives {
        require_text(alternative, "alternative text")?;
    }
    let mut evidence = HashSet::new();
    for reference in &definition.evidence {
        if !evidence.insert((
            reference.document_id,
            reference.revision_id,
            reference.block_id,
            reference.byte_range.start,
            reference.byte_range.end,
        )) {
            return Err(DecisionError::DuplicateEvidence(reference.block_id).into());
        }
    }
    let mut dependencies = HashSet::new();
    for dependency in &definition.dependencies {
        let (kind, id) = match dependency {
            DecisionDependency::Entity { entity_id, .. } => ("entity", *entity_id),
            DecisionDependency::Decision { decision_id, .. } => ("decision", *decision_id),
        };
        if !dependencies.insert((kind, id)) {
            return Err(DecisionError::DuplicateDependency(id).into());
        }
    }
    Ok(definition)
}

fn require_text(text: &str, field: &'static str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(DecisionError::MissingField(field).into());
    }
    Ok(())
}

fn event(status: DecisionStatus, actor: &str) -> Result<DecisionEvent> {
    require_text(actor, "actor")?;
    let recorded_at_unix_ms = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    Ok(DecisionEvent {
        status,
        actor: actor.to_owned(),
        recorded_at_unix_ms,
    })
}

impl Project {
    /// Takes the decisions of several books, after those of the project itself, with the pages
    /// they name now.
    pub(crate) fn absorb_decisions(
        &self,
        sources: &[crate::merge::MergeSource],
        relabel: &mut crate::merge::Relabel,
    ) -> Result<()> {
        let mut added = Registry {
            schema_version: SCHEMA_VERSION,
            decisions: BTreeMap::new(),
        };
        let mut texts = Vec::new();
        let mut paths = Vec::new();
        for source in &sources[1..] {
            for (id, history) in source.project.read_decisions()?.decisions {
                for version in &history.versions {
                    let revision = &version.revision;
                    let (json, _) = source.project.read_decision_definition(id, revision)?;
                    texts.push((revision.id, json, revision.sha256.clone()));
                    paths.push(id);
                }
                added.decisions.insert(id, history);
            }
        }
        if texts.is_empty() {
            return Ok(());
        }
        relabel.rehash(&texts)?;
        storage::mkdir(&self.path(BIBLE)?)?;
        storage::mkdir(&self.path(DECISIONS)?)?;
        for ((revision, json, _), id) in texts.iter().zip(paths) {
            storage::mkdir(&self.path(&format!("{DECISIONS}/{id}"))?)?;
            let path = self.decision_path(id, *revision)?;
            storage::write(&path, relabel.text(json).as_bytes(), false)?;
        }
        let mut whole = sources[0].project.read_decisions()?;
        whole.decisions.extend(relabel.item(&added)?.decisions);
        self.write_decisions(&whole)
    }
}
