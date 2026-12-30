//! Portable authoring records. The project and workflow services enforce their grants on use.

pub use crate::artifact::{ArtifactRef, FormatVersion};
use crate::{
    PatchEdit, PatchError, Project, Result, RevisionBinding,
    canon::{Audience, SceneRef, TimeWindow},
    check_metadata_size, json_bytes, storage,
};
use narrative_core::{ByteRange, ContentHash};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

pub(crate) const AUTHORING: &str = ".narrative/authoring";

impl Project {
    pub(crate) fn prepare_authoring_storage(&self) -> Result<()> {
        storage::mkdir(&self.path(AUTHORING)?)?;
        let ignore = self.path(&format!("{AUTHORING}/.gitignore"))?;
        if storage::metadata(&ignore)?.is_none() {
            storage::write(&ignore, b"*\n!.gitignore\n", false)?;
        }
        Ok(())
    }

    pub(crate) fn write_authoring_record(
        &self,
        kind: &str,
        record: &impl Serialize,
    ) -> Result<ContentHash> {
        let bytes = json_bytes(record)?;
        let hash = ContentHash::of(&bytes);
        let path = self.path(&format!("{AUTHORING}/{kind}-{hash}.json"))?;
        check_metadata_size(&path, &bytes)?;
        if storage::metadata(&path)?.is_none() {
            storage::write(&path, &bytes, false)?;
        } else if storage::read(&path, storage::MAX_METADATA_BYTES)? != bytes {
            return Err(PatchError::CorruptPatch(hash).into());
        }
        Ok(hash)
    }

    pub(crate) fn read_authoring_record<T: DeserializeOwned>(
        &self,
        kind: &str,
        hash: &ContentHash,
    ) -> Result<T> {
        let path = self.path(&format!("{AUTHORING}/{kind}-{hash}.json"))?;
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *hash {
            return Err(PatchError::CorruptPatch(hash.clone()).into());
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub saved: RevisionBinding,
    pub working: Option<ArtifactRef>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadScope {
    pub scenes: Vec<SceneRef>,
    pub audience: Audience,
    pub cutoff: Option<SceneRef>,
    pub story_time: Option<TimeWindow>,
    pub references: Vec<ArtifactRef>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EditScope {
    pub id: Uuid,
    pub target: EditTarget,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditTarget {
    Ranges {
        base: Snapshot,
        ranges: Vec<ScopedRange>,
    },
    TranslationRange {
        track: crate::TranslationTrack,
        source: RevisionBinding,
        target: RevisionBinding,
        alignment: ContentHash,
        group_id: Uuid,
        scene_id: Uuid,
        range: ScopedRange,
    },
    NewChapter {
        document_id: Uuid,
        after_document_id: Option<Uuid>,
        expected_manifest_sha256: ContentHash,
        file_name: String,
    },
    NewScene {
        base: Snapshot,
        scene_id: Uuid,
        after_scene_id: Option<Uuid>,
        expected_manifest_sha256: ContentHash,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedRange {
    pub id: Uuid,
    pub byte_range: ByteRange,
    pub start_block_id: Option<Uuid>,
    pub end_block_id: Option<Uuid>,
}

pub struct StagedAuthoringText {
    pub text: String,
    pub content_sha256: ContentHash,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RangePatch {
    pub schema_version: FormatVersion<2>,
    pub base: Snapshot,
    pub scope_id: Uuid,
    pub operations: Vec<RangePatchOperation>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RangePatchOperation {
    Range(RangeOperation),
    Legacy(PatchEdit),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RangeOperation {
    ReplaceRange {
        range_id: Uuid,
        byte_range: ByteRange,
        expected_before_hash: ContentHash,
        left_anchor: Anchor,
        right_anchor: Anchor,
        text: String,
    },
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub byte_range: ByteRange,
    pub sha256: ContentHash,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Generate,
    Continue,
    Insert,
    Rewrite,
    Expand,
    Condense,
    Improve,
    Transform,
    Alternatives,
    Review,
    Discuss,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoringRequest {
    pub schema_version: FormatVersion<1>,
    pub project_id: Uuid,
    pub action: Action,
    pub instruction: String,
    pub read_scope: ReadScope,
    pub edit_scope: Option<EditScope>,
    pub refine_from: Option<ArtifactRef>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoringSession {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub request: AuthoringRequest,
    pub effective_constraints: Vec<String>,
    pub turns: Vec<AuthoringTurn>,
    pub active_candidate: Option<ArtifactRef>,
    pub working_revision: Option<RevisionBinding>,
    pub reviews: Vec<DraftReview>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoringTurn {
    pub instruction: String,
    pub base: Option<ArtifactRef>,
    pub run_id: Uuid,
    pub result: Option<ArtifactRef>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftProposal {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub session_id: Uuid,
    pub scope_id: Uuid,
    pub label: Option<String>,
    pub parents: Vec<ArtifactRef>,
    pub run_id: Uuid,
    pub dependencies: Vec<ArtifactRef>,
    pub content: DraftContent,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftContent {
    RangePatch { sha256: ContentHash },
    CreateChapter { markdown_sha256: ContentHash },
    CreateScene { markdown_sha256: ContentHash },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftReview {
    pub proposal: ArtifactRef,
    pub actor: String,
    pub disposition: DraftDisposition,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftDisposition {
    Accepted { revision: RevisionBinding },
    Rejected,
    Deferred,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationStrategy {
    Direct,
    PlanFirst,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationPlan {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub session_id: Uuid,
    pub scope_id: Uuid,
    pub brief: ArtifactRef,
    pub strategy: GenerationStrategy,
    pub scenes: Vec<PlannedScene>,
    pub dependencies: Vec<ArtifactRef>,
    pub execution_plan_sha256: ContentHash,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedScene {
    pub scene_id: Uuid,
    pub brief: String,
    pub target_words: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationCheckpoint {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub plan: ArtifactRef,
    pub previous: Option<ArtifactRef>,
    pub stages: Vec<GenerationStage>,
    pub usage_run_ids: Vec<Uuid>,
    pub remaining_tokens: Option<u64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationStage {
    pub target: GenerationTarget,
    pub dependencies: Vec<ArtifactRef>,
    pub progress: StageProgress,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GenerationTarget {
    Chapter { document_id: Uuid },
    Scene { scene_id: Uuid },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum StageProgress {
    Pending,
    Incomplete {
        partial_sha256: Option<ContentHash>,
    },
    Stale {
        candidate: ArtifactRef,
    },
    Completed {
        candidate: ArtifactRef,
        actual_words: u32,
        provisional_state_sha256: Option<ContentHash>,
        accepted_revision: Option<RevisionBinding>,
    },
}
