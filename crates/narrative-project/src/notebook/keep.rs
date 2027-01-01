//! What saves the author from a loss: earlier texts of a note, the bin, and texts not saved yet.

use super::{NOTE_TITLE_BYTES, NOTEBOOK, Note, NoteRef, NotebookError, StoredNote, now};
use crate::{
    Error, Project, Result, SCHEMA_VERSION, at, json_bytes, merge::names_in,
    notebook::MAX_NOTE_BYTES, storage,
};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{Duration, UNIX_EPOCH},
};
use uuid::Uuid;

const HISTORY: &str = ".narrative/notebook-history";
pub(crate) const BIN: &str = ".narrative/notebook-trash";
const DRAFTS: &str = ".narrative/notebook-drafts";
/// The earlier texts kept for each note, the last ones.
const MOST_VERSIONS: usize = 100;
/// A text left alone this long is one the author may want back.
const PAUSE: Duration = Duration::from_secs(5 * 60);
/// While the author writes without a pause, a text is kept this often.
const STRIDE: Duration = Duration::from_secs(10 * 60);
/// A text not saved is kept even when it is too long to be saved.
const MAX_DRAFT_BYTES: u64 = 32 * 1024 * 1024;

/// An earlier text of a note.
#[derive(Clone, Debug, Serialize)]
pub struct NoteVersion {
    /// The number of the save that wrote it.
    pub revision: u64,
    pub modified_at_unix_ms: u64,
    pub title: Option<String>,
    pub bytes: usize,
}

/// A text that was typed and never saved.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnsavedNote {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub id: Uuid,
    /// The state of the note it was typed over. None for a note that was never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ContentHash>,
    pub kept_at_unix_ms: u64,
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
}

impl Project {
    fn history_folder(&self, id: Uuid) -> Result<PathBuf> {
        self.path(&format!("{HISTORY}/{id}"))
    }

    fn version_path(&self, id: Uuid, revision: u64) -> Result<PathBuf> {
        self.checked_file_path(&format!("{HISTORY}/{id}/{revision:010}.json"))
    }

    /// The numbers of the texts kept, the last one first.
    fn versions(&self, id: Uuid) -> Result<Vec<u64>> {
        let mut versions: Vec<u64> = names_in(&self.history_folder(id)?)?
            .iter()
            .filter_map(|name| name.strip_suffix(".json")?.parse().ok())
            .collect();
        versions.sort_unstable_by(|left, right| right.cmp(left));
        Ok(versions)
    }

    /// Keeps the text a save is about to replace, when it is one the author may want back: the
    /// last before a pause, one in ten minutes of writing, or one that loses a lot at once.
    /// The caller holds the lock.
    pub(super) fn keep_version(&self, known: &StoredNote, next: &Note, always: bool) -> Result<()> {
        let note = &known.note;
        if note.title == next.title && note.body == next.body {
            return Ok(());
        }
        let versions = self.versions(note.id)?;
        // When the last text was kept, and not when it was written: what is written after a long
        // pause would otherwise be kept at each save.
        let last = match versions.first() {
            Some(revision) => {
                let path = self.version_path(note.id, *revision)?;
                let kept = storage::metadata(&path)?.and_then(|file| file.modified().ok());
                kept.and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |at| at.as_millis() as u64)
            }
            None => note.created_at_unix_ms,
        };
        let now = now();
        let since = |then: u64| Duration::from_millis(now.saturating_sub(then));
        let shrinks = note.body.len() > 400 && next.body.len() * 3 < note.body.len() * 2;
        if !always && !shrinks && since(note.modified_at_unix_ms) < PAUSE && since(last) < STRIDE {
            return Ok(());
        }
        if versions.contains(&note.revision) {
            return Ok(());
        }
        self.update_gitignore()?;
        storage::mkdir(&self.path(HISTORY)?)?;
        storage::mkdir(&self.history_folder(note.id)?)?;
        let path = self.version_path(note.id, note.revision)?;
        storage::write(&path, &json_bytes(note)?, false)?;
        storage::sync_parent(&path)?;
        for old in versions.iter().skip(MOST_VERSIONS - 1) {
            let path = self.version_path(note.id, *old)?;
            at(&path, fs::remove_file(&path))?;
        }
        Ok(())
    }

    /// The earlier texts of a note, the last one first. One that cannot be read is left out.
    pub fn note_versions(&self, id: Uuid) -> Result<Vec<NoteVersion>> {
        let versions = self.versions(id)?;
        let read = |revision| {
            let note = self.version(id, revision).ok()?.note;
            Some(NoteVersion {
                revision,
                modified_at_unix_ms: note.modified_at_unix_ms,
                bytes: note.body.len(),
                title: note.title,
            })
        };
        Ok(versions.into_iter().filter_map(read).collect())
    }

    /// One earlier text, whole.
    pub fn note_version(&self, id: Uuid, revision: u64) -> Result<Note> {
        Ok(self.version(id, revision)?.note)
    }

    fn version(&self, id: Uuid, revision: u64) -> Result<StoredNote> {
        let path = self.version_path(id, revision)?;
        if storage::metadata(&path)?.is_none() {
            return Err(NotebookError::UnknownVersion.into());
        }
        self.read_note(id, &path)
    }

    /// Brings back the title and the text of an earlier version, as a new save. Who may read the
    /// note, its state and its place stay as they are now.
    pub fn restore_note_version(&self, expected: &NoteRef, revision: u64) -> Result<StoredNote> {
        let _lock = self.lock()?;
        let (path, known) = self.expect_note(expected)?;
        let old = self.version(expected.id, revision)?.note;
        let mut note = known.note.clone();
        note.title = old.title;
        note.body = old.body;
        if note == known.note {
            return Ok(known);
        }
        self.keep_version(&known, &note, true)?;
        self.replace_note(note, &path)
    }

    /// Puts a note in the bin. Nothing that lists, searches, sends or exports notes looks there,
    /// and neither does an earlier version of Plume.
    pub fn bin_note(&self, expected: &NoteRef) -> Result<()> {
        let _lock = self.lock()?;
        let (path, _) = self.expect_note(expected)?;
        self.update_gitignore()?;
        storage::mkdir(&self.path(BIN)?)?;
        let to = self.binned_path(expected.id)?;
        if storage::metadata(&to)?.is_some() {
            return Err(NotebookError::AlreadyThere.into());
        }
        storage::rename(&path, &to)?;
        storage::sync_parent(&path)?;
        storage::sync_parent(&to)
    }

    fn binned_path(&self, id: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&format!("{BIN}/{id}.json"))
    }

    /// The notes in the bin, the last changed first.
    pub fn binned_notes(&self) -> Result<Vec<StoredNote>> {
        let (notes, _) = self.kept_notes(BIN)?;
        Ok(notes.iter().map(|kept| kept.stored.clone()).collect())
    }

    fn expect_binned(&self, expected: &NoteRef) -> Result<(PathBuf, StoredNote)> {
        let path = self.binned_path(expected.id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(NotebookError::Unknown.into());
        }
        let known = self.read_note(expected.id, &path)?;
        if known.sha256 != expected.sha256 {
            return Err(NotebookError::Changed.into());
        }
        Ok((path, known))
    }

    /// Takes a note out of the bin, the same note with the same permissions.
    pub fn unbin_note(&self, expected: &NoteRef) -> Result<StoredNote> {
        let _lock = self.lock()?;
        let (path, known) = self.expect_binned(expected)?;
        storage::mkdir(&self.path(NOTEBOOK)?)?;
        let to = self.note_path(expected.id)?;
        if storage::metadata(&to)?.is_some() {
            return Err(NotebookError::AlreadyThere.into());
        }
        storage::rename(&path, &to)?;
        storage::sync_parent(&path)?;
        storage::sync_parent(&to)?;
        Ok(known)
    }

    /// Removes a note in the bin for good, with its earlier texts and what was not saved of it.
    pub fn forget_note(&self, expected: &NoteRef) -> Result<()> {
        let _lock = self.lock()?;
        let (path, known) = self.expect_binned(expected)?;
        // The note goes last: what stops halfway can be asked again.
        self.forget_traces(&known.note)?;
        at(&path, fs::remove_file(&path))?;
        storage::sync_parent(&path)
    }

    /// The caller holds the lock.
    pub(super) fn forget_traces(&self, note: &Note) -> Result<()> {
        for revision in self.versions(note.id)? {
            let path = self.version_path(note.id, revision)?;
            at(&path, fs::remove_file(&path))?;
        }
        let folder = self.history_folder(note.id)?;
        if storage::metadata(&folder)?.is_some() {
            // One that holds something else stays.
            let _ = fs::remove_dir(&folder);
        }
        self.drop_unsaved(note.id)?;
        self.forget_shelf(note)
    }

    fn unsaved_path(&self, id: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&format!("{DRAFTS}/{id}.json"))
    }

    /// Keeps a text that is not saved, for the day Plume stops before it is. It is never a note:
    /// nothing else reads it.
    pub fn keep_unsaved_note(
        &self,
        id: Uuid,
        base: Option<ContentHash>,
        title: Option<String>,
        body: String,
    ) -> Result<()> {
        let _lock = self.lock()?;
        let draft = UnsavedNote {
            schema_version: SCHEMA_VERSION,
            project_id: self.config.project_id,
            id,
            base,
            kept_at_unix_ms: now(),
            title: title.filter(|title| title.len() <= 4 * NOTE_TITLE_BYTES),
            body,
        };
        let bytes = json_bytes(&draft)?;
        if bytes.len() as u64 > MAX_DRAFT_BYTES {
            return Err(NotebookError::InvalidText.into());
        }
        self.update_gitignore()?;
        storage::mkdir(&self.path(DRAFTS)?)?;
        let path = self.unsaved_path(id)?;
        let exists = storage::metadata(&path)?.is_some();
        storage::write(&path, &bytes, exists)
    }

    /// The texts that were never saved, the last one first. One a note already says is dropped.
    pub fn unsaved_notes(&self) -> Result<Vec<UnsavedNote>> {
        let mut drafts = Vec::new();
        for name in names_in(&self.path(DRAFTS)?)? {
            let id = name.strip_suffix(".json").and_then(|id| id.parse().ok());
            let Some(id) = id else { continue };
            let bytes = storage::read(&self.unsaved_path(id)?, MAX_DRAFT_BYTES)?;
            let Ok(draft) = serde_json::from_slice::<UnsavedNote>(&bytes) else {
                continue;
            };
            if draft.id == id && draft.project_id == self.config.project_id {
                drafts.push(draft);
            }
        }
        drafts.retain(|draft| {
            self.note(draft.id).map_or(true, |known| {
                known.note.body != draft.body || known.note.title != draft.title
            })
        });
        drafts.sort_by_key(|draft| std::cmp::Reverse(draft.kept_at_unix_ms));
        Ok(drafts)
    }

    pub fn drop_unsaved_note(&self, id: Uuid) -> Result<()> {
        let _lock = self.lock()?;
        self.drop_unsaved(id)
    }

    /// The caller holds the lock.
    pub(super) fn drop_unsaved(&self, id: Uuid) -> Result<()> {
        let path = self.unsaved_path(id)?;
        if storage::metadata(&path)?.is_some() {
            at(&path, fs::remove_file(&path))?;
        }
        Ok(())
    }

    /// Copies the bin and the earlier texts of an imported book. What was never saved stays there.
    pub(super) fn absorb_kept_notes(
        &self,
        source: &Self,
        places: &HashMap<Option<Uuid>, Uuid>,
    ) -> Result<()> {
        for stored in source.binned_notes()? {
            let note = self.moved_note(stored.note, places);
            storage::mkdir(&self.path(BIN)?)?;
            self.write_note(note.clone(), &self.binned_path(note.id)?, false)?;
        }
        for name in names_in(&source.path(HISTORY)?)? {
            let Ok(id) = name.parse::<Uuid>() else {
                continue;
            };
            for revision in source.versions(id)? {
                let Ok(version) = source.version(id, revision) else {
                    continue;
                };
                storage::mkdir(&self.path(HISTORY)?)?;
                storage::mkdir(&self.history_folder(id)?)?;
                let note = self.moved_note(version.note, places);
                self.write_note(note, &self.version_path(id, revision)?, false)?;
            }
        }
        Ok(())
    }

    /// Whether a note is in the notebook or in the bin.
    pub(super) fn has_note(&self, id: Uuid) -> Result<bool> {
        Ok(storage::metadata(&self.note_path(id)?)?.is_some()
            || storage::metadata(&self.binned_path(id)?)?.is_some())
    }

    /// Writes the next state of a note that is there. The caller holds the lock.
    pub(super) fn replace_note(
        &self,
        mut note: Note,
        path: &std::path::Path,
    ) -> Result<StoredNote> {
        note.revision += 1;
        note.modified_at_unix_ms = now().max(note.modified_at_unix_ms);
        let stored = self.write_note(note, path, true)?;
        // The text is safe: a copy that stays would only be offered once more.
        let _ = self.drop_unsaved(stored.note.id);
        Ok(stored)
    }
}

const _: () = assert!(MAX_DRAFT_BYTES > MAX_NOTE_BYTES);

/// An error that leaves the note as it was.
pub(super) fn is_notebook_error(error: &Error) -> bool {
    matches!(error, Error::Notebook(_))
}
