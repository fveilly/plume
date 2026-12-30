use crate::{
    Chapter, ChapterWrite, Error, Project, Result, Revision, RevisionBinding, Scene, check_version,
    manuscript::{JOURNAL, Receipt, clear_journal, latest, working_hash},
    markdown,
    organization::same_file,
    scene_layout, storage, write_json,
};
use narrative_core::{ByteRange, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const ARCHIVE: &str = ".narrative/archived-chapters";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PendingChapterArchive {
    schema_version: u32,
    receipt: Receipt,
    archive_transaction: Uuid,
    file_name: String,
}

impl Project {
    /// Remove an exact chapter from the active manuscript while retaining its file and revisions.
    pub fn archive_chapter(&self, binding: &RevisionBinding, file_name: &str) -> Result<()> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let manifest = self.manifest()?;
        if let Some(chapter) = manifest
            .archived_chapters
            .iter()
            .find(|c| c.document_id == binding.document_id)
        {
            let base = bound_revision(chapter, binding)?;
            let archived = self.archived_file(binding.document_id, file_name)?;
            if chapter.file_name == file_name
                && working_hash(&archived)?.as_ref() == Some(&base.sha256)
            {
                return Ok(());
            }
            return Err(Error::PendingWriteConflict(binding.document_id));
        }
        let chapter = manifest
            .chapters
            .iter()
            .find(|c| c.document_id == binding.document_id)
            .ok_or(Error::UnknownDocument(binding.document_id))?;
        let base = bound_revision(chapter, binding)?;
        if chapter.file_name != file_name {
            return Err(Error::ChapterOrSceneRenamed);
        }
        self.require_current(chapter, base)?;
        self.load_snapshot(base)?;
        Self::verify_passage_locks(&self.protected_blocks(chapter.document_id, base)?, &[])?;

        let archived = self.archived_file(chapter.document_id, file_name)?;
        storage::mkdir(&self.path(ARCHIVE)?)?;
        let directory = archived
            .parent()
            .expect("archived file has a chapter directory");
        storage::mkdir(directory)?;
        storage::sync_parent(directory)?;
        if storage::metadata(&archived)?.is_some() {
            return Err(Error::PendingWriteConflict(chapter.document_id));
        }
        let pending = PendingChapterArchive {
            schema_version: SCHEMA_VERSION,
            receipt: Receipt {
                patch_id: None,
                document_id: chapter.document_id,
                revision_id: base.id,
                revision_sha256: base.sha256.clone(),
            },
            archive_transaction: Uuid::new_v4(),
            file_name: file_name.into(),
        };
        let journal = self.path(JOURNAL)?;
        let source = self.manuscript_path(file_name)?;
        let (witness, _) = self.archive_staging_paths(pending.archive_transaction)?;
        write_json(&journal, &pending, false)?;
        storage::sync_parent(&journal)?;
        storage::at(&witness, fs::hard_link(&source, &witness))?;
        storage::sync_parent(&witness)?;
        self.recover_chapter_archive_locked(&journal, pending)?
            .ok_or(Error::PendingWriteConflict(binding.document_id))?;
        Ok(())
    }

    pub(super) fn recover_chapter_archive_locked(
        &self,
        journal: &Path,
        pending: PendingChapterArchive,
    ) -> Result<Option<Receipt>> {
        check_version("pending chapter archive", pending.schema_version)?;
        let receipt = &pending.receipt;
        let id = receipt.document_id;
        let conflict = || Error::PendingWriteConflict(id);
        let archived = self.archived_file(id, &pending.file_name)?;
        let (witness, staged) = self.archive_staging_paths(pending.archive_transaction)?;
        let mut manifest = self.manifest()?;
        let matches = |chapter: &Chapter| {
            chapter.file_name == pending.file_name
                && chapter.latest().is_some_and(|revision| {
                    revision.id == receipt.revision_id && revision.sha256 == receipt.revision_sha256
                })
        };
        if let Some(chapter) = manifest
            .archived_chapters
            .iter()
            .find(|c| c.document_id == id)
        {
            if !matches(chapter)
                || working_hash(&archived)?.as_ref() != Some(&receipt.revision_sha256)
            {
                return Err(conflict());
            }
        } else {
            let position = manifest
                .chapters
                .iter()
                .position(|c| c.document_id == id)
                .ok_or_else(conflict)?;
            if !matches(&manifest.chapters[position]) {
                return Err(conflict());
            }
            let source = self.manuscript_path(&pending.file_name)?;
            let source_exists = storage::metadata(&source)?.is_some();
            let staged_exists = storage::metadata(&staged)?.is_some();
            let archived_exists = storage::metadata(&archived)?.is_some();
            if storage::metadata(&witness)?.is_none() {
                if source_exists && !staged_exists && !archived_exists {
                    clear_journal(journal)?;
                    return Ok(None);
                }
                return Err(conflict());
            }
            if working_hash(&witness)?.as_ref() != Some(&receipt.revision_sha256) {
                return Err(conflict());
            }
            if !staged_exists {
                if !source_exists || archived_exists || !same_file(&source, &witness)? {
                    return Err(conflict());
                }
                storage::at(&source, fs::rename(&source, &staged))?;
                storage::sync_parent(&source)?;
                storage::sync_parent(&staged)?;
            }
            if storage::metadata(&source)?.is_some() || !same_file(&staged, &witness)? {
                return Err(conflict());
            }
            if !archived_exists {
                storage::at(&archived, fs::hard_link(&staged, &archived))?;
            }
            if !same_file(&archived, &witness)?
                || working_hash(&archived)?.as_ref() != Some(&receipt.revision_sha256)
            {
                return Err(conflict());
            }
            storage::sync_parent(&archived)?;
            let chapter = manifest.chapters.remove(position);
            manifest.archived_chapters.push(chapter);
            self.write_manifest(&manifest)?;
        }
        self.sync_manifests()?;
        for path in [&staged, &witness] {
            if storage::metadata(path)?.is_some() {
                if !same_file(path, &archived)? {
                    return Err(conflict());
                }
                clear_journal(path)?;
            }
        }
        clear_journal(journal)?;
        Ok(Some(pending.receipt))
    }

    fn archived_file(&self, document_id: Uuid, file_name: &str) -> Result<PathBuf> {
        self.chapter_file(file_name)?;
        let file_name = crate::short_name(file_name);
        self.path(&format!("{ARCHIVE}/{document_id}/{file_name}"))
    }

    fn archive_staging_paths(&self, transaction: Uuid) -> Result<(PathBuf, PathBuf)> {
        Ok((
            self.path(&format!(".narrative/archive-{transaction}.link"))?,
            self.path(&format!(".narrative/archive-{transaction}.md"))?,
        ))
    }

    pub fn remove_scene(&self, binding: &RevisionBinding, scene_id: Uuid) -> Result<ChapterWrite> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let position = manifest
            .chapters
            .iter()
            .position(|c| c.document_id == binding.document_id)
            .ok_or(Error::UnknownDocument(binding.document_id))?;
        let chapter = &manifest.chapters[position];
        let base = bound_revision(chapter, binding)?;
        self.require_current(chapter, base)?;
        if !base.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(base.id));
        }
        let at = base
            .scenes
            .iter()
            .position(|scene| scene.id == scene_id)
            .ok_or(Error::UnknownScene(scene_id))?;
        let source = self.load_snapshot(base)?;
        let removed = removal_range(base, &source, at);
        let before = source
            .get(..removed.start)
            .ok_or(Error::InvalidSceneRemoval)?;
        let after = source
            .get(removed.end..)
            .ok_or(Error::InvalidSceneRemoval)?;
        let text = format!("{before}{after}");
        let survivors: Vec<_> = base
            .scenes
            .iter()
            .filter(|scene| scene.id != scene_id)
            .collect();
        let (scenes, starts) = retain_scene_layout(base, &text, removed, &survivors)?;
        Self::verify_passage_locks(&self.protected_blocks(chapter.document_id, base)?, &scenes)?;
        let revision = self.new_revision(&text, Some(base.id), scenes, Vec::new(), starts)?;
        Ok(self
            .commit_write_locked(&mut manifest, position, &text, revision, false, None)?
            .result())
    }
}

fn bound_revision<'a>(chapter: &'a Chapter, binding: &RevisionBinding) -> Result<&'a Revision> {
    let revision = latest(chapter)?;
    if revision.id != binding.revision_id || revision.sha256 != binding.sha256 {
        return Err(Error::StaleRevision {
            requested: binding.revision_id,
            current: revision.id,
        });
    }
    Ok(revision)
}

fn removal_range(base: &Revision, source: &str, position: usize) -> ByteRange {
    let bom = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    if base.scenes.len() == 1 {
        return (bom..source.len()).into();
    }
    let scene = &base.scenes[position];
    if base.manual_scene_starts.is_some() {
        return (scene.byte_range.start.max(bom)..scene.byte_range.end).into();
    }
    if let Some(next) = base.scenes.get(position + 1) {
        (scene.byte_range.start.max(bom)..next.byte_range.start).into()
    } else {
        (base.scenes[position - 1].byte_range.end..scene.byte_range.end).into()
    }
}

fn retain_scene_layout(
    base: &Revision,
    text: &str,
    removed: ByteRange,
    survivors: &[&Scene],
) -> Result<(Vec<Scene>, Option<Vec<Uuid>>)> {
    let mut scenes = markdown::parse(text, &base.scene_separator);
    if survivors.is_empty() {
        return Ok((scenes, None));
    }
    let shift = |offset| {
        if offset >= removed.end {
            offset - (removed.end - removed.start)
        } else {
            offset
        }
    };
    let manual = base.manual_scene_starts.is_some();
    if manual {
        let cuts = survivors
            .iter()
            .skip(1)
            .map(|scene| shift(scene.byte_range.start));
        scenes = scene_layout::partition(text, scenes, cuts)?;
    }
    if scenes.len() != survivors.len() {
        return Err(Error::InvalidSceneRemoval);
    }
    for (scene, original) in scenes.iter_mut().zip(survivors) {
        if scene.blocks.len() != original.blocks.len() {
            return Err(Error::InvalidSceneRemoval);
        }
        scene.id = original.id;
        for (block, previous) in scene.blocks.iter_mut().zip(&original.blocks) {
            let start = shift(previous.byte_range.start);
            let expected =
                (start..start + previous.byte_range.end - previous.byte_range.start).into();
            if block.byte_range != expected
                || block.kind != previous.kind
                || block.sha256 != previous.sha256
            {
                return Err(Error::InvalidSceneRemoval);
            }
            block.id = previous.id;
        }
    }
    let starts = if manual {
        Some(
            scenes
                .iter()
                .skip(1)
                .map(|scene| scene.blocks.first().map(|block| block.id))
                .collect::<Option<Vec<_>>>()
                .ok_or(Error::InvalidSceneRemoval)?,
        )
    } else {
        None
    };
    Ok((scenes, starts))
}
