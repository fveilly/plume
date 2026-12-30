//! Taking what the author already wrote into the open project. The window never names a file or
//! a folder: only the ones the author picked here are read.

use crate::{Desktop, PendingImport, UiResult, localization::Labels, message, preferences};
use narrative_editor::{
    Error,
    book_file::{BookFile, BookFileError, FORMATS, FileChapter, FileTarget},
    merge::{MergeError, PageAnswers, ProjectError},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    cmp::Ordering,
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{DragDropEvent, Emitter, Manager, async_runtime::spawn_blocking};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

/// What was picked last, and the project it was picked for.
pub struct PendingBooks {
    project_id: Uuid,
    picked: Picked,
}

#[derive(Clone)]
enum Picked {
    Folders(Vec<PathBuf>),
    File(Arc<BookFile>),
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum BooksImportRequest {
    /// Names what this build can import.
    Formats,
    /// Lets the author pick files or folders, and says what they hold.
    Choose {
        project_id: Uuid,
        /// The open book, which receives single chapters.
        book: Option<Uuid>,
        folders: bool,
    },
    /// The same for what was dropped on the window last.
    Dropped {
        project_id: Uuid,
        book: Option<Uuid>,
    },
    Plan {
        project_id: Uuid,
        answers: PageAnswers,
    },
    Import {
        project_id: Uuid,
        answers: PageAnswers,
    },
    /// Writes the chapters into a new book with this title, or without one at the end of `book`.
    ImportBookFile {
        project_id: Uuid,
        chapters: Vec<FileChapter>,
        title: Option<String>,
        book: Option<Uuid>,
    },
}

const AGAIN: &str = "Choose these books again.";

/// What the picked files and folders are.
#[derive(Debug, Eq, PartialEq)]
enum Source {
    /// Folders of Plume projects.
    Books(Vec<PathBuf>),
    File(PathBuf),
    /// Files that each hold a part of one book.
    Parts(Vec<PathBuf>),
    /// Markdown files.
    Chapters(Vec<PathBuf>),
}

const PROJECT_FILE: &str = "narrative.toml";

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|it| it.eq_ignore_ascii_case(extension))
}

fn sort_paths(paths: &mut [PathBuf]) {
    paths.sort_by(|left, right| by_number(&left.to_string_lossy(), &right.to_string_lossy()));
}

/// Whether several files like this one can be the chapters of a book.
fn is_for_chapters(path: &Path) -> bool {
    FORMATS
        .iter()
        .filter(|format| format.is_for_chapters)
        .flat_map(|format| format.extensions)
        .any(|extension| has_extension(path, extension))
}

fn is_book_file(path: &Path) -> bool {
    // Word keeps such a file beside each document that is open.
    let is_lock = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("~$"));
    let mut extensions = FORMATS.iter().flat_map(|format| format.extensions);
    !is_lock && extensions.any(|extension| has_extension(path, extension))
}

/// The names of what this build can import.
fn formats() -> Vec<&'static str> {
    let files = FORMATS.iter().map(|format| format.name);
    files.chain(["Markdown", "Plume"]).collect()
}

/// Tells what the author picked. A folder is a Plume book, or holds some, or holds chapters or the
/// file of a book. The error is the key of a message.
fn recognize(paths: &[PathBuf]) -> std::result::Result<Source, &'static str> {
    let is_book = |folder: &Path| folder.join(PROJECT_FILE).is_file();
    let (mut books, mut files, mut chapters) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        if path.is_dir() {
            if is_book(path) {
                books.push(path.clone());
                continue;
            }
            let mut inside: Vec<_> = fs::read_dir(path)
                .map_err(|_| "import-unknown")?
                .filter_map(|entry| Some(entry.ok()?.path()))
                .collect();
            sort_paths(&mut inside);
            let take = |found: &mut Vec<PathBuf>, is_kind: &dyn Fn(&Path) -> bool| {
                let before = found.len();
                found.extend(inside.iter().filter(|it| is_kind(it)).cloned());
                found.len() > before
            };
            let _ = take(&mut books, &is_book)
                || take(&mut chapters, &|it| it.is_file() && has_extension(it, "md"))
                || take(&mut files, &|it| it.is_file() && is_book_file(it));
        } else if path.file_name().is_some_and(|name| name == PROJECT_FILE) {
            books.extend(path.parent().map(Path::to_path_buf));
        } else if is_book_file(path) {
            files.push(path.clone());
        } else if has_extension(path, "md") {
            chapters.push(path.clone());
        } else {
            return Err("import-unknown");
        }
    }
    // A file can be picked with its folder.
    let mut seen = BTreeSet::new();
    files.retain(|file| seen.insert(file.clone()));
    match (&books[..], &files[..], &chapters[..]) {
        ([], [], []) => Err("import-unknown"),
        ([], [file], []) => Ok(Source::File(file.clone())),
        ([], _, []) if files.iter().all(|it| is_for_chapters(it)) => Ok(Source::Parts(files)),
        ([], [_, ..], []) => Err("import-one-file"),
        ([], [], _) => Ok(Source::Chapters(chapters)),
        (_, [], []) => {
            let mut seen = BTreeSet::new();
            books.retain(|book| seen.insert(book.clone()));
            sort_paths(&mut books);
            Ok(Source::Books(books))
        }
        _ => Err("import-mixed"),
    }
}

/// Keeps what is dropped on the window until the page asks what it is.
pub fn drag(window: &tauri::Window, event: &DragDropEvent) {
    let is_over = match event {
        DragDropEvent::Enter { .. } => true,
        DragDropEvent::Leave => false,
        DragDropEvent::Drop { paths, .. } => {
            if let Ok(mut dropped) = window.state::<Desktop>().dropped.lock() {
                dropped.clone_from(paths);
            }
            let _ = window.emit("files-dropped", ());
            false
        }
        _ => return,
    };
    let _ = window.emit("files-over", is_over);
}

/// Compares names the way an author counts: volume 2 comes before volume 10.
fn by_number(left: &str, right: &str) -> Ordering {
    let parts = |name: &str| {
        let mut parts: Vec<(String, u64)> = vec![Default::default()];
        for character in name.to_lowercase().chars() {
            let last = parts.last_mut().expect("there is always one part");
            match character.to_digit(10) {
                Some(digit) => last.1 = last.1.saturating_mul(10).saturating_add(digit.into()),
                None if last.1 > 0 => parts.push((character.into(), 0)),
                None => last.0.push(character),
            }
        }
        parts
    };
    parts(left).cmp(&parts(right))
}

fn explain(error: &Error, labels: &Labels) -> String {
    if let Error::BookFile(error) = error {
        return labels
            .get(match error {
                BookFileError::Unreadable => "book-file-unreadable",
                BookFileError::Protected => "book-file-protected",
                BookFileError::TooLarge => "book-file-too-large",
                BookFileError::Empty => "book-file-empty",
                BookFileError::Garbled => "book-file-garbled",
                BookFileError::OldWord => "book-file-old-word",
                BookFileError::Chapters => "book-file-chapters-changed",
            })
            .into();
    }
    let Error::Project(ProjectError::Merge(error)) = error else {
        return error.to_string();
    };
    let (key, title) = match error {
        MergeError::Copy(title) => ("books-import-copy", Some(title)),
        MergeError::Unfinished(title) => ("books-import-unfinished", Some(title)),
        MergeError::Language(title) => ("books-import-language", Some(title)),
        MergeError::Separator(title) => ("books-import-separator", Some(title)),
        MergeError::Changed(title) => ("books-import-changed", Some(title)),
        MergeError::OpenQuestions => ("books-import-open-questions", None),
        MergeError::SameBook => ("books-import-same-book", None),
        MergeError::Interrupted => ("books-import-interrupted", None),
    };
    match title {
        Some(title) => format!("{title} — {}", labels.get(key)),
        None => labels.get(key).into(),
    }
}

#[tauri::command]
pub async fn import_books(
    app: tauri::AppHandle,
    request: BooksImportRequest,
) -> UiResult<serde_json::Value> {
    spawn_blocking(move || run(&app, request))
        .await
        .map_err(message)?
}

fn pick(app: &tauri::AppHandle, labels: &Labels, folders: bool) -> UiResult<Vec<PathBuf>> {
    let dialog = app.dialog().file().set_title(labels.get("import-choose"));
    let picked = if folders {
        dialog.blocking_pick_folders()
    } else {
        let extensions = FORMATS.iter().flat_map(|format| format.extensions).copied();
        let extensions: Vec<_> = extensions.chain(["md", "toml"]).collect();
        dialog
            .add_filter(formats().join(", "), &extensions)
            .blocking_pick_files()
    };
    picked
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.into_path().map_err(message))
        .collect()
}

fn run(app: &tauri::AppHandle, request: BooksImportRequest) -> UiResult<serde_json::Value> {
    let desktop = app.state::<Desktop>();
    let labels = preferences::active_labels(app);
    let remember = |project_id, picked| -> UiResult<()> {
        *desktop.pending_books.lock().map_err(message)? = Some(PendingBooks { project_id, picked });
        Ok(())
    };
    let picked = |project_id| -> UiResult<Picked> {
        let pending = desktop.pending_books.lock().map_err(message)?;
        let pending = pending.as_ref().filter(|it| it.project_id == project_id);
        Ok(pending.ok_or(AGAIN)?.picked.clone())
    };
    let chosen = |project_id| match picked(project_id)? {
        Picked::Folders(folders) => Ok(folders),
        Picked::File(_) => Err(AGAIN.to_owned()),
    };
    let explained = |error: Error| explain(&error, &labels);
    let open = |project_id, book, paths: Vec<PathBuf>| -> UiResult<serde_json::Value> {
        if paths.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        let editor = desktop.current(Some(project_id))?;
        match recognize(&paths)
            .map_err(|key| labels.get(key).replace("%formats%", &formats().join(", ")))?
        {
            Source::Books(folders) => {
                let plan = editor
                    .plan_books(&folders, &PageAnswers::new())
                    .map_err(explained)?;
                remember(project_id, Picked::Folders(folders))?;
                Ok(json!({ "kind": "books", "plan": plan }))
            }
            Source::File(path) => {
                let file = BookFile::open(&path).map_err(|error| explained(error.into()))?;
                let found = json!({ "kind": "file", "file": file.preview() });
                remember(project_id, Picked::File(Arc::new(file)))?;
                Ok(found)
            }
            Source::Parts(paths) => {
                let file = BookFile::open_parts(paths).map_err(|(path, error)| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    format!("{name} — {}", explained(error.into()))
                })?;
                let found = json!({ "kind": "file", "file": file.preview() });
                remember(project_id, Picked::File(Arc::new(file)))?;
                Ok(found)
            }
            Source::Chapters(paths) => {
                let preview = editor.preview_import(book, &paths).map_err(message)?;
                let found = json!({ "kind": "chapters", "preview": preview });
                *desktop.pending_import.lock().map_err(message)? = Some(PendingImport {
                    editor,
                    book,
                    paths,
                    preview_sha256: preview.preview_sha256,
                });
                Ok(found)
            }
        }
    };
    match request {
        BooksImportRequest::Formats => Ok(json!(formats())),
        BooksImportRequest::Choose {
            project_id,
            book,
            folders,
        } => {
            desktop.current(Some(project_id))?;
            open(project_id, book, pick(app, &labels, folders)?)
        }
        BooksImportRequest::Dropped { project_id, book } => {
            let paths = std::mem::take(&mut *desktop.dropped.lock().map_err(message)?);
            open(project_id, book, paths)
        }
        BooksImportRequest::Plan {
            project_id,
            answers,
        } => {
            let editor = desktop.current(Some(project_id))?;
            let plan = editor
                .plan_books(&chosen(project_id)?, &answers)
                .map_err(explained)?;
            serde_json::to_value(plan).map_err(message)
        }
        BooksImportRequest::Import {
            project_id,
            answers,
        } => {
            let editor = desktop.current(Some(project_id))?;
            let first = labels.get("first-book-title");
            let workspace = editor
                .import_books(&chosen(project_id)?, &answers, first)
                .map_err(explained)?;
            *desktop.pending_books.lock().map_err(message)? = None;
            serde_json::to_value(workspace).map_err(message)
        }
        BooksImportRequest::ImportBookFile {
            project_id,
            chapters,
            title,
            book,
        } => {
            let editor = desktop.current(Some(project_id))?;
            let Picked::File(file) = picked(project_id)? else {
                return Err(AGAIN.into());
            };
            let target = match &title {
                Some(title) => FileTarget::New {
                    title,
                    first_title: labels.get("first-book-title"),
                },
                None => FileTarget::Append(book),
            };
            let workspace = editor
                .import_book_file(&file, &chapters, target)
                .map_err(explained)?;
            *desktop.pending_books.lock().map_err(message)? = None;
            serde_json::to_value(workspace).map_err(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::by_number;

    #[test]
    fn volumes_are_sorted_by_their_number() {
        let mut names = ["Tome 10", "tome 2", "Tome 1", "Tome 1 bis", "Prologue"];
        names.sort_by(|left, right| by_number(left, right));
        assert_eq!(
            names,
            ["Prologue", "Tome 1", "Tome 1 bis", "tome 2", "Tome 10"]
        );
    }

    #[cfg(all(
        feature = "import-docx",
        feature = "import-epub",
        feature = "import-pdf"
    ))]
    #[test]
    fn the_import_follows_what_was_picked() {
        use super::{Source, recognize};
        use std::fs;

        let scratch = tempfile::tempdir().unwrap();
        let path = |name: &str| scratch.path().join(name);
        let write = |name: &str| {
            fs::create_dir_all(path(name).parent().unwrap()).unwrap();
            fs::write(path(name), "").unwrap();
        };
        for name in [
            "saga/tome 10/narrative.toml",
            "saga/tome 2/narrative.toml",
            "saga/notes.md",
            "chapitres/10.md",
            "chapitres/2.md",
            "chapitres/image.png",
            "livre/roman.EPUB",
            "autre.epub",
            "roman.pdf",
            "roman.docx",
            "word/~$roman.docx",
            "word/roman.docx",
            "un par un/2.docx",
            "un par un/1.docx",
            "ancien.odt",
            "vide/rien.txt",
        ] {
            write(name);
        }
        let see = |names: &[&str]| recognize(&names.iter().map(|it| path(it)).collect::<Vec<_>>());

        let two = Source::Books(vec![path("saga/tome 2")]);
        assert_eq!(see(&["saga/tome 2"]), Ok(two));
        let two = Source::Books(vec![path("saga/tome 2")]);
        assert_eq!(see(&["saga/tome 2/narrative.toml", "saga/tome 2"]), Ok(two));
        let both = Source::Books(vec![path("saga/tome 2"), path("saga/tome 10")]);
        assert_eq!(see(&["saga"]), Ok(both));
        let both = Source::Chapters(vec![path("chapitres/2.md"), path("chapitres/10.md")]);
        assert_eq!(see(&["chapitres"]), Ok(both));
        let one = Source::Chapters(vec![path("saga/notes.md")]);
        assert_eq!(see(&["saga/notes.md"]), Ok(one));
        assert_eq!(see(&["livre"]), Ok(Source::File(path("livre/roman.EPUB"))));
        assert_eq!(see(&["roman.pdf"]), Ok(Source::File(path("roman.pdf"))));

        assert_eq!(see(&["roman.docx"]), Ok(Source::File(path("roman.docx"))));
        assert_eq!(see(&["word"]), Ok(Source::File(path("word/roman.docx"))));

        let parts = ["un par un/1.docx", "un par un/2.docx"];
        let both = || Ok(Source::Parts(parts.map(path).to_vec()));
        assert_eq!(see(&["un par un"]), both());
        assert_eq!(see(&["un par un", "un par un/2.docx"]), both());
        assert_eq!(see(&["roman.docx", "roman.pdf"]), Err("import-one-file"));

        assert_eq!(see(&["livre", "autre.epub"]), Err("import-one-file"));
        assert_eq!(see(&["autre.epub", "chapitres"]), Err("import-mixed"));
        for unknown in ["ancien.odt", "vide", "missing.md5"] {
            assert_eq!(see(&[unknown]), Err("import-unknown"));
        }
    }
}
