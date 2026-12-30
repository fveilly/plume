use narrative_core::ContentHash;
use narrative_project::{Error, ManuscriptWatcher, Project};
use serde_json::json;
use std::{fs, path::PathBuf};
use uuid::Uuid;

const SOURCE: &str = "\u{feff}# Gare\r\n\r\nLa pendule retarde.";

struct TestBook {
    directory: tempfile::TempDir,
    project: Project,
    root: PathBuf,
}

impl TestBook {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
        let book = Self {
            directory,
            project,
            root,
        };
        book.import("chapter.md", SOURCE);
        book
    }

    fn import(&self, name: &str, text: &str) {
        let source = self.directory.path().join(name);
        fs::write(&source, text).unwrap();
        self.project.import(&source).unwrap();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.join("manuscript").join(name)
    }

    fn journal(&self) -> PathBuf {
        self.root.join(".narrative/pending-rename.json")
    }
}

#[test]
fn rename_and_move_preserve_exact_bytes_and_every_source_identity() {
    let book = TestBook::new();
    book.import("two.md", "Autre chapitre.");
    book.import("three.md", "Troisième chapitre.");
    let original = book.project.chapter(1).unwrap();
    let id = original.chapter().document_id;
    let refs = original
        .revision()
        .source_ref(id, &original.revision().scenes[0].blocks[1]);
    let renamed = book.project.rename_chapter(id, "La gare.md").unwrap();
    assert!(renamed.changed);
    assert_eq!(renamed.chapter, 1);
    assert!(!book.file("chapter.md").exists());
    assert_eq!(
        fs::read(book.file("La gare.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(!book.journal().exists());

    let moved = book.project.move_chapter(id, 3).unwrap();
    assert!(moved.changed);
    assert_eq!(moved.chapter, 3);
    assert_eq!(
        book.project.chapter(1).unwrap().chapter().file_name,
        "two.md"
    );
    assert_eq!(
        book.project.chapter(2).unwrap().chapter().file_name,
        "three.md"
    );
    let current = book.project.chapter(3).unwrap();
    assert_eq!(current.chapter().document_id, id);
    assert_eq!(current.chapter().revisions.len(), 1);
    assert_eq!(
        current.revision().scenes[0].id,
        original.revision().scenes[0].id
    );
    assert_eq!(
        current
            .revision()
            .source_ref(id, &current.revision().scenes[0].blocks[1]),
        refs
    );
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        SOURCE
    );
    assert!(!book.project.move_chapter(id, 3).unwrap().changed);
    assert!(
        !book
            .project
            .rename_chapter(id, "La gare.md")
            .unwrap()
            .changed
    );
    assert!(matches!(
        book.project.move_chapter(id, 0),
        Err(Error::UnknownChapter(0))
    ));
    assert!(matches!(
        book.project.move_chapter(id, 4),
        Err(Error::UnknownChapter(4))
    ));
    assert!(matches!(
        book.project.move_chapter(Uuid::nil(), 1),
        Err(Error::UnknownDocument(_))
    ));
}

#[test]
fn a_case_only_rename_updates_the_exact_directory_spelling() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let renamed = book
        .project
        .rename_chapter(original.chapter().document_id, "Chapter.md")
        .unwrap();
    assert_eq!(renamed.file_name, "Chapter.md");
    let mut files = fs::read_dir(book.root.join("manuscript")).unwrap();
    assert_eq!(files.next().unwrap().unwrap().file_name(), "Chapter.md");
    assert!(files.next().is_none());
    let actual = book.project.chapter(1).unwrap();
    assert_eq!(actual.revision().id, original.revision().id);
    assert_eq!(actual.source(), SOURCE);
}

#[test]
fn rename_rejects_nonportable_and_occupied_names_without_overwriting() {
    let book = TestBook::new();
    book.import("two.md", "Registered other chapter.");
    let id = book.project.chapter(1).unwrap().chapter().document_id;
    fs::write(book.file("Unregistered.md"), "Unregistered working file.").unwrap();
    for path in ["../outside.md", "CON.md"] {
        assert!(matches!(
            book.project.rename_chapter(id, path),
            Err(Error::InvalidFileName(_))
        ));
    }
    for occupied in ["TWO.md", "unregistered.md", "Unregistered.md"] {
        assert!(matches!(
            book.project.rename_chapter(id, occupied),
            Err(Error::ChapterNameInUse(_))
        ));
    }
    assert_eq!(fs::read_to_string(book.file("chapter.md")).unwrap(), SOURCE);
    assert_eq!(
        fs::read_to_string(book.file("Unregistered.md")).unwrap(),
        "Unregistered working file."
    );
    assert!(!book.journal().exists());
}

#[test]
fn adopting_an_external_rename_requires_exact_bytes_and_resumes_watching() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let id = original.chapter().document_id;
    let mut watcher = ManuscriptWatcher::new(&book.project);
    watcher.poll().unwrap();
    fs::write(book.file("new.md"), SOURCE).unwrap();
    assert!(matches!(
        book.project.adopt_chapter_rename(id, "new.md"),
        Err(Error::AdoptSourcePresent(_))
    ));
    fs::rename(book.file("chapter.md"), book.file("original-copy.md")).unwrap();
    assert_eq!(watcher.poll().unwrap().problems.len(), 1);
    fs::write(book.file("new.md"), "Unrelated content.").unwrap();
    assert!(matches!(
        book.project.adopt_chapter_rename(id, "new.md"),
        Err(Error::AdoptContentMismatch(_))
    ));
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].file_name,
        "chapter.md"
    );

    let adopted = book
        .project
        .adopt_chapter_rename(id, "original-copy.md")
        .unwrap();
    assert_eq!(adopted.document_id, id);
    assert!(watcher.poll().unwrap().refresh_search);
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.revision().id, original.revision().id);
    let changed = SOURCE.replace("retarde", "s'arrête");
    fs::write(book.file("original-copy.md"), &changed).unwrap();
    assert_eq!(watcher.poll().unwrap().recorded, 0);
    assert_eq!(watcher.poll().unwrap().recorded, 1);
    assert_eq!(book.project.chapter(1).unwrap().source(), changed);
}

#[test]
fn a_managed_rename_keeps_unrecorded_working_bytes() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let changed = SOURCE.replace("retarde", "avance");
    fs::write(book.file("chapter.md"), &changed).unwrap();
    book.project
        .rename_chapter(original.chapter().document_id, "clock.md")
        .unwrap();
    assert!(!book.file("chapter.md").exists());
    assert_eq!(fs::read_to_string(book.file("clock.md")).unwrap(), changed);
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        1
    );
    assert_eq!(book.project.index_changed().unwrap(), 1);
    assert_eq!(
        book.project
            .chapter(1)
            .unwrap()
            .revision()
            .parent_revision_id,
        Some(original.revision().id)
    );
}

#[test]
fn recovery_resumes_a_staged_rename_and_leaves_an_unrelated_destination_alone() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let id = original.chapter().document_id;
    let transaction = Uuid::new_v4();
    let witness = book
        .root
        .join(format!(".narrative/rename-{transaction}.link"));
    let staged = book
        .root
        .join(format!(".narrative/rename-{transaction}.md"));
    let old = book.file("chapter.md");
    let new = book.file("quai.md");
    let journal = serde_json::to_vec(&json!({
        "schema_version": 1,
        "transaction_id": transaction,
        "document_id": id,
        "revision_id": original.revision().id,
        "revision_sha256": original.revision().sha256,
        "working_sha256": ContentHash::of(SOURCE.as_bytes()),
        "old_name": "chapter.md",
        "new_name": "quai.md",
    }))
    .unwrap();
    fs::write(book.journal(), &journal).unwrap();
    assert!(book.project.recover_chapter_rename().unwrap().is_none());
    assert!(!book.journal().exists());
    assert!(old.exists());

    fs::write(book.journal(), journal).unwrap();
    fs::hard_link(&old, &witness).unwrap();
    fs::rename(&old, &staged).unwrap();
    fs::write(&new, SOURCE).unwrap();
    assert!(matches!(
        book.project.recover_chapter_rename(),
        Err(Error::PendingRenameConflict(found)) if found == transaction
    ));
    assert_eq!(fs::read_to_string(&new).unwrap(), SOURCE);
    assert!(!same_file::is_same_file(&new, &witness).unwrap());
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].file_name,
        "chapter.md"
    );
    fs::rename(&new, book.file("independent-copy.md")).unwrap();
    let recovered = book.project.recover_chapter_rename().unwrap().unwrap();
    assert_eq!(recovered.file_name, "quai.md");
    assert_eq!(fs::read_to_string(new).unwrap(), SOURCE);
    assert_eq!(
        book.project.chapter(1).unwrap().revision().id,
        original.revision().id
    );
    assert!(!staged.exists() && !witness.exists() && !book.journal().exists());
}

#[cfg(windows)]
#[test]
fn recovery_finishes_an_actual_failed_manifest_replacement() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    let book = TestBook::new();
    let before = book.project.chapter(1).unwrap();
    let id = before.chapter().document_id;
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.root.join(".narrative/manifest.json"))
        .unwrap();
    assert!(matches!(
        book.project.rename_chapter(id, "updated.md"),
        Err(Error::Io { path, .. }) if path.ends_with("manifest.json")
    ));
    assert!(book.journal().exists());
    assert!(!book.file("chapter.md").exists());
    assert_eq!(fs::read_to_string(book.file("updated.md")).unwrap(), SOURCE);
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].file_name,
        "chapter.md"
    );
    drop(guard);
    assert_eq!(
        book.project
            .recover_chapter_rename()
            .unwrap()
            .unwrap()
            .file_name,
        "updated.md"
    );
    let after = book.project.chapter(1).unwrap();
    assert_eq!(after.revision().id, before.revision().id);
    assert!(!book.journal().exists());
}
