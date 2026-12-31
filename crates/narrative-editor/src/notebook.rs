//! The author's notebook as the app asks for it. None of this needs or reaches a model.

use crate::{Editor, Result};
use narrative_core::ByteRange;
use narrative_project::{
    Error as ProjectError, RangeBuffer,
    notebook::{NoteAnchor, NoteDraft, NotePlace, NoteRef, Notebook, NotebookError, StoredNote},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum NotebookRequest {
    List,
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
    Delete {
        expected: NoteRef,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum NotebookResponse {
    Notebook(Notebook),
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
        match request {
            NotebookRequest::List => Ok(NotebookResponse::Notebook(project.notebook()?)),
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
            NotebookRequest::Delete { expected } => match project.delete_note(&expected) {
                Ok(()) => Ok(NotebookResponse::Deleted),
                Err(ProjectError::Notebook(NotebookError::Changed)) => changed(expected.id),
                // It is gone already.
                Err(ProjectError::Notebook(NotebookError::Unknown)) => {
                    Ok(NotebookResponse::Deleted)
                }
                Err(error) => Err(error.into()),
            },
        }
    }
}
