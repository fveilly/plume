//! Books that were projects of their own join the one that is open.

use narrative_core::ContentHash;
use narrative_project::{
    DismissedPoint, Error, ImageEdit, ImageSource, Project, RevisionBinding,
    canon::{Definition, Entry},
    merge::{MergeError, MergePlan, MergeSource, PageAnswer, PageAnswers},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

struct Shelf {
    temp: tempfile::TempDir,
}

impl Shelf {
    fn new() -> Self {
        Self {
            temp: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn book(&self, name: &str, chapters: &[&str]) -> Project {
        let project =
            Project::init(&self.path(name), "fr-FR".parse().unwrap(), "***".into()).unwrap();
        for (index, text) in chapters.iter().enumerate() {
            let file = self.path(&format!("{:02}.md", index + 1));
            fs::write(&file, text).unwrap();
            project.import(&file).unwrap();
        }
        project
    }

    fn sources(&self, names: &[&str]) -> Vec<MergeSource> {
        names
            .iter()
            .map(|name| MergeSource::read(&self.path(name)).unwrap())
            .collect()
    }

    /// What the first book asks when it takes in the others.
    fn plan(&self, names: &[&str], answers: &PageAnswers) -> MergePlan {
        let host = Project::open(&self.path(names[0])).unwrap();
        host.plan_import(&self.sources(&names[1..]), answers)
            .unwrap()
    }

    /// Takes the other books into a copy of the first, which stays as it is.
    fn merge(&self, names: &[&str], answers: &PageAnswers) -> Result<Project, Error> {
        let root = self.path("Saga");
        let _ = fs::remove_dir_all(&root);
        self.copy(names[0], "Saga");
        let host = Project::open(&root)?;
        host.import_books(&self.sources(&names[1..]), answers, names[0])?;
        Project::open(&root)
    }

    fn copy(&self, from: &str, to: &str) {
        let (from, to) = (self.path(from), self.path(to));
        for path in files(&from).into_keys() {
            let to = to.join(path.strip_prefix(&from).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(&path, to).unwrap();
        }
    }
}

fn page(project: &Project, name: &str, more: &str, body: &str) -> Uuid {
    let markdown = format!(
        "+++\nschema_version = 1\nkind = 'personnage'\nname = '{name}'\n{more}\n+++\n{body}"
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), markdown).unwrap();
    let candidate = project.propose_entity(file.path(), None).unwrap();
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id
}

fn pin(project: &Project, id: Uuid) -> Value {
    json!({ "entity_id": id, "revision": project.catalog_entity(id, None).unwrap().revision })
}

/// An event of the first chapter that names people.
fn event(project: &Project, title: &str, who: &[Uuid]) -> Uuid {
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let source = revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    let who: Vec<_> = who.iter().map(|id| pin(project, *id)).collect();
    let definition: Definition = serde_json::from_value(json!({
        "schema_version": 1, "authority": "manuscript", "story_time": { "kind": "unknown" },
        "entry": { "kind": "event", "title": title, "state": "occurred", "participants": who },
        "evidence": [source], "dependencies": [],
    }))
    .unwrap();
    project
        .record_event(definition, None, "Autrice")
        .unwrap()
        .id
}

/// Every file of a folder with its content.
fn files(root: &Path) -> BTreeMap<PathBuf, ContentHash> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path, ContentHash::of(&bytes));
            }
        }
    }
    found
}

fn answers(plan: &MergePlan) -> Vec<(&str, PageAnswer)> {
    let questions = plan.questions.iter();
    questions
        .map(|question| (question.name.as_str(), question.answer))
        .collect()
}

#[test]
fn books_keep_their_text_and_their_history_and_the_originals_stay_untouched() {
    let shelf = Shelf::new();
    let one = shelf.book("Le port", &["Un.\r\n", "Deux.\n", "Trois.\n"]);
    let two = shelf.book("La crue", &["Un.\r\n"]);
    let changed = "\u{feff}Un, revu.\r\n";
    fs::write(shelf.path("Le port/manuscript/01.md"), changed).unwrap();
    one.index_changed().unwrap();
    let removed = one.chapter(2).unwrap();
    let binding = RevisionBinding::new(removed.chapter().document_id, removed.revision());
    one.archive_chapter(&binding, "02.md").unwrap();
    fs::create_dir(shelf.path("Le port/manuscript/images")).unwrap();
    fs::write(shelf.path("Le port/manuscript/images/carte.png"), b"image").unwrap();
    fs::write(shelf.path("Le port/STYLE.md"), "Au passé.\n").unwrap();
    fs::write(shelf.path("La crue/STYLE.md"), "Au présent.\n").unwrap();
    for name in ["Le port", "La crue"] {
        fs::write(shelf.path(name).join("BOOK.md"), "Une saga.\n").unwrap();
    }
    fs::create_dir(shelf.path("La crue/Notes")).unwrap();
    fs::create_dir_all(shelf.path("La crue/translations/en-GB")).unwrap();
    fs::write(shelf.path("La crue/translations/en-GB/01.md"), "One.\n").unwrap();
    let before = files(shelf.temp.path());

    let names = ["Le port", "La crue"];
    let plan = shelf.plan(&names, &PageAnswers::new());
    let books: Vec<_> = plan
        .books
        .iter()
        .map(|book| {
            (
                book.title.as_str(),
                book.chapters,
                book.translated,
                book.others.len(),
            )
        })
        .collect();
    // The second book leaves its notes, and the style that differs from the one in use.
    assert_eq!(books, [("Le port", 2, false, 0), ("La crue", 1, true, 2)]);
    assert_eq!(files(shelf.temp.path()), before, "a plan changes nothing");
    let saga = shelf.merge(&names, &PageAnswers::new()).unwrap();
    let after = files(shelf.temp.path());
    for (path, hash) in &before {
        assert_eq!(after.get(path), Some(hash), "{}", path.display());
    }

    let manifest = saga.manifest().unwrap();
    let files: Vec<_> = manifest
        .chapters
        .iter()
        .map(|chapter| chapter.file_name.as_str())
        .collect();
    assert_eq!(files, ["Le port/01.md", "Le port/03.md", "La crue/01.md"]);
    assert_eq!(manifest.chapters[0].revisions.len(), 2);
    let first = saga.chapter(1).unwrap();
    assert_eq!(first.source(), changed);
    let known = one.chapter(1).unwrap();
    assert_eq!(first.chapter().document_id, known.chapter().document_id);
    assert_eq!(first.revision().id, known.revision().id);
    let own = two.chapter(1).unwrap();
    assert_eq!(saga.chapter(3).unwrap().revision().id, own.revision().id);
    assert_eq!(manifest.archived_chapters.len(), 1);
    let archived = format!(
        "Saga/.narrative/archived-chapters/{}/02.md",
        binding.document_id
    );
    assert_eq!(
        fs::read_to_string(shelf.path(&archived)).unwrap(),
        "Deux.\n"
    );
    let image = shelf.path("Saga/manuscript/Le port/images/carte.png");
    assert_eq!(fs::read(image).unwrap(), b"image");
    // The rules of the open book stay as they are.
    let rules = |name: &str| fs::read_to_string(shelf.path("Saga").join(name)).unwrap();
    assert_eq!(rules("BOOK.md"), "Une saga.\n");
    assert_eq!(rules("STYLE.md"), "Au passé.\n");
    // The saga goes on like any other.
    fs::write(shelf.path("Saga/manuscript/La crue/01.md"), "Un, suite.\n").unwrap();
    saga.index_changed().unwrap();
    assert_eq!(saga.chapter(3).unwrap().chapter().revisions.len(), 2);
}

#[test]
fn a_joined_page_says_what_both_said_and_what_named_either_stays_current() {
    let shelf = Shelf::new();
    let names = ["Le port", "La crue", "Le phare"];
    let one = shelf.book(names[0], &["Maëlle arrive.\n"]);
    let two = shelf.book(names[1], &["Maëlle rame.\n"]);
    let three = shelf.book(names[2], &["Une autre Maëlle.\n"]);
    let first = page(
        &one,
        "Maëlle",
        "aliases = ['La passeuse']\n[properties]\nyeux = 'verts'\nville = 'Brest'",
        "Elle vient du port.\n",
    );
    let second = page(
        &two,
        "maëlle",
        "aliases = ['Capitaine']\n[properties]\nyeux = 'verts'\nville = 'Nantes'",
        "Elle commande.\n",
    );
    // This page says the same as the first, byte for byte, about someone else.
    let other = page(
        &three,
        "Maëlle",
        "aliases = ['La passeuse']\n[properties]\nyeux = 'verts'\nville = 'Brest'",
        "Elle vient du port.\n",
    );
    let arrives = event(&one, "Maëlle arrive", &[first]);
    let rows = event(&two, "Maëlle rame", &[second]);
    let appears = event(&three, "L'autre apparaît", &[other]);

    // A decision pins the page of the second book.
    let mut pinned = pin(&two, second);
    pinned["kind"] = json!("entity");
    let decision = json!({ "schema_version": 1, "scope": { "kind": "book" },
        "decision": "Maëlle garde la barre.", "rationale": "Elle connaît le fleuve.",
        "dependencies": [pinned] });
    let file = shelf.path("decision.json");
    fs::write(&file, decision.to_string()).unwrap();
    let decided = two.propose_decision(&file, None, "Autrice").unwrap();
    let decided = two
        .approve_decision(decided.summary.id, &decided.version.revision, "Autrice")
        .unwrap();

    let plan = shelf.plan(&names, &PageAnswers::new());
    assert_eq!(
        answers(&plan),
        [
            ("maëlle", PageAnswer::Same { id: first }),
            ("Maëlle", PageAnswer::Same { id: first })
        ]
    );
    assert_eq!(plan.questions[1].choices[0].books.len(), 2);
    let apart = PageAnswers::from([(other, None)]);
    let plan = shelf.plan(&names, &apart);
    assert_eq!(answers(&plan)[1], ("Maëlle", PageAnswer::Different));
    let saga = shelf.merge(&names, &apart).unwrap();

    let pages = saga.catalog_entities(None).unwrap();
    assert_eq!(pages.len(), 2);
    let joined = saga.catalog_entity(first, None).unwrap();
    assert_eq!(joined.metadata.name, "Maëlle");
    assert_eq!(joined.metadata.aliases, ["La passeuse", "Capitaine"]);
    let properties = json!(joined.metadata.properties);
    assert_eq!(
        properties,
        json!({ "yeux": "verts", "ville": "Brest", "ville (La crue)": "Nantes" })
    );
    assert!(
        joined
            .markdown
            .ends_with("+++\nElle vient du port.\n\n## La crue\n\nElle commande.\n")
    );
    // What each page said before can still be read.
    for (book, id) in [(&one, first), (&two, second)] {
        let own = book.catalog_entity(id, None).unwrap();
        let kept = saga.catalog_entity(first, Some(own.revision.id)).unwrap();
        assert_eq!(kept.markdown, own.markdown);
    }
    // What the open book recorded still names the page it was written with.
    let old = one.canon_record(arrives, None).unwrap().revision;
    assert_eq!(saga.canon_record(arrives, None).unwrap().revision, old);
    for (event, page) in [(rows, first), (appears, other)] {
        let record = saga.canon_record(event, None).unwrap();
        let Entry::Event { participants, .. } = &record.definition.entry else {
            panic!("an event stays an event");
        };
        let current = saga.catalog_entity(page, None).unwrap().revision;
        assert_eq!(participants[0].entity_id, page);
        assert_eq!(participants[0].revision, current, "{event}");
    }
    let kept = saga.decision(decided.summary.id, None).unwrap();
    assert_eq!(kept.status, narrative_project::DecisionStatus::Approved);
    let current = json!(joined.revision);
    let definition = json!(kept.definition);
    assert_eq!(definition["dependencies"][0]["entity_id"], json!(first));
    assert_eq!(definition["dependencies"][0]["revision"], current);
    // A record that names nobody else keeps its digest.
    assert_eq!(
        saga.canon_record(appears, None).unwrap().revision,
        three.canon_record(appears, None).unwrap().revision
    );
    let line = saga.storyline().unwrap().events;
    assert_eq!(line.len(), 3);
}

#[test]
fn only_the_author_settles_a_doubt_and_the_answer_outlives_a_new_order() {
    let shelf = Shelf::new();
    let one = shelf.book("Un", &["Un.\n"]);
    let two = shelf.book("Deux", &["Deux.\n"]);
    let nora = page(&one, "Nora", "", "");
    let mother = page(&one, "Nora Vidal", "aliases = ['Nora']", "");
    let doubt = page(&two, "Nora", "", "");
    let camille = page(&one, "Camille", "", "");
    let captain = page(&two, "La capitaine", "", "");
    let order = ["Un", "Deux"];
    let plan = shelf.plan(&order, &PageAnswers::new());
    assert_eq!(answers(&plan), [("Nora", PageAnswer::Open)]);
    assert_eq!(plan.questions[0].choices.len(), 2);
    assert_eq!(plan.pages.len(), 5);
    assert!(matches!(
        shelf.merge(&order, &PageAnswers::new()),
        Err(Error::Merge(MergeError::OpenQuestions))
    ));
    assert!(!Project::open(&shelf.path("Saga")).unwrap().is_saga());

    // The author also joins two pages that share no name.
    let known = PageAnswers::from([(doubt, Some(mother)), (captain, Some(camille))]);
    let plan = shelf.plan(&order, &known);
    assert_eq!(
        answers(&plan),
        [
            ("La capitaine", PageAnswer::Same { id: camille }),
            ("Nora", PageAnswer::Same { id: mother })
        ]
    );
    let plan = shelf.plan(&["Deux", "Un"], &known);
    let mut found = answers(&plan);
    found.sort_by_key(|(name, _)| *name);
    assert_eq!(
        found,
        [
            ("Camille", PageAnswer::Same { id: captain }),
            ("Nora Vidal", PageAnswer::Same { id: doubt })
        ]
    );
    // Told apart once, they are not joined because the books changed places.
    let apart = PageAnswers::from([(doubt, None), (mother, None)]);
    let plan = shelf.plan(&["Deux", "Un"], &apart);
    assert_eq!(answers(&plan)[0], ("Nora", PageAnswer::Open));

    let both = PageAnswers::from([(captain, Some(camille)), (doubt, Some(camille))]);
    assert!(matches!(
        plan_error(&shelf, &order, &both),
        Error::Merge(MergeError::SameBook)
    ));
    let saga = shelf.merge(&order, &known).unwrap();
    assert_eq!(saga.catalog_entities(None).unwrap().len(), 3);
    let kept = saga.catalog_entity(nora, None).unwrap();
    assert_eq!(
        kept.revision,
        one.catalog_entity(nora, None).unwrap().revision
    );
}

fn plan_error(shelf: &Shelf, names: &[&str], answers: &PageAnswers) -> Error {
    let host = Project::open(&shelf.path(names[0])).unwrap();
    let books = shelf.sources(&names[1..]);
    host.plan_import(&books, answers).unwrap_err()
}

#[test]
fn a_book_that_cannot_join_is_refused_and_nothing_is_left_behind() {
    let shelf = Shelf::new();
    let one = shelf.book("Un", &["Un.\n"]);
    page(&one, "Nora", "", "");
    shelf.book("Deux", &["Deux.\n"]);
    let none = PageAnswers::new();
    let refused = |names: &[&str]| match shelf.merge(names, &none) {
        Ok(_) => panic!("{names:?} became a saga"),
        Err(error) => error.to_string(),
    };

    assert!(refused(&["Un", "Un"]).contains("in the saga already"));
    // A copy keeps the records of its model even with an identity of its own.
    shelf.copy("Un", "Copie");
    let config = shelf.path("Copie/narrative.toml");
    let own = one.config().project_id.to_string();
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace(&own, &Uuid::new_v4().to_string())).unwrap();
    assert!(refused(&["Un", "Copie"]).contains("“Copie”"));

    let english = Project::init(&shelf.path("En"), "en-GB".parse().unwrap(), "***".into());
    english.unwrap();
    assert!(refused(&["Un", "En"]).contains("language"));
    Project::init(&shelf.path("Autre"), "fr-FR".parse().unwrap(), "---".into()).unwrap();
    assert!(refused(&["Un", "Autre"]).contains("scenes"));
    let pending = shelf.path("Deux/.narrative/pending-write.json");
    fs::write(&pending, "{}").unwrap();
    assert!(refused(&["Un", "Deux"]).contains("unfinished"));
    fs::remove_file(&pending).unwrap();

    // A snapshot that no longer matches its digest stops the copy half way.
    let snapshots = shelf.path("Deux/.narrative/snapshots");
    let snapshot = fs::read_dir(snapshots).unwrap().next().unwrap();
    let snapshot = snapshot.unwrap().path();
    let saved = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, "Autre chose.\n").unwrap();
    refused(&["Un", "Deux"]);
    let left = Project::open(&shelf.path("Saga")).unwrap();
    assert_eq!(left.books().len(), 1);
    assert_eq!(left.chapter(1).unwrap().source(), "Un.\n");
    assert!(!shelf.path("Saga/.narrative/import").exists());
    fs::write(&snapshot, saved).unwrap();
    // The same project can try again, and take the same book only once.
    let deux = shelf.sources(&["Deux"]);
    left.import_books(&deux, &none, "").unwrap();
    assert_eq!(left.reopen().unwrap().books().len(), 2);
    assert!(left.import_books(&deux, &none, "").is_err());
}

#[test]
fn a_saga_takes_in_another_book_and_keeps_the_order_of_its_story() {
    let shelf = Shelf::new();
    let titles = ["Tome 1".to_owned(), "Tome 2".to_owned()];
    let locale: narrative_core::Locale = "fr-FR".parse().unwrap();
    let old = Project::init_saga(&shelf.path("Ancienne"), locale, "***".into(), &titles).unwrap();
    let file = shelf.path("01.md");
    fs::write(&file, "Un.\n").unwrap();
    for book in old.books() {
        old.book(book.id).unwrap().import(&file).unwrap();
    }
    old.move_book_in_story(old.books()[1].id, 1).unwrap();
    shelf.book("Tome 1", &["Trois.\n"]);
    let names = ["Ancienne", "Tome 1"];
    let plan = shelf.plan(&names, &PageAnswers::new());
    assert_eq!(plan.books[0].books, titles);
    let saga = shelf.merge(&names, &PageAnswers::new()).unwrap();
    let folders = |books: Vec<&narrative_project::Book>| -> Vec<String> {
        books.iter().map(|book| book.folder.clone()).collect()
    };
    assert_eq!(
        folders(saga.books().iter().collect()),
        ["Tome 1", "Tome 2", "Tome 1 2"]
    );
    assert_eq!(
        folders(saga.story_books()),
        ["Tome 2", "Tome 1", "Tome 1 2"]
    );
    assert_eq!(saga.manifest().unwrap().chapters.len(), 3);
}

/// Two books with pages, events and a decision, the first of them a saga already.
fn ready() -> Shelf {
    let shelf = Shelf::new();
    let locale: narrative_core::Locale = "fr-FR".parse().unwrap();
    let titles = ["Le port".to_owned()];
    let one = Project::init_saga(&shelf.path("Un"), locale, "***".into(), &titles).unwrap();
    let file = shelf.path("01.md");
    fs::write(&file, "Maëlle arrive.\n").unwrap();
    one.book(one.books()[0].id).unwrap().import(&file).unwrap();
    let two = shelf.book("Deux", &["Maëlle rame.\n"]);
    for (book, more) in [(&one, ""), (&two, "aliases = ['Capitaine']")] {
        let who = page(book, "Maëlle", more, "");
        event(book, "Maëlle est là", &[who]);
    }
    shelf
}

#[test]
fn nothing_the_open_book_holds_is_written_again_apart_from_its_lists() {
    let shelf = ready();
    let root = shelf.path("Un");
    fs::create_dir_all(root.join("translations/en-GB")).unwrap();
    fs::write(root.join("translations/en-GB/01.md"), "Maëlle arrives.\n").unwrap();
    fs::create_dir_all(root.join(".narrative/assistant")).unwrap();
    fs::write(root.join(".narrative/assistant/talk.json"), "{}").unwrap();
    let host = Project::open(&root).unwrap();
    let (before, id) = (files(&root), host.config().project_id);
    host.import_books(&shelf.sources(&["Deux"]), &PageAnswers::new(), "")
        .unwrap();
    let after = files(&root);
    let changed: Vec<_> = before
        .iter()
        .filter(|(path, hash)| after.get(*path) != Some(hash))
        .map(|(path, _)| path.strip_prefix(&root).unwrap().to_owned())
        .collect();
    let lists = ["bible/catalog.json", "narrative.toml"];
    assert_eq!(changed, lists.map(PathBuf::from));
    let saga = Project::open(&root).unwrap();
    assert_eq!(saga.config().project_id, id);
    assert_eq!(saga.storyline().unwrap().events.len(), 2);
}

#[test]
fn what_the_author_dismissed_in_a_scene_follows_it_into_the_saga() {
    let shelf = Shelf::new();
    shelf.book("Le port", &["Un.\n"]);
    let two = shelf.book("La crue", &["Deux.\n"]);
    let scene = two.chapter(1).unwrap().revision().scenes[0].id;
    let point = DismissedPoint {
        fact: "muette".into(),
        quotes: vec!["Deux".into()],
    };
    two.dismiss_point(scene, point, true).unwrap();
    let saga = shelf.merge(&["Le port", "La crue"], &PageAnswers::new());
    let kept = saga.unwrap().dismissed_points(scene).unwrap();
    assert!(kept[0].covers("muette", &["Deux".into()]));
}

/// Keeps what a model found in a text and wrote for a page.
fn read_by(project: &Project, model: &str, text: &str, page: Uuid) {
    let sha256 = ContentHash::of(text.as_bytes());
    let analysis = json!({ "schema_version": 1, "scene_sha256": sha256, "prompt_version": 8,
        "model": model, "run_id": Uuid::nil(), "names": [], "events": [], "dropped": 0 });
    let analysis = serde_json::from_value(analysis).unwrap();
    project.record_scene_analysis(&analysis).unwrap();
    let article = json!({ "schema_version": 1, "page": page, "prompt_version": 1, "model": model,
        "notes": [], "seen": [sha256], "quotes": [], "over": [], "parts": [] });
    let article = serde_json::from_value(article).unwrap();
    project.record_article(&article).unwrap();
}

#[test]
fn what_a_model_read_follows_its_book_and_the_open_one_keeps_its_own() {
    let shelf = ready();
    let page_of = |project: &Project| project.catalog_entities(None).unwrap()[0].id;
    let [one, two] = ["Un", "Deux"].map(|name| Project::open(&shelf.path(name)).unwrap());
    let both = "Un texte des deux livres.";
    read_by(&one, "one", both, page_of(&one));
    read_by(&two, "two", "Un autre texte.", page_of(&two));
    read_by(&two, "two", both, page_of(&two));
    let alone = page(&two, "Le bac", "", "");
    read_by(&two, "two", "Un dernier.", alone);
    let source = files(&shelf.path("Deux"));

    let saga = shelf.merge(&["Un", "Deux"], &PageAnswers::new()).unwrap();
    assert_eq!(files(&shelf.path("Deux")), source);
    let model = |text: &str| {
        let found = saga.scene_analysis(&ContentHash::of(text.as_bytes()));
        found.unwrap().unwrap().model
    };
    assert_eq!(model(both), "one");
    assert_eq!(model("Un autre texte."), "two");
    assert_eq!(saga.analyzed_texts().unwrap().len(), 3);
    let writer = |page| saga.article(page).unwrap().unwrap().model;
    assert_eq!(writer(page_of(&one)), "one");
    assert_eq!(writer(alone), "two");
    let kept = fs::read_dir(saga.folder().join(".narrative/analysis")).unwrap();
    let kept: Vec<_> = kept.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(kept, ["readings.sqlite"]);
}

#[test]
fn the_images_of_a_page_follow_it_into_the_other_project() {
    let shelf = ready();
    let picture = |tail: &str| [b"\xff\xd8\xff", tail.as_bytes()].concat();
    let page_of = |project: &Project| project.catalog_entities(None).unwrap()[0].id;
    for (name, tails) in [("Un", ["same", "one"]), ("Deux", ["same", "two"])] {
        let project = Project::open(&shelf.path(name)).unwrap();
        let images = tails.map(|tail| ImageEdit {
            image: ImageSource::New(picture(tail)),
            caption: format!("{name} {tail}"),
        });
        project
            .set_page_images(page_of(&project), &[], images.into())
            .unwrap();
    }
    let saga = shelf.merge(&["Un", "Deux"], &PageAnswers::new()).unwrap();
    let images = saga.page_images(page_of(&saga)).unwrap();
    let captions: Vec<_> = images.iter().map(|image| image.caption.as_str()).collect();
    assert_eq!(captions, ["Un same", "Un one", "Deux two"]);
    for (image, tail) in images.iter().zip(["same", "one", "two"]) {
        assert_eq!(saga.page_image(&image.file).unwrap(), Some(picture(tail)));
    }
}

#[cfg(windows)]
#[test]
fn an_import_that_stops_half_way_is_taken_back_when_the_project_opens() {
    use std::os::windows::fs::OpenOptionsExt;
    let shelf = ready();
    let root = shelf.path("Un");
    let host = Project::open(&root).unwrap();
    for name in ["Un", "Deux"] {
        let project = Project::open(&shelf.path(name)).unwrap();
        let page = project.catalog_entities(None).unwrap()[0].id;
        read_by(&project, name, name, page);
    }
    let before = files(&root);
    let catalog = root.join("bible/catalog.json");
    // Another program that only lets others read: the file cannot be replaced or put back.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&catalog)
        .unwrap();
    let books = shelf.sources(&["Deux"]);
    assert!(host.import_books(&books, &PageAnswers::new(), "").is_err());
    assert_ne!(files(&root), before, "some files were already in place");
    assert!(matches!(
        host.add_book("Trois", ""),
        Err(Error::Merge(MergeError::Interrupted))
    ));
    drop(held);
    let host = Project::open(&root).unwrap();
    assert_eq!(files(&root), before);
    assert!(!root.join("manuscript/Deux").exists());
    host.import_books(&books, &PageAnswers::new(), "").unwrap();
    let saga = Project::open(&root).unwrap();
    assert_eq!(saga.books().len(), 2);
    assert_eq!(saga.analyzed_texts().unwrap().len(), 2);
}

#[test]
fn a_page_taken_out_of_a_book_stays_out_of_the_saga_and_can_come_back() {
    let shelf = Shelf::new();
    let names = ["Le port", "La crue"];
    let one = shelf.book(names[0], &["Maëlle arrive.\n"]);
    let two = shelf.book(names[1], &["Maëlle rame.\n"]);
    let first = page(&one, "Maëlle", "", "");
    let second = page(&two, "Maëlle", "", "");
    let short = page(&two, "Maë", "", "");
    let crowd = page(&two, "La foule", "", "");
    let rows = event(&two, "Maëlle rame", &[short, crowd]);
    let head = |id| two.catalog_entity(id, None).unwrap().revision;
    two.retire_entity(short, &head(short), Some(second))
        .unwrap();
    two.retire_entity(crowd, &head(crowd), None).unwrap();

    let saga = shelf.merge(&names, &PageAnswers::new()).unwrap();
    let pages = saga.catalog_entities(None).unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].id, first);
    assert_eq!(pages[0].metadata.aliases, ["Maë"]);
    let who = || -> Vec<Uuid> {
        let events = saga.storyline().unwrap().events;
        let event = events.into_iter().find(|event| event.id == rows).unwrap();
        event.participants
    };
    assert_eq!(who(), [first]);
    saga.restore_entity(short).unwrap();
    saga.restore_entity(crowd).unwrap();
    assert_eq!(who(), [short, crowd]);
    let kept = saga.catalog_entity(first, None).unwrap();
    assert!(kept.metadata.aliases.is_empty());
}
