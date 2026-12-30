use narrative_project::{ManuscriptWatcher, Project};
use std::{fs, path::PathBuf};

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
        Self {
            directory,
            project,
            root,
        }
    }

    fn import(&self, name: &str, text: &str) {
        let path = self.directory.path().join(name);
        fs::write(&path, text).unwrap();
        self.project.import(&path).unwrap();
    }

    fn working(&self, name: &str) -> PathBuf {
        self.root.join("manuscript").join(name)
    }
}

#[test]
fn watching_waits_for_matching_samples_and_preserves_exact_source_bytes() {
    let book = TestBook::new();
    book.import("one.md", "# Gare\r\n\r\nPorte.");
    book.import("two.md", "Autre chapitre.\r\n");
    let before = book.project.chapter(1).unwrap();
    let untouched = book.project.chapter(2).unwrap().revision().id;
    let mut watch = ManuscriptWatcher::new(&book.project);
    assert!(watch.poll().unwrap().refresh_search);

    let path = book.working("one.md");
    fs::write(&path, "# Gare\r\n\r\nLa porte").unwrap();
    assert_eq!(watch.poll().unwrap().recorded, 0);
    let settled = "# Gare\r\n\r\nLa porte grince.";
    fs::write(&path, settled).unwrap();
    assert_eq!(watch.poll().unwrap().recorded, 0);
    let update = watch.poll().unwrap();
    assert_eq!(update.recorded, 1);
    assert!(update.refresh_search);
    let chapter = book.project.chapter(1).unwrap();
    assert_eq!(chapter.source().as_bytes(), settled.as_bytes());
    assert_eq!(fs::read(path).unwrap(), settled.as_bytes());
    assert_eq!(
        chapter.revision().parent_revision_id,
        Some(before.revision().id)
    );
    assert_eq!(
        book.project.load_snapshot(before.revision()).unwrap(),
        before.source()
    );
    assert_eq!(book.project.chapter(2).unwrap().revision().id, untouched);
    assert_eq!(watch.poll().unwrap().recorded, 0);
    assert_eq!(chapter.chapter().revisions.len(), 2);
}

#[test]
fn invalid_or_missing_files_do_not_block_other_chapters() {
    let book = TestBook::new();
    book.import("one.md", "Premier chapitre.");
    book.import("two.md", "Deuxième chapitre.");
    let one = book.working("one.md");
    let two = book.working("two.md");
    let original = book.project.chapter(1).unwrap().revision().id;
    let mut watch = ManuscriptWatcher::new(&book.project);
    watch.poll().unwrap();

    fs::remove_file(&one).unwrap();
    let removed = watch.poll().unwrap();
    assert!(removed.visibility_changed);
    assert_eq!(removed.problems[0].file_name, "one.md");
    let unchanged = watch.poll().unwrap();
    assert!(!unchanged.visibility_changed);
    assert!(unchanged.problems.is_empty());
    fs::write(&one, [0xff, 0xfe, 0x41]).unwrap();
    fs::write(&two, "Deuxième chapitre changé.").unwrap();
    let problem = watch.poll().unwrap().problems.pop().unwrap();
    assert!(problem.message.contains("UTF-8"));
    let update = watch.poll().unwrap();
    assert_eq!(update.recorded, 1);
    assert!(update.problems.is_empty());
    assert_eq!(
        book.project.manifest().unwrap().chapters[0]
            .latest()
            .unwrap()
            .id,
        original
    );

    fs::write(&one, "Premier chapitre remplacé.").unwrap();
    assert_eq!(watch.poll().unwrap().recorded, 0);
    assert_eq!(watch.poll().unwrap().recorded, 1);
    assert_eq!(
        book.project.chapter(1).unwrap().source(),
        "Premier chapitre remplacé."
    );
}

#[test]
fn foreground_revisions_clear_pending_samples_and_new_imports_are_watched() {
    let book = TestBook::new();
    book.import("one.md", "Ancien contenu.");
    let mut watch = ManuscriptWatcher::new(&book.project);
    watch.poll().unwrap();
    fs::write(book.working("one.md"), "Modification externe.").unwrap();
    assert_eq!(watch.poll().unwrap().recorded, 0);
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let from_foreground = book.project.chapter(1).unwrap().revision().id;
    let update = watch.poll().unwrap();
    assert!(update.refresh_search);
    assert_eq!(update.recorded, 0);
    assert_eq!(
        book.project.chapter(1).unwrap().revision().id,
        from_foreground
    );

    book.import("two.md", "Nouveau chapitre.");
    assert!(watch.poll().unwrap().refresh_search);
    fs::write(book.working("two.md"), "Nouveau chapitre révisé.").unwrap();
    assert_eq!(watch.poll().unwrap().recorded, 0);
    assert_eq!(watch.poll().unwrap().recorded, 1);
    assert_eq!(
        book.project.chapter(2).unwrap().source(),
        "Nouveau chapitre révisé."
    );
}

#[test]
fn watching_registers_stable_new_chapters_in_place_and_in_filename_order() {
    let book = TestBook::new();
    book.import("original.md", "Le manuscrit commence ici.");
    let mut watch = ManuscriptWatcher::new(&book.project);
    assert!(watch.poll().unwrap().refresh_search);
    let original = book.project.chapter(1).unwrap();
    let first = book.working("02 - Le quai.MD");
    let second = book.working("03 - La porte.md");
    fs::write(&second, "Contenu incomplet").unwrap();
    fs::write(book.working("notes.txt"), "Ne fait pas partie du manuscrit").unwrap();
    fs::write(book.working(".draft.md"), "Temporaire").unwrap();
    fs::create_dir(book.working("folder.md")).unwrap();
    fs::write(book.working("folder.md/nested.md"), "Chapitre imbriqué").unwrap();
    assert_eq!(watch.poll().unwrap().discovered, 0);

    let first_text = "\u{feff}# Le quai\r\n\r\nMaëlle attend.\r\n";
    let second_text = "La porte se ferme.\n";
    fs::write(&second, second_text).unwrap();
    fs::write(&first, first_text).unwrap();
    assert_eq!(watch.poll().unwrap().discovered, 0);
    let update = watch.poll().unwrap();
    assert_eq!(update.discovered, 2);
    assert_eq!(update.recorded, 0);
    assert!(update.refresh_search);
    let names = book
        .project
        .manifest()
        .unwrap()
        .chapters
        .into_iter()
        .map(|chapter| chapter.file_name)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["original.md", "02 - Le quai.MD", "03 - La porte.md"]
    );
    let registered = book.project.chapter(2).unwrap();
    assert_eq!(registered.source(), first_text);
    assert_eq!(
        book.project.load_snapshot(registered.revision()).unwrap(),
        first_text
    );
    assert_eq!(fs::read(first).unwrap(), first_text.as_bytes());
    assert_eq!(fs::read(second).unwrap(), second_text.as_bytes());
    assert_eq!(
        book.project.chapter(1).unwrap().revision().id,
        original.revision().id
    );
    assert_eq!(watch.poll().unwrap().discovered, 0);
}

#[test]
fn discovery_does_not_duplicate_a_foreground_import_or_adopt_a_possible_rename() {
    let book = TestBook::new();
    book.import("original.md", "Le quai est désert.");
    let mut watch = ManuscriptWatcher::new(&book.project);
    watch.poll().unwrap();
    let original = book.project.chapter(1).unwrap();
    fs::rename(book.working("original.md"), book.working("renamed.md")).unwrap();
    let separate = book.working("new.md");
    fs::write(&separate, "Un autre chapitre.").unwrap();
    assert_eq!(watch.poll().unwrap().discovered, 0);
    book.project.import(&separate).unwrap();
    assert_eq!(watch.poll().unwrap().discovered, 0);
    assert_eq!(book.project.manifest().unwrap().chapters.len(), 2);
    let adopted = book
        .project
        .adopt_chapter_rename(original.chapter().document_id, "renamed.md")
        .unwrap();
    assert_eq!(adopted.document_id, original.chapter().document_id);
    assert_eq!(
        book.project.chapter(1).unwrap().revision().id,
        original.revision().id
    );
    assert_eq!(watch.poll().unwrap().discovered, 0);
}

#[test]
fn periodic_verification_finds_edits_with_unchanged_filesystem_metadata() {
    let book = TestBook::new();
    book.import("one.md", "Porte ouverte.");
    let path = book.working("one.md");
    let mut watch = ManuscriptWatcher::new(&book.project);
    watch.poll().unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut replacement = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    use std::io::Write;
    replacement.write_all(b"Porte fermee. ").unwrap();
    replacement.set_modified(modified).unwrap();
    drop(replacement);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    assert_eq!(watch.poll().unwrap().recorded, 0);
    assert!((0..40).any(|_| watch.poll().unwrap().recorded == 1));
    assert_eq!(book.project.chapter(1).unwrap().source(), "Porte fermee. ");
}
