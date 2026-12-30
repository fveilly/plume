use narrative_project::{Error, FrozenChapter, Project, RevisionBinding, SceneLayoutEdit};
use serde_json::json;
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Book {
    _directory: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn new(source: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let incoming = directory.path().join("chapter.md");
        fs::write(&incoming, source).unwrap();
        project.import(&incoming).unwrap();
        Self {
            _directory: directory,
            root,
            project,
        }
    }

    fn working(&self) -> PathBuf {
        self.root.join("manuscript/chapter.md")
    }
}

fn binding(chapter: &FrozenChapter) -> RevisionBinding {
    RevisionBinding {
        document_id: chapter.chapter().document_id,
        revision_id: chapter.revision().id,
        sha256: chapter.revision().sha256.clone(),
    }
}

#[test]
fn removing_scenes_preserves_bom_crlf_duplicate_ids_and_undo_bytes() {
    let source = "\u{feff}# A\r\n\r\nSame.\r\n\r\n***\r\n\r\n# B\r\n\r\nRemove.\r\n\r\n***\r\n\r\n# C\r\n\r\nSame.\r\n";
    let book = Book::new(source);
    let original = book.project.chapter(1).unwrap();
    let scenes = &original.revision().scenes;
    let middle = scenes[1].id;
    book.project
        .set_scene_title(&binding(&original), middle, None, Some("Bout".into()))
        .unwrap();
    book.project
        .remove_scene(&binding(&original), middle)
        .unwrap();
    let updated = book.project.chapter(1).unwrap();
    assert_eq!(
        updated.source(),
        "\u{feff}# A\r\n\r\nSame.\r\n\r\n***\r\n\r\n# C\r\n\r\nSame.\r\n"
    );
    for (current, old) in updated
        .revision()
        .scenes
        .iter()
        .zip([&scenes[0], &scenes[2]])
    {
        assert_eq!(current.id, old.id);
        assert_eq!(current.blocks[1].id, old.blocks[1].id);
    }
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        source
    );
    assert!(matches!(
        book.project.remove_scene(&binding(&original), middle),
        Err(Error::StaleRevision { .. })
    ));
    book.project.undo_chapter_bound(&binding(&updated)).unwrap();
    let restored = book.project.chapter(1).unwrap();
    assert_eq!(restored.source(), source);
    assert_eq!(restored.revision().scenes[1].id, middle);
    assert_eq!(restored.chapter().scene_titles[&middle], "Bout");

    book.project
        .remove_scene(&binding(&restored), scenes[0].id)
        .unwrap();
    let after_first = book.project.chapter(1).unwrap();
    assert!(after_first.source().starts_with('\u{feff}'));
    assert_eq!(after_first.revision().scenes[0].id, middle);
    book.project
        .remove_scene(&binding(&after_first), scenes[2].id)
        .unwrap();
    let after_last = book.project.chapter(1).unwrap();
    assert!(!after_last.source().contains("***"));
    assert_eq!(after_last.revision().scenes[0].id, middle);
    book.project
        .remove_scene(&binding(&after_last), middle)
        .unwrap();
    let empty = book.project.chapter(1).unwrap();
    assert_eq!(empty.source(), "\u{feff}");
    assert!(empty.revision().scenes[0].blocks.is_empty());
}

#[test]
fn removing_a_manually_bounded_scene_keeps_the_other_anchors() {
    let book = Book::new("One.\n\nTwo.\n\nThree.");
    for block in [1, 2] {
        let current = book.project.chapter(1).unwrap();
        let id = current
            .revision()
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .nth(block)
            .unwrap()
            .id;
        book.project
            .edit_scene_layout(1, current.revision().id, SceneLayoutEdit::SplitBefore(id))
            .unwrap();
    }
    let original = book.project.chapter(1).unwrap();
    let scenes = &original.revision().scenes;
    book.project
        .remove_scene(&binding(&original), scenes[1].id)
        .unwrap();
    let updated = book.project.chapter(1).unwrap();
    assert_eq!(updated.source(), "One.\n\nThree.");
    assert_eq!(updated.revision().scenes[1].id, scenes[2].id);
    assert_eq!(
        updated.revision().manual_scene_starts,
        Some(vec![scenes[2].blocks[0].id])
    );
}

#[test]
fn archiving_moves_exact_bytes_and_history_and_allows_reusing_the_filename() {
    let source = "\u{feff}Une phrase.\r\n";
    let book = Book::new(source);
    let original = book.project.chapter(1).unwrap();
    let base = binding(&original);
    fs::write(book.working(), "External edit").unwrap();
    assert!(matches!(
        book.project.archive_chapter(&base, "chapter.md"),
        Err(Error::UnindexedChapter(_))
    ));
    fs::write(book.working(), source).unwrap();
    book.project.archive_chapter(&base, "chapter.md").unwrap();
    book.project.archive_chapter(&base, "chapter.md").unwrap();
    let manifest = book.project.manifest().unwrap();
    assert!(manifest.chapters.is_empty());
    assert_eq!(manifest.archived_chapters[0].document_id, base.document_id);
    assert_eq!(
        book.project
            .load_snapshot(manifest.archived_chapters[0].latest().unwrap())
            .unwrap(),
        source
    );
    let archived = book.root.join(format!(
        ".narrative/archived-chapters/{}/chapter.md",
        base.document_id
    ));
    assert_eq!(fs::read(&archived).unwrap(), source.as_bytes());
    assert!(!book.working().exists());
    assert!(
        book.project
            .create_blank_chapter(base.document_id, "chapter.md")
            .is_err()
    );
    book.project
        .create_blank_chapter(Uuid::new_v4(), "chapter.md")
        .unwrap();
    book.project.archive_chapter(&base, "chapter.md").unwrap();
    assert_eq!(fs::read(book.working()).unwrap(), b"");
    assert_eq!(fs::read(archived).unwrap(), source.as_bytes());
}

#[test]
fn an_interrupted_archive_recovers_and_never_unlinks_a_replacement() {
    let source = "Keep this source.";
    let book = Book::new(source);
    let base = binding(&book.project.chapter(1).unwrap());
    let transaction = Uuid::new_v4();
    let metadata = book.root.join(".narrative");
    let journal = metadata.join("pending-write.json");
    let staged = metadata.join(format!("archive-{transaction}.md"));
    let witness = metadata.join(format!("archive-{transaction}.link"));
    let archive_dir = metadata.join(format!("archived-chapters/{}", base.document_id));
    fs::create_dir_all(&archive_dir).unwrap();
    fs::write(
        &journal,
        serde_json::to_vec(&json!({
            "schema_version": 1,
            "receipt": {
                "document_id": base.document_id,
                "revision_id": base.revision_id,
                "revision_sha256": base.sha256,
            },
            "archive_transaction": transaction,
            "file_name": "chapter.md",
        }))
        .unwrap(),
    )
    .unwrap();
    fs::hard_link(book.working(), &witness).unwrap();
    fs::rename(book.working(), &staged).unwrap();
    fs::write(book.working(), "Unexpected external file").unwrap();
    assert!(matches!(
        book.project.recover_manuscript_write(),
        Err(Error::PendingWriteConflict(_))
    ));
    assert_eq!(
        fs::read_to_string(book.working()).unwrap(),
        "Unexpected external file"
    );
    assert_eq!(fs::read_to_string(&staged).unwrap(), source);
    fs::rename(book.working(), book.root.join("external.md")).unwrap();
    book.project.recover_manuscript_write().unwrap().unwrap();
    assert!(!journal.exists());
    assert!(!staged.exists());
    assert!(!witness.exists());
    assert_eq!(
        fs::read_to_string(archive_dir.join("chapter.md")).unwrap(),
        source
    );
    assert!(book.project.manifest().unwrap().chapters.is_empty());
}
