//! How the author arranges the notes: folders, favourites, tags, links and variants.
//!
//! All of it is in one file beside the notes, so that arranging a note changes neither the note nor
//! the exact state of it that a request names. An earlier version of Plume does not read this file.

use super::{Note, NotebookError};
use crate::{Project, Result, SCHEMA_VERSION, json_bytes, storage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

pub(crate) const SHELVES: &str = ".narrative/notebook-shelves.json";
const MAX_SHELVES_BYTES: u64 = 16 * 1024 * 1024;
const MOST_FOLDERS: usize = 500;
const DEEPEST: usize = 8;
const FOLDER_NAME_BYTES: usize = 160;
const MOST_TAGS: usize = 20;
const TAG_BYTES: usize = 80;
const MOST_LINKS: usize = 50;
const LINK_NAME_BYTES: usize = 512;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shelves {
    pub schema_version: u32,
    pub project_id: Uuid,
    #[serde(default)]
    pub folders: Vec<Folder>,
    /// Only the notes that have something here.
    #[serde(default)]
    pub notes: BTreeMap<Uuid, Shelf>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Uuid>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shelf {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Uuid>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Ways to go from one thing to another. They give a model nothing to read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<NoteLink>,
    /// The note this one is another version of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_of: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Note,
    /// A page of the Story Bible.
    Page,
    /// The document of the library this note was copied from.
    Document,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoteLink {
    pub kind: LinkKind,
    pub id: Uuid,
    /// Its name when it was linked, for the day it is gone.
    pub name: String,
}

/// One thing the author does. Each can be asked twice without harm.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShelfChange {
    AddFolder {
        id: Uuid,
        name: String,
        #[serde(default)]
        parent: Option<Uuid>,
    },
    RenameFolder {
        id: Uuid,
        name: String,
    },
    MoveFolder {
        id: Uuid,
        #[serde(default)]
        parent: Option<Uuid>,
    },
    /// Its notes and its folders go to the folder that holds it.
    RemoveFolder {
        id: Uuid,
    },
    File {
        notes: Vec<Uuid>,
        #[serde(default)]
        folder: Option<Uuid>,
    },
    Favorite {
        note: Uuid,
        favorite: bool,
    },
    Tags {
        note: Uuid,
        tags: Vec<String>,
    },
    Link {
        note: Uuid,
        link: NoteLink,
    },
    Unlink {
        note: Uuid,
        id: Uuid,
    },
    Variant {
        note: Uuid,
        of: Uuid,
    },
}

impl Shelves {
    fn empty(project_id: Uuid) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            project_id,
            folders: Vec::new(),
            notes: BTreeMap::new(),
        }
    }

    fn folder(&self, id: Uuid) -> Result<&Folder> {
        let mut folders = self.folders.iter();
        folders
            .find(|folder| folder.id == id)
            .ok_or_else(|| NotebookError::UnknownFolder.into())
    }

    /// The folder and those that hold it, up to the top. A file changed by hand can have a loop.
    fn way_up(&self, from: Option<Uuid>) -> Result<Vec<Uuid>> {
        let mut way = Vec::new();
        let mut next = from;
        while let Some(id) = next {
            if way.contains(&id) {
                return Err(NotebookError::FolderInItself.into());
            }
            way.push(id);
            next = self.folder(id)?.parent;
        }
        Ok(way)
    }

    /// How many folders are under one, one inside the other.
    fn depth_under(&self, id: Uuid) -> usize {
        let mut level = vec![id];
        for depth in 0..=DEEPEST {
            let is_inside = |folder: &&Folder| folder.parent.is_some_and(|up| level.contains(&up));
            level = self
                .folders
                .iter()
                .filter(is_inside)
                .map(|folder| folder.id)
                .collect();
            if level.is_empty() {
                return depth;
            }
        }
        DEEPEST + 1
    }

    fn free_name(&self, name: &str, parent: Option<Uuid>, but: Uuid) -> Result<String> {
        let name = line(name, FOLDER_NAME_BYTES).ok_or(NotebookError::FolderName)?;
        let taken = self.folders.iter().any(|folder| {
            folder.id != but
                && folder.parent == parent
                && super::find::folded(&folder.name) == super::find::folded(&name)
        });
        if taken {
            return Err(NotebookError::FolderNameTaken.into());
        }
        Ok(name)
    }

    fn apply(&mut self, change: ShelfChange, exists: &dyn Fn(Uuid) -> Result<bool>) -> Result<()> {
        let known = |id: Uuid| match exists(id)? {
            true => Ok(id),
            false => Err(crate::Error::from(NotebookError::Unknown)),
        };
        match change {
            ShelfChange::AddFolder { id, name, parent } => {
                if self.folders.iter().any(|folder| folder.id == id) {
                    return Ok(());
                }
                let name = self.free_name(&name, parent, id)?;
                if self.folders.len() >= MOST_FOLDERS || self.way_up(parent)?.len() >= DEEPEST {
                    return Err(NotebookError::TooManyFolders.into());
                }
                self.folders.push(Folder { id, name, parent });
            }
            ShelfChange::RenameFolder { id, name } => {
                let name = self.free_name(&name, self.folder(id)?.parent, id)?;
                let mut folders = self.folders.iter_mut();
                if let Some(folder) = folders.find(|folder| folder.id == id) {
                    folder.name = name;
                }
            }
            ShelfChange::MoveFolder { id, parent } => {
                let name = self.folder(id)?.name.clone();
                let way = self.way_up(parent)?;
                if way.contains(&id) {
                    return Err(NotebookError::FolderInItself.into());
                }
                if way.len() + 1 + self.depth_under(id) > DEEPEST {
                    return Err(NotebookError::TooManyFolders.into());
                }
                self.free_name(&name, parent, id)?;
                let mut folders = self.folders.iter_mut();
                if let Some(folder) = folders.find(|folder| folder.id == id) {
                    folder.parent = parent;
                }
            }
            ShelfChange::RemoveFolder { id } => {
                let Ok(removed) = self.folder(id).cloned() else {
                    return Ok(());
                };
                self.folders.retain(|folder| folder.id != id);
                let mut inner = Vec::new();
                for folder in &mut self.folders {
                    if folder.parent == Some(id) {
                        folder.parent = removed.parent;
                        inner.push(folder.id);
                    }
                }
                for id in inner {
                    self.name_apart(id);
                }
                for shelf in self.notes.values_mut() {
                    if shelf.folder == Some(id) {
                        shelf.folder = removed.parent;
                    }
                }
            }
            ShelfChange::File { notes, folder } => {
                if let Some(id) = folder {
                    self.folder(id)?;
                }
                for note in notes {
                    self.notes.entry(known(note)?).or_default().folder = folder;
                }
            }
            ShelfChange::Favorite { note, favorite } => {
                self.notes.entry(known(note)?).or_default().favorite = favorite;
            }
            ShelfChange::Tags { note, tags } => {
                let mut kept: Vec<String> = Vec::new();
                let mut seen = HashSet::new();
                for tag in tags {
                    let tag = line(&tag, TAG_BYTES).ok_or(NotebookError::Tags)?;
                    if seen.insert(super::find::folded(&tag)) {
                        kept.push(tag);
                    }
                }
                if kept.len() > MOST_TAGS {
                    return Err(NotebookError::Tags.into());
                }
                self.notes.entry(known(note)?).or_default().tags = kept;
            }
            ShelfChange::Link { note, link } => {
                let name = line(&link.name, LINK_NAME_BYTES).ok_or(NotebookError::UnknownLink)?;
                if link.id == note || link.kind == LinkKind::Note && !exists(link.id)? {
                    return Err(NotebookError::UnknownLink.into());
                }
                let shelf = self.notes.entry(known(note)?).or_default();
                shelf.links.retain(|other| other.id != link.id);
                if shelf.links.len() >= MOST_LINKS {
                    return Err(NotebookError::TooManyLinks.into());
                }
                shelf.links.push(NoteLink { name, ..link });
            }
            ShelfChange::Unlink { note, id } => {
                if let Some(shelf) = self.notes.get_mut(&note) {
                    shelf.links.retain(|link| link.id != id);
                }
            }
            ShelfChange::Variant { note, of } => {
                if note == of {
                    return Err(NotebookError::UnknownLink.into());
                }
                known(of)?;
                self.notes.entry(known(note)?).or_default().variant_of = Some(of);
            }
        }
        self.notes.retain(|_, shelf| *shelf != Shelf::default());
        Ok(())
    }

    /// Gives a folder that joins others a name that none of them has.
    fn name_apart(&mut self, id: Uuid) {
        let Ok(folder) = self.folder(id).cloned() else {
            return;
        };
        let others: BTreeSet<_> = self
            .folders
            .iter()
            .filter(|other| other.id != id && other.parent == folder.parent)
            .map(|other| super::find::folded(&other.name))
            .collect();
        let mut name = folder.name.clone();
        let mut number = 2;
        while others.contains(&super::find::folded(&name)) {
            name = format!("{} ({number})", folder.name);
            number += 1;
        }
        if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) {
            folder.name = name;
        }
    }
}

/// A name on one line, or None when it is empty or too long.
fn line(text: &str, most: usize) -> Option<String> {
    let text = text.trim();
    let is_line = !text.is_empty() && text.len() <= most && !text.chars().any(char::is_control);
    is_line.then(|| text.to_owned())
}

impl Project {
    /// A file that cannot be read, or that a later version wrote, is an error and stays as it is.
    pub fn shelves(&self) -> Result<Shelves> {
        let path = self.checked_file_path(SHELVES)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Shelves::empty(self.config.project_id));
        }
        let bytes = storage::read(&path, MAX_SHELVES_BYTES)?;
        serde_json::from_slice::<Shelves>(&bytes)
            .ok()
            .filter(|shelves| {
                shelves.schema_version == SCHEMA_VERSION
                    && shelves.project_id == self.config.project_id
            })
            .ok_or_else(|| NotebookError::UnreadableShelves.into())
    }

    /// Arranges the notebook. No note is written.
    pub fn arrange_notes(&self, changes: Vec<ShelfChange>) -> Result<Shelves> {
        let _lock = self.lock()?;
        let before = self.shelves()?;
        let mut shelves = before.clone();
        for change in changes {
            shelves.apply(change, &|id| self.has_note(id))?;
        }
        if shelves != before {
            self.update_gitignore()?;
            self.write_shelves(&shelves)?;
        }
        Ok(shelves)
    }

    pub(super) fn write_shelves(&self, shelves: &Shelves) -> Result<()> {
        let path = self.checked_file_path(SHELVES)?;
        let bytes = json_bytes(shelves)?;
        if bytes.len() as u64 > MAX_SHELVES_BYTES {
            return Err(NotebookError::TooManyFolders.into());
        }
        let exists = storage::metadata(&path)?.is_some();
        storage::write(&path, &bytes, exists)?;
        storage::sync_parent(&path)
    }

    /// Forgets where a note deleted for good was. The caller holds the lock.
    pub(super) fn forget_shelf(&self, note: &Note) -> Result<()> {
        let Ok(mut shelves) = self.shelves() else {
            return Ok(());
        };
        if shelves.notes.remove(&note.id).is_some() {
            self.write_shelves(&shelves)?;
        }
        Ok(())
    }

    /// Adds the folders of an imported book to the others. `self` is the staged project, which has
    /// the file already when the saga or an earlier book had one.
    pub(super) fn absorb_shelves(&self, source: &Self, pages: &HashMap<Uuid, Uuid>) -> Result<()> {
        let added = source.shelves()?;
        if added == Shelves::empty(source.config.project_id) {
            return Ok(());
        }
        let mut shelves = self.shelves()?;
        for folder in added.folders {
            if shelves.folders.iter().any(|known| known.id == folder.id) {
                continue;
            }
            let id = folder.id;
            shelves.folders.push(folder);
            shelves.name_apart(id);
        }
        for (id, mut shelf) in added.notes {
            for link in &mut shelf.links {
                if link.kind == LinkKind::Page
                    && let Some(new) = pages.get(&link.id)
                {
                    link.id = *new;
                }
            }
            shelves.notes.entry(id).or_insert(shelf);
        }
        let parent = self.path(".narrative")?;
        crate::at(&parent, std::fs::create_dir_all(&parent))?;
        self.write_shelves(&shelves)
    }
}
