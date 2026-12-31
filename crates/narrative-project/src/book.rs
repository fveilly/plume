//! The books of a saga: one project, one Story Bible, several manuscripts.
//!
//! Each book has a folder under `manuscript` and a manifest of its own, in the
//! format of a single book. In memory a chapter of a saga carries its book's
//! folder in its name (`Tome 1/01.md`), so that every record that names a
//! chapter names its book too. A project without books is a single book and
//! keeps the layout it always had.

use crate::{
    Chapter, Error, MANIFEST, MANIFEST_VERSION, MAX_METADATA_BYTES, Manifest, Project, Result,
    check_metadata_size,
    merge::{copy_file, files_in, hash_file},
    portable_file_name, storage, utf8, windows_device_name,
};
use narrative_core::Locale;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

const MAX_BOOKS: usize = 64;
const MAX_TITLE: usize = 200;
const MAX_FOLDER: usize = 80;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Book {
    pub id: Uuid,
    pub title: String,
    /// The folder of its chapters under `manuscript`. It stays when the title changes.
    pub folder: String,
}

/// A chapter to create, with text that comes from another format.
pub struct NewChapter {
    pub file_name: String,
    pub text: String,
}

/// The manifests a change touches, written beside their files and not yet in place.
pub(crate) struct StagedManifest(Vec<(PathBuf, NamedTempFile)>);

impl StagedManifest {
    pub(crate) fn publish(self) -> Result<()> {
        for (path, temp) in self.0 {
            storage::publish(&path, temp, true)?;
            storage::sync_parent(&path)?;
        }
        Ok(())
    }
}

impl Project {
    /// Creates a project of several books that share one Story Bible.
    pub fn init_saga(
        root: &Path,
        source_locale: Locale,
        scene_separator: String,
        titles: &[String],
    ) -> Result<Self> {
        let mut books = Vec::new();
        for title in titles {
            let book = new_book(&books, title)?;
            books.push(book);
        }
        if books.is_empty() {
            return Err(Error::InvalidBookTitle);
        }
        Self::create(root, source_locale, scene_separator, books)
    }

    pub fn is_saga(&self) -> bool {
        !self.config.books.is_empty()
    }

    /// The books in reading order, or none for a project that is a single book.
    pub fn books(&self) -> &[Book] {
        &self.config.books
    }

    /// The books in the order of the story: a prequel read last can come first.
    pub fn story_books(&self) -> Vec<&Book> {
        let order = &self.config.story_order;
        let mut books: Vec<_> = self.config.books.iter().collect();
        // Without an order of its own, the story follows the reading order.
        books.sort_by_key(|book| order.iter().position(|id| *id == book.id));
        books
    }

    /// The place of every chapter when the books are taken in the order of the story.
    pub fn story_ranks(&self, manifest: &Manifest) -> HashMap<Uuid, usize> {
        let books: HashMap<_, _> = self
            .story_books()
            .into_iter()
            .enumerate()
            .map(|(place, book)| (book.folder.as_str(), place))
            .collect();
        let mut chapters: Vec<_> = manifest
            .chapters
            .iter()
            .map(|chapter| {
                let book = self.book_named(&chapter.file_name);
                let place = book.and_then(|book| books.get(book.folder.as_str()));
                (place, chapter.document_id)
            })
            .collect();
        chapters.sort_by_key(|(place, _)| *place);
        chapters
            .into_iter()
            .enumerate()
            .map(|(rank, (_, id))| (id, rank))
            .collect()
    }

    /// The same project seen through one of its books: chapters are numbered
    /// from one, and nothing outside the book is listed or searched.
    pub fn book(&self, id: Uuid) -> Result<Self> {
        if !self.config.books.iter().any(|book| book.id == id) {
            return Err(Error::UnknownBook(id));
        }
        Ok(Self {
            book: Some(id),
            ..self.clone()
        })
    }

    /// The project with all its books.
    pub fn whole(&self) -> Self {
        Self {
            book: None,
            ..self.clone()
        }
    }

    /// The book this view is limited to.
    pub fn current_book(&self) -> Option<&Book> {
        self.config
            .books
            .iter()
            .find(|book| Some(book.id) == self.book)
    }

    /// The book a chapter belongs to, read from its name.
    pub fn book_named(&self, file_name: &str) -> Option<&Book> {
        self.place_of(file_name)
            .map(|index| &self.config.books[index])
    }

    /// The view of the book a chapter belongs to; the project itself for a single book.
    pub fn book_of(&self, document_id: Uuid) -> Result<Self> {
        if !self.is_saga() {
            return Ok(self.clone());
        }
        let manifest = self.whole().manifest()?;
        let name = manifest
            .chapters
            .iter()
            .chain(&manifest.archived_chapters)
            .find(|chapter| chapter.document_id == document_id)
            .map(|chapter| &chapter.file_name)
            .ok_or(Error::UnknownDocument(document_id))?;
        let id = self
            .book_named(name)
            .ok_or_else(|| Error::InvalidFileName(name.into()))?
            .id;
        self.book(id)
    }

    /// Adds an empty book at the end. A project that is a single book becomes a saga, and
    /// `first_title` names the book it had.
    pub fn add_book(&self, title: &str, first_title: &str) -> Result<Book> {
        self.add_written_book(title, first_title, &[])
    }

    /// Adds a book at the end with its chapters, or not at all.
    pub fn add_written_book(
        &self,
        title: &str,
        first_title: &str,
        chapters: &[NewChapter],
    ) -> Result<Book> {
        valid_title(title)?;
        check_new_chapters(chapters)?;
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut current = self.whole().reopen()?;
        if !current.is_saga() {
            current.divide(first_title)?;
            current = current.reopen()?;
        }
        let manuscript = current.path("manuscript")?;
        let mut taken = current.config.books.clone();
        let book = loop {
            let book = new_book(&taken, title)?;
            // An attempt that was interrupted may have left files. They are not ours to replace.
            if files_in(&manuscript.join(&book.folder))?.is_empty() {
                break book;
            }
            taken.push(book);
        };
        // The files come first: a book listed without them could not be read.
        current.prepare_book(&book)?;
        let folder = manuscript.join(&book.folder);
        current.write_chapters(&folder, chapters, |written| {
            if !written.is_empty() {
                let manifest = Manifest {
                    schema_version: MANIFEST_VERSION,
                    chapters: written,
                    archived_chapters: Vec::new(),
                };
                let path = current.book_manifest(&book)?;
                let bytes = current.history_bytes(&manifest)?;
                check_metadata_size(&path, &bytes)?;
                storage::write(&path, &bytes, true)?;
                storage::sync_parent(&path)?;
            }
            current.update_books(|books, story| {
                books.push(book.clone());
                story.push(book.id);
            })
        })?;
        Ok(book)
    }

    /// The number that the next file of this book takes: files are named after their place, and one
    /// that moved or left keeps its number.
    pub fn next_file_number(&self) -> Result<usize> {
        let count = self.manifest()?.chapters.len();
        let folders = self.chapter_folders()?;
        let numbers = files_in(&folders[0].1)?.into_iter().filter_map(|name| {
            let end = name.find(|it: char| !it.is_ascii_digit())?;
            // A longer number is a year or a date.
            (end <= 3).then(|| name[..end].parse::<usize>().ok())?
        });
        Ok(numbers.max().unwrap_or(0).max(count) + 1)
    }

    /// Writes chapters after those of a book, all or none of them. The project is that book, or a
    /// view of it.
    pub fn append_chapters(&self, chapters: &[NewChapter]) -> Result<()> {
        check_new_chapters(chapters)?;
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let current = self.reopen()?;
        if current.is_saga() && current.current_book().is_none() {
            return Err(Error::BookRequired);
        }
        let mut manifest = current.manifest()?;
        let folders = current.chapter_folders()?;
        let (prefix, folder) = &folders[0];
        current.write_chapters(folder, chapters, |mut written| {
            for chapter in &mut written {
                chapter.file_name.insert_str(0, prefix);
            }
            manifest.chapters.extend(written);
            current.write_manifest(&manifest)
        })
    }

    /// Writes chapter files and their history. They count once `list` has recorded them, and
    /// are removed again if anything fails before that.
    fn write_chapters(
        &self,
        folder: &Path,
        chapters: &[NewChapter],
        list: impl FnOnce(Vec<Chapter>) -> Result<()>,
    ) -> Result<()> {
        let (mut files, mut ids) = (Vec::new(), Vec::new());
        let write = || {
            let mut written = Vec::with_capacity(chapters.len());
            for NewChapter { file_name, text } in chapters {
                let path = folder.join(file_name);
                storage::write(&path, text.as_bytes(), false)?;
                files.push(path.clone());
                let document_id = Uuid::new_v4();
                ids.push(document_id);
                written.push(Chapter {
                    document_id,
                    file_name: file_name.clone(),
                    revisions: vec![self.record_revision(&path, text.as_bytes(), None)?].into(),
                    scene_titles: Default::default(),
                });
            }
            list(written)
        };
        write().inspect_err(|_| {
            // The list may be in place although writing it reported an error.
            let unlisted = self.whole().reopen().and_then(|now| now.manifest());
            if unlisted
                .is_ok_and(|now| !now.chapters.iter().any(|it| ids.contains(&it.document_id)))
            {
                for path in &files {
                    let _ = fs::remove_file(path);
                }
            }
        })
    }

    /// Changes the title of a book. Its folder, and so its chapters, stay where they are.
    pub fn rename_book(&self, id: Uuid, expected: &str, title: &str) -> Result<()> {
        let title = valid_title(title)?;
        let _lock = self.lock()?;
        let current = self.whole().reopen()?;
        let position = current.position(id)?;
        if current.config.books[position].title != expected {
            return Err(Error::StaleManuscriptSettings);
        }
        current.update_books(|books, _| books[position].title = title)
    }

    /// Changes the reading order of the books. The story keeps its own order if it has one.
    pub fn move_book(&self, id: Uuid, to: usize) -> Result<()> {
        self.reorder(id, to, false)
    }

    /// Changes when the story of a book takes place among the others.
    pub fn move_book_in_story(&self, id: Uuid, to: usize) -> Result<()> {
        self.reorder(id, to, true)
    }

    fn reorder(&self, id: Uuid, to: usize, in_story: bool) -> Result<()> {
        let _lock = self.lock()?;
        let current = self.whole().reopen()?;
        current.position(id)?;
        let to = to
            .checked_sub(1)
            .filter(|to| *to < current.config.books.len())
            .ok_or(Error::UnknownBookNumber(to))?;
        let follows = current.config.story_order.is_empty();
        current.update_books(|books, story| {
            if in_story {
                move_to(story, |other| *other == id, to);
            } else {
                move_to(books, |book| book.id == id, to);
                if follows {
                    *story = books.iter().map(|book| book.id).collect();
                }
            }
        })
    }

    fn position(&self, id: Uuid) -> Result<usize> {
        self.config
            .books
            .iter()
            .position(|book| book.id == id)
            .ok_or(Error::UnknownBook(id))
    }

    /// Creates the folder and the empty history of a book that has none yet.
    pub(crate) fn prepare_book(&self, book: &Book) -> Result<()> {
        storage::mkdir(&self.path(&format!("manuscript/{}", book.folder))?)?;
        storage::mkdir(&self.path(".narrative/books")?)?;
        storage::mkdir(&self.path(&format!(".narrative/books/{}", book.id))?)?;
        let manifest = Manifest {
            schema_version: MANIFEST_VERSION,
            chapters: Vec::new(),
            archived_chapters: Vec::new(),
        };
        let path = self.book_manifest(book)?;
        storage::write(&path, &self.history_bytes(&manifest)?, false)?;
        storage::sync_parent(&path)
    }

    /// Moves the chapters of a single book into a folder of their own, so that others can join
    /// it. Everything is copied first. The new settings make the copies count, and only then do
    /// the files they were made from go. The caller holds the write lock.
    pub(crate) fn divide(&self, title: &str) -> Result<()> {
        let from = self.path("manuscript")?;
        let mut taken = Vec::new();
        let book = loop {
            let book = new_book(&taken, title)?;
            // An attempt that was interrupted left copies that serve again.
            if is_copy(&from, &from.join(&book.folder))? {
                break book;
            }
            taken.push(book);
        };
        let to = from.join(&book.folder);
        storage::mkdir(&to)?;
        for name in files_in(&from)? {
            let is_own = name_in(&name, &book.folder).is_some();
            if !is_own && storage::metadata(&to.join(&name))?.is_none() {
                copy_file(&from.join(&name), &to.join(&name))?;
            }
        }
        let history = storage::read(&self.path(MANIFEST)?, MAX_METADATA_BYTES)?;
        let path = self.book_manifest(&book)?;
        let parent = path.parent().expect("a manifest has a folder");
        storage::at(parent, fs::create_dir_all(parent))?;
        storage::write(&path, &history, false)?;
        storage::sync_parent(&path)?;
        self.update_books(|books, story| {
            story.push(book.id);
            books.push(book);
        })?;
        // The project is whole from here on. What remains is done when it is opened next.
        let _ = self.reopen()?.finish_division();
        Ok(())
    }

    pub(crate) fn is_divided_in_part(&self) -> Result<bool> {
        Ok(self.is_saga() && storage::metadata(&self.path(MANIFEST)?)?.is_some())
    }

    /// Removes the files a saga no longer reads, when a book has the same text. One that was
    /// changed in the meantime stays where it is.
    pub(crate) fn finish_division(&self) -> Result<()> {
        if !self.is_divided_in_part()? {
            return Ok(());
        }
        if let [book] = self.books() {
            self.name_book_in_notes(book.id)?;
        }
        let from = self.path("manuscript")?;
        let old = self.read_one(&self.path(MANIFEST)?)?;
        let recorded: HashMap<_, _> = old
            .chapters
            .iter()
            .filter_map(|chapter| Some((chapter.file_name.as_str(), &chapter.latest()?.sha256)))
            .collect();
        let mut folders = Vec::new();
        for name in files_in(&from)? {
            if self.place_of(&name).is_some() {
                continue;
            }
            let path = from.join(&name);
            let hash = hash_file(&path)?;
            let mut is_kept = recorded.get(name.as_str()) == Some(&&hash)
                && storage::metadata(&self.snapshot_path(&hash)?)?.is_some();
            for book in &self.config.books {
                let copy = from.join(&book.folder).join(&name);
                is_kept |= storage::metadata(&copy)?.is_some() && hash_file(&copy)? == hash;
            }
            if is_kept {
                storage::at(&path, fs::remove_file(&path))?;
                folders.extend(name.rsplit_once('/').map(|(folder, _)| folder.to_owned()));
            }
        }
        // The deepest folders come first. One that still holds something stays.
        folders.sort_unstable_by_key(|folder| std::cmp::Reverse(folder.len()));
        for folder in &folders {
            let mut folder = Some(folder.as_str());
            while let Some(path) = folder.filter(|path| fs::remove_dir(from.join(path)).is_ok()) {
                folder = path.rsplit_once('/').map(|(parent, _)| parent);
            }
        }
        let path = self.path(MANIFEST)?;
        storage::at(&path, fs::remove_file(&path))
    }

    /// The caller holds the write lock and read the configuration under it.
    fn update_books(&self, change: impl FnOnce(&mut Vec<Book>, &mut Vec<Uuid>)) -> Result<()> {
        let mut books = self.config.books.clone();
        let mut story: Vec<_> = self.story_books().iter().map(|book| book.id).collect();
        change(&mut books, &mut story);
        let path = self.path(crate::CONFIG)?;
        let encoded = self.config_with(&books, &story)?;
        storage::write(&path, encoded.as_bytes(), true)?;
        storage::sync_parent(&path)
    }

    /// The settings file with these books. What else it says stays.
    pub(crate) fn config_with(&self, books: &[Book], story: &[Uuid]) -> Result<String> {
        let path = self.path(crate::CONFIG)?;
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        let mut table: toml::Table = toml::from_str(utf8(&path, &bytes)?)?;
        if story.iter().eq(books.iter().map(|book| &book.id)) {
            table.remove("story_order");
        } else {
            table.insert("story_order".into(), toml::Value::try_from(story)?);
        }
        table.insert("books".into(), toml::Value::try_from(books)?);
        let encoded = toml::to_string_pretty(&table)?;
        check_metadata_size(&path, encoded.as_bytes())?;
        Ok(encoded)
    }

    pub(crate) fn check_books(&self) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        let mut folders = std::collections::HashSet::new();
        for book in &self.config.books {
            if !valid_folder(&book.folder)
                || !ids.insert(book.id)
                || !folders.insert(book.folder.to_lowercase())
            {
                return Err(Error::InvalidBooks);
            }
        }
        let mut story = std::collections::HashSet::new();
        let order = &self.config.story_order;
        if !order.is_empty()
            && (order.len() != ids.len()
                || !order.iter().all(|id| ids.contains(id) && story.insert(id)))
        {
            return Err(Error::InvalidBooks);
        }
        Ok(())
    }

    fn book_manifest(&self, book: &Book) -> Result<PathBuf> {
        self.path(&format!(".narrative/books/{}/manifest.json", book.id))
    }

    fn visible_books(&self) -> impl Iterator<Item = &Book> {
        self.config
            .books
            .iter()
            .filter(|book| self.book.is_none_or(|id| id == book.id))
    }

    /// The files that hold the history of the chapters this view lists.
    pub(crate) fn manifest_paths(&self) -> Result<Vec<PathBuf>> {
        if !self.is_saga() {
            return Ok(vec![self.path(MANIFEST)?]);
        }
        self.visible_books()
            .map(|book| self.book_manifest(book))
            .collect()
    }

    pub(crate) fn read_manifest(&self) -> Result<Manifest> {
        if !self.is_saga() {
            return self.read_one(&self.path(MANIFEST)?);
        }
        let mut whole = Manifest {
            schema_version: MANIFEST_VERSION,
            chapters: Vec::new(),
            archived_chapters: Vec::new(),
        };
        for book in self.visible_books() {
            let mut manifest = self.read_one(&self.book_manifest(book)?)?;
            whole.schema_version = whole.schema_version.min(manifest.schema_version);
            for chapter in manifest
                .chapters
                .iter_mut()
                .chain(&mut manifest.archived_chapters)
            {
                chapter.file_name = format!("{}/{}", book.folder, chapter.file_name);
            }
            whole.chapters.append(&mut manifest.chapters);
            whole
                .archived_chapters
                .append(&mut manifest.archived_chapters);
        }
        Ok(whole)
    }

    pub(crate) fn read_one(&self, path: &Path) -> Result<Manifest> {
        let manifest = self.read_history(path)?;
        for chapter in manifest.chapters.iter().chain(&manifest.archived_chapters) {
            portable_file_name(Path::new(&chapter.file_name))?;
        }
        Ok(manifest)
    }

    /// Writes the new history beside the current one. A saga only rewrites the
    /// books that changed, so an edit in one chapter replaces one file.
    pub(crate) fn stage_manifest(&self, manifest: &Manifest) -> Result<StagedManifest> {
        if !self.is_saga() {
            let path = self.path(MANIFEST)?;
            let bytes = self.history_bytes(manifest)?;
            check_metadata_size(&path, &bytes)?;
            self.back_up_history(manifest, &path)?;
            return Ok(StagedManifest(vec![(
                path.clone(),
                storage::stage(&path, &bytes)?,
            )]));
        }
        let mut kept = 0;
        let mut staged = Vec::new();
        for book in self.visible_books() {
            let own = |chapters: &[Chapter]| -> Vec<Chapter> {
                chapters
                    .iter()
                    .filter_map(|chapter| {
                        let name = name_in(&chapter.file_name, &book.folder)?;
                        Some(Chapter {
                            file_name: name.to_owned(),
                            ..chapter.clone()
                        })
                    })
                    .collect()
            };
            let part = Manifest {
                schema_version: manifest.schema_version,
                chapters: own(&manifest.chapters),
                archived_chapters: own(&manifest.archived_chapters),
            };
            kept += part.chapters.len() + part.archived_chapters.len();
            let path = self.book_manifest(book)?;
            let bytes = self.history_bytes(&part)?;
            if storage::read(&path, MAX_METADATA_BYTES)? == bytes {
                continue;
            }
            check_metadata_size(&path, &bytes)?;
            self.back_up_history(manifest, &path)?;
            staged.push((path.clone(), storage::stage(&path, &bytes)?));
        }
        // A chapter that belongs to no book here would silently lose its history.
        if kept != manifest.chapters.len() + manifest.archived_chapters.len() {
            return Err(Error::InvalidBooks);
        }
        Ok(StagedManifest(staged))
    }

    pub(crate) fn write_manifest(&self, manifest: &Manifest) -> Result<()> {
        self.stage_manifest(manifest)?.publish()
    }

    pub(crate) fn sync_manifests(&self) -> Result<()> {
        self.manifest_paths()?
            .iter()
            .try_for_each(|path| storage::sync_parent(path))
    }

    fn place_of(&self, file_name: &str) -> Option<usize> {
        let (folder, _) = file_name.split_once('/')?;
        self.config
            .books
            .iter()
            .position(|book| book.folder == folder)
    }

    /// The full name of a chapter that the author named within the current book.
    pub(crate) fn chapter_name(&self, name: &str) -> Result<String> {
        if self.is_saga() && !name.contains('/') {
            let book = self.current_book().ok_or(Error::BookRequired)?;
            portable_file_name(Path::new(name))?;
            return Ok(format!("{}/{name}", book.folder));
        }
        self.chapter_file(name)?;
        Ok(name.to_owned())
    }

    /// The full name a chapter takes beside another one, in the same book.
    pub(crate) fn sibling_name(&self, chapter: &str, name: &str) -> Result<String> {
        let folder = chapter.rsplit_once('/').map(|(folder, _)| folder);
        let name = match folder {
            Some(folder) if !name.contains('/') => format!("{folder}/{name}"),
            _ => name.to_owned(),
        };
        self.chapter_file(&name)?;
        if name.rsplit_once('/').map(|(folder, _)| folder) != folder {
            return Err(Error::InvalidFileName(name.into()));
        }
        Ok(name)
    }

    /// The file of a chapter relative to the project, for a name that is safe to use.
    pub(crate) fn chapter_file(&self, file_name: &str) -> Result<String> {
        let name = match file_name.split_once('/') {
            Some((_, name)) if self.place_of(file_name).is_some() => name,
            None if !self.is_saga() => file_name,
            _ => return Err(Error::InvalidFileName(file_name.into())),
        };
        portable_file_name(Path::new(name))?;
        Ok(format!("manuscript/{file_name}"))
    }

    /// The folders that hold chapters, each with the prefix of their names.
    pub(crate) fn chapter_folders(&self) -> Result<Vec<(String, PathBuf)>> {
        if !self.is_saga() {
            return Ok(vec![(String::new(), self.path("manuscript")?)]);
        }
        self.visible_books()
            .map(|book| {
                Ok((
                    format!("{}/", book.folder),
                    self.path(&format!("manuscript/{}", book.folder))?,
                ))
            })
            .collect()
    }

    /// Where the chapters this view lists are in the manifest of the whole project.
    pub fn span_in(&self, whole: &Manifest) -> std::ops::Range<usize> {
        match self.current_book() {
            Some(book) => self.book_span(whole, &format!("{}/", book.folder)),
            None => 0..whole.chapters.len(),
        }
    }

    /// Where the chapters of the book of `file_name` start and end in a manifest.
    pub(crate) fn book_span(&self, manifest: &Manifest, file_name: &str) -> std::ops::Range<usize> {
        if !self.is_saga() {
            return 0..manifest.chapters.len();
        }
        let place = self.place_of(file_name);
        let count = |keep: &dyn Fn(Option<usize>) -> bool| {
            manifest
                .chapters
                .iter()
                .take_while(|chapter| keep(self.place_of(&chapter.file_name)))
                .count()
        };
        count(&|other| other < place)..count(&|other| other <= place)
    }
}

/// The name of a chapter without the folder of its book.
pub fn short_name(file_name: &str) -> &str {
    file_name
        .rsplit_once('/')
        .map_or(file_name, |(_, name)| name)
}

fn name_in<'a>(file_name: &'a str, folder: &str) -> Option<&'a str> {
    file_name.strip_prefix(folder)?.strip_prefix('/')
}

/// Whether a folder holds nothing but copies of the files beside it. One that is missing does.
fn is_copy(from: &Path, folder: &Path) -> Result<bool> {
    for name in files_in(folder)? {
        let original = from.join(&name);
        if storage::metadata(&original)?.is_none()
            || hash_file(&original)? != hash_file(&folder.join(&name))?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn new_book(books: &[Book], title: &str) -> Result<Book> {
    if books.len() >= MAX_BOOKS {
        return Err(Error::TooManyBooks(MAX_BOOKS));
    }
    let title = valid_title(title)?;
    Ok(Book {
        id: Uuid::new_v4(),
        folder: folder_for(books, &title),
        title,
    })
}

fn move_to<T>(items: &mut Vec<T>, is_moved: impl Fn(&T) -> bool, to: usize) {
    if let Some(from) = items.iter().position(is_moved) {
        let item = items.remove(from);
        items.insert(to, item);
    }
}

fn check_new_chapters(chapters: &[NewChapter]) -> Result<()> {
    let mut names = std::collections::HashSet::new();
    for NewChapter { file_name, text } in chapters {
        portable_file_name(Path::new(file_name))?;
        if !names.insert(file_name.to_lowercase()) {
            return Err(Error::DuplicateImportName(file_name.clone()));
        }
        if text.len() as u64 > storage::MAX_SOURCE_BYTES {
            return Err(Error::TooLarge {
                path: file_name.into(),
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
    }
    Ok(())
}

fn valid_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() || title.len() > MAX_TITLE || title.chars().any(char::is_control) {
        return Err(Error::InvalidBookTitle);
    }
    Ok(title.to_owned())
}

/// A folder named after the title, free of what a file system refuses and
/// different from the folders of the other books.
fn folder_for(books: &[Book], title: &str) -> String {
    let mut base = String::new();
    for c in title.chars() {
        if base.len() + c.len_utf8() > MAX_FOLDER - 8 {
            break;
        }
        base.push(if "<>:\"/\\|?*".contains(c) { ' ' } else { c });
    }
    let words: Vec<_> = base.split_whitespace().collect();
    let mut base = words.join(" ").trim_matches(['.', ' ']).to_owned();
    if !valid_folder(&base) {
        base = "Book".into();
    }
    (1..)
        .map(|number| match number {
            1 => base.clone(),
            _ => format!("{base} {number}"),
        })
        .find(|folder| {
            !books
                .iter()
                .any(|book| book.folder.to_lowercase() == folder.to_lowercase())
        })
        .expect("a finite list leaves a free name")
}

fn valid_folder(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FOLDER
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !windows_device_name(name)
}
