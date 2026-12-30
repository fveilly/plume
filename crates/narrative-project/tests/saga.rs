//! Several books in one project: each keeps its chapters, its numbering and its history.

use narrative_project::{CreationPlacement, Error, ManuscriptWatcher, Project, RevisionBinding};
use std::{fs, path::PathBuf};
use uuid::Uuid;
#[cfg(windows)]
use {
    narrative_core::ContentHash,
    narrative_project::{
        PatchEdit, PatchProposal,
        change_impact::{
            Limits, Mutation, Request,
            repairs::{Disposition, Group, Request as RepairRequest, ScenePatch},
        },
    },
};

struct Saga {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Saga {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Les Écluses");
        let project = Project::init_saga(
            &root,
            "fr-FR".parse().unwrap(),
            "***".into(),
            &["Tome 1 : L'arrivée".into(), "La crue".into()],
        )
        .unwrap();
        let saga = Self {
            scratch,
            root,
            project,
        };
        saga.import(0, "01.md", "Maëlle arrive.\n\nLe port ferme.\n");
        saga.import(0, "02.md", "Maëlle attend.\n");
        saga.import(1, "01.md", "La crue monte.\n\nMaëlle rame.\n");
        saga
    }

    fn view(&self, book: usize) -> Project {
        self.project.book(self.project.books()[book].id).unwrap()
    }

    fn import(&self, book: usize, name: &str, text: &str) -> usize {
        let path = self.scratch.path().join(name);
        fs::write(&path, text).unwrap();
        self.view(book).import(&path).unwrap()
    }

    fn manifest(&self, book: usize) -> PathBuf {
        self.root.join(format!(
            ".narrative/books/{}/manifest.json",
            self.project.books()[book].id
        ))
    }

    fn names(&self) -> Vec<String> {
        self.project
            .manifest()
            .unwrap()
            .chapters
            .into_iter()
            .map(|chapter| chapter.file_name)
            .collect()
    }
}

#[test]
fn every_book_numbers_its_own_chapters_and_the_project_lists_them_all() {
    let saga = Saga::new();
    let books = saga.project.books();
    assert_eq!(books[0].title, "Tome 1 : L'arrivée");
    assert_eq!(books[0].folder, "Tome 1 L'arrivée");
    assert_eq!(
        saga.names(),
        [
            "Tome 1 L'arrivée/01.md",
            "Tome 1 L'arrivée/02.md",
            "La crue/01.md"
        ]
    );
    assert!(
        saga.root
            .join("manuscript/Tome 1 L'arrivée/02.md")
            .is_file()
    );
    assert!(!saga.root.join(".narrative/manifest.json").exists());

    let second = saga.view(1);
    assert_eq!(second.manifest().unwrap().chapters.len(), 1);
    let opening = second.chapter(1).unwrap();
    assert!(opening.source().starts_with("La crue monte."));
    assert!(matches!(second.chapter(2), Err(Error::UnknownChapter(2))));
    let id = opening.chapter().document_id;
    assert_eq!(
        saga.project.chapter_by_id(id).unwrap().source(),
        opening.source()
    );
    let found = saga.project.book_of(id).unwrap();
    assert_eq!(found.current_book(), Some(&books[1]));
    assert_eq!(
        saga.project.span_in(&saga.project.manifest().unwrap()),
        0..3
    );
    assert_eq!(second.span_in(&saga.project.manifest().unwrap()), 2..3);

    // Reopening reads the same books, and a view stays on its book.
    let reopened = Project::open(&saga.root).unwrap();
    assert_eq!(reopened.books(), books);
    assert_eq!(second.reopen().unwrap().current_book(), Some(&books[1]));
}

#[test]
fn a_chapter_always_goes_to_a_book_that_was_named() {
    let saga = Saga::new();
    let path = saga.scratch.path().join("03.md");
    fs::write(&path, "Maëlle repart.\n").unwrap();
    assert!(matches!(
        saga.project.import(&path),
        Err(Error::BookRequired)
    ));
    assert!(matches!(
        saga.project.create_blank_chapter(Uuid::new_v4(), "03.md"),
        Err(Error::BookRequired)
    ));

    // The same file name can be used in both books, but not twice in one.
    assert_eq!(saga.import(1, "02.md", "Maëlle attend.\n"), 2);
    assert!(matches!(
        saga.view(1).create_blank_chapter(Uuid::new_v4(), "02.md"),
        Err(Error::ChapterNameInUse(_))
    ));
    let blank = Uuid::new_v4();
    saga.view(0).create_blank_chapter(blank, "03.md").unwrap();
    assert_eq!(
        saga.names(),
        [
            "Tome 1 L'arrivée/01.md",
            "Tome 1 L'arrivée/02.md",
            "Tome 1 L'arrivée/03.md",
            "La crue/01.md",
            "La crue/02.md"
        ]
    );

    for name in [
        "../02.md",
        "Ailleurs/02.md",
        "La crue/x/02.md",
        "La crue\\x.md",
    ] {
        assert!(matches!(
            saga.project.rename_chapter(blank, name),
            Err(Error::InvalidFileName(_))
        ));
    }
    // A rename keeps the chapter in its book.
    assert!(matches!(
        saga.project.rename_chapter(blank, "La crue/09.md"),
        Err(Error::InvalidFileName(_))
    ));
    let placement = saga.project.rename_chapter(blank, "Fin.md").unwrap();
    assert_eq!(
        (placement.file_name.as_str(), placement.chapter),
        ("Tome 1 L'arrivée/Fin.md", 3)
    );
}

#[test]
fn an_edit_replaces_the_history_of_one_book_only() {
    let saga = Saga::new();
    let before = fs::read(saga.manifest(0)).unwrap();
    let chapter = saga.view(1).chapter(1).unwrap();
    saga.view(1)
        .save_chapter(1, chapter.revision().id, "La crue baisse.\n")
        .unwrap();
    assert_eq!(fs::read(saga.manifest(0)).unwrap(), before);
    let history = fs::read_to_string(saga.manifest(1)).unwrap();
    // On disk a book is written like any single manuscript.
    assert!(history.contains("\"file_name\": \"01.md\""));
    assert_eq!(
        saga.project.chapter(3).unwrap().source(),
        "La crue baisse.\n"
    );
}

#[test]
fn chapters_move_and_leave_within_their_book() {
    let saga = Saga::new();
    let first = saga.project.chapter(1).unwrap();
    let id = first.chapter().document_id;
    assert_eq!(saga.project.move_chapter(id, 2).unwrap().chapter, 2);
    assert!(matches!(
        saga.project.move_chapter(id, 3),
        Err(Error::UnknownChapter(3))
    ));
    assert_eq!(
        saga.names(),
        [
            "Tome 1 L'arrivée/02.md",
            "Tome 1 L'arrivée/01.md",
            "La crue/01.md"
        ]
    );
    // Before a chapter of its own book, and never of another.
    let of = |chapter: usize| {
        let chapter = saga.project.chapter(chapter).unwrap();
        chapter.chapter().document_id
    };
    let (second, elsewhere) = (of(1), of(3));
    let place = |before| {
        let moved = saga.project.move_chapter_before(id, before);
        moved.map(|it| (it.chapter, it.changed))
    };
    assert_eq!(place(Some(second)).unwrap(), (1, true));
    assert_eq!(place(Some(second)).unwrap(), (1, false));
    assert_eq!(place(Some(id)).unwrap(), (1, false));
    assert!(matches!(
        place(Some(elsewhere)),
        Err(Error::UnknownDocument(_))
    ));
    assert_eq!(place(None).unwrap(), (2, true));
    assert_eq!(saga.names()[1], "Tome 1 L'arrivée/01.md");
    saga.project
        .archive_chapter(
            &RevisionBinding::new(id, first.revision()),
            "Tome 1 L'arrivée/01.md",
        )
        .unwrap();
    assert_eq!(saga.view(0).manifest().unwrap().chapters.len(), 1);
    assert_eq!(saga.view(0).manifest().unwrap().archived_chapters.len(), 1);
    assert!(
        saga.view(1)
            .manifest()
            .unwrap()
            .archived_chapters
            .is_empty()
    );
    assert!(
        saga.root
            .join(format!(".narrative/archived-chapters/{id}/01.md"))
            .is_file()
    );
}

#[test]
fn a_new_chapter_takes_its_place_in_its_book_whatever_happens_in_the_others() {
    let saga = Saga::new();
    let second = saga.view(1);
    let grant = second
        .reserve_creation(CreationPlacement::Chapter {
            file_name: "00.md".into(),
            after_document_id: None,
        })
        .unwrap();
    let review = saga
        .project
        .propose_creation(&grant.grant_sha256, "Avant la crue.\n")
        .unwrap();
    assert_eq!(
        (review.chapter, review.file_name.as_str()),
        (1, "La crue/00.md")
    );
    // Work in another book does not make the proposal stale.
    let other = saga.view(0).chapter(1).unwrap();
    saga.view(0)
        .save_chapter(1, other.revision().id, "Maëlle revient.\n")
        .unwrap();
    saga.project
        .apply_creation(&review.proposal_sha256)
        .unwrap();
    assert_eq!(
        saga.names(),
        [
            "Tome 1 L'arrivée/01.md",
            "Tome 1 L'arrivée/02.md",
            "La crue/00.md",
            "La crue/01.md"
        ]
    );
}

#[test]
fn books_are_added_renamed_and_ordered_without_touching_their_chapters() {
    let saga = Saga::new();
    let names = saga.names();
    let added = saga.project.add_book("La crue", "").unwrap();
    assert_eq!(added.folder, "La crue 2");
    let project = saga.project.reopen().unwrap();
    assert_eq!(project.books().len(), 3);
    assert!(
        project
            .book(added.id)
            .unwrap()
            .manifest()
            .unwrap()
            .chapters
            .is_empty()
    );

    let first = project.books()[0].id;
    assert!(matches!(
        project.rename_book(first, "Autre", "Le quai"),
        Err(Error::StaleManuscriptSettings)
    ));
    project
        .rename_book(first, "Tome 1 : L'arrivée", "Le quai")
        .unwrap();
    project.move_book(first, 2).unwrap();
    assert!(matches!(
        project.move_book(first, 4),
        Err(Error::UnknownBookNumber(4))
    ));
    let project = project.reopen().unwrap();
    let books: Vec<_> = project
        .books()
        .iter()
        .map(|book| (book.title.as_str(), book.folder.as_str()))
        .collect();
    assert_eq!(
        books,
        [
            ("La crue", "La crue"),
            ("Le quai", "Tome 1 L'arrivée"),
            ("La crue", "La crue 2")
        ]
    );
    let moved: Vec<_> = project
        .manifest()
        .unwrap()
        .chapters
        .into_iter()
        .map(|chapter| chapter.file_name)
        .collect();
    assert_eq!(moved, [&names[2], &names[0], &names[1]].map(String::clone));

    // The other settings of the project survive a change of the list, and the reverse.
    let mut settings = project.manuscript_settings();
    settings.name = "Les Écluses du Nord".into();
    project
        .update_manuscript_settings(&project.manuscript_settings(), settings)
        .unwrap();
    let project = project.reopen().unwrap();
    assert_eq!(project.books().len(), 3);
    assert_eq!(project.manuscript_settings().name, "Les Écluses du Nord");
}

#[test]
fn a_single_book_has_no_list_of_books() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Seul");
    let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    assert!(!project.is_saga());
    let config = fs::read_to_string(root.join("narrative.toml")).unwrap();
    assert!(!config.contains("books"));
    assert!(root.join(".narrative/manifest.json").is_file());
    assert!(!root.join(".narrative/books").exists());
    assert!(matches!(
        project.add_book("Tome 2", " "),
        Err(Error::InvalidBookTitle)
    ));
    assert!(!project.reopen().unwrap().is_saga());
    assert!(matches!(
        project.create_blank_chapter(Uuid::new_v4(), "Tome 1/01.md"),
        Err(Error::InvalidFileName(_))
    ));
    let blank = Uuid::new_v4();
    project.create_blank_chapter(blank, "01.md").unwrap();
    let view = project.book_of(blank).unwrap();
    assert_eq!(view.manifest().unwrap().chapters.len(), 1);
}

/// A single book with two chapters, one of them twice revised, and an image.
fn alone(root: &std::path::Path) -> Project {
    let project = Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    for (name, text) in [("01.md", "Un.\r\n"), ("02.md", "Deux.\n")] {
        let path = scratch.path().join(name);
        fs::write(&path, text).unwrap();
        project.import(&path).unwrap();
    }
    fs::write(root.join("manuscript/01.md"), "\u{feff}Un, revu.\r\n").unwrap();
    project.index_changed().unwrap();
    fs::create_dir_all(root.join("manuscript/images/plans")).unwrap();
    fs::write(root.join("manuscript/images/plans/quai.png"), b"image").unwrap();
    fs::write(root.join("manuscript/notes.txt"), "Une note.").unwrap();
    project
}

fn listed(directory: &std::path::Path) -> Vec<String> {
    let entries = fs::read_dir(directory).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_second_book_moves_the_first_to_a_folder_with_its_text_and_its_history() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Seul");
    let project = alone(&root);
    let before = project.manifest().unwrap();
    let config = fs::read_to_string(root.join("narrative.toml")).unwrap();

    let added = project.add_book("Tome 2", "Tome 1").unwrap();
    assert_eq!(added.folder, "Tome 2");
    let saga = Project::open(&root).unwrap();
    let books: Vec<_> = saga.books().iter().map(|book| &book.title).collect();
    assert_eq!(books, ["Tome 1", "Tome 2"]);
    assert_eq!(saga.config().project_id, project.config().project_id);
    for line in config.lines() {
        assert!(
            fs::read_to_string(root.join("narrative.toml"))
                .unwrap()
                .contains(line)
        );
    }
    let after = saga.manifest().unwrap();
    for (old, new) in before.chapters.iter().zip(&after.chapters) {
        assert_eq!(new.file_name, format!("Tome 1/{}", old.file_name));
        assert_eq!(new.document_id, old.document_id);
        let ids = |chapter: &narrative_project::Chapter| -> Vec<Uuid> {
            chapter
                .revisions
                .iter()
                .map(|revision| revision.id)
                .collect()
        };
        assert_eq!(ids(new), ids(old));
    }
    assert_eq!(after.chapters.len(), 2);
    let manuscript = root.join("manuscript");
    assert_eq!(listed(&manuscript), ["Tome 1", "Tome 2"]);
    assert_eq!(
        listed(&manuscript.join("Tome 1")),
        ["01.md", "02.md", "images", "notes.txt"]
    );
    let text = fs::read(manuscript.join("Tome 1/01.md")).unwrap();
    assert_eq!(text, "\u{feff}Un, revu.\r\n".as_bytes());
    let image = manuscript.join("Tome 1/images/plans/quai.png");
    assert_eq!(fs::read(image).unwrap(), b"image");
    assert!(!root.join(".narrative/manifest.json").exists());
    // Nothing looks changed to the project afterwards.
    assert!(saga.index_changed().is_ok());
    assert_eq!(saga.chapter(1).unwrap().chapter().revisions.len(), 2);
}

#[test]
fn moving_the_first_book_starts_again_after_an_interruption() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Seul");
    let project = alone(&root);
    let manuscript = root.join("manuscript");
    // The first attempt copied one chapter. The author then wrote in the other one, and a folder
    // of theirs has the name of the second attempt.
    fs::create_dir(manuscript.join("Tome 1")).unwrap();
    fs::copy(manuscript.join("02.md"), manuscript.join("Tome 1/02.md")).unwrap();
    assert!(!Project::open(&root).unwrap().is_saga());
    project.add_book("Tome 2", "Tome 1").unwrap();
    let saga = Project::open(&root).unwrap();
    assert_eq!(saga.books()[0].folder, "Tome 1");
    assert_eq!(listed(&manuscript), ["Tome 1", "Tome 2"]);

    // Stopped right after the list of books was written, the old files are still there.
    let history = saga.books()[0].id;
    let history = root.join(format!(".narrative/books/{history}/manifest.json"));
    let text = fs::read_to_string(&history).unwrap();
    fs::write(root.join(".narrative/manifest.json"), text).unwrap();
    fs::copy(manuscript.join("Tome 1/01.md"), manuscript.join("01.md")).unwrap();
    fs::write(manuscript.join("02.md"), "Deux, écrit après.\n").unwrap();
    // The copy of the first chapter was changed since: its old text is still a revision.
    fs::write(manuscript.join("Tome 1/01.md"), "Un, encore.\n").unwrap();
    let saga = Project::open(&root).unwrap();
    assert!(!root.join(".narrative/manifest.json").exists());
    // What nobody else holds stays where the author can find it.
    assert_eq!(listed(&manuscript), ["02.md", "Tome 1", "Tome 2"]);
    assert_eq!(saga.manifest().unwrap().chapters.len(), 2);
}

#[test]
fn a_folder_that_has_the_name_of_the_first_book_is_left_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Seul");
    let project = alone(&root);
    let manuscript = root.join("manuscript");
    fs::create_dir(manuscript.join("Tome 1")).unwrap();
    fs::write(manuscript.join("Tome 1/idées.md"), "Une idée.\n").unwrap();
    project.add_book("Tome 2", "Tome 1").unwrap();
    let saga = Project::open(&root).unwrap();
    assert_eq!(saga.books()[0].title, "Tome 1");
    assert_eq!(saga.books()[0].folder, "Tome 1 2");
    // The folder came along like any other the author keeps beside the chapters.
    let kept = manuscript.join("Tome 1 2/Tome 1/idées.md");
    assert_eq!(fs::read_to_string(kept).unwrap(), "Une idée.\n");
    assert_eq!(saga.manifest().unwrap().chapters.len(), 2);
}

#[test]
fn unusable_titles_and_lists_of_books_are_refused() {
    let scratch = tempfile::tempdir().unwrap();
    let create = |name: &str, titles: &[&str]| {
        let titles: Vec<_> = titles.iter().map(|title| title.to_string()).collect();
        Project::init_saga(
            &scratch.path().join(name),
            "fr-FR".parse().unwrap(),
            "***".into(),
            &titles,
        )
    };
    assert!(matches!(create("a", &[]), Err(Error::InvalidBookTitle)));
    assert!(matches!(
        create("b", &["Un", " \n "]),
        Err(Error::InvalidBookTitle)
    ));
    let project = create("c", &["CON", "???", "Fin...", "fin"]).unwrap();
    let folders: Vec<_> = project
        .books()
        .iter()
        .map(|book| book.folder.as_str())
        .collect();
    assert_eq!(folders, ["Book", "Book 2", "Fin", "fin 2"]);

    let config = scratch.path().join("c/narrative.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("\"Book 2\"", "\"../ailleurs\"")).unwrap();
    assert!(matches!(
        Project::open(&scratch.path().join("c")),
        Err(Error::InvalidBooks)
    ));
}

#[test]
fn the_watcher_finds_new_files_in_the_folder_of_each_book() {
    let saga = Saga::new();
    let mut watcher = ManuscriptWatcher::new(&saga.project);
    watcher.poll().unwrap();
    fs::write(
        saga.root.join("manuscript/La crue/02.md"),
        "Le pont cède.\n",
    )
    .unwrap();
    fs::write(saga.root.join("manuscript/perdu.md"), "Sans livre.\n").unwrap();
    // A book added while the watcher runs is followed too.
    let third = saga.project.add_book("Le large", "").unwrap();
    fs::write(
        saga.root.join("manuscript/Le large/01.md"),
        "La mer s'ouvre.\n",
    )
    .unwrap();
    watcher.poll().unwrap();
    assert_eq!(watcher.poll().unwrap().discovered, 2);
    let project = saga.project.reopen().unwrap();
    let names: Vec<_> = project
        .manifest()
        .unwrap()
        .chapters
        .into_iter()
        .map(|chapter| chapter.file_name)
        .collect();
    assert_eq!(
        names[2..],
        ["La crue/01.md", "La crue/02.md", "Le large/01.md"]
    );
    assert_eq!(
        project.book(third.id).unwrap().chapter(1).unwrap().source(),
        "La mer s'ouvre.\n"
    );
}

#[cfg(windows)]
#[test]
fn a_repair_across_two_books_resumes_when_only_one_of_them_was_written() {
    use std::os::windows::fs::OpenOptionsExt;

    let saga = Saga::new();
    let entity = saga.scratch.path().join("entity.md");
    let original = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n";
    fs::write(&entity, original).unwrap();
    let candidate = saga.project.propose_entity(&entity, None).unwrap();
    let active = saga
        .project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    fs::write(&entity, original.replace("Maëlle", "Nora")).unwrap();
    let candidate = saga
        .project
        .propose_entity(&entity, Some((active.id, active.revision)))
        .unwrap();
    let impact = saga
        .project
        .preview_change_impact(Request {
            schema_version: 1,
            candidates: vec![Mutation::Entity {
                candidate_id: candidate.id,
                revision: candidate.revision,
            }],
            scan_documents: None,
            limits: Limits::default(),
        })
        .unwrap()
        .change_sha256;
    // Chapter 1 of the first book and chapter 1 of the second.
    let patches = [(1, 0), (3, 1)].map(|(ordinal, block)| {
        let frozen = saga.project.chapter(ordinal).unwrap();
        let revision = frozen.revision();
        let scene = &revision.scenes[0];
        let block = &scene.blocks[block];
        ScenePatch {
            document_id: frozen.chapter().document_id,
            scene_id: scene.id,
            proposal: PatchProposal {
                schema_version: 1,
                base_revision_id: revision.id,
                base_revision: revision.sha256.clone(),
                operations: vec![PatchEdit::ReplaceBlock {
                    block_id: block.id,
                    expected_before_hash: block.sha256.clone(),
                    text: block
                        .byte_range
                        .slice(frozen.source())
                        .unwrap()
                        .replace("Maëlle", "Nora"),
                }],
            },
        }
    });
    let staged = saga
        .project
        .stage_repairs(RepairRequest {
            schema_version: 1,
            change_sha256: impact,
            groups: vec![Group {
                id: Uuid::new_v4(),
                title: "Rename".into(),
                rationale: "Use the selected name.".into(),
                disposition: Disposition::Selected,
                requires: Vec::new(),
                patches: patches.into(),
            }],
        })
        .unwrap();
    let before = [0, 1].map(|book| ContentHash::of(&fs::read(saga.manifest(book)).unwrap()));

    // Reading stays possible, replacing does not: the second book cannot be written.
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(saga.manifest(1))
        .unwrap();
    assert!(
        saga.project
            .commit_repairs(&staged.stage_sha256, "Author", true)
            .is_err()
    );
    let after = [0, 1].map(|book| ContentHash::of(&fs::read(saga.manifest(book)).unwrap()));
    assert_ne!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
    drop(guard);

    saga.view(0).recover_repair_transaction().unwrap().unwrap();
    for (ordinal, text) in [
        (1, "Nora arrive.\n\nLe port ferme.\n"),
        (3, "La crue monte.\n\nNora rame.\n"),
    ] {
        let chapter = saga.project.chapter(ordinal).unwrap();
        assert_eq!(chapter.source(), text);
        assert_eq!(chapter.chapter().revisions.len(), 2);
    }
    assert!(saga.project.recover_repair_transaction().unwrap().is_none());
}

#[cfg(windows)]
#[test]
fn an_interrupted_save_in_one_book_is_finished_from_any_view() {
    use std::os::windows::fs::OpenOptionsExt;

    let saga = Saga::new();
    let chapter = saga.view(1).chapter(1).unwrap();
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(saga.manifest(1))
        .unwrap();
    assert!(
        saga.view(1)
            .save_chapter(1, chapter.revision().id, "Le pont cède.\n")
            .is_err()
    );
    drop(guard);
    // The next write, in the other book, finishes the interrupted one first.
    let other = saga.view(0).chapter(1).unwrap();
    saga.view(0)
        .save_chapter(1, other.revision().id, "Maëlle revient.\n")
        .unwrap();
    assert_eq!(saga.view(1).chapter(1).unwrap().source(), "Le pont cède.\n");
}

#[test]
fn the_story_has_an_order_of_its_own_once_the_author_gives_it_one() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Saga");
    let titles = ["Un", "Deux", "Trois"].map(String::from);
    let project =
        Project::init_saga(&root, "fr-FR".parse().unwrap(), "***".into(), &titles).unwrap();
    let ids: Vec<_> = project.books().iter().map(|book| book.id).collect();
    let input = scratch.path().join("01.md");
    fs::write(&input, "Texte.\n").unwrap();
    for id in &ids {
        project.book(*id).unwrap().import(&input).unwrap();
    }
    let config = || fs::read_to_string(root.join("narrative.toml")).unwrap();
    let orders = || {
        let project = Project::open(&root).unwrap();
        let names = |books: Vec<&narrative_project::Book>| -> Vec<String> {
            books.iter().map(|book| book.title.clone()).collect()
        };
        (
            names(project.books().iter().collect()),
            names(project.story_books()),
        )
    };
    let both = |reading: [&str; 3], story: [&str; 3]| {
        (
            reading.map(String::from).to_vec(),
            story.map(String::from).to_vec(),
        )
    };
    // The story follows the reading order, also when that changes.
    project.move_book(ids[2], 1).unwrap();
    assert_eq!(orders().1, ["Trois", "Un", "Deux"]);
    project.move_book(ids[2], 3).unwrap();
    assert!(!config().contains("story_order"));

    project.move_book_in_story(ids[2], 1).unwrap();
    assert_eq!(
        orders(),
        both(["Un", "Deux", "Trois"], ["Trois", "Un", "Deux"])
    );
    let whole = Project::open(&root).unwrap();
    let manifest = whole.manifest().unwrap();
    let ranks = whole.story_ranks(&manifest);
    let of = |chapter: usize| ranks[&manifest.chapters[chapter].document_id];
    assert_eq!([of(0), of(1), of(2)], [1, 2, 0]);
    // From now on, only the author changes the order of the story.
    whole.move_book(ids[1], 1).unwrap();
    assert_eq!(
        orders(),
        both(["Deux", "Un", "Trois"], ["Trois", "Un", "Deux"])
    );
    whole.add_book("Quatre", "").unwrap();
    assert_eq!(orders().1, ["Trois", "Un", "Deux", "Quatre"]);
    assert!(whole.move_book_in_story(ids[0], 5).is_err());

    // A list that does not name every book once is refused.
    let text = config();
    let broken = text.replacen(&ids[0].to_string(), &ids[1].to_string(), 1);
    fs::write(root.join("narrative.toml"), broken).unwrap();
    assert!(Project::open(&root).is_err());
}
