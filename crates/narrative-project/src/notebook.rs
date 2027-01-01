//! The author's notebook: notes about the book that are not part of it.
//!
//! Each note is one JSON file named after its ID. The manuscript, its history and the Story Bible
//! never read them. A file that cannot be read is listed by its name and never written again.

mod place;

pub use place::{NoteAnchor, NotePlace, NoteScene, NoteSpot};

use crate::{
    Error, Manifest, Project, RangeBuffer, Result, SCHEMA_VERSION, json_bytes, merge::names_in,
    storage,
};
use narrative_core::{ByteRange, ContentHash};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(crate) const NOTEBOOK: &str = ".narrative/notebook";
pub const NOTE_TITLE_BYTES: usize = 512;
pub const NOTE_BODY_BYTES: usize = 64 * 1024;
/// What the whole notebook allows.
const SETTINGS: &str = ".narrative/notebook-settings.json";
/// A note with its passage and what stands around it stays far under this.
const MAX_NOTE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum NotebookError {
    #[error("write something in the note before saving it")]
    Empty,
    #[error("the title of a note is a single line of up to 512 bytes, and its text at most 64 KB")]
    InvalidText,
    #[error("the note changed since it was opened; both texts are kept")]
    Changed,
    #[error("the note does not exist any more")]
    Unknown,
    #[error("this note cannot be read; its file was left as it is")]
    Unreadable,
    #[error("the place chosen for this note is not in the project any more")]
    UnknownScope,
    #[error("select the passage of the note first")]
    NoPassage,
    #[error(
        "a note about a passage stays within one scene; choose a shorter passage or the chapter"
    )]
    SeveralScenes,
    #[error("the passage is too long for a note; choose a shorter one or the chapter")]
    LongPassage,
    #[error("this setting for the AI is not known to this version of Plume")]
    UnknownPolicy,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    #[default]
    Note,
    Idea,
    Intention,
    Instruction,
    Todo,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteState {
    #[default]
    Open,
    Done,
    Archived,
}

/// Who may read a note besides the author. A value this version does not know forbids it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "String", into = "String")]
pub enum NoteAi {
    #[default]
    OnRequest,
    /// Plume may add it to a request by itself, in a project that allows it. An older version does
    /// not know the word, and forbids the note.
    Automatic,
    Private,
    Unknown(String),
}

impl From<String> for NoteAi {
    fn from(value: String) -> Self {
        match value.as_str() {
            "on_request" => Self::OnRequest,
            "automatic" => Self::Automatic,
            "private" => Self::Private,
            _ => Self::Unknown(value),
        }
    }
}

impl From<NoteAi> for String {
    fn from(policy: NoteAi) -> Self {
        match policy {
            NoteAi::OnRequest => "on_request".into(),
            NoteAi::Automatic => "automatic".into(),
            NoteAi::Private => "private".into(),
            NoteAi::Unknown(value) => value,
        }
    }
}

/// What a note is about, by the IDs of the project and never by a name or a number.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteScope {
    Free,
    /// No ID stands for the only book of a project.
    Book {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<Uuid>,
    },
    Chapter {
        document_id: Uuid,
    },
    Scene {
        document_id: Uuid,
        scene_id: Uuid,
    },
    Passage {
        anchor: NoteAnchor,
    },
}

impl NoteScope {
    pub fn document_id(&self) -> Option<Uuid> {
        match self {
            Self::Free | Self::Book { .. } => None,
            Self::Chapter { document_id } | Self::Scene { document_id, .. } => Some(*document_id),
            Self::Passage { anchor } => Some(anchor.saved.document_id),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub id: Uuid,
    /// Counts the saves of this note.
    pub revision: u64,
    pub created_at_unix_ms: u64,
    pub modified_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Markdown.
    pub body: String,
    pub kind: NoteKind,
    pub state: NoteState,
    /// Tells of something the reader must not learn yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reveal: bool,
    pub ai: NoteAi,
    pub scope: NoteScope,
    /// The first passage the note was about, once it is about another one or about none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NoteAnchor>,
}

/// One exact state of a note.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoteRef {
    pub id: Uuid,
    pub sha256: ContentHash,
}

#[derive(Clone, Debug, Serialize)]
pub struct StoredNote {
    #[serde(flatten)]
    pub note: Note,
    pub sha256: ContentHash,
}

impl StoredNote {
    pub fn reference(&self) -> NoteRef {
        NoteRef {
            id: self.note.id,
            sha256: self.sha256.clone(),
        }
    }
}

/// What the author wrote. The project adds the rest.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteDraft {
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
    #[serde(default)]
    pub kind: NoteKind,
    #[serde(default)]
    pub state: NoteState,
    #[serde(default)]
    pub reveal: bool,
    #[serde(default)]
    pub ai: NoteAi,
    /// None leaves a note where it is, even when that place is gone.
    #[serde(default)]
    pub scope: Option<NoteScopeDraft>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteScopeDraft {
    Free,
    Book {
        #[serde(default)]
        book_id: Option<Uuid>,
    },
    Chapter {
        document_id: Uuid,
    },
    Scene {
        document_id: Uuid,
        scene_id: Uuid,
    },
    Passage {
        buffer: RangeBuffer,
        selection_utf16: ByteRange,
    },
}

#[derive(Debug, Serialize)]
pub struct NoteView {
    #[serde(flatten)]
    pub stored: StoredNote,
    pub place: NotePlace,
}

#[derive(Debug, Default, Serialize)]
pub struct Notebook {
    pub notes: Vec<NoteView>,
    /// The names of the files that could not be read.
    pub unreadable: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotebookSettings {
    /// Lets a request get the notes that allow it without the author attaching them.
    pub automatic_notes: bool,
}

impl Project {
    /// A file that is missing or cannot be read allows nothing.
    pub fn notebook_settings(&self) -> Result<NotebookSettings> {
        let path = self.path(SETTINGS)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(NotebookSettings::default());
        }
        let bytes = storage::read(&path, MAX_NOTE_BYTES)?;
        Ok(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    pub fn save_notebook_settings(&self, settings: NotebookSettings) -> Result<()> {
        let _lock = self.lock()?;
        self.update_gitignore()?;
        let path = self.path(SETTINGS)?;
        let exists = storage::metadata(&path)?.is_some();
        storage::write(&path, &json_bytes(&settings)?, exists)
    }

    /// Every note, the last changed first, with its place in the recorded text.
    pub fn notebook(&self) -> Result<Notebook> {
        let (notes, unreadable) = self.stored_notes()?;
        if notes.is_empty() {
            return Ok(Notebook {
                notes: Vec::new(),
                unreadable,
            });
        }
        let manifest = self.whole().manifest()?;
        let mut places = place::Places::new(self, &manifest);
        let notes = notes
            .into_iter()
            .map(|stored| {
                Ok(NoteView {
                    place: places.of(&stored.note.scope)?,
                    stored,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Notebook { notes, unreadable })
    }

    /// Where the notes about passages of an open chapter stand in the text of the editor, saved
    /// or not.
    pub fn place_notes(&self, buffer: &RangeBuffer) -> Result<HashMap<Uuid, NotePlace>> {
        let document_id = buffer.saved.document_id;
        let (notes, _) = self.stored_notes()?;
        let anchors: Vec<_> = notes
            .iter()
            .filter_map(|stored| match &stored.note.scope {
                NoteScope::Passage { anchor } if anchor.saved.document_id == document_id => {
                    Some((stored.note.id, anchor))
                }
                _ => None,
            })
            .collect();
        if anchors.is_empty() {
            return Ok(HashMap::new());
        }
        let manifest = self.whole().manifest()?;
        place::in_buffer(self, &manifest, buffer, &anchors)
    }

    /// The passage a selection stands for. Nothing is written.
    pub fn note_passage(
        &self,
        buffer: &RangeBuffer,
        selection_utf16: ByteRange,
    ) -> Result<NoteAnchor> {
        let manifest = self.whole().manifest()?;
        let Some((chapter, true)) = find_chapter(&manifest, buffer.saved.document_id) else {
            return Err(NotebookError::UnknownScope.into());
        };
        place::anchor(self, chapter, buffer, selection_utf16)
    }

    pub fn note(&self, id: Uuid) -> Result<StoredNote> {
        let path = self.note_path(id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(NotebookError::Unknown.into());
        }
        self.read_note(id, &path)
    }

    /// Saves a new note under an ID its author's window chose, so that a repeated request does
    /// not write it twice.
    pub fn create_note(&self, id: Uuid, draft: NoteDraft) -> Result<StoredNote> {
        let _lock = self.lock()?;
        let path = self.note_path(id)?;
        let now = now();
        let mut note = Note {
            schema_version: SCHEMA_VERSION,
            project_id: self.config.project_id,
            id,
            revision: 1,
            created_at_unix_ms: now,
            modified_at_unix_ms: now,
            title: None,
            body: String::new(),
            kind: NoteKind::default(),
            state: NoteState::default(),
            reveal: false,
            ai: NoteAi::default(),
            scope: NoteScope::Free,
            origin: None,
        };
        self.fill_note(&mut note, draft)?;
        if storage::metadata(&path)?.is_some() {
            let known = self.read_note(id, &path)?;
            note.created_at_unix_ms = known.note.created_at_unix_ms;
            note.modified_at_unix_ms = known.note.modified_at_unix_ms;
            return if note == known.note {
                Ok(known)
            } else {
                Err(NotebookError::Changed.into())
            };
        }
        self.update_gitignore()?;
        storage::mkdir(&self.path(NOTEBOOK)?)?;
        self.write_note(note, &path, false)
    }

    pub fn update_note(&self, expected: &NoteRef, draft: NoteDraft) -> Result<StoredNote> {
        let _lock = self.lock()?;
        let (path, known) = self.expect_note(expected)?;
        let mut note = known.note.clone();
        self.fill_note(&mut note, draft)?;
        if note == known.note {
            return Ok(known);
        }
        note.revision += 1;
        note.modified_at_unix_ms = now().max(note.modified_at_unix_ms);
        self.write_note(note, &path, true)
    }

    /// Removes a note for good.
    pub fn delete_note(&self, expected: &NoteRef) -> Result<()> {
        let _lock = self.lock()?;
        let (path, _) = self.expect_note(expected)?;
        storage::at(&path, fs::remove_file(&path))?;
        storage::sync_parent(&path)
    }

    fn expect_note(&self, expected: &NoteRef) -> Result<(PathBuf, StoredNote)> {
        let path = self.note_path(expected.id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(NotebookError::Unknown.into());
        }
        let known = self.read_note(expected.id, &path)?;
        if known.sha256 != expected.sha256 {
            return Err(NotebookError::Changed.into());
        }
        Ok((path, known))
    }

    fn fill_note(&self, note: &mut Note, draft: NoteDraft) -> Result<()> {
        let title = draft.title.as_deref().map(str::trim).unwrap_or_default();
        if title.is_empty() && draft.body.trim().is_empty() {
            return Err(NotebookError::Empty.into());
        }
        if title.len() > NOTE_TITLE_BYTES
            || title.chars().any(char::is_control)
            || draft.body.len() > NOTE_BODY_BYTES
            || draft.body.contains('\0')
        {
            return Err(NotebookError::InvalidText.into());
        }
        if matches!(draft.ai, NoteAi::Unknown(_)) && draft.ai != note.ai {
            return Err(NotebookError::UnknownPolicy.into());
        }
        if let Some(scope) = draft.scope {
            let scope = self.note_scope(scope)?;
            if scope != note.scope
                && let NoteScope::Passage { anchor } = std::mem::replace(&mut note.scope, scope)
            {
                note.origin.get_or_insert(anchor);
            }
        }
        note.title = (!title.is_empty()).then(|| title.to_owned());
        note.body = draft.body;
        note.kind = draft.kind;
        note.state = draft.state;
        note.reveal = draft.reveal;
        note.ai = draft.ai;
        Ok(())
    }

    fn note_scope(&self, draft: NoteScopeDraft) -> Result<NoteScope> {
        let chapter = |document_id| -> Result<crate::Chapter> {
            let manifest = self.whole().manifest()?;
            let mut chapters = manifest.chapters.into_iter();
            chapters
                .find(|chapter| chapter.document_id == document_id)
                .ok_or_else(|| NotebookError::UnknownScope.into())
        };
        Ok(match draft {
            NoteScopeDraft::Free => NoteScope::Free,
            NoteScopeDraft::Book { book_id } => {
                let books = self.books();
                let known = match book_id {
                    Some(id) => books.iter().any(|book| book.id == id),
                    None => books.is_empty(),
                };
                if !known {
                    return Err(NotebookError::UnknownScope.into());
                }
                NoteScope::Book { book_id }
            }
            NoteScopeDraft::Chapter { document_id } => {
                chapter(document_id)?;
                NoteScope::Chapter { document_id }
            }
            NoteScopeDraft::Scene {
                document_id,
                scene_id,
            } => {
                let chapter = chapter(document_id)?;
                let mut scenes = chapter.latest().into_iter().flat_map(|last| &last.scenes);
                if !scenes.any(|scene| scene.id == scene_id) {
                    return Err(NotebookError::UnknownScope.into());
                }
                NoteScope::Scene {
                    document_id,
                    scene_id,
                }
            }
            NoteScopeDraft::Passage {
                buffer,
                selection_utf16,
            } => NoteScope::Passage {
                anchor: self.note_passage(&buffer, selection_utf16)?,
            },
        })
    }

    /// The readable notes, the last changed first, and the names of the other files.
    fn stored_notes(&self) -> Result<(Vec<StoredNote>, Vec<String>)> {
        let mut notes = Vec::new();
        let mut unreadable = Vec::new();
        for name in names_in(&self.path(NOTEBOOK)?)? {
            let Some(stem) = name.strip_suffix(".json") else {
                continue;
            };
            let stored = stem
                .parse()
                .ok()
                .and_then(|id| self.read_note(id, &self.note_path(id).ok()?).ok());
            match stored {
                Some(stored) => notes.push(stored),
                None => unreadable.push(name),
            }
        }
        notes.sort_by_key(|stored| {
            (
                std::cmp::Reverse(stored.note.modified_at_unix_ms),
                stored.note.id,
            )
        });
        Ok((notes, unreadable))
    }

    fn note_path(&self, id: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&format!("{NOTEBOOK}/{id}.json"))
    }

    /// What a reader of JSON says can quote the note, and errors are kept in a journal.
    fn read_note(&self, id: Uuid, path: &std::path::Path) -> Result<StoredNote> {
        let bytes = storage::read(path, MAX_NOTE_BYTES)?;
        let note = serde_json::from_slice::<Note>(&bytes)
            .ok()
            .filter(|note| {
                note.schema_version == SCHEMA_VERSION
                    && note.id == id
                    && note.project_id == self.config.project_id
            })
            .ok_or(NotebookError::Unreadable)?;
        Ok(StoredNote {
            note,
            sha256: ContentHash::of(&bytes),
        })
    }

    fn write_note(&self, note: Note, path: &std::path::Path, replace: bool) -> Result<StoredNote> {
        let bytes = json_bytes(&note)?;
        if bytes.len() as u64 > MAX_NOTE_BYTES {
            return Err(NotebookError::InvalidText.into());
        }
        storage::write(path, &bytes, replace)?;
        storage::sync_parent(path)?;
        Ok(StoredNote {
            note,
            sha256: ContentHash::of(&bytes),
        })
    }

    /// Copies the notes of an imported book. `places` gives the new ID of each of its books. A
    /// file that cannot be read is copied as it is.
    pub(crate) fn absorb_notes(
        &self,
        source: &Self,
        places: &HashMap<Option<Uuid>, Uuid>,
    ) -> Result<()> {
        for name in names_in(&source.path(NOTEBOOK)?)? {
            let Some(id) = name
                .strip_suffix(".json")
                .and_then(|stem| stem.parse::<Uuid>().ok())
            else {
                continue;
            };
            let from = source.note_path(id)?;
            let to = self.note_path(id)?;
            storage::mkdir(&self.path(NOTEBOOK)?)?;
            match source.read_note(id, &from) {
                Ok(StoredNote { mut note, .. }) => {
                    note.project_id = self.config.project_id;
                    if let NoteScope::Book { book_id } = &mut note.scope
                        && let Some(new) = places.get(book_id)
                    {
                        *book_id = Some(*new);
                    }
                    self.write_note(note, &to, false)?;
                }
                Err(Error::Notebook(_)) => {
                    storage::write(
                        &to,
                        &storage::read(&from, crate::MAX_METADATA_BYTES)?,
                        false,
                    )?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Gives the notes about the only book the ID it gets in a saga. The caller holds the lock.
    pub(crate) fn name_book_in_notes(&self, book: Uuid) -> Result<()> {
        let (notes, _) = self.stored_notes()?;
        for StoredNote { mut note, .. } in notes {
            if note.scope == (NoteScope::Book { book_id: None }) {
                note.scope = NoteScope::Book {
                    book_id: Some(book),
                };
                let path = self.note_path(note.id)?;
                self.write_note(note, &path, true)?;
            }
        }
        Ok(())
    }

    pub(crate) fn note_count(&self) -> Result<usize> {
        let names = names_in(&self.path(NOTEBOOK)?)?;
        Ok(names.iter().filter(|name| name.ends_with(".json")).count())
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The chapter with this ID, and whether it still is part of the book.
fn find_chapter(manifest: &Manifest, document_id: Uuid) -> Option<(&crate::Chapter, bool)> {
    let is_it = |chapter: &&crate::Chapter| chapter.document_id == document_id;
    let present = manifest.chapters.iter().find(is_it);
    present
        .map(|chapter| (chapter, true))
        .or_else(|| Some((manifest.archived_chapters.iter().find(is_it)?, false)))
}
