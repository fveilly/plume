//! The notebook beside the book: what is kept, where a passage is found again, and what never
//! changes because of a note.

use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    Error, Project, RangeBuffer, RevisionBinding,
    merge::{MergeSource, PageAnswers},
    notebook::{
        NoteAi, NoteDraft, NoteKind, NotePlace, NoteRef, NoteScope, NoteScopeDraft, NoteState,
        NotebookError, StoredNote,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const STORE_ROOM: &str = "# La réserve\n\nÉloïse ouvrit le tiroir. 🗝️ Le bouton bleu roula sous la table.\n\nLa porte grinça.\n\n***\n\nLe gardien referma le tiroir.\n\nLa porte grinça.\n";
const RETURN: &str = "# Le retour\n\nLe gardien posa une boîte vide sur la table.\n";
const BUTTON: &str = "Le bouton bleu roula sous la table.";
const DOOR: &str = "La porte grinça.";

struct Book {
    _temp: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn of(first: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("projet");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        for (name, text) in [("Reserve.md", first), ("Retour.md", RETURN)] {
            let path = temp.path().join(name);
            fs::write(&path, text).unwrap();
            project.import(&path).unwrap();
        }
        Self {
            _temp: temp,
            root,
            project,
        }
    }

    fn new() -> Self {
        Self::of(STORE_ROOM)
    }

    fn buffer(&self, text: &str) -> RangeBuffer {
        let frozen = self.project.chapter(1).unwrap();
        RangeBuffer {
            saved: RevisionBinding::new(frozen.chapter().document_id, frozen.revision()),
            scene_id: None,
            text: text.into(),
        }
    }

    /// The page that shows one scene.
    fn scene(&self, index: usize) -> RangeBuffer {
        let frozen = self.project.chapter(1).unwrap();
        let scene = &frozen.revision().scenes[index];
        RangeBuffer {
            scene_id: Some(scene.id),
            ..self.buffer(scene.byte_range.slice(frozen.source()).unwrap())
        }
    }

    /// Saves the chapter as an editor beside Plume would.
    fn save(&self, text: &str) {
        fs::write(self.root.join("manuscript/Reserve.md"), text).unwrap();
        assert_eq!(self.project.index_changed().unwrap(), 1);
    }

    fn annotate(&self, buffer: RangeBuffer, selection: ByteRange) -> StoredNote {
        self.project
            .create_note(Uuid::new_v4(), passage(buffer, selection))
            .unwrap()
    }

    fn place(&self) -> NotePlace {
        let mut notes = self.project.notebook().unwrap().notes;
        assert_eq!(notes.len(), 1);
        notes.remove(0).place
    }

    /// Everything but the notebook and what says that Git leaves it alone.
    fn files(&self) -> BTreeMap<PathBuf, ContentHash> {
        let mut files = files(&self.root);
        files.retain(|path, _| !path.starts_with(self.root.join(".narrative/notebook")));
        files.remove(&self.root.join(".narrative/write.lock"));
        files
    }
}

fn files(root: &Path) -> BTreeMap<PathBuf, ContentHash> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let hash = ContentHash::of(&fs::read(&path).unwrap_or_default());
                found.insert(path, hash);
            }
        }
    }
    found
}

fn idea(body: &str) -> NoteDraft {
    NoteDraft {
        title: None,
        body: body.into(),
        kind: NoteKind::Idea,
        state: NoteState::Open,
        reveal: false,
        ai: NoteAi::OnRequest,
        scope: None,
    }
}

fn passage(buffer: RangeBuffer, selection_utf16: ByteRange) -> NoteDraft {
    NoteDraft {
        kind: NoteKind::Note,
        scope: Some(NoteScopeDraft::Passage {
            buffer,
            selection_utf16,
        }),
        ..idea("Rappeler le bouton au dernier chapitre.")
    }
}

/// The `number`th place of some words, as the text field of a page counts it.
fn selection(text: &str, words: &str, number: usize) -> ByteRange {
    let (start, _) = text.match_indices(words).nth(number).unwrap();
    let units = |end: usize| {
        let shown = text[..end].trim_start_matches('\u{feff}');
        shown.replace("\r\n", "\n").encode_utf16().count()
    };
    (units(start)..units(start + words.len())).into()
}

fn attached(place: &NotePlace) -> (ByteRange, bool) {
    let NotePlace::Attached {
        passage,
        provisional,
    } = place
    else {
        panic!("the passage was not found again: {place:?}");
    };
    (passage.byte_range, *provisional)
}

fn refused(result: Result<impl Sized, Error>) -> NotebookError {
    match result.err() {
        Some(Error::Notebook(error)) => error,
        Some(error) => panic!("unexpected error: {error}"),
        None => panic!("the request was accepted"),
    }
}

#[test]
fn a_note_is_kept_changed_archived_and_removed_without_touching_the_book() {
    let book = Book::new();
    assert!(book.project.notebook().unwrap().notes.is_empty());
    assert!(!book.root.join(".narrative/notebook").exists());
    let before = book.files();

    let id = Uuid::new_v4();
    let text = "Le gardien a peut-être inventé le vol.\nÀ garder pour la fin.";
    let note = book.project.create_note(id, idea(text)).unwrap();
    assert_eq!(note.note.revision, 1);
    assert_eq!(note.note.ai, NoteAi::OnRequest);
    // The same request sent twice writes one note, and another text is not lost over it.
    let again = book.project.create_note(id, idea(text)).unwrap();
    assert_eq!(again.reference(), note.reference());
    assert!(matches!(
        refused(book.project.create_note(id, idea("Autre idée"))),
        NotebookError::Changed
    ));

    let reopened = Project::open(&book.root).unwrap();
    let changed = NoteDraft {
        title: Some("  Le vol  ".into()),
        state: NoteState::Archived,
        kind: NoteKind::Todo,
        reveal: true,
        ..idea("Vérifier qui ferme le tiroir.")
    };
    let archived = reopened.update_note(&note.reference(), changed).unwrap();
    assert_eq!(archived.note.revision, 2);
    assert_eq!(archived.note.title.as_deref(), Some("Le vol"));
    // A window that still holds the first text cannot replace the second.
    assert!(matches!(
        refused(reopened.update_note(&note.reference(), idea("Texte ancien"))),
        NotebookError::Changed
    ));
    assert!(matches!(
        refused(reopened.delete_note(&note.reference())),
        NotebookError::Changed
    ));
    let listed = reopened.notebook().unwrap().notes;
    assert_eq!(listed[0].stored.note, archived.note);
    assert_eq!(listed[0].place, NotePlace::Here { scene: None });

    reopened.delete_note(&archived.reference()).unwrap();
    assert!(reopened.notebook().unwrap().notes.is_empty());
    assert!(matches!(refused(reopened.note(id)), NotebookError::Unknown));
    assert_eq!(book.files(), before);
}

#[test]
fn empty_and_oversized_notes_are_refused() {
    let book = Book::new();
    let project = &book.project;
    let create = |draft| refused(project.create_note(Uuid::new_v4(), draft));
    assert!(matches!(create(idea(" \n ")), NotebookError::Empty));
    assert!(matches!(
        create(idea(&"é".repeat(257 * 1024))),
        NotebookError::InvalidText
    ));
    for title in ["Deux\nlignes".to_owned(), "a".repeat(513)] {
        let draft = NoteDraft {
            title: Some(title),
            ..idea("Corps")
        };
        assert!(matches!(create(draft), NotebookError::InvalidText));
    }
    let unknown = NoteDraft {
        ai: NoteAi::Unknown("summarized".into()),
        ..idea("Corps")
    };
    assert!(matches!(create(unknown), NotebookError::UnknownPolicy));
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_left_alone() {
    let book = Book::new();
    let kept = book
        .project
        .create_note(Uuid::new_v4(), idea("Une idée"))
        .unwrap();
    let folder = book.root.join(".narrative/notebook");
    let stored = fs::read_to_string(folder.join(format!("{}.json", kept.note.id))).unwrap();
    let broken = [
        ("bad.json".to_owned(), stored.clone()),
        (
            format!("{}.json", Uuid::new_v4()),
            "{\"body\": \"Une".into(),
        ),
        // A copy under another name, and a note of another project.
        (format!("{}.json", Uuid::new_v4()), stored.clone()),
        (
            format!("{}.json", kept.note.id),
            stored.replace(
                &book.project.config().project_id.to_string(),
                &Uuid::new_v4().to_string(),
            ),
        ),
    ];
    for (name, text) in &broken {
        fs::write(folder.join(name), text).unwrap();
    }
    let other = book
        .project
        .create_note(Uuid::new_v4(), idea("Une autre"))
        .unwrap();
    let notebook = book.project.notebook().unwrap();
    assert_eq!(notebook.notes.len(), 1);
    assert_eq!(notebook.notes[0].stored.note, other.note);
    assert_eq!(notebook.unreadable.len(), 4);
    assert!(matches!(
        refused(
            book.project
                .update_note(&kept.reference(), idea("Remplacée"))
        ),
        NotebookError::Unreadable
    ));
    assert!(matches!(
        refused(book.project.create_note(kept.note.id, idea("Remplacée"))),
        NotebookError::Unreadable
    ));
    for (name, text) in &broken {
        assert_eq!(&fs::read_to_string(folder.join(name)).unwrap(), text);
    }
}

#[test]
fn a_policy_of_a_later_version_is_kept_and_not_understood_as_a_permission() {
    let book = Book::new();
    let note = book
        .project
        .create_note(Uuid::new_v4(), idea("Une idée"))
        .unwrap();
    let path = book
        .root
        .join(format!(".narrative/notebook/{}.json", note.note.id));
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("on_request", "summarized")).unwrap();
    let known = book.project.note(note.note.id).unwrap();
    assert_eq!(known.note.ai, NoteAi::Unknown("summarized".into()));
    let draft = NoteDraft {
        ai: known.note.ai.clone(),
        ..idea("Une idée revue")
    };
    let saved = book.project.update_note(&known.reference(), draft).unwrap();
    assert_eq!(saved.note.ai, known.note.ai);
}

#[test]
fn a_failed_save_loses_nothing_and_can_be_tried_again() {
    let book = Book::new();
    let folder = book.root.join(".narrative/notebook");
    fs::write(&folder, "in the way").unwrap();
    let id = Uuid::new_v4();
    assert!(book.project.create_note(id, idea("Une idée")).is_err());
    fs::remove_file(&folder).unwrap();
    let note = book.project.create_note(id, idea("Une idée")).unwrap();
    // A file at the place of the lock keeps the note that is there.
    let path = folder.join(format!("{id}.json"));
    let bytes = fs::read(&path).unwrap();
    let expected = NoteRef {
        id,
        sha256: ContentHash::of(b"another state"),
    };
    assert!(
        book.project
            .update_note(&expected, idea("Perdue ?"))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(ContentHash::of(&bytes), note.sha256);
}

#[test]
fn git_leaves_the_notebook_out_of_new_and_older_projects() {
    let book = Book::new();
    let rules = book.root.join(".narrative/.gitignore");
    let has_rule = || {
        let text = fs::read_to_string(&rules).unwrap();
        text.lines().filter(|line| *line == "/notebook/").count()
    };
    assert_eq!(has_rule(), 1);
    fs::write(&rules, "/index.sqlite\n").unwrap();
    book.project
        .create_note(Uuid::new_v4(), idea("Une idée"))
        .unwrap();
    assert_eq!(has_rule(), 1);
    fs::write(&rules, "/index.sqlite\n").unwrap();
    Project::open(&book.root).unwrap();
    assert_eq!(has_rule(), 1);
}

#[test]
fn a_scope_must_be_in_the_project_when_it_is_chosen_and_may_go_later() {
    let book = Book::new();
    let chapter = book.project.chapter(1).unwrap();
    let document_id = chapter.chapter().document_id;
    let scene_id = chapter.revision().scenes[1].id;
    let with = |scope| NoteDraft {
        scope: Some(scope),
        ..idea("Vérifier qui ferme le tiroir.")
    };
    let gone = Uuid::new_v4();
    for scope in [
        NoteScopeDraft::Chapter { document_id: gone },
        NoteScopeDraft::Scene {
            document_id,
            scene_id: gone,
        },
        NoteScopeDraft::Book {
            book_id: Some(gone),
        },
    ] {
        assert!(matches!(
            refused(book.project.create_note(Uuid::new_v4(), with(scope))),
            NotebookError::UnknownScope
        ));
    }
    let scene = NoteScopeDraft::Scene {
        document_id,
        scene_id,
    };
    let note = book
        .project
        .create_note(Uuid::new_v4(), with(scene))
        .unwrap();
    let NotePlace::Here { scene: Some(scene) } = book.place() else {
        panic!("the scene of the note is there");
    };
    assert_eq!((scene.id, scene.number), (scene_id, 2));

    book.save("# La réserve\n\nTout autre chose.\n");
    assert_eq!(book.place(), NotePlace::Removed);
    // The note can still be written without choosing another place.
    let kept = book
        .project
        .update_note(&note.reference(), idea("Toujours là"))
        .unwrap();
    assert_eq!(kept.note.scope, note.note.scope);
    let free = NoteDraft {
        scope: Some(NoteScopeDraft::Free),
        ..idea("Toujours là")
    };
    book.project.update_note(&kept.reference(), free).unwrap();
    assert_eq!(book.place(), NotePlace::Here { scene: None });
}

#[test]
fn the_same_exact_passage_is_kept_from_a_scene_a_chapter_and_unsaved_text() {
    let windows = format!("\u{feff}{}", STORE_ROOM.replace('\n', "\r\n"));
    for source in [STORE_ROOM, &windows] {
        let book = Book::of(source);
        let before = book.files();
        let bytes = source.find(BUTTON).unwrap();
        let exact = ByteRange::from(bytes..bytes + BUTTON.len());

        let whole = book.buffer(source);
        let note = book.annotate(whole, selection(source, BUTTON, 0));
        let NoteScope::Passage { anchor } = &note.note.scope else {
            panic!("expected a passage");
        };
        assert_eq!(anchor.byte_range, exact);
        assert_eq!(anchor.quote, BUTTON);
        assert_eq!(anchor.text_sha256, ContentHash::of(source.as_bytes()));
        assert_eq!(attached(&book.place()), (exact, false));

        let scene = book.scene(0);
        let text = scene.text.clone();
        let in_scene = book.annotate(scene, selection(&text, BUTTON, 0));
        let NoteScope::Passage { anchor: other } = &in_scene.note.scope else {
            panic!("expected a passage");
        };
        assert_eq!(anchor, other);

        // A key takes two units and a mark after it: half of it is no selection.
        let key = selection(source, "🗝", 0);
        let half = ByteRange::from(key.start + 1..key.end);
        assert!(matches!(
            refused(
                book.project
                    .create_note(Uuid::new_v4(), passage(book.buffer(source), half))
            ),
            NotebookError::NoPassage
        ));

        // The author typed before the passage and did not save.
        let typed = source.replace("Éloïse ouvrit", "Ce soir-là, Éloïse ouvrit");
        let note = book.annotate(book.buffer(&typed), selection(&typed, BUTTON, 0));
        let NoteScope::Passage { anchor } = &note.note.scope else {
            panic!("expected a passage");
        };
        assert_eq!(anchor.byte_range.start, typed.find(BUTTON).unwrap());
        assert_ne!(anchor.text_sha256, anchor.saved.sha256);
        let places = book.project.place_notes(&book.buffer(&typed)).unwrap();
        let (range, provisional) = attached(&places[&note.note.id]);
        assert_eq!(range.slice(&typed), Some(BUTTON));
        assert!(provisional);
        for place in places.values() {
            let NotePlace::Attached { passage, .. } = place else {
                panic!("each note finds its passage");
            };
            assert_eq!(passage.selection_utf16, Some(selection(&typed, BUTTON, 0)));
        }
        assert_eq!(book.files(), before);
        assert_eq!(book.project.chapter(1).unwrap().source(), source);
    }
}

#[test]
fn a_selection_over_two_scenes_is_refused_and_not_cut() {
    let book = Book::new();
    let from = selection(STORE_ROOM, DOOR, 0).start;
    let to = selection(STORE_ROOM, DOOR, 1).end;
    let draft = passage(book.buffer(STORE_ROOM), (from..to).into());
    assert!(matches!(
        refused(book.project.create_note(Uuid::new_v4(), draft)),
        NotebookError::SeveralScenes
    ));
    assert!(matches!(
        refused(book.project.create_note(
            Uuid::new_v4(),
            passage(book.buffer(STORE_ROOM), (3..3).into())
        )),
        NotebookError::NoPassage
    ));
    assert!(book.project.notebook().unwrap().notes.is_empty());
}

#[test]
fn a_passage_is_followed_through_edits_and_never_guessed() {
    let book = Book::new();
    book.annotate(book.buffer(STORE_ROOM), selection(STORE_ROOM, BUTTON, 0));
    let at = |text: &str| {
        book.save(text);
        let (range, provisional) = attached(&book.place());
        assert_eq!(range.slice(text), Some(BUTTON));
        assert!(!provisional);
    };
    // Text before it, another title, and another beginning of its paragraph.
    let longer = STORE_ROOM.replace("# La réserve\n", "# La cave\n\nIl pleuvait sur la cour.\n");
    at(&longer);
    at(&longer.replace("Éloïse ouvrit le tiroir.", "Le tiroir s’ouvrit."));
    at(STORE_ROOM);

    // The sentence leaves for another paragraph: where it went is proposed, and not decided.
    let moved = STORE_ROOM.replace(&format!(" {BUTTON}"), "").replace(
        "referma le tiroir.",
        &format!("referma le tiroir. {BUTTON}"),
    );
    book.save(&moved);
    let NotePlace::Candidates { passages, total } = book.place() else {
        panic!("a sentence that moved is for the author to confirm");
    };
    assert_eq!((passages.len(), total), (1, 1));
    assert_eq!(passages[0].byte_range.slice(&moved), Some(BUTTON));
    assert_eq!(passages[0].scene.as_ref().unwrap().number, 2);

    // Removed, then back again.
    book.save(&STORE_ROOM.replace(BUTTON, "Rien ne bougea."));
    assert_eq!(book.place(), NotePlace::Missing);
    let note = book.project.notebook().unwrap().notes.remove(0);
    let NoteScope::Passage { anchor } = &note.stored.note.scope else {
        panic!("the note still has its first passage");
    };
    assert_eq!(anchor.quote, BUTTON);
    let current = book.project.chapter(1).unwrap().revision().id;
    book.project.undo_chapter(1, current).unwrap();
    assert!(matches!(
        book.place(),
        NotePlace::Candidates { total: 1, .. }
    ));
    book.save(STORE_ROOM);
    attached(&book.place());
}

#[test]
fn a_reworded_passage_keeps_its_note_when_both_sides_still_tell_the_place() {
    let book = Book::new();
    book.annotate(book.buffer(STORE_ROOM), selection(STORE_ROOM, BUTTON, 0));
    for words in [
        "Le petit bouton bleu roula sous la table.",
        "Le bouton bleu roula lentement, puis il disparut sous la table basse.",
        "Un bouton roula sous la table.",
    ] {
        let text = STORE_ROOM.replace(BUTTON, words);
        // Among the changes that are not saved, then in the book.
        let places = book.project.place_notes(&book.buffer(&text)).unwrap();
        let (range, _) = attached(places.values().next().unwrap());
        assert_eq!(range.slice(&text), Some(words));
        book.save(&text);
        assert_eq!(attached(&book.place()).0.slice(&text), Some(words));
    }
    let reworded = "Le petit bouton bleu roula sous la table.";
    for text in [
        // Another sentence, a second paragraph, a side that changed too, and a side found twice.
        STORE_ROOM.replace(BUTTON, "Rien ne bougea."),
        STORE_ROOM.replace(BUTTON, "Le petit bouton bleu.\n\nIl roula sous la table."),
        STORE_ROOM
            .replace(BUTTON, reworded)
            .replace("ouvrit le tiroir. 🗝️", "vit le coffre."),
        STORE_ROOM.replace(BUTTON, reworded) + "\nÉloïse ouvrit le tiroir. 🗝️ Il était vide.\n",
    ] {
        book.save(&text);
        assert_eq!(book.place(), NotePlace::Missing, "{text}");
    }
}

#[test]
fn equal_passages_are_all_shown_once_nothing_tells_them_apart() {
    let book = Book::new();
    let second = STORE_ROOM.match_indices(DOOR).nth(1).unwrap().0;
    book.annotate(book.buffer(STORE_ROOM), selection(STORE_ROOM, DOOR, 1));
    assert_eq!(attached(&book.place()).0.start, second);

    // What stood before it still tells which one it is.
    let longer = STORE_ROOM.replace("Éloïse ouvrit", "Ce soir-là, Éloïse ouvrit");
    book.save(&longer);
    let second = longer.match_indices(DOOR).nth(1).unwrap().0;
    assert_eq!(attached(&book.place()).0.start, second);

    let equal = longer.replace("***\n\nLe gardien referma le tiroir.\n\n", "");
    book.save(&equal);
    let NotePlace::Candidates { passages, total } = book.place() else {
        panic!("two equal places are for the author to tell apart");
    };
    assert_eq!((passages.len(), total), (2, 2));

    // One of them alone may still be the other one.
    let single = equal.replacen(&format!("{DOOR}\n\n"), "", 1);
    book.save(&single);
    assert!(matches!(
        book.place(),
        NotePlace::Candidates { total: 1, .. }
    ));
}

#[test]
fn the_passage_of_a_refrain_is_not_taken_for_its_first_time() {
    let refrain = "Le vent tournait autour de la tour. Personne ne vint. La cloche se tut enfin.";
    let text = format!("# Le vent\n\n{refrain}\n\nLa nuit passa.\n\n{refrain}\n\nLe jour vint.\n");
    let book = Book::of(&text);
    let words = "Personne ne vint.";
    book.annotate(book.buffer(&text), selection(&text, words, 1));
    attached(&book.place());
    book.save(&text.replace(&format!("La nuit passa.\n\n{refrain}\n\n"), ""));
    assert!(matches!(
        book.place(),
        NotePlace::Candidates { total: 1, .. }
    ));
}

#[test]
fn a_passage_of_unsaved_text_waits_for_the_text_that_is_saved() {
    let book = Book::new();
    let typed = STORE_ROOM.replace(DOOR, "Une clef tourna dans la serrure.");
    let words = "tourna dans la serrure";
    let note = book.annotate(book.buffer(&typed), selection(&typed, words, 0));
    // Without the draft, the words are nowhere in the book.
    assert_eq!(book.place(), NotePlace::Missing);
    let places = book.project.place_notes(&book.buffer(STORE_ROOM)).unwrap();
    assert_eq!(places[&note.note.id], NotePlace::Missing);
    // More was typed before it was saved.
    let saved = typed.replacen("Éloïse ouvrit", "Ce soir-là, Éloïse ouvrit", 1);
    book.save(&saved);
    // The words stand twice in it, and what followed them is the same.
    let (range, provisional) = attached(&book.place());
    assert_eq!(range.start, saved.find(words).unwrap());
    assert!(!provisional);
}

#[test]
fn notes_outlive_their_chapter_and_follow_it_under_another_name_and_place() {
    let book = Book::new();
    let note = book.annotate(book.buffer(STORE_ROOM), selection(STORE_ROOM, BUTTON, 0));
    let document_id = note.note.scope.document_id().unwrap();
    book.project.rename_chapter(document_id, "Cave.md").unwrap();
    attached(&book.place());
    book.project.move_chapter(document_id, 2).unwrap();
    attached(&book.place());

    let free = NoteDraft {
        scope: Some(NoteScopeDraft::Free),
        ..idea("Rappeler le bouton au dernier chapitre.")
    };
    let free = book.project.update_note(&note.reference(), free).unwrap();
    assert_eq!(free.note.scope, NoteScope::Free);
    let origin = free.note.origin.as_ref().unwrap();
    assert_eq!(origin.quote, BUTTON);

    // Attached again elsewhere, it still knows the first passage.
    let buffer = RangeBuffer {
        saved: {
            let chapter = book.project.chapter_by_id(document_id).unwrap();
            RevisionBinding::new(document_id, chapter.revision())
        },
        scene_id: None,
        text: STORE_ROOM.into(),
    };
    let again = passage(buffer, selection(STORE_ROOM, DOOR, 0));
    let again = book.project.update_note(&free.reference(), again).unwrap();
    assert_eq!(again.note.origin.as_ref(), Some(origin));
    attached(&book.place());
}

#[test]
fn notes_join_a_saga_with_their_book() {
    let temp = tempfile::tempdir().unwrap();
    let book = |name: &str, text: &str| {
        let project = Project::init(
            &temp.path().join(name),
            "fr-FR".parse().unwrap(),
            "***".into(),
        )
        .unwrap();
        let file = temp.path().join("01.md");
        fs::write(&file, text).unwrap();
        project.import(&file).unwrap();
        let about = NoteDraft {
            scope: Some(NoteScopeDraft::Book { book_id: None }),
            ..idea(&format!("Sur {name}"))
        };
        project.create_note(Uuid::new_v4(), about).unwrap();
        let chapter = project.chapter(1).unwrap();
        let buffer = RangeBuffer {
            saved: RevisionBinding::new(chapter.chapter().document_id, chapter.revision()),
            scene_id: None,
            text: text.into(),
        };
        let selected = selection(text, "tiroir", 0);
        project
            .create_note(Uuid::new_v4(), passage(buffer, selected))
            .unwrap();
        project
    };
    let host = book("Un", "# Un\n\nLe tiroir reste ouvert.\n");
    book("Deux", "# Deux\n\nUn autre tiroir se ferme.\n");
    let source = MergeSource::read(&temp.path().join("Deux")).unwrap();
    host.import_books(&[source], &PageAnswers::new(), "Un")
        .unwrap();

    let saga = Project::open(&temp.path().join("Un")).unwrap();
    let ids: Vec<_> = saga.books().iter().map(|book| book.id).collect();
    let notebook = saga.notebook().unwrap();
    assert_eq!((notebook.notes.len(), notebook.unreadable.len()), (4, 0));
    let mut about = BTreeMap::new();
    for view in &notebook.notes {
        assert_eq!(view.stored.note.project_id, saga.config().project_id);
        match &view.stored.note.scope {
            NoteScope::Book { book_id } => {
                about.insert(view.stored.note.body.clone(), book_id.unwrap());
                assert_eq!(view.place, NotePlace::Here { scene: None });
            }
            _ => {
                attached(&view.place);
            }
        }
    }
    assert_eq!(about["Sur Un"], ids[0]);
    assert_eq!(about["Sur Deux"], ids[1]);
    // The notebook of one book is the notebook of the project.
    assert_eq!(
        saga.book(ids[1]).unwrap().notebook().unwrap().notes.len(),
        4
    );
}
