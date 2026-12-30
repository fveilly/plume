use narrative_core::{ByteRange, ContentHash, Locale, SourceRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProjectConfig {
    pub schema_version: u32,
    pub project_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub source_locale: Locale,
    pub scene_separator: String,
    /// The books of a saga in the order of the story, when it is not the reading order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub story_order: Vec<Uuid>,
    /// The books of a saga in reading order. A project without any is a single book.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub books: Vec<crate::Book>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManuscriptSettings {
    pub name: String,
    pub source_locale: Locale,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Manifest {
    /// The format of the file it was read from.
    pub schema_version: u32,
    pub chapters: Vec<Chapter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archived_chapters: Vec<Chapter>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Chapter {
    pub document_id: Uuid,
    pub file_name: String,
    pub revisions: crate::History,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scene_titles: BTreeMap<Uuid, String>,
}

impl Chapter {
    pub fn latest(&self) -> Option<&Revision> {
        self.revisions.last().map(|revision| &**revision)
    }

    pub fn revision(&self, id: Uuid) -> Option<&Revision> {
        let mut revisions = self.revisions.iter().rev();
        revisions
            .find(|revision| revision.id == id)
            .map(|revision| &**revision)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Revision {
    pub id: Uuid,
    pub parent_revision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from_revision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_patch_id: Option<ContentHash>,
    pub sha256: ContentHash,
    pub recorded_at_unix_ms: u64,
    pub scene_separator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_scene_starts: Option<Vec<Uuid>>,
    pub scenes: crate::Scenes,
    pub identity_diagnostics: Vec<IdentityDiagnostic>,
}

impl Revision {
    pub fn scene_layout_resolved(&self) -> bool {
        !self
            .identity_diagnostics
            .iter()
            .any(|entry| matches!(entry, IdentityDiagnostic::UnresolvedSceneStart { .. }))
    }

    pub fn source_ref(&self, document_id: Uuid, block: &Block) -> SourceRef {
        SourceRef {
            document_id,
            revision_id: self.id,
            revision_sha256: self.sha256.clone(),
            block_id: block.id,
            byte_range: block.byte_range,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Scene {
    pub id: Uuid,
    pub byte_range: ByteRange,
    pub sha256: ContentHash,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Block {
    pub id: Uuid,
    pub kind: BlockKind,
    pub byte_range: ByteRange,
    pub sha256: ContentHash,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Heading,
    Paragraph,
    ListItem,
    Quote,
    Code,
    Html,
    ThematicBreak,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum IdentityDiagnostic {
    AmbiguousBlock {
        new_block_id: Uuid,
        byte_range: ByteRange,
    },
    AmbiguousEditedBlock {
        new_block_id: Uuid,
        byte_range: ByteRange,
        candidate_block_ids: Vec<Uuid>,
    },
    AmbiguousScene {
        new_scene_id: Uuid,
        byte_range: ByteRange,
    },
    UnresolvedSceneStart {
        block_id: Uuid,
    },
}
