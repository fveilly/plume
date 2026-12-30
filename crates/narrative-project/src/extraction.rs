//! Evidence-linked extraction records. Canon approval belongs to the project registries.

pub use crate::artifact::{ArtifactRef, FormatVersion};
use crate::{
    Error, Project, Result, RevisionBinding,
    canon::{Endpoint, EntityRef, EventState, SceneRef, StoryTime, Visibility},
    check_metadata_size, storage,
};
use narrative_core::{ContentHash, Locale, SourceRef};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

const EXTRACTION: &str = ".narrative/extraction";
const SCENE_CACHE: &str = ".narrative/extraction/cache";

impl Project {
    pub(crate) fn init_extraction_storage(&self) -> Result<()> {
        storage::mkdir(&self.path(EXTRACTION)?)?;
        let ignore = self.path(&format!("{EXTRACTION}/.gitignore"))?;
        if storage::metadata(&ignore)?.is_none() {
            storage::write(&ignore, b"*\n!.gitignore\n", false)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    CharactersAndMentions,
    RelationshipsAndKnowledge,
    LocationsAndGeography,
    InstitutionsCultureAndEconomy,
    WorldRulesAndPhenomena,
    ObjectsAndResources,
    EventsAndChronology,
    PlotThreadsAndRevelations,
    TerminologyAndStyle,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MentionKind {
    Character,
    Location,
    Institution,
}

impl MentionKind {
    pub fn category(self) -> Category {
        match self {
            Self::Character => Category::CharactersAndMentions,
            Self::Location => Category::LocationsAndGeography,
            Self::Institution => Category::InstitutionsCultureAndEconomy,
        }
    }
}

#[derive(Serialize)]
pub struct CatalogName {
    pub entity: EntityRef,
    pub kind: MentionKind,
    pub forms: Vec<String>,
}

/// A checked source span, resolved by the application from the extraction packet.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Support {
    pub source: SourceRef,
    pub span_sha256: ContentHash,
    pub attribution: Attribution,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Attribution {
    Narrator,
    Character { speaker: Identity },
    InWorldDocument { title: String },
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EntityLink {
    Catalog { entity: EntityRef },
    Local { candidate_id: Uuid },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Identity {
    Unknown,
    Ambiguous { possibilities: Vec<EntityLink> },
    Linked { target: EntityLink },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicStatus {
    Observation,
    Assertion,
    Belief,
    Rumour,
    Hypothesis,
    Interpretation,
    Plan,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClaimValue {
    Text {
        text: String,
    },
    Quantity {
        value: Number,
        unit: String,
        approximate: bool,
    },
    Entity {
        identity: Identity,
    },
    Boolean {
        value: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Finding {
    Mention {
        surface: Option<String>,
        identity: Identity,
    },
    Claim {
        subject: Identity,
        predicate: String,
        object: ClaimValue,
        negated: bool,
        qualification: Option<String>,
    },
    Event {
        title: String,
        state: EventState,
        participants: Vec<Identity>,
    },
    StateTransition {
        subject: Identity,
        predicate: String,
        before: String,
        after: String,
    },
    Knowledge {
        character: Identity,
        proposition: String,
        state: KnowledgeState,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeState {
    Learns,
    Knows,
    Forgets,
    Believes,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityAnchors {
    pub subject: Option<SourceRef>,
    pub object: Option<SourceRef>,
}

impl IdentityAnchors {
    pub fn is_empty(&self) -> bool {
        self.subject.is_none() && self.object.is_none()
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConflictTarget {
    Candidate { candidate_id: Uuid },
    Approved { record: Endpoint },
}

/// An immutable proposal. Its status and any approved destination live in separate records.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub category: Category,
    pub finding: Finding,
    pub epistemic_status: EpistemicStatus,
    pub story_time: StoryTime,
    pub time_qualification: Option<String>,
    pub visibility: Visibility,
    pub supports: Vec<Support>,
    #[serde(default, skip_serializing_if = "IdentityAnchors::is_empty")]
    pub identity_anchors: IdentityAnchors,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<ArtifactRef>,
    pub conflicts: Vec<ConflictTarget>,
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub project_id: Uuid,
    pub candidate: ArtifactRef,
    pub previous: Option<ArtifactRef>,
    pub actor: String,
    pub recorded_at_unix_ms: u64,
    pub disposition: Disposition,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Disposition {
    Accepted {
        record: Endpoint,
    },
    EditedAndAccepted {
        edited_candidate: ArtifactRef,
        record: Endpoint,
    },
    Rejected,
    Deferred,
    Superseded {
        successor: ArtifactRef,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceOrigin {
    Manuscript,
    Translation { edition: Option<String> },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceStatus {
    Unknown,
    Verified { approval_sha256: ContentHash },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub schema_version: FormatVersion<1>,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub requested_categories: Vec<Category>,
    pub units: Vec<UnitCoverage>,
    pub issues: Vec<CoverageIssue>,
    pub pending_reviews: Vec<ArtifactRef>,
    pub execution_plan_sha256: Option<ContentHash>,
    pub max_input_tokens: Option<u64>,
    pub max_output_tokens: Option<u64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnitCoverage {
    pub id: Uuid,
    pub scene: SceneRef,
    pub blocks: Vec<Uuid>,
    pub source_origin: SourceOrigin,
    pub source_status: SourceStatus,
    pub locale: Locale,
    pub dependency_fingerprint: ContentHash,
    pub attempted_categories: Vec<Category>,
    pub progress: UnitProgress,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnitResult {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub unit_id: Uuid,
    pub dependency_fingerprint: ContentHash,
    pub candidates: Vec<ArtifactRef>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnitProgress {
    Unscanned,
    Completed {
        artifact: ArtifactRef,
    },
    Partial {
        artifact: ArtifactRef,
    },
    Skipped {
        reason: CoverageReason,
    },
    Failed {
        reason: CoverageReason,
    },
    Stale {
        previous_artifact: Option<ArtifactRef>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageReason {
    BudgetLimit,
    MissingInput,
    Cancelled,
    ProviderError,
    InvalidEvidence,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageIssue {
    pub unit_id: Uuid,
    pub candidate: Option<ArtifactRef>,
    pub kind: CoverageIssueKind,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageIssueKind {
    MissingInput,
    UnresolvedIdentity,
    UnresolvedEvidence,
    CompetingEvidence,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneArtifact {
    pub scene: SceneRef,
    pub source_status: SourceStatus,
    pub catalog_sha256: ContentHash,
    pub result: UnitResult,
    pub candidates: Vec<Candidate>,
    pub coverage: Coverage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addressed_reply: Option<AddressedReply>,
}

/// Local audit data for a bounded, byte-addressed reply. Record numbers are one-based.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AddressedReply {
    pub raw_json: String,
    pub rejected: Vec<RejectedRecord>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RejectedRecord {
    pub record: usize,
    pub reason: RecordRejection,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordRejection {
    InvalidSchema,
    InvalidEvidence,
    Duplicate,
}

impl SceneArtifact {
    pub fn is_partial(&self) -> bool {
        self.addressed_reply
            .as_ref()
            .is_some_and(|reply| !reply.rejected.is_empty())
    }
}

#[derive(Debug, Serialize)]
pub struct SceneExtractionStatus {
    pub scene: SceneRef,
    pub previous_scene: SceneRef,
    pub previous_fingerprint: ContentHash,
    pub progress: UnitProgress,
    pub evidence_pending: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheEntry {
    schema_version: FormatVersion<1>,
    sha256: ContentHash,
    artifact: SceneArtifact,
}

impl Project {
    pub fn extraction_catalog(&self) -> Result<Vec<CatalogName>> {
        let locale = self.config().source_locale.as_str();
        Ok(self
            .catalog_entities(None)?
            .into_iter()
            .filter_map(|record| {
                let kind = match record.metadata.kind.as_str() {
                    "character" => MentionKind::Character,
                    "location" => MentionKind::Location,
                    "institution" => MentionKind::Institution,
                    _ => return None,
                };
                let mut forms: Vec<_> = record.metadata.source_names().map(str::to_owned).collect();
                if let Some(local) = record.metadata.locale_forms.get(locale) {
                    forms.extend_from_slice(local);
                }
                Some(CatalogName {
                    entity: EntityRef {
                        entity_id: record.id,
                        revision: record.revision,
                    },
                    kind,
                    forms,
                })
            })
            .collect())
    }

    pub fn extraction_source_status(&self, frozen: &crate::FrozenChapter) -> Result<SourceStatus> {
        Ok(match self.translation_source_approval(frozen)? {
            None => SourceStatus::Unknown,
            Some((_, approval_sha256)) => SourceStatus::Verified { approval_sha256 },
        })
    }

    pub fn cached_scene_extraction(&self, key: &ContentHash) -> Result<Option<SceneArtifact>> {
        let path = self.path(&format!("{SCENE_CACHE}/{key}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        let record: CacheEntry = serde_json::from_slice(&bytes)?;
        if record.artifact.result.dependency_fingerprint != *key
            || record.artifact.result.project_id != self.config().project_id
            || ContentHash::of(&serde_json::to_vec(&record.artifact)?) != record.sha256
        {
            return Err(Error::CorruptExtractionCache(key.clone()));
        }
        Ok(Some(record.artifact))
    }

    pub fn scene_extraction_status(
        &self,
        scene: &SceneRef,
        key: &ContentHash,
    ) -> Result<SceneExtractionStatus> {
        let current = self.reopen()?;
        let artifact = current
            .cached_scene_extraction(key)?
            .ok_or_else(|| Error::UnknownExtractionArtifact(key.clone()))?;
        if artifact.scene.scene_id != scene.scene_id
            || artifact.scene.source.document_id != scene.source.document_id
        {
            return Err(Error::MismatchedExtractionScene);
        }
        let chapter = current.chapter_by_id(scene.source.document_id)?;
        let revision = chapter.revision();
        if scene.source != RevisionBinding::new(chapter.chapter().document_id, revision)
            || !revision
                .scenes
                .iter()
                .any(|entry| entry.id == scene.scene_id)
        {
            return Err(Error::StaleExtraction);
        }
        let unit = artifact_unit(&artifact)?;
        let result = match &unit.progress {
            UnitProgress::Completed { artifact: result } if !artifact.is_partial() => result,
            UnitProgress::Partial { artifact: result } if artifact.is_partial() => result,
            _ => return Err(Error::CorruptExtractionCache(key.clone())),
        };
        let evidence_pending = !current.extraction_inputs_match(&chapter, &artifact, unit)?;
        let progress = if evidence_pending {
            UnitProgress::Stale {
                previous_artifact: Some(result.clone()),
            }
        } else if artifact.is_partial() {
            UnitProgress::Partial {
                artifact: result.clone(),
            }
        } else {
            UnitProgress::Completed {
                artifact: result.clone(),
            }
        };
        Ok(SceneExtractionStatus {
            scene: scene.clone(),
            previous_scene: artifact.scene,
            previous_fingerprint: key.clone(),
            progress,
            evidence_pending,
        })
    }

    pub fn store_scene_extraction(&self, artifact: SceneArtifact) -> Result<(SceneArtifact, bool)> {
        let _lock = self.lock()?;
        let current = self.reopen()?;
        let key = &artifact.result.dependency_fingerprint;
        let chapter = current.chapter_by_id(artifact.scene.source.document_id)?;
        let unit = artifact_unit(&artifact)?;
        if artifact.result.project_id != current.config().project_id
            || !current.extraction_inputs_match(&chapter, &artifact, unit)?
        {
            return Err(Error::StaleExtraction);
        }
        if let Some(existing) = current.cached_scene_extraction(key)? {
            return Ok((existing, true));
        }
        current.init_extraction_storage()?;
        storage::mkdir(&current.path(SCENE_CACHE)?)?;
        let path = current.path(&format!("{SCENE_CACHE}/{key}.json"))?;
        let sha256 = ContentHash::of(&serde_json::to_vec(&artifact)?);
        let record = CacheEntry {
            schema_version: FormatVersion,
            sha256,
            artifact,
        };
        let bytes = serde_json::to_vec(&record)?;
        check_metadata_size(&path, &bytes)?;
        storage::write(&path, &bytes, false)?;
        storage::sync_parent(&path)?;
        Ok((record.artifact, false))
    }

    fn extraction_inputs_match(
        &self,
        chapter: &crate::FrozenChapter,
        artifact: &SceneArtifact,
        unit: &UnitCoverage,
    ) -> Result<bool> {
        let revision = chapter.revision();
        Ok(
            artifact.scene.source == RevisionBinding::new(chapter.chapter().document_id, revision)
                && revision
                    .scenes
                    .iter()
                    .any(|scene| scene.id == artifact.scene.scene_id)
                && unit.locale == self.config().source_locale
                && artifact.source_status == self.extraction_source_status(chapter)?
                && artifact.catalog_sha256
                    == ContentHash::of(&serde_json::to_vec(&self.extraction_catalog()?)?),
        )
    }
}

fn artifact_unit(artifact: &SceneArtifact) -> Result<&UnitCoverage> {
    let [unit] = artifact.coverage.units.as_slice() else {
        return Err(Error::CorruptExtractionCache(
            artifact.result.dependency_fingerprint.clone(),
        ));
    };
    if unit.id != artifact.result.unit_id
        || unit.scene != artifact.scene
        || unit.dependency_fingerprint != artifact.result.dependency_fingerprint
    {
        return Err(Error::CorruptExtractionCache(
            artifact.result.dependency_fingerprint.clone(),
        ));
    }
    Ok(unit)
}
