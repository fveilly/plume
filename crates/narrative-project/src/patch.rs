pub(crate) mod edit;
mod range;
pub(super) use edit::Draft as PatchDraft;
pub use range::{
    AuthoringRangeContext, PinnedRange, RangeBuffer, RangeReview, utf16_source_offset,
};

use crate::{
    Chapter, ChapterWrite, Error, Manifest, Project, Result, Revision, RevisionBinding, Scene,
    check_metadata_size, check_version, json_bytes,
    manuscript::{Receipt, latest},
    markdown, storage, write_json,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const PATCHES: &str = ".narrative/patches";
pub(super) const LOCKS: &str = ".narrative/patch-locks.json";

#[derive(Debug, thiserror::Error)]
pub enum PatchError {
    #[error("scene {0} does not exist in this chapter; scene numbers start at 1")]
    UnknownScene(usize),
    #[error("document {0} is not in this project")]
    UnknownDocument(Uuid),
    #[error("patch base revision is stale; expected the latest revision {0}")]
    Stale(Uuid),
    #[error("patch scope scene {0} does not exist in its base revision")]
    InvalidScope(Uuid),
    #[error("block {0} does not exist in the base revision")]
    UnknownBlock(Uuid),
    #[error("block {0} is outside the authorized scene")]
    OutsideScope(Uuid),
    #[error(
        "the operation requires its own authorized scene or whole-document scope and must be the only operation"
    )]
    InvalidOperationScope,
    #[error("scene {0} does not match its expected before-hash")]
    SceneBeforeHash(Uuid),
    #[error("patch operations overlap at block {0}")]
    Overlap(Uuid),
    #[error("a replacement for scene {0} overlaps another patch in that scene")]
    OverlappingSceneRepair(Uuid),
    #[error("block {0} no longer matches its expected before-hash")]
    BeforeHash(Uuid),
    #[error("block {0} is locked")]
    Locked(Uuid),
    #[error(
        "locked block {0} cannot be identified in the current revision; review and unlock it explicitly"
    )]
    LockDrift(Uuid),
    #[error("a patch must change the manuscript")]
    NoChanges,
    #[error("save a nonempty scene, or use chapter editing to remove it")]
    EmptySceneEdit,
    #[error(
        "the proposed Markdown changes block or scene boundaries outside the selected operation"
    )]
    ChangesStructure,
    #[error(
        "the replacement would make a manual scene start unresolved; review the scene layout before replacing the chapter"
    )]
    UnresolvedManualStart,
    #[error("patch content does not match stored ID {0}")]
    CorruptPatch(ContentHash),
    #[error("the editor selection is outside the pinned scene or splits a Unicode character")]
    InvalidRange,
    #[error("the range proposal does not match its granted selection or exact anchors")]
    InvalidRangeProposal,
    #[error("the active editor buffer changed since the selection was pinned")]
    ChangedRangeBuffer,
    #[error(
        "interrupted patch {0} conflicts with the working manuscript or manifest; preserve both and resolve the conflict before retrying"
    )]
    PendingConflict(ContentHash),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub schema_version: u32,
    pub base_revision_id: Uuid,
    pub base_revision: ContentHash,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    ReplaceBlock {
        block_id: Uuid,
        expected_before_hash: ContentHash,
        text: String,
    },
    InsertBefore {
        block_id: Uuid,
        expected_before_hash: ContentHash,
        text: String,
    },
    InsertAfter {
        block_id: Uuid,
        expected_before_hash: ContentHash,
        text: String,
    },
    DeleteBlock {
        block_id: Uuid,
        expected_before_hash: ContentHash,
    },
    ReplaceScene {
        scene_id: Uuid,
        expected_before_hash: ContentHash,
        text: String,
    },
    ReplaceDocument {
        text: String,
    },
}

impl Operation {
    pub(crate) fn allowed_in_scene_repair(&self) -> bool {
        matches!(
            self,
            Self::ReplaceBlock { .. }
                | Self::InsertBefore { .. }
                | Self::InsertAfter { .. }
                | Self::DeleteBlock { .. }
                | Self::ReplaceScene { .. }
        )
    }
}

#[derive(Deserialize, Serialize)]
struct StoredPatch {
    document_id: Uuid,
    scene_id: Option<Uuid>,
    proposal: Proposal,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PatchReview {
    pub schema_version: u32,
    pub patch_id: ContentHash,
    pub file_name: String,
    pub document_id: Uuid,
    pub scene_id: Option<Uuid>,
    pub base_revision_id: Uuid,
    pub base_revision: ContentHash,
    pub result_sha256: ContentHash,
    pub hunks: Vec<PatchHunk>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PatchHunk {
    pub operation: PatchOperation,
    pub byte_range: ByteRange,
    pub source_ref: Option<SourceRef>,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchOperation {
    ReplaceBlock,
    InsertBefore,
    InsertAfter,
    DeleteBlock,
    ReplaceScene,
    ReplaceDocument,
    ReplaceRange,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PatchApplied {
    pub patch_id: ContentHash,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
}

#[derive(Deserialize, Serialize)]
struct PassageLocks {
    schema_version: u32,
    locks: Vec<PassageLock>,
}

#[derive(Deserialize, Serialize)]
struct PassageLock {
    document_id: Uuid,
    block_id: Uuid,
    sha256: ContentHash,
}

struct Prepared {
    draft: edit::Draft,
    review: PatchReview,
}

struct PatchInput<'a> {
    path: PathBuf,
    source: String,
    blocks: edit::Blocks<'a>,
    protected: HashMap<Uuid, ContentHash>,
}

impl Project {
    /// Apply reviewed prose replacements in a single chapter revision, retaining scene boundaries.
    pub fn apply_scene_replacements(
        &self,
        binding: &RevisionBinding,
        patch_id: &ContentHash,
        replacements: std::collections::BTreeMap<Uuid, String>,
    ) -> Result<ChapterWrite> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let index = manifest
            .chapters
            .iter()
            .position(|chapter| chapter.document_id == binding.document_id)
            .ok_or(Error::UnknownDocument(binding.document_id))?;
        let chapter = &manifest.chapters[index];
        let revision = latest(chapter)?;
        if revision.applied_patch_id.as_ref() == Some(patch_id)
            && revision.parent_revision_id == Some(binding.revision_id)
            && chapter
                .revision(binding.revision_id)
                .is_some_and(|base| base.sha256 == binding.sha256)
        {
            self.require_current(chapter, revision)?;
            return Ok(ChapterWrite::unchanged(binding.document_id, revision));
        }
        let proposals = replacements
            .into_iter()
            .map(|(scene_id, text)| {
                let scene = revision
                    .scenes
                    .iter()
                    .find(|scene| scene.id == scene_id)
                    .ok_or(PatchError::InvalidScope(scene_id))?;
                Ok((
                    scene_id,
                    Proposal {
                        schema_version: SCHEMA_VERSION,
                        base_revision_id: binding.revision_id,
                        base_revision: binding.sha256.clone(),
                        operations: vec![Operation::ReplaceScene {
                            scene_id,
                            expected_before_hash: scene.sha256.clone(),
                            text,
                        }],
                    },
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let scopes = proposals
            .iter()
            .map(|(id, proposal)| (*id, proposal))
            .collect::<Vec<_>>();
        let draft = self.render_repair_draft(chapter, revision, &scopes)?;
        let base_id = revision.id;
        Ok(self
            .commit_scoped_draft(&mut manifest, index, base_id, draft, Some(patch_id.clone()))?
            .result())
    }

    pub fn save_scene_by_id(
        &self,
        document_id: Uuid,
        scene_id: Uuid,
        base_revision_id: Uuid,
        base_revision: &ContentHash,
        text: &str,
    ) -> Result<ChapterWrite> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let index = manifest
            .chapters
            .iter()
            .position(|chapter| chapter.document_id == document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        let chapter = &manifest.chapters[index];
        let revision = latest(chapter)?;
        let scene = revision
            .scenes
            .iter()
            .find(|scene| scene.id == scene_id)
            .ok_or(PatchError::InvalidScope(scene_id))?;
        let patch = StoredPatch {
            document_id,
            scene_id: Some(scene_id),
            proposal: Proposal {
                schema_version: SCHEMA_VERSION,
                base_revision_id,
                base_revision: base_revision.clone(),
                operations: vec![Operation::ReplaceScene {
                    scene_id,
                    expected_before_hash: scene.sha256.clone(),
                    text: text.to_owned(),
                }],
            },
        };
        let draft = match self.render_patch(chapter, revision, &patch) {
            Ok(draft) => draft,
            Err(Error::Patch(PatchError::NoChanges)) => {
                return Ok(ChapterWrite::unchanged(document_id, revision));
            }
            Err(error) => return Err(error),
        };
        if !markdown::has_scene_text(text) {
            return Err(PatchError::EmptySceneEdit.into());
        }
        let base_id = revision.id;
        Ok(self
            .commit_scoped_draft(&mut manifest, index, base_id, draft, None)?
            .result())
    }

    pub fn propose_patch(
        &self,
        chapter_number: usize,
        scene_number: usize,
        proposal_path: &Path,
    ) -> Result<PatchReview> {
        self.store_patch(chapter_number, Some(scene_number), proposal_path)
    }

    pub fn propose_document_patch(
        &self,
        chapter_number: usize,
        proposal_path: &Path,
    ) -> Result<PatchReview> {
        self.store_patch(chapter_number, None, proposal_path)
    }

    pub fn propose_scene_patch_by_id(
        &self,
        document_id: Uuid,
        scene_id: Uuid,
        proposal: Proposal,
    ) -> Result<PatchReview> {
        let _lock = self.lock()?;
        self.store_scene_patch_locked(document_id, scene_id, proposal)
    }

    pub(super) fn store_scene_patch_locked(
        &self,
        document_id: Uuid,
        scene_id: Uuid,
        proposal: Proposal,
    ) -> Result<PatchReview> {
        check_version("patch", proposal.schema_version)?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(PatchError::UnknownDocument(document_id))?;
        let revision = latest(chapter)?;
        check_base(revision, &proposal)?;
        if !revision.scenes.iter().any(|scene| scene.id == scene_id) {
            return Err(PatchError::InvalidScope(scene_id).into());
        }
        self.store_prepared_patch(chapter, revision, Some(scene_id), proposal)
    }

    fn store_patch(
        &self,
        chapter_number: usize,
        scene_number: Option<usize>,
        proposal_path: &Path,
    ) -> Result<PatchReview> {
        let proposal: Proposal = read_json(proposal_path)?;
        check_version("patch", proposal.schema_version)?;
        let _lock = self.lock()?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .get(
                chapter_number
                    .checked_sub(1)
                    .ok_or(Error::UnknownChapter(chapter_number))?,
            )
            .ok_or(Error::UnknownChapter(chapter_number))?;
        let revision = latest(chapter)?;
        check_base(revision, &proposal)?;
        let scene_id = if let Some(number) = scene_number {
            let index = number
                .checked_sub(1)
                .ok_or(PatchError::UnknownScene(number))?;
            Some(
                revision
                    .scenes
                    .get(index)
                    .ok_or(PatchError::UnknownScene(number))?
                    .id,
            )
        } else {
            None
        };
        self.store_prepared_patch(chapter, revision, scene_id, proposal)
    }

    fn store_prepared_patch(
        &self,
        chapter: &Chapter,
        revision: &Revision,
        scene_id: Option<Uuid>,
        proposal: Proposal,
    ) -> Result<PatchReview> {
        let patch = StoredPatch {
            document_id: chapter.document_id,
            scene_id,
            proposal,
        };
        let bytes = json_bytes(&patch)?;
        let id = ContentHash::of(&bytes);
        let prepared = self.prepare(chapter, revision, &patch, &id)?;
        storage::mkdir(&self.path(PATCHES)?)?;
        let path = self.patch_path(&id)?;
        check_metadata_size(&path, &bytes)?;
        if storage::metadata(&path)?.is_none() {
            storage::write(&path, &bytes, false)?;
        } else if storage::read(&path, storage::MAX_METADATA_BYTES)? != bytes {
            return Err(PatchError::CorruptPatch(id).into());
        }
        Ok(prepared.review)
    }

    pub fn inspect_patch(&self, id: &ContentHash) -> Result<PatchReview> {
        let patch = self.read_patch(id)?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == patch.document_id)
            .ok_or(PatchError::UnknownDocument(patch.document_id))?;
        Ok(self.prepare(chapter, latest(chapter)?, &patch, id)?.review)
    }

    pub fn apply_patch(&self, id: &ContentHash) -> Result<PatchApplied> {
        let _lock = self.lock()?;
        if let Some(recovered) = self.recover_write_locked()?
            && recovered.patch_id.as_ref() == Some(id)
        {
            return Ok(PatchApplied {
                patch_id: id.clone(),
                document_id: recovered.document_id,
                revision_id: recovered.revision_id,
                revision_sha256: recovered.revision_sha256,
            });
        }
        let patch = self.read_patch(id)?;
        let mut manifest = self.manifest()?;
        let index = manifest
            .chapters
            .iter()
            .position(|chapter| chapter.document_id == patch.document_id)
            .ok_or(PatchError::UnknownDocument(patch.document_id))?;
        let chapter = &manifest.chapters[index];
        let base = latest(chapter)?;
        let prepared = self.prepare(chapter, base, &patch, id)?;
        let base_id = base.id;
        let receipt = self.commit_scoped_draft(
            &mut manifest,
            index,
            base_id,
            prepared.draft,
            Some(id.clone()),
        )?;
        Ok(PatchApplied {
            patch_id: id.clone(),
            document_id: receipt.document_id,
            revision_id: receipt.revision_id,
            revision_sha256: receipt.revision_sha256,
        })
    }

    fn commit_scoped_draft(
        &self,
        manifest: &mut Manifest,
        index: usize,
        base_id: Uuid,
        draft: edit::Draft,
        patch_id: Option<ContentHash>,
    ) -> Result<Receipt> {
        let mut revision = self.new_revision(
            &draft.text,
            Some(base_id),
            draft.scenes,
            draft.diagnostics,
            draft.manual_scene_starts,
        )?;
        revision.applied_patch_id = patch_id.clone();
        self.commit_write_locked(manifest, index, &draft.text, revision, false, patch_id)
    }

    pub fn set_passage_lock(
        &self,
        chapter_number: usize,
        block_id: Uuid,
        locked: bool,
    ) -> Result<()> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .get(
                chapter_number
                    .checked_sub(1)
                    .ok_or(Error::UnknownChapter(chapter_number))?,
            )
            .ok_or(Error::UnknownChapter(chapter_number))?;
        let mut locks = self.passage_locks()?;
        let existing = locks
            .locks
            .iter()
            .position(|lock| lock.document_id == chapter.document_id && lock.block_id == block_id);
        if locked {
            let revision = latest(chapter)?;
            self.require_current(chapter, revision)?;
            let block = revision
                .scenes
                .iter()
                .flat_map(|scene| &scene.blocks)
                .find(|block| block.id == block_id)
                .ok_or(PatchError::UnknownBlock(block_id))?;
            let entry = PassageLock {
                document_id: chapter.document_id,
                block_id,
                sha256: block.sha256.clone(),
            };
            if let Some(index) = existing {
                locks.locks[index] = entry;
            } else {
                locks.locks.push(entry);
            }
        } else if let Some(index) = existing {
            locks.locks.remove(index);
        } else {
            return Ok(());
        }
        write_json(&self.path(LOCKS)?, &locks, true)
    }

    fn patch_path(&self, id: &ContentHash) -> Result<PathBuf> {
        self.path(&format!("{PATCHES}/{id}.json"))
    }

    fn read_patch(&self, id: &ContentHash) -> Result<StoredPatch> {
        let bytes = storage::read(&self.patch_path(id)?, storage::MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *id {
            return Err(PatchError::CorruptPatch(id.clone()).into());
        }
        let patch: StoredPatch = serde_json::from_slice(&bytes)?;
        check_version("patch", patch.proposal.schema_version)?;
        Ok(patch)
    }

    fn passage_locks(&self) -> Result<PassageLocks> {
        let path = self.path(LOCKS)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(PassageLocks {
                schema_version: SCHEMA_VERSION,
                locks: Vec::new(),
            });
        }
        let locks: PassageLocks = read_json(&path)?;
        check_version("passage locks", locks.schema_version)?;
        Ok(locks)
    }

    pub fn chapter_passage_locks(
        &self,
        chapter: &crate::FrozenChapter,
    ) -> Result<HashMap<Uuid, ContentHash>> {
        self.protected_blocks(chapter.chapter().document_id, chapter.revision())
    }

    pub(super) fn protected_blocks(
        &self,
        document_id: Uuid,
        revision: &Revision,
    ) -> Result<HashMap<Uuid, ContentHash>> {
        let protected = self
            .passage_locks()?
            .locks
            .into_iter()
            .filter(|lock| lock.document_id == document_id)
            .map(|lock| (lock.block_id, lock.sha256))
            .collect();
        if let Some(block_id) = unresolved_lock(&protected, &revision.scenes) {
            return Err(PatchError::LockDrift(block_id).into());
        }
        Ok(protected)
    }

    pub(super) fn verify_passage_locks(
        protected: &HashMap<Uuid, ContentHash>,
        scenes: &[Scene],
    ) -> Result<()> {
        if let Some(block_id) = unresolved_lock(protected, scenes) {
            return Err(PatchError::Locked(block_id).into());
        }
        Ok(())
    }

    fn prepare(
        &self,
        chapter: &Chapter,
        revision: &Revision,
        patch: &StoredPatch,
        id: &ContentHash,
    ) -> Result<Prepared> {
        let mut draft = self.render_patch(chapter, revision, patch)?;
        let review = PatchReview {
            schema_version: SCHEMA_VERSION,
            patch_id: id.clone(),
            file_name: chapter.file_name.clone(),
            document_id: chapter.document_id,
            scene_id: patch.scene_id,
            base_revision_id: revision.id,
            base_revision: revision.sha256.clone(),
            result_sha256: ContentHash::of(draft.text.as_bytes()),
            hunks: std::mem::take(&mut draft.hunks),
        };
        Ok(Prepared { draft, review })
    }

    fn render_patch(
        &self,
        chapter: &Chapter,
        revision: &Revision,
        patch: &StoredPatch,
    ) -> Result<edit::Draft> {
        check_base(revision, &patch.proposal)?;
        let input = self.patch_input(chapter, revision)?;
        let draft = edit::render(
            &input.path,
            chapter.document_id,
            revision,
            patch,
            &input.source,
            &input.blocks,
            &input.protected,
        )?;
        Self::verify_passage_locks(&input.protected, &draft.scenes)?;
        Ok(draft)
    }

    pub(super) fn render_repair_draft(
        &self,
        chapter: &Chapter,
        revision: &Revision,
        patches: &[(Uuid, &Proposal)],
    ) -> Result<PatchDraft> {
        for (_, proposal) in patches {
            check_version("patch", proposal.schema_version)?;
            check_base(revision, proposal)?;
        }
        let input = self.patch_input(chapter, revision)?;
        let draft = edit::render_group(
            &input.path,
            chapter.document_id,
            revision,
            patches,
            &input.source,
            &input.blocks,
            &input.protected,
        )?;
        Self::verify_passage_locks(&input.protected, &draft.scenes)?;
        Ok(draft)
    }

    fn patch_input<'a>(&self, chapter: &Chapter, revision: &'a Revision) -> Result<PatchInput<'a>> {
        self.require_current(chapter, revision)?;
        if !revision.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(revision.id));
        }
        let source = self.load_snapshot(revision)?;
        let blocks: HashMap<_, _> = revision
            .scenes
            .iter()
            .flat_map(|scene| {
                scene
                    .blocks
                    .iter()
                    .map(move |block| (block.id, (scene.id, block)))
            })
            .collect();
        let protected = self.protected_blocks(chapter.document_id, revision)?;
        Ok(PatchInput {
            path: self.manuscript_path(&chapter.file_name)?,
            source,
            blocks,
            protected,
        })
    }
}

fn unresolved_lock(protected: &HashMap<Uuid, ContentHash>, scenes: &[Scene]) -> Option<Uuid> {
    if protected.is_empty() {
        return None;
    }
    let intact = scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .filter(|block| protected.get(&block.id) == Some(&block.sha256))
        .map(|block| block.id)
        .collect::<std::collections::HashSet<_>>();
    protected
        .keys()
        .filter(|id| !intact.contains(id))
        .min()
        .copied()
}

fn check_base(revision: &Revision, proposal: &Proposal) -> Result<()> {
    if revision.id != proposal.base_revision_id || revision.sha256 != proposal.base_revision {
        return Err(PatchError::Stale(revision.id).into());
    }
    Ok(())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&storage::read(
        path,
        storage::MAX_METADATA_BYTES,
    )?)?)
}

impl Project {
    /// Takes the passages the author locked in several books.
    pub(crate) fn absorb_passage_locks(&self, sources: &[crate::merge::MergeSource]) -> Result<()> {
        let mut whole = self.passage_locks()?;
        for source in sources {
            whole.locks.extend(source.project.passage_locks()?.locks);
        }
        if whole.locks.is_empty() {
            return Ok(());
        }
        write_json(&self.path(LOCKS)?, &whole, false)
    }
}
