//! The author's notebook as the app asks for it. None of this needs or reaches a model.

use crate::{Editor, Result, library};
use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    Error as ProjectError, RangeBuffer,
    library::{Document, DocumentText},
    notebook::{
        FoundNote, Note, NoteAnchor, NoteChange, NoteDraft, NotePlace, NoteRef, NoteVersion,
        NoteView, NotebookError, ShelfChange, Shelves, StoredNote, UnsavedNote,
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum NotebookRequest {
    /// Every note. Without `whole`, a long text is cut after its beginning.
    List {
        #[serde(default)]
        whole: bool,
    },
    /// One note with its whole text.
    Open {
        id: Uuid,
    },
    /// The notes that have these words, wherever they are in a long text.
    Find {
        words: String,
    },
    /// Where the passages of the open chapter stand in the text as it is typed.
    Place {
        buffer: RangeBuffer,
    },
    /// The exact passage a note would be about. Nothing is written.
    Passage {
        buffer: RangeBuffer,
        selection_utf16: ByteRange,
    },
    Create {
        id: Uuid,
        draft: NoteDraft,
    },
    Update {
        expected: NoteRef,
        draft: NoteDraft,
    },
    /// Changes what is said of a note, and not its text.
    Amend {
        expected: NoteRef,
        change: NoteChange,
    },
    Delete {
        expected: NoteRef,
    },
    Arrange {
        changes: Vec<ShelfChange>,
    },
    /// Puts a note in the bin.
    Bin {
        expected: NoteRef,
    },
    Binned,
    Unbin {
        expected: NoteRef,
    },
    /// Removes a note of the bin for good.
    Forget {
        expected: NoteRef,
    },
    Versions {
        id: Uuid,
    },
    Version {
        id: Uuid,
        revision: u64,
    },
    RestoreVersion {
        expected: NoteRef,
        revision: u64,
    },
    /// Keeps a text that is not saved yet, in case Plume stops.
    KeepUnsaved {
        id: Uuid,
        #[serde(default)]
        base: Option<ContentHash>,
        #[serde(default)]
        title: Option<String>,
        body: String,
    },
    DropUnsaved {
        id: Uuid,
    },
    /// The documents the author keeps beside the book.
    References,
    /// The text read from a document.
    Reference {
        id: Uuid,
        sha256: ContentHash,
    },
    RemoveReference {
        id: Uuid,
        sha256: ContentHash,
    },
}

/// A list shows the beginning of a text. Opening the note gives the rest.
const LISTED_BYTES: usize = 4 * 1024;

#[derive(Debug, Serialize)]
pub struct ListedNote {
    #[serde(flatten)]
    pub view: NoteView,
    /// The size of the whole text.
    pub bytes: usize,
    /// Whether `body` is only the beginning.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

impl ListedNote {
    fn new(mut view: NoteView, whole: bool) -> Self {
        let body = &mut view.stored.note.body;
        let bytes = body.len();
        let cut = !whole && bytes > LISTED_BYTES;
        if cut {
            let mut end = LISTED_BYTES;
            while !body.is_char_boundary(end) {
                end -= 1;
            }
            body.truncate(end);
        }
        Self { view, bytes, cut }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum NotebookResponse {
    Notebook {
        notes: Vec<ListedNote>,
        /// The names of the files that could not be read.
        unreadable: Vec<String>,
        /// None when the file of the folders cannot be read. It is left as it is.
        shelves: Option<Shelves>,
        /// What was typed and never saved.
        unsaved: Vec<UnsavedNote>,
        binned: usize,
    },
    Note {
        note: Box<StoredNote>,
    },
    Found {
        found: Vec<FoundNote>,
    },
    Arranged {
        shelves: Shelves,
    },
    Binned {
        notes: Vec<StoredNote>,
    },
    Versions {
        versions: Vec<NoteVersion>,
    },
    Version {
        note: Box<Note>,
    },
    Kept,
    References {
        documents: Vec<Document>,
        unreadable: Vec<String>,
    },
    Reference {
        document: Box<Document>,
        text: DocumentText,
    },
    Places {
        places: HashMap<Uuid, NotePlace>,
    },
    Passage {
        anchor: NoteAnchor,
    },
    /// The selection goes over the end of a scene.
    SeveralScenes,
    Saved {
        note: Box<StoredNote>,
    },
    Deleted,
    /// Another state of the note is on the disk, or none. The text of the author was not written.
    Changed {
        note: Option<Box<StoredNote>>,
    },
}

impl Editor {
    /// Keeps a copy of a file beside the book. Nothing of it goes in a note or a chapter.
    pub fn add_reference(&self, path: &Path) -> Result<Document> {
        library::add(&self.project().reopen()?, path)
    }

    pub fn notebook(&self, request: NotebookRequest) -> Result<NotebookResponse> {
        let project = self.project().reopen()?;
        let changed = |id| -> Result<_> {
            match project.note(id) {
                Ok(note) => Ok(NotebookResponse::Changed {
                    note: Some(Box::new(note)),
                }),
                Err(ProjectError::Notebook(NotebookError::Unknown)) => {
                    Ok(NotebookResponse::Changed { note: None })
                }
                Err(error) => Err(error.into()),
            }
        };
        let saved = |id, result| match result {
            Ok(note) => Ok(NotebookResponse::Saved {
                note: Box::new(note),
            }),
            Err(ProjectError::Notebook(NotebookError::Changed | NotebookError::Unknown)) => {
                changed(id)
            }
            Err(error) => Err(error.into()),
        };
        // A note that left the notebook or changed meanwhile is an answer, not a failure.
        let removed = |id, result| match result {
            Ok(()) => Ok(NotebookResponse::Deleted),
            Err(ProjectError::Notebook(NotebookError::Changed)) => changed(id),
            // It is gone already.
            Err(ProjectError::Notebook(NotebookError::Unknown)) => Ok(NotebookResponse::Deleted),
            Err(error) => Err(error.into()),
        };
        match request {
            NotebookRequest::List { whole } => {
                let notebook = project.notebook()?;
                let listed = |view| ListedNote::new(view, whole);
                Ok(NotebookResponse::Notebook {
                    notes: notebook.notes.into_iter().map(listed).collect(),
                    unreadable: notebook.unreadable,
                    shelves: project.shelves().ok(),
                    unsaved: project.unsaved_notes()?,
                    binned: project.binned_notes()?.len(),
                })
            }
            NotebookRequest::Open { id } => match project.note(id) {
                Ok(note) => Ok(NotebookResponse::Note {
                    note: Box::new(note),
                }),
                Err(ProjectError::Notebook(NotebookError::Unknown)) => {
                    Ok(NotebookResponse::Changed { note: None })
                }
                Err(error) => Err(error.into()),
            },
            NotebookRequest::Find { words } => Ok(NotebookResponse::Found {
                found: project.find_notes(&words)?,
            }),
            NotebookRequest::Place { buffer } => Ok(NotebookResponse::Places {
                places: project.place_notes(&buffer)?,
            }),
            NotebookRequest::Passage {
                buffer,
                selection_utf16,
            } => match project.note_passage(&buffer, selection_utf16) {
                Ok(anchor) => Ok(NotebookResponse::Passage { anchor }),
                Err(ProjectError::Notebook(NotebookError::SeveralScenes)) => {
                    Ok(NotebookResponse::SeveralScenes)
                }
                Err(error) => Err(error.into()),
            },
            NotebookRequest::Create { id, draft } => saved(id, project.create_note(id, draft)),
            NotebookRequest::Update { expected, draft } => {
                saved(expected.id, project.update_note(&expected, draft))
            }
            NotebookRequest::Amend { expected, change } => {
                saved(expected.id, project.amend_note(&expected, change))
            }
            NotebookRequest::Delete { expected } => {
                removed(expected.id, project.delete_note(&expected))
            }
            NotebookRequest::Arrange { changes } => Ok(NotebookResponse::Arranged {
                shelves: project.arrange_notes(changes)?,
            }),
            NotebookRequest::Bin { expected } => removed(expected.id, project.bin_note(&expected)),
            NotebookRequest::Binned => Ok(NotebookResponse::Binned {
                notes: project.binned_notes()?,
            }),
            NotebookRequest::Unbin { expected } => {
                saved(expected.id, project.unbin_note(&expected))
            }
            NotebookRequest::Forget { expected } => {
                removed(expected.id, project.forget_note(&expected))
            }
            NotebookRequest::Versions { id } => Ok(NotebookResponse::Versions {
                versions: project.note_versions(id)?,
            }),
            NotebookRequest::Version { id, revision } => Ok(NotebookResponse::Version {
                note: Box::new(project.note_version(id, revision)?),
            }),
            NotebookRequest::RestoreVersion { expected, revision } => saved(
                expected.id,
                project.restore_note_version(&expected, revision),
            ),
            NotebookRequest::KeepUnsaved {
                id,
                base,
                title,
                body,
            } => {
                project.keep_unsaved_note(id, base, title, body)?;
                Ok(NotebookResponse::Kept)
            }
            NotebookRequest::DropUnsaved { id } => {
                project.drop_unsaved_note(id)?;
                Ok(NotebookResponse::Kept)
            }
            NotebookRequest::References => {
                let library = project.library()?;
                Ok(NotebookResponse::References {
                    documents: library.documents,
                    unreadable: library.unreadable,
                })
            }
            NotebookRequest::Reference { id, sha256 } => {
                let document = project.document_version(id, &sha256)?;
                Ok(NotebookResponse::Reference {
                    text: library::text(&project, &document)?,
                    document: Box::new(document),
                })
            }
            NotebookRequest::RemoveReference { id, sha256 } => {
                project.remove_document(id, &sha256)?;
                Ok(NotebookResponse::Deleted)
            }
        }
    }
}
