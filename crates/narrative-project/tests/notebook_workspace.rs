//! Long notes, folders, earlier texts, the bin and recovered texts, and what an earlier version of
//! Plume still reads.

use narrative_core::ContentHash;
use narrative_project::{
    Error, Project,
    merge::{MergeSource, PageAnswers},
    notebook::{
        LinkKind, NOTE_BODY_BYTES, NoteAi, NoteChange, NoteDraft, NoteLink, NoteState,
        NotebookError, ShelfChange, StoredNote,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

struct Book {
    _temp: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn named(name: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(name);
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let path = temp.path().join("Cloche.md");
        fs::write(&path, format!("# {name}\n\nLe registre était vide.\n")).unwrap();
        project.import(&path).unwrap();
        Self {
            _temp: temp,
            root,
            project,
        }
    }

    fn note(&self, body: &str) -> StoredNote {
        self.project
            .create_note(Uuid::new_v4(), text(body))
            .unwrap()
    }

    fn file(&self, folder: &str, id: Uuid) -> PathBuf {
        self.root.join(format!(".narrative/{folder}/{id}.json"))
    }

    /// Makes a note look as if it was saved some time ago.
    fn age(&self, note: &StoredNote, minutes: u64) -> StoredNote {
        let path = self.file("notebook", note.note.id);
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for field in ["created_at_unix_ms", "modified_at_unix_ms"] {
            value[field] = (value[field].as_u64().unwrap() - minutes * 60_000).into();
        }
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        self.project.note(note.note.id).unwrap()
    }
}

fn text(body: &str) -> NoteDraft {
    serde_json::from_value(serde_json::json!({"body": body})).unwrap()
}

fn refused(result: Result<impl Sized, Error>) -> NotebookError {
    match result {
        Err(Error::Notebook(error)) => error,
        Err(error) => panic!("another error: {error}"),
        Ok(_) => panic!("not refused"),
    }
}

fn manuscript(root: &Path) -> BTreeMap<PathBuf, ContentHash> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.join("manuscript"), root.join(".narrative/snapshots")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => {
                    files.insert(path.clone(), ContentHash::of(&fs::read(&path).unwrap()));
                }
            }
        }
    }
    files
}

#[test]
fn a_long_text_is_kept_byte_for_byte_up_to_the_limit() {
    let book = Book::named("long");
    let phrase = "Été 🗝️ — « Déjà ? » \\ \"\r\n\r\n";
    for size in [65_535, 65_536, 65_537, 102_400, NOTE_BODY_BYTES] {
        let mut body = phrase.repeat(size / phrase.len());
        body.push_str(&"x".repeat(size - body.len()));
        let note = book.note(&body);
        assert_eq!(book.project.note(note.note.id).unwrap().note.body, body);
    }
    // The longest text whose every byte takes six in the file.
    let worst = "\u{1}".repeat(NOTE_BODY_BYTES);
    assert_eq!(book.note(&worst).note.body.len(), NOTE_BODY_BYTES);
    let long = "x".repeat(NOTE_BODY_BYTES + 1);
    assert!(matches!(
        refused(book.project.create_note(Uuid::new_v4(), text(&long))),
        NotebookError::InvalidText
    ));
    // The author keeps it all the same.
    let id = Uuid::new_v4();
    let kept = book.project.keep_unsaved_note(id, None, None, long.clone());
    kept.unwrap();
    assert_eq!(book.project.unsaved_notes().unwrap()[0].body, long);
}

#[test]
fn notes_are_arranged_without_being_written() {
    let book = Book::named("shelves");
    let (a, b) = (book.note("Une idée"), book.note("Une autre"));
    let before = fs::read(book.file("notebook", a.note.id)).unwrap();
    let chapters = manuscript(&book.root);
    let (plot, inner, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let arrange = |changes| book.project.arrange_notes(changes);
    let folder = |id, name: &str, parent| ShelfChange::AddFolder {
        id,
        name: name.into(),
        parent,
    };
    arrange(vec![
        folder(plot, "Intrigue", None),
        folder(inner, "Gare", Some(plot)),
        folder(other, "Gare", None),
        ShelfChange::File {
            notes: vec![a.note.id, b.note.id],
            folder: Some(inner),
        },
        ShelfChange::Favorite {
            note: a.note.id,
            favorite: true,
        },
        ShelfChange::Tags {
            note: a.note.id,
            tags: vec!["Été".into(), " ete ".into(), "fin".into()],
        },
    ])
    .unwrap();
    let shelf = book.project.shelves().unwrap().notes[&a.note.id].clone();
    assert_eq!(shelf.folder, Some(inner));
    assert!(shelf.favorite);
    assert_eq!(shelf.tags, ["Été", "fin"]);

    // No loop, no two folders of one name in one place, and nothing changes after a refusal.
    let known = book.project.shelves().unwrap();
    let into = |id, parent| vec![ShelfChange::MoveFolder { id, parent }];
    for (changes, is_expected) in [
        (into(plot, Some(inner)), "loop"),
        (into(plot, Some(plot)), "loop"),
        (into(other, Some(plot)), "taken"),
        (vec![folder(Uuid::new_v4(), "GARE", None)], "taken"),
        (into(plot, Some(Uuid::new_v4())), "unknown"),
    ] {
        let found = match refused(arrange(changes)) {
            NotebookError::FolderInItself => "loop",
            NotebookError::FolderNameTaken => "taken",
            NotebookError::UnknownFolder => "unknown",
            error => panic!("{error}"),
        };
        assert_eq!(found, is_expected);
        assert_eq!(book.project.shelves().unwrap(), known);
    }

    // A folder that goes leaves what it held to the one above, under a name of its own.
    arrange(vec![ShelfChange::RemoveFolder { id: plot }]).unwrap();
    let shelves = book.project.shelves().unwrap();
    let names: Vec<_> = shelves.folders.iter().map(|folder| &folder.name).collect();
    assert_eq!(names, ["Gare (2)", "Gare"]);
    assert_eq!(shelves.notes[&b.note.id].folder, Some(inner));
    arrange(vec![ShelfChange::RemoveFolder { id: inner }]).unwrap();
    let shelves = book.project.shelves().unwrap();
    assert!(!shelves.notes.contains_key(&b.note.id));

    assert_eq!(fs::read(book.file("notebook", a.note.id)).unwrap(), before);
    assert_eq!(manuscript(&book.root), chapters);
    let rules = fs::read_to_string(book.root.join(".narrative/.gitignore")).unwrap();
    assert!(rules.contains("/notebook-shelves.json\n"));
}

#[test]
fn folders_that_cannot_be_read_are_left_alone_and_hide_no_note() {
    let book = Book::named("damaged");
    let note = book.note("Une idée");
    let path = book.root.join(".narrative/notebook-shelves.json");
    fs::write(&path, b"{\"schema_version\": 9}").unwrap();
    let change = ShelfChange::Favorite {
        note: note.note.id,
        favorite: true,
    };
    assert!(matches!(
        refused(book.project.arrange_notes(vec![change])),
        NotebookError::UnreadableShelves
    ));
    assert_eq!(fs::read(&path).unwrap(), b"{\"schema_version\": 9}");
    assert_eq!(book.project.notebook().unwrap().notes.len(), 1);
    assert_eq!(book.project.find_notes("IDEE").unwrap().len(), 1);
}

#[test]
fn a_link_outlives_what_it_leads_to() {
    let book = Book::named("links");
    let (a, b) = (book.note("Une idée"), book.note("Une autre"));
    let link = |kind, id, name: &str| ShelfChange::Link {
        note: a.note.id,
        link: NoteLink {
            kind,
            id,
            name: name.into(),
        },
    };
    let page = Uuid::new_v4();
    let links = vec![
        link(LinkKind::Note, b.note.id, "Une autre"),
        link(LinkKind::Page, page, "La gare"),
        link(LinkKind::Page, page, "La gare des brumes"),
    ];
    let shelves = book.project.arrange_notes(links).unwrap();
    assert_eq!(shelves.notes[&a.note.id].links.len(), 2);
    for id in [a.note.id, Uuid::new_v4()] {
        let nowhere = vec![link(LinkKind::Note, id, "Nulle part")];
        assert!(matches!(
            refused(book.project.arrange_notes(nowhere)),
            NotebookError::UnknownLink
        ));
    }
    book.project.bin_note(&b.reference()).unwrap();
    book.project.forget_note(&b.reference()).unwrap();
    let links = &book.project.shelves().unwrap().notes[&a.note.id].links;
    assert_eq!(links[0].name, "Une autre");
    assert_eq!(links[1].name, "La gare des brumes");
}

#[test]
fn a_search_ignores_accents_reads_tags_and_follows_every_change() {
    let book = Book::named("search");
    let long = format!(
        "{}\n\nL’échéance du marché 🗝️.",
        "Une ligne. ".repeat(9_000)
    );
    let note = book.note(&long);
    let other = book.note("Rien");
    let found = |words: &str| -> Vec<Uuid> {
        let found = book.project.find_notes(words).unwrap();
        found.into_iter().map(|note| note.id).collect()
    };
    assert_eq!(found("ECHEANCE marche"), [note.note.id]);
    let excerpt = book
        .project
        .find_notes("echeance")
        .unwrap()
        .remove(0)
        .excerpt;
    assert!(excerpt.unwrap().contains("L’échéance du marché 🗝️."));
    let tags = ShelfChange::Tags {
        note: other.note.id,
        tags: vec!["Épilogue".into()],
    };
    book.project.arrange_notes(vec![tags]).unwrap();
    assert_eq!(found("epilogue"), [other.note.id]);
    let other = book
        .project
        .update_note(&other.reference(), text("L’échéance aussi"))
        .unwrap();
    assert_eq!(found("echeance").len(), 2);
    book.project.bin_note(&other.reference()).unwrap();
    assert_eq!(found("echeance"), [note.note.id]);
    book.project.unbin_note(&other.reference()).unwrap();
    assert_eq!(found("echeance").len(), 2);
    assert!(matches!(
        refused(book.project.find_notes("  ")),
        NotebookError::Empty
    ));
}

#[test]
fn an_earlier_text_comes_back_without_an_earlier_permission() {
    let book = Book::named("history");
    let first = book.age(&book.note("Le train attend."), 30);
    let second = book
        .project
        .update_note(&first.reference(), text("La gare part."))
        .unwrap();
    // Written in one go: not one version for each pause between two words.
    let third = book
        .project
        .update_note(&second.reference(), text("La gare part seule."))
        .unwrap();
    let versions = book.project.note_versions(first.note.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].revision, 1);
    let private = NoteChange {
        ai: Some(NoteAi::Private),
        state: Some(NoteState::Done),
        ..NoteChange::default()
    };
    let hidden = book
        .project
        .amend_note(&third.reference(), private)
        .unwrap();
    assert_eq!(hidden.note.body, "La gare part seule.");
    let back = book
        .project
        .restore_note_version(&hidden.reference(), 1)
        .unwrap();
    assert_eq!(back.note.body, "Le train attend.");
    assert_eq!(back.note.ai, NoteAi::Private);
    assert_eq!(back.note.state, NoteState::Done);
    assert_eq!(back.note.revision, hidden.note.revision + 1);
    // What it replaced can come back too.
    let versions = book.project.note_versions(first.note.id).unwrap();
    let last = book
        .project
        .note_version(first.note.id, versions[0].revision)
        .unwrap();
    assert_eq!(last.body, "La gare part seule.");
    assert!(matches!(
        refused(book.project.restore_note_version(&hidden.reference(), 1)),
        NotebookError::Changed
    ));
    assert!(matches!(
        refused(book.project.restore_note_version(&back.reference(), 99)),
        NotebookError::UnknownVersion
    ));
}

#[test]
fn a_text_that_loses_much_at_once_is_kept() {
    let book = Book::named("loss");
    let note = book.note(&"Une page entière. ".repeat(100));
    let short = book
        .project
        .update_note(&note.reference(), text("Une ligne."))
        .unwrap();
    assert_eq!(book.project.note_versions(note.note.id).unwrap().len(), 1);
    assert_eq!(short.note.body, "Une ligne.");
}

#[test]
fn a_note_in_the_bin_is_found_nowhere_and_comes_back_the_same() {
    let book = Book::named("bin");
    let note = book.age(&book.note("Une idée"), 30);
    let note = book
        .project
        .update_note(&note.reference(), text("Une idée, en mieux"))
        .unwrap();
    let favorite = ShelfChange::Favorite {
        note: note.note.id,
        favorite: true,
    };
    book.project.arrange_notes(vec![favorite]).unwrap();
    let bytes = fs::read(book.file("notebook", note.note.id)).unwrap();
    book.project.bin_note(&note.reference()).unwrap();
    // An earlier version of Plume reads this folder alone.
    assert!(!book.file("notebook", note.note.id).exists());
    assert!(book.project.notebook().unwrap().notes.is_empty());
    assert!(matches!(
        refused(book.project.note(note.note.id)),
        NotebookError::Unknown
    ));
    assert!(matches!(
        refused(book.project.update_note(&note.reference(), text("Non"))),
        NotebookError::Unknown
    ));
    assert_eq!(book.project.binned_notes().unwrap().len(), 1);

    // Another note took its place: the one in the bin does not replace it.
    let taken = book.project.create_note(note.note.id, text("Autre"));
    let taken = taken.unwrap();
    assert!(matches!(
        refused(book.project.unbin_note(&note.reference())),
        NotebookError::AlreadyThere
    ));
    assert!(matches!(
        refused(book.project.bin_note(&taken.reference())),
        NotebookError::AlreadyThere
    ));
    fs::remove_file(book.file("notebook", note.note.id)).unwrap();

    book.project.unbin_note(&note.reference()).unwrap();
    assert_eq!(
        fs::read(book.file("notebook", note.note.id)).unwrap(),
        bytes
    );
    assert!(book.project.shelves().unwrap().notes[&note.note.id].favorite);
    assert_eq!(book.project.note_versions(note.note.id).unwrap().len(), 1);

    // For good: its earlier texts and its place go with it.
    book.project.bin_note(&note.reference()).unwrap();
    let id = note.note.id;
    let unsaved = book
        .project
        .keep_unsaved_note(id, None, None, "Pas fini".into());
    unsaved.unwrap();
    book.project.forget_note(&note.reference()).unwrap();
    assert!(book.project.binned_notes().unwrap().is_empty());
    assert!(book.project.note_versions(id).unwrap().is_empty());
    assert!(book.project.unsaved_notes().unwrap().is_empty());
    assert!(!book.project.shelves().unwrap().notes.contains_key(&id));
    let history = book.root.join(format!(".narrative/notebook-history/{id}"));
    assert!(!history.exists());
}

#[test]
fn a_text_never_saved_is_offered_until_a_note_says_it() {
    let book = Book::named("unsaved");
    let note = book.note("Une idée");
    let id = note.note.id;
    let base = Some(note.sha256.clone());
    let keep = |body: &str| {
        let kept = book
            .project
            .keep_unsaved_note(id, base.clone(), None, body.into());
        kept.unwrap();
    };
    keep("Une idée plus lo");
    keep("Une idée plus longue");
    let unsaved = book.project.unsaved_notes().unwrap();
    assert_eq!(unsaved.len(), 1);
    assert_eq!(unsaved[0].base, base);
    assert_eq!(unsaved[0].body, "Une idée plus longue");
    // It is not the note: a request would still send the saved text.
    assert_eq!(book.project.note(id).unwrap().note.body, "Une idée");
    let saved = text("Une idée plus longue");
    book.project.update_note(&note.reference(), saved).unwrap();
    assert!(book.project.unsaved_notes().unwrap().is_empty());
    keep("Autre chose");
    book.project.drop_unsaved_note(id).unwrap();
    assert!(book.project.unsaved_notes().unwrap().is_empty());
}

#[test]
fn what_is_read_twice_is_still_what_is_on_the_disk() {
    let book = Book::named("fresh");
    let note = book.note("Une idée");
    let path = book.file("notebook", note.note.id);
    let old = SystemTime::now() - Duration::from_secs(3600);
    let set = |path: &Path| {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
    };
    set(&path).unwrap();
    for _ in 0..2 {
        let notes = book.project.reopen().unwrap().notebook().unwrap().notes;
        assert_eq!(notes[0].stored.note.body, "Une idée");
    }
    let bytes = fs::read_to_string(&path).unwrap();
    fs::write(&path, bytes.replace("Une idée", "Une idée bleue")).unwrap();
    let notes = book.project.notebook().unwrap().notes;
    assert_eq!(notes[0].stored.note.body, "Une idée bleue");
    fs::remove_file(&path).unwrap();
    assert!(book.project.notebook().unwrap().notes.is_empty());
    assert!(old < SystemTime::now() && old > UNIX_EPOCH);
}

#[test]
fn a_notebook_joins_a_saga_with_its_folders_its_bin_and_its_earlier_texts() {
    let (saga, tome) = (Book::named("saga"), Book::named("tome"));
    let mut kept = Vec::new();
    for book in [&saga, &tome] {
        let note = book.age(&book.note("Une idée"), 30);
        let note = book
            .project
            .update_note(&note.reference(), text("Une idée, en mieux"))
            .unwrap();
        let folder = Uuid::new_v4();
        let changes = vec![
            ShelfChange::AddFolder {
                id: folder,
                name: "Intrigue".into(),
                parent: None,
            },
            ShelfChange::File {
                notes: vec![note.note.id],
                folder: Some(folder),
            },
        ];
        book.project.arrange_notes(changes).unwrap();
        let binned = book.note("À jeter");
        book.project.bin_note(&binned.reference()).unwrap();
        kept.push((note.note.id, folder));
    }
    let source = MergeSource::read(&tome.root).unwrap();
    saga.project
        .import_books(&[source], &PageAnswers::new(), "saga")
        .unwrap();
    let project = Project::open(&saga.root).unwrap();
    assert_eq!(project.notebook().unwrap().notes.len(), 2);
    assert_eq!(project.binned_notes().unwrap().len(), 2);
    let shelves = project.shelves().unwrap();
    let names: Vec<_> = shelves.folders.iter().map(|folder| &folder.name).collect();
    assert_eq!(names, ["Intrigue", "Intrigue (2)"]);
    for (id, folder) in kept {
        assert_eq!(shelves.notes[&id].folder, Some(folder));
        assert_eq!(project.note_versions(id).unwrap().len(), 1);
    }
}
