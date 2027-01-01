use narrative_project::{Error, PatchError, Project};
use serde_json::json;
use std::{fs, path::PathBuf};
use uuid::Uuid;

const SOURCE: &str = "\u{feff}# Gare\r\n\r\nUne porte grince.\r\n\r\nLe quai est vide.";

#[test]
fn opening_a_project_ignores_local_state_without_replacing_custom_rules() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let ignore = root.join(".narrative/.gitignore");
    let defaults =
        b"/index.sqlite\n/index.sqlite-*\n/write.lock\n/usage/\n/specialist-runs/\n/notebook/\n/notebook-settings.json\n/notebook-shelves.json\n/notebook-history/\n/notebook-trash/\n/notebook-drafts/\n/library/\n/bible-view.json\n/analysis/readings.sqlite-*\n";
    assert_eq!(fs::read(&ignore).unwrap(), defaults);
    fs::write(
        &ignore,
        b"# Custom\r\n/write.lock\r\n/usage/\r\n/local-notes",
    )
    .unwrap();
    for _ in 0..2 {
        Project::open(root).unwrap();
        assert_eq!(
            fs::read(&ignore).unwrap(),
            b"# Custom\r\n/write.lock\r\n/usage/\r\n/local-notes\r\n/specialist-runs/\r\n/notebook/\r\n/notebook-settings.json\r\n/notebook-shelves.json\r\n/notebook-history/\r\n/notebook-trash/\r\n/notebook-drafts/\r\n/library/\r\n/bible-view.json\r\n/analysis/readings.sqlite-*\r\n"
        );
    }
    fs::remove_file(&ignore).unwrap();
    Project::open(root).unwrap();
    assert_eq!(fs::read(ignore).unwrap(), defaults);
}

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
        let path = self.directory.path().join(name);
        fs::write(&path, text).unwrap();
        self.project.import(&path).unwrap();
    }

    fn working(&self) -> PathBuf {
        self.root.join("manuscript/chapter.md")
    }

    fn manifest(&self) -> PathBuf {
        self.root.join(".narrative/manifest.json")
    }

    fn journal(&self) -> PathBuf {
        self.root.join(".narrative/pending-write.json")
    }
}

#[test]
fn save_noop_undo_and_restore_keep_exact_bytes_and_history() {
    let book = TestBook::new();
    book.import("other.md", "Autre chapitre.\r\n");
    let original = book.project.chapter(1).unwrap();
    let id = original.revision().id;
    let original_manifest = fs::read(book.manifest()).unwrap();
    let noop = book.project.save_chapter(1, id, SOURCE).unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.revision_id, id);
    assert_eq!(fs::read(book.manifest()).unwrap(), original_manifest);
    assert!(
        matches!(book.project.undo_chapter(1, id), Err(Error::NoParentRevision(base)) if base == id)
    );

    let changed = SOURCE.replace("grince", "claque");
    let saved = book.project.save_chapter(1, id, &changed).unwrap();
    assert!(saved.changed);
    assert_ne!(saved.revision_id, id);
    assert_eq!(fs::read(book.working()).unwrap(), changed.as_bytes());
    let latest = book.project.chapter(1).unwrap();
    assert_eq!(latest.revision().parent_revision_id, Some(id));
    assert!(latest.revision().restored_from_revision_id.is_none());
    assert_eq!(
        latest.revision().scenes[0].blocks[2].id,
        original.revision().scenes[0].blocks[2].id
    );

    let undone = book.project.undo_chapter(1, saved.revision_id).unwrap();
    assert_eq!(undone.revision_sha256, original.revision().sha256);
    assert_ne!(undone.revision_id, id);
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    let current = book.project.chapter(1).unwrap();
    assert_eq!(
        current.revision().parent_revision_id,
        Some(saved.revision_id)
    );
    assert_eq!(current.revision().restored_from_revision_id, Some(id));
    assert_eq!(
        current.revision().scenes[0].blocks[1].id,
        original.revision().scenes[0].blocks[1].id
    );

    let restored = book
        .project
        .restore_chapter(1, undone.revision_id, saved.revision_id)
        .unwrap();
    assert_ne!(restored.revision_id, saved.revision_id);
    assert_eq!(restored.revision_sha256, saved.revision_sha256);
    assert_eq!(fs::read(book.working()).unwrap(), changed.as_bytes());
    let final_chapter = book.project.chapter(1).unwrap();
    assert_eq!(
        final_chapter.revision().parent_revision_id,
        Some(undone.revision_id)
    );
    assert_eq!(
        final_chapter.revision().restored_from_revision_id,
        Some(saved.revision_id)
    );
    assert_eq!(final_chapter.chapter().revisions.len(), 4);
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        SOURCE
    );
    assert_eq!(
        book.project.load_snapshot(latest.revision()).unwrap(),
        changed
    );
    assert_eq!(
        book.project.chapter(2).unwrap().chapter().revisions.len(),
        1
    );
    assert!(!book.journal().exists());
}

#[test]
fn stale_writes_and_external_edits_are_rejected_without_overwriting() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap().revision().id;
    let changed = SOURCE.replace("grince", "claque");
    let saved = book.project.save_chapter(1, original, &changed).unwrap();
    assert!(matches!(
        book.project.undo_chapter(1, original),
        Err(Error::StaleRevision { requested, current }) if requested == original && current == saved.revision_id
    ));
    assert!(matches!(
        book.project.save_chapter(1, original, SOURCE),
        Err(Error::StaleRevision { .. })
    ));
    assert!(matches!(
        book.project
            .restore_chapter(1, saved.revision_id, Uuid::nil()),
        Err(Error::UnknownRevision(_))
    ));

    let external = b"Original editor's unsaved revision";
    fs::write(book.working(), external).unwrap();
    assert!(matches!(
        book.project.save_chapter(1, saved.revision_id, SOURCE),
        Err(Error::UnindexedChapter(_))
    ));
    assert!(matches!(
        book.project.restore_chapter(1, saved.revision_id, original),
        Err(Error::UnindexedChapter(_))
    ));
    assert!(matches!(
        book.project.undo_chapter(1, saved.revision_id),
        Err(Error::UnindexedChapter(_))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), external);
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        2
    );
}

#[test]
fn restore_recreates_a_missing_file_and_rejects_a_corrupt_snapshot() {
    let book = TestBook::new();
    let initial = book.project.chapter(1).unwrap();
    let base = initial.revision();
    let changed = book
        .project
        .save_chapter(1, base.id, "Le quai et la pluie.\r\n")
        .unwrap();
    fs::remove_file(book.working()).unwrap();
    assert!(matches!(
        book.project.undo_chapter(1, changed.revision_id),
        Err(Error::UnindexedChapter(_))
    ));
    let restored = book
        .project
        .restore_chapter(1, changed.revision_id, base.id)
        .unwrap();
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    assert_eq!(restored.revision_sha256, base.sha256);
    assert_ne!(restored.revision_id, base.id);
    assert_eq!(
        book.project
            .chapter(1)
            .unwrap()
            .revision()
            .restored_from_revision_id,
        Some(base.id)
    );

    fs::write(
        book.root.join(format!(
            ".narrative/snapshots/{}.md",
            changed.revision_sha256
        )),
        "Damaged snapshot",
    )
    .unwrap();
    assert!(matches!(
        book.project
            .restore_chapter(1, restored.revision_id, changed.revision_id),
        Err(Error::CorruptSnapshot(_))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
}

#[test]
fn restore_reparses_historical_bytes_under_the_current_scene_separator() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap().revision().id;
    let historical = format!("{SOURCE}\r\n\r\n***\r\n\r\nDernière scène.");
    let saved = book.project.save_chapter(1, original, &historical).unwrap();
    assert_eq!(book.project.chapter(1).unwrap().revision().scenes.len(), 2);
    let config = book.root.join("narrative.toml");
    let changed = fs::read_to_string(&config)
        .unwrap()
        .replace("\"***\"", "\"---\"");
    fs::write(config, changed).unwrap();
    let project = Project::open(&book.root).unwrap();
    assert_eq!(project.index_changed().unwrap(), 1);
    let latest = project.chapter(1).unwrap().revision().id;
    let altered = project.save_chapter(1, latest, "Autre version.").unwrap();

    project
        .restore_chapter(1, altered.revision_id, saved.revision_id)
        .unwrap();
    let result = project.chapter(1).unwrap();
    assert_eq!(result.source(), historical);
    assert_eq!(result.revision().scene_separator, "---");
    assert_eq!(result.revision().scenes.len(), 1);
    assert_eq!(
        result.revision().restored_from_revision_id,
        Some(saved.revision_id)
    );
}

#[test]
fn save_restore_and_undo_apply_the_same_passage_locks() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap().revision().id;
    let changed = SOURCE.replace("grince", "claque");
    let saved = book.project.save_chapter(1, original, &changed).unwrap();
    let locked = book.project.chapter(1).unwrap().revision().scenes[0].blocks[1].id;
    book.project.set_passage_lock(1, locked, true).unwrap();
    for rejected in [
        book.project.save_chapter(1, saved.revision_id, SOURCE),
        book.project.restore_chapter(1, saved.revision_id, original),
        book.project.undo_chapter(1, saved.revision_id),
    ] {
        assert!(
            matches!(rejected, Err(Error::Patch(PatchError::Locked(block))) if block == locked)
        );
    }
    let unrelated = changed.replace("vide", "silencieux");
    let accepted = book
        .project
        .save_chapter(1, saved.revision_id, &unrelated)
        .unwrap();
    assert_eq!(
        book.project.chapter(1).unwrap().revision().scenes[0].blocks[1].id,
        locked
    );
    assert!(book.project.undo_chapter(1, accepted.revision_id).is_ok());
    assert_eq!(fs::read_to_string(book.working()).unwrap(), changed);
}

#[test]
fn recover_checks_journal_phases_and_preserves_a_conflicting_working_file() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let base_manifest = fs::read(book.manifest()).unwrap();
    let saved_text = SOURCE.replace("grince", "claque");
    let saved = book
        .project
        .save_chapter(1, original.revision().id, &saved_text)
        .unwrap();
    let latest = book.project.chapter(1).unwrap();
    let saved_manifest = fs::read(book.manifest()).unwrap();
    let pending = serde_json::to_vec(&json!({
        "schema_version": 1,
        "receipt": saved,
        "base_revision_id": original.revision().id,
        "base_revision": original.revision().sha256,
        "revision": latest.revision(),
    }))
    .unwrap();

    fs::write(book.manifest(), &base_manifest).unwrap();
    fs::write(book.working(), SOURCE).unwrap();
    fs::write(book.journal(), &pending).unwrap();
    assert!(book.project.recover_manuscript_write().unwrap().is_none());
    assert!(!book.journal().exists());
    assert_eq!(fs::read(book.manifest()).unwrap(), base_manifest);

    fs::write(book.working(), "Concurrent editor").unwrap();
    fs::write(book.journal(), &pending).unwrap();
    assert!(matches!(
        book.project.recover_manuscript_write(),
        Err(Error::PendingWriteConflict(document)) if document == saved.document_id
    ));
    assert!(book.journal().exists());
    assert_eq!(
        fs::read_to_string(book.working()).unwrap(),
        "Concurrent editor"
    );
    assert_eq!(fs::read(book.manifest()).unwrap(), base_manifest);

    fs::write(book.working(), &saved_text).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    assert_eq!(fs::read(book.manifest()).unwrap(), saved_manifest);
    assert!(!book.journal().exists());
    fs::write(book.journal(), &pending).unwrap();
    assert_eq!(
        book.project
            .recover_manuscript_write()
            .unwrap()
            .unwrap()
            .revision_id,
        saved.revision_id
    );
    assert_eq!(fs::read(book.manifest()).unwrap(), saved_manifest);
    assert!(!book.journal().exists());
}

#[cfg(windows)]
#[test]
fn a_real_manifest_replace_failure_leaves_an_exact_recoverable_write() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    let book = TestBook::new();
    let before = book.project.chapter(1).unwrap();
    let current = before.revision().id;
    // Let the service read the manifest while withholding share-delete, which
    // a Windows rename over an open destination needs.
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.manifest())
        .unwrap();
    let changed = SOURCE.replace("grince", "claque");
    assert!(
        matches!(book.project.save_chapter(1, current, &changed), Err(Error::Io { path, .. }) if path.ends_with("manifest.json"))
    );
    assert!(book.journal().exists());
    assert_eq!(fs::read_to_string(book.working()).unwrap(), changed);
    assert_eq!(
        book.project.manifest().unwrap().chapters[0]
            .latest()
            .unwrap()
            .id,
        current
    );
    drop(guard);
    let recovered = book.project.recover_manuscript_write().unwrap().unwrap();
    assert_eq!(
        book.project.chapter(1).unwrap().revision().id,
        recovered.revision_id
    );
    assert_eq!(
        book.project.load_snapshot(before.revision()).unwrap(),
        SOURCE
    );
    assert!(!book.journal().exists());
}
