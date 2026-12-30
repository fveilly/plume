use crate::{
    Chapter, Error, Project, Result, RevisionBinding, check_version,
    manuscript::{clear_journal, latest, working_hash},
    storage, write_json,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const RENAME_JOURNAL: &str = ".narrative/pending-rename.json";

#[derive(Debug, Serialize)]
pub struct ChapterPlacement {
    pub document_id: Uuid,
    pub file_name: String,
    pub chapter: usize,
    pub changed: bool,
}

impl ChapterPlacement {
    fn new(index: usize, chapter: &Chapter, changed: bool) -> Self {
        Self {
            document_id: chapter.document_id,
            file_name: chapter.file_name.clone(),
            chapter: index + 1,
            changed,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct PendingRename {
    schema_version: u32,
    transaction_id: Uuid,
    document_id: Uuid,
    revision_id: Uuid,
    revision_sha256: ContentHash,
    working_sha256: ContentHash,
    old_name: String,
    new_name: String,
}

impl Project {
    pub(super) fn creation_destination(
        &self,
        file_name: &str,
        allow_exact: bool,
    ) -> Result<PathBuf> {
        let destination = self.manuscript_path(file_name)?;
        let spellings = Spellings::read(&destination, &destination)?;
        if spellings.other_spelling || (!allow_exact && storage::metadata(&destination)?.is_some())
        {
            return Err(Error::CreationCollision(file_name.to_owned()));
        }
        Ok(destination)
    }

    /// Changes the place of a chapter within its book.
    pub fn move_chapter(&self, document_id: Uuid, to: usize) -> Result<ChapterPlacement> {
        self.place_chapter(document_id, |_, _, span| {
            to.checked_sub(1)
                .map(|to| span.start + to)
                .filter(|to| *to < span.end)
                .ok_or(Error::UnknownChapter(to))
        })
    }

    /// Puts a chapter before another one of its book, or at the end. A list can leave out the
    /// chapters whose file is missing, so a number would not say where.
    pub fn move_chapter_before(
        &self,
        document_id: Uuid,
        before: Option<Uuid>,
    ) -> Result<ChapterPlacement> {
        self.place_chapter(document_id, |chapters, index, span| {
            let Some(before) = before else {
                return Ok(span.end - 1);
            };
            let next = chapter_index(chapters, before)?;
            if !span.contains(&next) {
                return Err(Error::UnknownDocument(before));
            }
            // The chapters after the place it leaves move up.
            Ok(if index < next { next - 1 } else { next })
        })
    }

    fn place_chapter(
        &self,
        document_id: Uuid,
        place: impl FnOnce(&[Chapter], usize, &Range<usize>) -> Result<usize>,
    ) -> Result<ChapterPlacement> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let index = chapter_index(&manifest.chapters, document_id)?;
        let span = self.book_span(&manifest, &manifest.chapters[index].file_name);
        let destination = place(&manifest.chapters, index, &span)?;
        let moved = index != destination;
        if moved {
            let chapter = manifest.chapters.remove(index);
            manifest.chapters.insert(destination, chapter);
            self.write_manifest(&manifest)?;
        }
        Ok(ChapterPlacement::new(
            destination - span.start,
            &manifest.chapters[destination],
            moved,
        ))
    }

    pub fn rename_chapter(&self, document_id: Uuid, file_name: &str) -> Result<ChapterPlacement> {
        self.rename_or_adopt(document_id, file_name, false, None)
    }

    pub fn rename_chapter_bound(
        &self,
        binding: &RevisionBinding,
        expected_name: &str,
        file_name: &str,
    ) -> Result<ChapterPlacement> {
        self.rename_or_adopt(
            binding.document_id,
            file_name,
            false,
            Some((binding, expected_name)),
        )
    }

    pub fn set_scene_title(
        &self,
        binding: &RevisionBinding,
        scene_id: Uuid,
        expected: Option<&str>,
        title: Option<String>,
    ) -> Result<()> {
        if title.as_ref().is_some_and(|title| {
            title.is_empty()
                || title.len() > 512
                || title.trim() != title
                || title.chars().any(char::is_control)
        }) {
            return Err(Error::InvalidSceneTitle);
        }
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        self.recover_rename_locked()?;
        let mut manifest = self.manifest()?;
        let index = chapter_index(&manifest.chapters, binding.document_id)?;
        let chapter = &mut manifest.chapters[index];
        let revision = latest(chapter)?;
        self.require_title_binding(chapter, revision, binding)?;
        if !revision.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(revision.id));
        }
        if !revision.scenes.iter().any(|scene| scene.id == scene_id) {
            return Err(Error::InvalidCreationTarget);
        }
        let current = chapter.scene_titles.get(&scene_id).map(String::as_str);
        if current == title.as_deref() {
            return Ok(());
        }
        if current != expected {
            return Err(Error::ChapterOrSceneRenamed);
        }
        if let Some(title) = title {
            chapter.scene_titles.insert(scene_id, title);
        } else {
            chapter.scene_titles.remove(&scene_id);
        }
        self.write_manifest(&manifest)
    }

    fn require_title_binding(
        &self,
        chapter: &Chapter,
        revision: &crate::Revision,
        binding: &RevisionBinding,
    ) -> Result<()> {
        if revision.id != binding.revision_id || revision.sha256 != binding.sha256 {
            return Err(Error::StaleRevision {
                requested: binding.revision_id,
                current: revision.id,
            });
        }
        self.require_current(chapter, revision)
    }

    pub fn adopt_chapter_rename(
        &self,
        document_id: Uuid,
        file_name: &str,
    ) -> Result<ChapterPlacement> {
        self.rename_or_adopt(document_id, file_name, true, None)
    }

    pub fn recover_chapter_rename(&self) -> Result<Option<ChapterPlacement>> {
        let _lock = self.lock()?;
        self.recover_rename_locked()
    }

    fn rename_or_adopt(
        &self,
        document_id: Uuid,
        file_name: &str,
        adopt: bool,
        expected: Option<(&RevisionBinding, &str)>,
    ) -> Result<ChapterPlacement> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        if expected.is_some() {
            self.recover_rename_locked()?;
        }
        let mut manifest = self.manifest()?;
        let index = chapter_index(&manifest.chapters, document_id)?;
        let chapter = &manifest.chapters[index];
        let file_name = &self.sibling_name(&chapter.file_name, file_name)?;
        let ordinal = index - self.book_span(&manifest, file_name).start;
        if let Some((binding, expected_name)) = expected {
            self.require_title_binding(chapter, latest(chapter)?, binding)?;
            if chapter.file_name != expected_name && chapter.file_name != *file_name {
                return Err(Error::ChapterOrSceneRenamed);
            }
        }
        if chapter.file_name == *file_name {
            return Ok(ChapterPlacement::new(ordinal, chapter, false));
        }
        check_registered_name(&manifest.chapters, document_id, file_name)?;
        let old = self.manuscript_path(&chapter.file_name)?;
        let new = self.manuscript_path(file_name)?;
        let names = Spellings::read(&old, &new)?;
        if names.other_spelling {
            return Err(Error::ChapterNameInUse(file_name.to_owned()));
        }
        let revision = latest(chapter)?;
        if adopt {
            if names.old {
                return Err(Error::AdoptSourcePresent(chapter.file_name.clone()));
            }
            if !names.new || working_hash(&new)?.as_ref() != Some(&revision.sha256) {
                return Err(Error::AdoptContentMismatch(file_name.to_owned()));
            }
            manifest.chapters[index].file_name = file_name.to_owned();
            self.write_manifest(&manifest)?;
            return Ok(ChapterPlacement::new(
                ordinal,
                &manifest.chapters[index],
                true,
            ));
        }
        if !names.old {
            return Err(Error::RenameSourceMissing(chapter.file_name.clone()));
        }
        if names.destination_occupied(&old, &new)? {
            return Err(Error::ChapterNameInUse(file_name.to_owned()));
        }
        let working_sha256 = working_hash(&old)?
            .ok_or_else(|| Error::RenameSourceMissing(chapter.file_name.clone()))?;
        let pending = PendingRename {
            schema_version: SCHEMA_VERSION,
            transaction_id: Uuid::new_v4(),
            document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
            working_sha256,
            old_name: chapter.file_name.clone(),
            new_name: file_name.to_owned(),
        };
        let journal = self.path(RENAME_JOURNAL)?;
        let witness = self.rename_staging_path(pending.transaction_id, "link")?;
        write_json(&journal, &pending, false)?;
        storage::sync_parent(&journal)?;
        // Establish a second link before moving the original, both to verify
        // filesystem support and to check its identity during recovery.
        storage::at(&witness, fs::hard_link(&old, &witness))?;
        storage::sync_parent(&witness)?;
        self.recover_rename_locked()?
            .ok_or(Error::PendingRenameConflict(pending.transaction_id))
    }

    pub(super) fn has_rename_journal(&self) -> Result<bool> {
        Ok(storage::metadata(&self.path(RENAME_JOURNAL)?)?.is_some())
    }

    // Called with the project write lock held. Move the original to a private
    // path so a concurrent external replacement can never be silently unlinked.
    pub(super) fn recover_rename_locked(&self) -> Result<Option<ChapterPlacement>> {
        if self.current_book().is_some() {
            return self.whole().recover_rename_locked();
        }
        let journal = self.path(RENAME_JOURNAL)?;
        if storage::metadata(&journal)?.is_none() {
            return Ok(None);
        }
        if self.pending_manuscript_path()?.is_some() {
            return Err(Error::MultipleWriteJournals);
        }
        let pending: PendingRename =
            serde_json::from_slice(&storage::read(&journal, storage::MAX_METADATA_BYTES)?)?;
        check_version("pending chapter rename", pending.schema_version)?;
        let conflict = || Error::PendingRenameConflict(pending.transaction_id);
        if pending.old_name == pending.new_name {
            return Err(conflict());
        }
        let old = self.manuscript_path(&pending.old_name)?;
        let new = self.manuscript_path(&pending.new_name)?;
        let witness = self.rename_staging_path(pending.transaction_id, "link")?;
        let staged = self.rename_staging_path(pending.transaction_id, "md")?;
        let has_witness = storage::metadata(&witness)?.is_some();
        let has_stage = storage::metadata(&staged)?.is_some();
        let mut manifest = self.manifest()?;
        let index = chapter_index(&manifest.chapters, pending.document_id)?;
        let chapter = &manifest.chapters[index];
        let revision = latest(chapter)?;
        if revision.id != pending.revision_id || revision.sha256 != pending.revision_sha256 {
            return Err(conflict());
        }
        let names = Spellings::read(&old, &new)?;
        if chapter.file_name != pending.new_name {
            if chapter.file_name != pending.old_name {
                return Err(conflict());
            }
            check_registered_name(&manifest.chapters, pending.document_id, &pending.new_name)?;
            if !has_witness {
                if !has_stage && names.old && !names.new {
                    clear_journal(&journal)?;
                    return Ok(None);
                }
                return Err(conflict());
            }
            if !has_stage {
                if !names.old
                    || names.destination_occupied(&old, &new)?
                    || !same_file(&witness, &old)?
                    || working_hash(&witness)?.as_ref() != Some(&pending.working_sha256)
                {
                    return Err(conflict());
                }
                storage::sync_parent(&witness)?;
                storage::at(&old, fs::rename(&old, &staged))?;
                storage::sync_parent(&staged)?;
                storage::sync_parent(&old)?;
            } else if names.old {
                return Err(conflict());
            }

            if !same_file(&staged, &witness)?
                || working_hash(&staged)?.as_ref() != Some(&pending.working_sha256)
            {
                return Err(conflict());
            }
            if storage::metadata(&new)?.is_none() {
                storage::at(&new, fs::hard_link(&staged, &new))?;
            }
            let published = Spellings::read(&old, &new)?;
            if published.old
                || !published.new
                || published.other_spelling
                || !same_file(&new, &staged)?
                || working_hash(&new)?.as_ref() != Some(&pending.working_sha256)
            {
                return Err(conflict());
            }
            storage::sync_parent(&new)?;
            manifest.chapters[index].file_name = pending.new_name.clone();
            self.write_manifest(&manifest)?;
        }
        self.sync_manifests()?;
        for path in [&staged, &witness] {
            if storage::metadata(path)?.is_some() {
                if !Spellings::read(&old, &new)?.new || !same_file(path, &new)? {
                    return Err(conflict());
                }
                clear_journal(path)?;
            }
        }
        clear_journal(&journal)?;
        let ordinal = index - self.book_span(&manifest, &pending.new_name).start;
        Ok(Some(ChapterPlacement::new(
            ordinal,
            &manifest.chapters[index],
            true,
        )))
    }

    fn rename_staging_path(&self, id: Uuid, extension: &str) -> Result<PathBuf> {
        self.path(&format!(".narrative/rename-{id}.{extension}"))
    }
}

fn chapter_index(chapters: &[Chapter], id: Uuid) -> Result<usize> {
    chapters
        .iter()
        .position(|chapter| chapter.document_id == id)
        .ok_or(Error::UnknownDocument(id))
}

pub(super) fn check_registered_name(chapters: &[Chapter], id: Uuid, name: &str) -> Result<()> {
    let folded = name.to_lowercase();
    if chapters
        .iter()
        .any(|chapter| chapter.document_id != id && chapter.file_name.to_lowercase() == folded)
    {
        return Err(Error::ChapterNameInUse(name.to_owned()));
    }
    Ok(())
}

struct Spellings {
    old: bool,
    new: bool,
    other_spelling: bool,
}

impl Spellings {
    fn read(old: &Path, new: &Path) -> Result<Self> {
        let directory = old.parent().expect("manuscript path has a parent");
        let mut names = Self {
            old: false,
            new: false,
            other_spelling: false,
        };
        let folded_target = new
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_lowercase();
        for entry in storage::at(directory, fs::read_dir(directory))? {
            let name = storage::at(directory, entry)?.file_name();
            if old.file_name() == Some(&name) {
                names.old = true;
            } else if new.file_name() == Some(&name) {
                names.new = true;
            } else if name
                .to_str()
                .is_some_and(|name| name.to_lowercase() == folded_target)
            {
                names.other_spelling = true;
            }
        }
        Ok(names)
    }

    fn destination_occupied(&self, old: &Path, new: &Path) -> Result<bool> {
        Ok(self.new
            || self.other_spelling
            || (storage::metadata(new)?.is_some() && (!self.old || !same_file(old, new)?)))
    }
}

pub(super) fn same_file(left: &Path, right: &Path) -> Result<bool> {
    storage::at(left, same_file::is_same_file(left, right))
}
