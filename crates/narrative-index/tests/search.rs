use narrative_index::{EarlierScenes, Error, MAX_LIMIT, refresh, search, search_earlier_scenes};
use narrative_project::Project;
use rusqlite::Connection;
use std::{fs, path::PathBuf};
use uuid::Uuid;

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
        let input = self.directory.path().join(name);
        fs::write(&input, text).unwrap();
        self.project.import(&input).unwrap();
    }

    fn edit(&self, name: &str, text: &str) {
        fs::write(self.root.join("manuscript").join(name), text).unwrap();
    }
}

#[test]
fn scoped_search_rejects_a_revision_that_is_no_longer_current() {
    let book = TestBook::new();
    book.import(
        "chapter.md",
        "Mina ouvre la porte.\n\n***\n\nMina ferme la porte.\n",
    );
    let frozen = book.project.chapter(1).unwrap();
    let scope = || EarlierScenes {
        document_id: frozen.chapter().document_id,
        revision_id: frozen.revision().id,
        revision_sha256: &frozen.revision().sha256,
        before_scene: 2,
    };
    let hits = search_earlier_scenes(&book.project, scope(), "mina", 8)
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].scene, 1);
    book.edit(
        "chapter.md",
        "Mina répond.\n\n***\n\nMina ferme la porte.\n",
    );
    book.project.index_changed().unwrap();
    assert!(matches!(
        search_earlier_scenes(&book.project, scope(), "mina", 8),
        Err(Error::StaleScope)
    ));
}

#[test]
fn search_normalizes_terms_and_returns_exact_source_with_literal_phrase_syntax() {
    let book = TestBook::new();
    let source =
        "# Chapitre\r\n\r\n— « Noe\u{308}l approche », dit Maëlle.\r\n\r\n— Noël repart.\r\n";
    book.import("chapter.md", source);
    fs::create_dir(book.root.join("planning")).unwrap();
    fs::write(book.root.join("planning/notes.md"), "coccinelle").unwrap();

    let results = search(&book.project, "NOEL APPROCHE", MAX_LIMIT).unwrap();
    let [hit] = results.hits.as_slice() else {
        panic!("expected exactly one phrase hit, got {results:?}");
    };
    let frozen = book.project.chapter(1).unwrap();
    let reference = &hit.source_ref;
    assert_eq!(reference.document_id, frozen.chapter().document_id);
    assert_eq!(reference.revision_id, frozen.revision().id);
    assert_eq!(reference.revision_sha256, frozen.revision().sha256);
    let block = &frozen.revision().scenes[0].blocks[1];
    assert_eq!(reference.block_id, block.id);
    assert_eq!(reference.byte_range, block.byte_range);
    assert_eq!(
        reference.byte_range.slice(source),
        Some(hit.preview.as_str())
    );
    assert!(hit.preview.contains("Noe\u{308}l"));
    assert!(!hit.preview_truncated);
    assert!(
        search(&book.project, "Noël\" OR Maëlle", MAX_LIMIT)
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(
        search(&book.project, "coccinelle", MAX_LIMIT)
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(matches!(
        search(&book.project, "\"***\"", MAX_LIMIT),
        Err(Error::InvalidQuery)
    ));
    assert!(matches!(
        search(&book.project, "Noël", 0),
        Err(Error::InvalidLimit)
    ));
}

#[test]
fn refresh_only_reindexes_new_revisions_and_rebuilds_an_absent_database() {
    let book = TestBook::new();
    book.import("one.md", "Violette.\n");
    book.import("two.md", "Tournesol.\n");
    assert_eq!(refresh(&book.project).unwrap(), 2);
    assert_eq!(refresh(&book.project).unwrap(), 0);

    let before = search(&book.project, "tournesol", 1)
        .unwrap()
        .hits
        .pop()
        .unwrap();
    book.edit("one.md", "Marguerite.\n");
    assert_eq!(search(&book.project, "violette", 1).unwrap().hits.len(), 1);
    assert!(
        search(&book.project, "marguerite", 1)
            .unwrap()
            .hits
            .is_empty()
    );

    assert_eq!(book.project.index_changed().unwrap(), 1);
    assert_eq!(refresh(&book.project).unwrap(), 1);
    assert_eq!(refresh(&book.project).unwrap(), 0);
    assert!(
        search(&book.project, "violette", 1)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(
        search(&book.project, "marguerite", 1).unwrap().hits.len(),
        1
    );
    let after = search(&book.project, "tournesol", 1)
        .unwrap()
        .hits
        .pop()
        .unwrap();
    assert_eq!(before.source_ref, after.source_ref);

    fs::remove_file(book.project.search_database_path().unwrap()).unwrap();
    let rebuilt = search(&book.project, "tournesol", 1)
        .unwrap()
        .hits
        .pop()
        .unwrap();
    assert_eq!(rebuilt.source_ref, before.source_ref);
}

#[test]
fn failed_refresh_rolls_back_all_chapter_updates() {
    let book = TestBook::new();
    book.import("one.md", "Violette.\n");
    book.import("two.md", "Tournesol.\n");
    refresh(&book.project).unwrap();
    let original = book.project.manifest().unwrap();

    book.edit("one.md", "Marguerite.\n");
    let second_revision = "Lilas.\n";
    book.edit("two.md", second_revision);
    book.project.index_changed().unwrap();
    let new = book.project.manifest().unwrap();
    let hash = &new.chapters[1].latest().unwrap().sha256;
    let broken_blob = book.root.join(format!(".narrative/snapshots/{hash}.md"));
    fs::write(&broken_blob, "Damaged").unwrap();

    assert!(matches!(
        refresh(&book.project),
        Err(Error::Project(narrative_project::Error::CorruptSnapshot(_)))
    ));
    let connection = Connection::open(book.project.search_database_path().unwrap()).unwrap();
    let still_indexed: Uuid = connection
        .query_row(
            "SELECT revision_id FROM indexed_documents WHERE chapter_index = 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(still_indexed, original.chapters[0].latest().unwrap().id);
    drop(connection);
    fs::write(&broken_blob, second_revision).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), 2);
    assert_eq!(search(&book.project, "lilas", 1).unwrap().hits.len(), 1);
}

#[test]
fn ranked_output_is_bounded_and_ties_follow_manuscript_order() {
    let book = TestBook::new();
    let long_block = "é".repeat(300);
    book.import("first.md", &format!("Signal {long_block}.\n"));
    book.import("second.md", &format!("Signal {long_block}.\n"));
    let results = search(&book.project, "signal", 1).unwrap();
    let [hit] = results.hits.as_slice() else {
        panic!("expected one limited result, got {results:?}");
    };
    assert_eq!(hit.file_name, "first.md");
    assert!(hit.preview_truncated);
    assert_eq!(hit.preview.chars().count(), 240);
    assert!(hit.source_ref.byte_range.end > hit.preview.len());
}

#[test]
fn a_damaged_index_is_made_again_and_a_foreign_one_is_left_alone() {
    let book = TestBook::new();
    book.import("chapter.md", "Mina ouvre la porte.\n");
    let found = || search(&book.project, "mina", 8).unwrap().hits.len();
    assert_eq!(found(), 1);
    let path = book.root.join(".narrative/index.sqlite");

    fs::write(&path, "broken").unwrap();
    assert_eq!(found(), 1);
    let aside = book.root.join(".narrative/index.sqlite-damaged");
    assert_eq!(fs::read(&aside).unwrap(), b"broken");

    // Damage past the first page.
    let mut bytes = fs::read(&path).unwrap();
    bytes[4096..].fill(7);
    fs::write(&path, bytes).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), 1);
    assert_eq!(found(), 1);

    fs::remove_file(&path).unwrap();
    let foreign = Connection::open(&path).unwrap();
    foreign.execute_batch("CREATE TABLE theirs(a)").unwrap();
    drop(foreign);
    let bytes = fs::read(&path).unwrap();
    assert!(matches!(
        search(&book.project, "mina", 8),
        Err(Error::UnsupportedIndex { .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
