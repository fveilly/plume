use crate::{
    Chapter, Error, Manifest, PatchError, Project, Result, Revision, check_metadata_size,
    check_version, json_bytes, organization::check_registered_name, removal::PendingChapterArchive,
    scene_layout, storage, utf8,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const JOURNAL: &str = ".narrative/pending-write.json";
const LEGACY_PATCH_JOURNAL: &str = ".narrative/pending-patch.json";

#[derive(Debug, Serialize)]
pub struct ChapterWrite {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub changed: bool,
}

impl ChapterWrite {
    pub(super) fn unchanged(document_id: Uuid, revision: &Revision) -> Self {
        Self {
            document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
            changed: false,
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Receipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_id: Option<ContentHash>,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
}

impl Receipt {
    pub(super) fn result(self) -> ChapterWrite {
        ChapterWrite {
            document_id: self.document_id,
            revision_id: self.revision_id,
            revision_sha256: self.revision_sha256,
            changed: true,
        }
    }

    fn conflict(&self) -> Error {
        if let Some(id) = &self.patch_id {
            PatchError::PendingConflict(id.clone()).into()
        } else {
            Error::PendingWriteConflict(self.document_id)
        }
    }
}

#[derive(Deserialize, Serialize)]
struct PendingWrite {
    schema_version: u32,
    receipt: Receipt,
    base_revision_id: Uuid,
    base_revision: ContentHash,
    #[serde(default)]
    missing_manuscript: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    working_parent: Option<Revision>,
    revision: Revision,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PendingChapterCreation {
    pub schema_version: u32,
    pub receipt: Receipt,
    pub expected_manifest_sha256: ContentHash,
    pub after_document_id: Option<Uuid>,
    pub file_name: String,
    pub revision: Revision,
}

impl PendingChapterCreation {
    fn insert(self, manifest: &mut Manifest, position: usize) -> Receipt {
        manifest.chapters.insert(
            position,
            Chapter {
                document_id: self.receipt.document_id,
                file_name: self.file_name,
                revisions: vec![self.revision].into(),
                scene_titles: Default::default(),
            },
        );
        self.receipt
    }
}

impl PendingWrite {
    fn working_before(&self) -> Option<&ContentHash> {
        (!self.missing_manuscript).then_some(&self.base_revision)
    }

    fn parent_chain_valid(&self) -> bool {
        let parent = self
            .working_parent
            .as_ref()
            .map_or(self.base_revision_id, |revision| revision.id);
        self.revision.parent_revision_id == Some(parent)
            && self.working_parent.as_ref().is_none_or(|revision| {
                !self.missing_manuscript
                    && revision.parent_revision_id == Some(self.base_revision_id)
                    && revision.id != self.base_revision_id
                    && revision.id != self.revision.id
            })
    }
}

#[derive(Default)]
pub(super) struct WriteOptions {
    pub missing_manuscript: bool,
    pub patch_id: Option<ContentHash>,
    pub working_parent: Option<Revision>,
}

enum ChapterEdit<'a> {
    Save(&'a str),
    Restore(Uuid),
    Undo,
}

enum ChapterTarget<'a> {
    Number(usize),
    Document { id: Uuid, sha256: &'a ContentHash },
}

impl Project {
    pub(super) fn commit_chapter_creation_locked(
        &self,
        manifest: &mut Manifest,
        text: &str,
        pending: PendingChapterCreation,
    ) -> Result<Receipt> {
        if !self.is_history(
            manifest,
            &pending.file_name,
            &pending.expected_manifest_sha256,
        )? {
            return Err(Error::StaleCreation);
        }
        let position =
            self.chapter_position(manifest, &pending.file_name, pending.after_document_id)?;
        let working = self.creation_destination(&pending.file_name, false)?;
        let journal = self.path(JOURNAL)?;
        self.store_snapshot(&pending.revision, text.as_bytes())?;
        storage::sync_parent(&self.snapshot_path(&pending.revision.sha256)?)?;
        let journal_bytes = json_bytes(&pending)?;
        check_metadata_size(&journal, &journal_bytes)?;
        let file_name = pending.file_name.clone();
        let receipt = pending.insert(manifest, position);
        let staged_manifest = self.stage_manifest(manifest)?;
        let staged_working = storage::stage(&working, text.as_bytes())?;

        self.creation_destination(&file_name, false)?;
        storage::write(&journal, &journal_bytes, false)?;
        storage::sync_parent(&journal)?;
        storage::publish(&working, staged_working, false)?;
        storage::sync_parent(&working)?;
        staged_manifest.publish()?;
        clear_journal(&journal)?;
        Ok(receipt)
    }

    fn recover_chapter_creation_locked(
        &self,
        path: &Path,
        pending: PendingChapterCreation,
    ) -> Result<Option<Receipt>> {
        check_version("pending chapter creation", pending.schema_version)?;
        let revision = &pending.revision;
        if revision.parent_revision_id.is_some()
            || revision.id != pending.receipt.revision_id
            || revision.sha256 != pending.receipt.revision_sha256
            || revision.applied_patch_id != pending.receipt.patch_id
            || (pending.receipt.patch_id.is_none() && revision.sha256 != ContentHash::of(b""))
        {
            return Err(pending.receipt.conflict());
        }
        let mut manifest = self.manifest()?;
        if let Some(chapter) = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == pending.receipt.document_id)
        {
            let current = latest(chapter)?;
            if chapter.file_name != pending.file_name
                || current.id != revision.id
                || current.sha256 != revision.sha256
                || current.applied_patch_id != pending.receipt.patch_id
            {
                return Err(pending.receipt.conflict());
            }
            self.sync_manifests()?;
            clear_journal(path)?;
            return Ok(Some(pending.receipt));
        }
        if !self.is_history(
            &manifest,
            &pending.file_name,
            &pending.expected_manifest_sha256,
        )? {
            return Err(pending.receipt.conflict());
        }
        let working = self.creation_destination(&pending.file_name, true)?;
        let Some(actual) = working_hash(&working)? else {
            clear_journal(path)?;
            return Ok(None);
        };
        if actual != revision.sha256 || revision.scene_separator != self.config.scene_separator {
            return Err(pending.receipt.conflict());
        }
        check_registered_name(
            &manifest.chapters,
            pending.receipt.document_id,
            &pending.file_name,
        )?;
        let position =
            self.chapter_position(&manifest, &pending.file_name, pending.after_document_id)?;
        self.load_snapshot(revision)?;
        storage::sync_parent(&working)?;
        let receipt = pending.insert(&mut manifest, position);
        self.write_manifest(&manifest)?;
        clear_journal(path)?;
        Ok(Some(receipt))
    }

    pub fn save_chapter_from(
        &self,
        chapter_number: usize,
        base: Uuid,
        input: &Path,
    ) -> Result<ChapterWrite> {
        let bytes = storage::read(input, storage::MAX_SOURCE_BYTES)?;
        self.save_chapter(chapter_number, base, utf8(input, &bytes)?)
    }

    pub fn save_chapter(
        &self,
        chapter_number: usize,
        base: Uuid,
        text: &str,
    ) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Number(chapter_number),
            base,
            ChapterEdit::Save(text),
        )
    }

    pub fn save_chapter_by_id(
        &self,
        document_id: Uuid,
        base: Uuid,
        sha256: &ContentHash,
        text: &str,
    ) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Document {
                id: document_id,
                sha256,
            },
            base,
            ChapterEdit::Save(text),
        )
    }

    pub fn restore_chapter(
        &self,
        chapter_number: usize,
        base: Uuid,
        target: Uuid,
    ) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Number(chapter_number),
            base,
            ChapterEdit::Restore(target),
        )
    }

    pub fn restore_chapter_bound(
        &self,
        base: &crate::RevisionBinding,
        target: Uuid,
    ) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Document {
                id: base.document_id,
                sha256: &base.sha256,
            },
            base.revision_id,
            ChapterEdit::Restore(target),
        )
    }

    pub fn undo_chapter(&self, chapter_number: usize, base: Uuid) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Number(chapter_number),
            base,
            ChapterEdit::Undo,
        )
    }

    pub fn undo_chapter_bound(&self, base: &crate::RevisionBinding) -> Result<ChapterWrite> {
        self.edit_chapter(
            ChapterTarget::Document {
                id: base.document_id,
                sha256: &base.sha256,
            },
            base.revision_id,
            ChapterEdit::Undo,
        )
    }

    pub fn recover_manuscript_write(&self) -> Result<Option<ChapterWrite>> {
        let _lock = self.lock()?;
        Ok(self.recover_write_locked()?.map(Receipt::result))
    }

    fn edit_chapter(
        &self,
        target: ChapterTarget<'_>,
        expected: Uuid,
        edit: ChapterEdit<'_>,
    ) -> Result<ChapterWrite> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let index = match target {
            ChapterTarget::Number(number) => number
                .checked_sub(1)
                .filter(|&index| index < manifest.chapters.len())
                .ok_or(Error::UnknownChapter(number))?,
            ChapterTarget::Document { id, .. } => manifest
                .chapters
                .iter()
                .position(|chapter| chapter.document_id == id)
                .ok_or(Error::UnknownDocument(id))?,
        };
        let chapter = &manifest.chapters[index];
        let base = latest(chapter)?;
        if base.id != expected
            || matches!(target, ChapterTarget::Document { sha256, .. } if base.sha256 != *sha256)
        {
            return Err(Error::StaleRevision {
                requested: expected,
                current: base.id,
            });
        }
        let manuscript_path = self.manuscript_path(&chapter.file_name)?;
        let actual_hash = working_hash(&manuscript_path)?;
        let missing = actual_hash.is_none() && matches!(edit, ChapterEdit::Restore(_));
        if (!missing && actual_hash.as_ref() != Some(&base.sha256))
            || base.scene_separator != self.config.scene_separator
        {
            return Err(Error::UnindexedChapter(chapter.file_name.clone()));
        }
        let base_text = self.load_snapshot(base)?;
        let historical = match edit {
            ChapterEdit::Save(_) => None,
            ChapterEdit::Restore(target) => Some(target),
            ChapterEdit::Undo => Some(
                base.parent_revision_id
                    .ok_or(Error::NoParentRevision(base.id))?,
            ),
        };
        let historical = historical
            .map(|id| chapter.revision(id).ok_or(Error::UnknownRevision(id)))
            .transpose()?;
        let restored = historical
            .filter(|target| target.id != base.id)
            .map(|target| self.load_snapshot(target))
            .transpose()?;
        let text = match edit {
            ChapterEdit::Save(text) => text,
            _ => restored.as_deref().unwrap_or(&base_text),
        };
        if text.len() as u64 > storage::MAX_SOURCE_BYTES {
            return Err(Error::TooLarge {
                path: manuscript_path,
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
        let reference = historical.unwrap_or(base);
        let unchanged_bytes = !missing && ContentHash::of(text.as_bytes()) == base.sha256;
        if unchanged_bytes
            && base.manual_scene_starts == reference.manual_scene_starts
            && base.scene_layout_resolved() == reference.scene_layout_resolved()
        {
            return Ok(ChapterWrite::unchanged(chapter.document_id, base));
        }
        let protected = self.protected_blocks(chapter.document_id, base)?;
        let (scenes, diagnostics) =
            if historical.is_some() && reference.scene_separator == self.config.scene_separator {
                (
                    reference.scenes.to_vec(),
                    reference.identity_diagnostics.clone(),
                )
            } else {
                scene_layout::reconcile(
                    text,
                    &self.config.scene_separator,
                    Some((
                        reference,
                        if historical.is_some() {
                            text
                        } else {
                            &base_text
                        },
                    )),
                    reference.manual_scene_starts.as_deref(),
                )?
            };
        Self::verify_passage_locks(&protected, &scenes)?;
        let mut revision = self.new_revision(
            text,
            Some(base.id),
            scenes,
            diagnostics,
            reference.manual_scene_starts.clone(),
        )?;
        revision.restored_from_revision_id = historical.map(|target| target.id);
        if unchanged_bytes {
            return self.commit_scene_layout_locked(&mut manifest, index, revision);
        }
        Ok(self
            .commit_write_locked(&mut manifest, index, text, revision, missing, None)?
            .result())
    }

    // The caller holds the project write lock and has validated the edit against
    // the latest revision and passage locks. Keep the manifest publish last.
    pub(super) fn commit_write_locked(
        &self,
        manifest: &mut Manifest,
        chapter_index: usize,
        text: &str,
        revision: Revision,
        missing_manuscript: bool,
        patch_id: Option<ContentHash>,
    ) -> Result<Receipt> {
        self.commit_write_chain_locked(
            manifest,
            chapter_index,
            text,
            revision,
            WriteOptions {
                missing_manuscript,
                patch_id,
                working_parent: None,
            },
        )
    }

    pub(super) fn commit_write_chain_locked(
        &self,
        manifest: &mut Manifest,
        chapter_index: usize,
        text: &str,
        revision: Revision,
        options: WriteOptions,
    ) -> Result<Receipt> {
        let chapter = &mut manifest.chapters[chapter_index];
        let base = latest(chapter)?;
        let manuscript_path = self.manuscript_path(&chapter.file_name)?;
        let journal_path = self.path(JOURNAL)?;
        let snapshot_path = self.snapshot_path(&revision.sha256)?;
        let receipt = Receipt {
            patch_id: options.patch_id,
            document_id: chapter.document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
        };
        self.store_snapshot(&revision, text.as_bytes())?;
        storage::sync_parent(&snapshot_path)?;
        let pending = PendingWrite {
            schema_version: SCHEMA_VERSION,
            receipt,
            base_revision_id: base.id,
            base_revision: base.sha256.clone(),
            missing_manuscript: options.missing_manuscript,
            working_parent: options.working_parent,
            revision,
        };
        let journal_bytes = json_bytes(&pending)?;
        check_metadata_size(&journal_path, &journal_bytes)?;
        let working_before = pending.working_before().cloned();
        let unchanged_bytes = working_before.as_ref() == Some(&pending.receipt.revision_sha256);
        let file_name = chapter.file_name.clone();
        chapter.revisions.extend(pending.working_parent);
        chapter.revisions.push(pending.revision);
        let staged_manifest = self.stage_manifest(manifest)?;
        if unchanged_bytes {
            if working_hash(&manuscript_path)? != working_before {
                return Err(Error::UnindexedChapter(file_name));
            }
            staged_manifest.publish()?;
            return Ok(pending.receipt);
        }
        let staged_manuscript = storage::stage(&manuscript_path, text.as_bytes())?;

        storage::write(&journal_path, &journal_bytes, false)?;
        storage::sync_parent(&journal_path)?;
        if working_hash(&manuscript_path)? != working_before {
            clear_journal(&journal_path)?;
            return Err(Error::UnindexedChapter(file_name));
        }
        storage::publish(
            &manuscript_path,
            staged_manuscript,
            !options.missing_manuscript,
        )?;
        storage::sync_parent(&manuscript_path)?;
        staged_manifest.publish()?;
        clear_journal(&journal_path)?;
        Ok(pending.receipt)
    }

    // The caller holds the write lock. Recovery adopts an already-published
    // working file only if it matches the prepared snapshot exactly.
    pub(super) fn recover_write_locked(&self) -> Result<Option<Receipt>> {
        if self.current_book().is_some() {
            return self.whole().recover_write_locked();
        }
        let Some(path) = self.pending_manuscript_path()? else {
            self.recover_rename_locked()?;
            return Ok(None);
        };
        if self.has_rename_journal()? {
            return Err(Error::MultipleWriteJournals);
        }
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        if let Ok(creation) = serde_json::from_slice::<PendingChapterCreation>(&bytes) {
            return self.recover_chapter_creation_locked(&path, creation);
        }
        if let Ok(archive) = serde_json::from_slice::<PendingChapterArchive>(&bytes) {
            return self.recover_chapter_archive_locked(&path, archive);
        }
        let pending: PendingWrite = serde_json::from_slice(&bytes)?;
        check_version("pending manuscript write", pending.schema_version)?;
        if !pending.parent_chain_valid()
            || pending.revision.id != pending.receipt.revision_id
            || pending.revision.sha256 != pending.receipt.revision_sha256
            || pending.revision.id == pending.base_revision_id
        {
            return Err(pending.receipt.conflict());
        }
        let mut manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter_mut()
            .find(|chapter| chapter.document_id == pending.receipt.document_id)
            .ok_or_else(|| pending.receipt.conflict())?;
        let current = latest(chapter)?;
        if current.id == pending.revision.id && current.sha256 == pending.revision.sha256 {
            self.sync_manifests()?;
            clear_journal(&path)?;
            return Ok(Some(pending.receipt));
        }
        if current.id != pending.base_revision_id || current.sha256 != pending.base_revision {
            return Err(pending.receipt.conflict());
        }
        let manuscript_path = self.manuscript_path(&chapter.file_name)?;
        let actual = working_hash(&manuscript_path)?;
        if actual.as_ref() == pending.working_before() {
            clear_journal(&path)?;
            return Ok(None);
        }
        if actual.as_ref() != Some(&pending.revision.sha256) {
            return Err(pending.receipt.conflict());
        }
        self.load_snapshot(&pending.revision)?;
        if let Some(parent) = pending.working_parent {
            self.load_snapshot(&parent)?;
            chapter.revisions.push(parent);
        }
        storage::sync_parent(&manuscript_path)?;
        chapter.revisions.push(pending.revision);
        self.write_manifest(&manifest)?;
        clear_journal(&path)?;
        Ok(Some(pending.receipt))
    }

    pub(super) fn pending_manuscript_path(&self) -> Result<Option<PathBuf>> {
        let journal_path = self.path(JOURNAL)?;
        let legacy_path = self.path(LEGACY_PATCH_JOURNAL)?;
        match (
            storage::metadata(&journal_path)?,
            storage::metadata(&legacy_path)?,
        ) {
            (Some(_), None) => Ok(Some(journal_path)),
            (None, Some(_)) => Ok(Some(legacy_path)),
            (None, None) => Ok(None),
            (Some(_), Some(_)) => Err(Error::MultipleWriteJournals),
        }
    }
}

pub(super) fn latest(chapter: &Chapter) -> Result<&Revision> {
    chapter
        .latest()
        .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))
}

pub(super) fn working_hash(path: &Path) -> Result<Option<ContentHash>> {
    match storage::read(path, storage::MAX_SOURCE_BYTES) {
        Ok(bytes) => Ok(Some(ContentHash::of(&bytes))),
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn clear_journal(path: &Path) -> Result<()> {
    storage::at(path, fs::remove_file(path))?;
    storage::sync_parent(path)
}
