//! The Story Bible at a glance, and what it holds back before a point of the book.

use narrative_editor::{
    Editor, KnowledgeRequest, WorldbuildingRequest, analysis::ANALYSIS_VERSION,
};
use narrative_project::{Project, analysis::SceneAnalysis};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path};
use uuid::Uuid;

const CHAPTERS: [&str; 6] = [
    "# Le registre\n\nAlix Lorne signe le registre au Port de Brume. Un gardien passe.\n",
    "# L’absent\n\nAlix Lorne parle de Basile Fer. Le facteur est absent.\n",
    "# Le quai\n\nAlix Lorne attend.\n\n***\n\nBasile Fer arrive. Il lui remet la Cloche de cuivre. Le gardien dort.\n",
    "# Un mot\n\nUn billet signé L. M. traîne. Lou rencontre Lou Martin.\n",
    "# Un dépôt\n\nAlix Lorne confie la Cloche de cuivre à Éloi. Le gardien dort.\n",
    "# La vente\n\nAlix Lorne découvre que la Cloche de cuivre avait été vendue par l’Ombre, son vrai nom : Basile Fer. Le gardien dort. FUTUR.\n",
];

struct Book {
    temp: tempfile::TempDir,
    editor: Editor,
    project: Project,
    pages: HashMap<&'static str, Uuid>,
}

fn range(text: &str, words: &str) -> Value {
    let start = text.find(words).unwrap();
    json!({ "start": start, "end": start + words.len() })
}

fn event(text: &str, title: &str, who: &[&str], words: &str, changes: Value) -> Value {
    json!({ "title": title, "state": "occurred", "who": who, "after": [], "changes": changes,
        "evidence": range(text, words) })
}

fn change(subject: &str, kind: &str, value: &str) -> Value {
    json!({ "subject": subject, "kind": kind, "value": value, "believed_by": null })
}

fn page(project: &Project, directory: &Path, name: &str, kind: &str, aliases: &str) -> Uuid {
    let path = directory.join("page.md");
    let page = format!(
        "+++\nschema_version = 1\nkind = \"{kind}\"\nname = \"{name}\"\naliases = {aliases}\n+++\n"
    );
    fs::write(&path, page).unwrap();
    let draft = project.propose_entity(&path, None).unwrap();
    let page = project.approve_entity_candidate(draft.id, &draft.revision);
    page.unwrap().id
}

impl Book {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Book");
        let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
        let project = Project::open(&root).unwrap();
        for (index, text) in CHAPTERS.iter().enumerate() {
            let path = temp.path().join(format!("{index}.md"));
            fs::write(&path, text).unwrap();
            project.import(&path).unwrap();
        }
        let mut pages = HashMap::new();
        for (name, kind, aliases) in [
            ("Alix Lorne", "character", "[]"),
            ("Basile Fer", "character", "[\"Le facteur\", \"L’Ombre\"]"),
            ("Éloi", "character", "[]"),
            ("Lou", "character", "[\"L. M.\"]"),
            ("Lou Martin", "character", "[\"L. M.\"]"),
            ("Port de Brume", "place", "[]"),
            ("Cloche de cuivre", "object", "[]"),
        ] {
            let page = page(&project, temp.path(), name, kind, aliases);
            pages.insert(name, page);
        }
        Self {
            temp,
            editor,
            project,
            pages,
        }
    }

    /// Records what a model would have found, without one.
    fn analyzed(self) -> Self {
        let chapters = self.project.present_chapters().unwrap();
        let mut scenes = Vec::new();
        for chapter in &chapters {
            for scene in &chapter.revision().scenes {
                let text = scene.byte_range.slice(chapter.source()).unwrap();
                let mut events = Vec::new();
                let mut traits = Vec::new();
                if text.contains("signe le registre") {
                    events.push(event(
                        text,
                        "Alix signe",
                        &["Alix Lorne"],
                        "Alix Lorne signe",
                        json!([change("Alix Lorne", "place", "Port de Brume")]),
                    ));
                }
                if text.contains("parle de Basile") {
                    traits.push(
                        json!({ "subject": "Basile Fer", "kind": "trade", "value": "facteur",
                        "evidence": range(text, "Le facteur est absent.") }),
                    );
                }
                if text.contains("remet la Cloche") {
                    events.push(event(
                        text,
                        "Basile remet la cloche",
                        &["Basile Fer", "Alix Lorne"],
                        "Il lui remet la Cloche de cuivre.",
                        json!([change("Cloche de cuivre", "holder", "Alix Lorne")]),
                    ));
                }
                if text.contains("confie la Cloche") {
                    events.push(event(
                        text,
                        "Alix confie la cloche à Éloi",
                        &["Alix Lorne", "Éloi"],
                        "Alix Lorne confie la Cloche de cuivre à Éloi.",
                        json!([change("Cloche de cuivre", "holder", "Éloi")]),
                    ));
                }
                if text.contains("découvre") {
                    let mut sold = event(
                        text,
                        "La vente secrète",
                        &["Basile Fer"],
                        "avait été vendue par l’Ombre",
                        json!([change("Cloche de cuivre", "condition", "vendue")]),
                    );
                    sold["recalled"] = json!(true);
                    events.push(sold);
                    events.push(event(
                        text,
                        "Alix découvre la vente",
                        &["Alix Lorne"],
                        "Alix Lorne découvre",
                        json!([change(
                            "Alix Lorne",
                            "knowledge",
                            "la cloche avait été vendue"
                        )]),
                    ));
                }
                let run = Uuid::new_v4();
                let analysis: SceneAnalysis = serde_json::from_value(json!({
                    "schema_version": 1, "scene_sha256": scene.sha256,
                    "prompt_version": ANALYSIS_VERSION, "model": "fixture", "run_id": run,
                    "time": null, "names": [], "events": events, "traits": traits, "dropped": 0 }))
                .unwrap();
                self.project.record_scene_analysis(&analysis).unwrap();
                if !events.is_empty() {
                    scenes.push(json!({ "scene_id": scene.id, "run_id": run }));
                }
            }
        }
        for answer in [
            json!({ "operation": "accept_ready", "scenes": scenes }),
            json!({ "operation": "settle_traits" }),
        ] {
            let answer = serde_json::from_value(answer).unwrap();
            let done = self.editor.answer_story_analysis(answer).unwrap();
            assert_eq!(done.conflicts, Vec::<String>::new());
        }
        self
    }

    fn ask(&self, command: Value) -> Value {
        let command: KnowledgeRequest = serde_json::from_value(command).unwrap();
        self.editor.knowledge(command).unwrap()
    }

    fn chapter(&self, number: u64) -> Uuid {
        let chapter = self.project.chapter(number as usize).unwrap();
        chapter.chapter().document_id
    }

    fn scene(&self, number: usize, scene: usize) -> Uuid {
        self.project.chapter(number).unwrap().revision().scenes[scene].id
    }

    fn until(&self, chapter: usize, scene: Option<usize>, edge: &str) -> Value {
        json!({ "document_id": self.chapter(chapter as u64),
            "scene_id": scene.map(|scene| self.scene(chapter, scene)), "edge": edge })
    }

    fn outline(&self, until: Value) -> Value {
        self.ask(json!({ "operation": "bible_outline", "until": until }))
    }

    fn sheet(&self, name: &str, until: Value) -> Value {
        self.ask(json!({ "operation": "page_sheet", "id": self.pages[name], "until": until }))
    }

    fn mentions(&self, name: &str, chapter: u64, until: Value) -> Value {
        self.ask(
            json!({ "operation": "page_mentions", "id": self.pages[name],
            "chapters": [self.chapter(chapter)], "until": until }),
        )
    }

    fn arrange(&self, changes: Value) -> Result<Value, String> {
        let request: WorldbuildingRequest =
            serde_json::from_value(json!({ "operation": "arrange_bible", "changes": changes }))
                .unwrap();
        let answer = self.editor.worldbuilding(request, None::<&Path>);
        answer.map_err(|error| error.to_string())
    }
}

fn row<'a>(outline: &'a Value, name: &str) -> Option<&'a Value> {
    let mut rows = outline["pages"].as_array().unwrap().iter();
    rows.find(|row| row["name"] == name)
}

fn featured(outline: &Value) -> Vec<&str> {
    let pages = outline["pages"].as_array().unwrap();
    let cards = outline["featured"].as_array().unwrap().iter();
    let name =
        |card: &Value| pages.iter().find(|page| page["id"] == card["id"]).unwrap()["name"].as_str();
    cards.map(|card| name(card).unwrap()).collect()
}

#[test]
fn a_book_without_an_analysis_still_has_its_pages_and_its_mentions() {
    let book = Book::new();
    let here = book.chapter(2);
    let outline = book.ask(json!({ "operation": "bible_outline", "here": here }));
    assert_eq!(outline["outcome"], "found");
    assert_eq!(outline["chapters"].as_array().unwrap().len(), 6);
    assert_eq!(outline["pages"].as_array().unwrap().len(), 7);
    let basile = row(&outline, "Basile Fer").unwrap();
    // The name, then the alias. Nothing says that he is there.
    assert_eq!(basile["here"], json!([2, 0, 0]));
    assert_eq!(basile["mentions"], 5);
    assert_eq!(
        row(&outline, "Cloche de cuivre").unwrap()["here"],
        Value::Null
    );
    assert!(featured(&outline)[..2] == ["Alix Lorne", "Basile Fer"]);
    assert!(
        featured(&outline)
            .iter()
            .all(|name| *name != "Port de Brume")
    );
    // Two pages have the alias: it counts for neither, and both say so.
    let lou = row(&outline, "Lou").unwrap();
    assert_eq!(
        (&lou["mentions"], &lou["shared"]),
        (&json!(1), &json!(true))
    );

    let seen = book.mentions("Basile Fer", 2, Value::Null);
    let words: Vec<_> = seen["passages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|passage| &passage["words"])
        .collect();
    assert_eq!(words, ["Basile Fer", "Le facteur"]);
    assert_eq!(seen["events"], json!([]));
}

#[test]
fn a_mention_an_event_and_taking_part_are_three_things() {
    let book = Book::new().analyzed();
    let here = book.chapter(6);
    let outline = book.ask(json!({ "operation": "bible_outline", "here": here }));
    // Basile is only remembered there, and the bell takes part in nothing.
    assert_eq!(
        row(&outline, "Basile Fer").unwrap()["here"],
        json!([2, 1, 0])
    );
    assert_eq!(
        row(&outline, "Cloche de cuivre").unwrap()["here"],
        json!([1, 1, 0])
    );
    assert_eq!(
        row(&outline, "Alix Lorne").unwrap()["here"],
        json!([1, 1, 1])
    );
    assert_eq!(row(&outline, "Basile Fer").unwrap()["line"], "Facteur");
    let seen = book.mentions("Basile Fer", 6, Value::Null);
    assert_eq!(seen["events"][0]["recalled"], true);
    assert_eq!(seen["events"][0]["takes_part"], false);
    let strip = &book.sheet("Alix Lorne", Value::Null)["strip"];
    assert_eq!(strip[0], json!([0, 1, 1, 1]));
    assert_eq!(strip.as_array().unwrap().len(), 5);
}

#[test]
fn who_acts_comes_before_a_word_the_book_often_writes() {
    let book = Book::new();
    page(
        &book.project,
        book.temp.path(),
        "Gardien",
        "character",
        "[]",
    );
    let order = |outline: &Value| {
        let pages = outline["pages"].as_array().unwrap();
        let mut people: Vec<_> = pages
            .iter()
            .filter(|page| page["kind"] == "character")
            .map(|page| {
                let name = page["name"].as_str().unwrap().to_owned();
                (page["rank"].as_u64().unwrap(), name)
            })
            .collect();
        people.sort();
        people.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
    };
    // Without an analysis, only the names can tell.
    let outline = book.outline(Value::Null);
    assert_eq!(row(&outline, "Gardien").unwrap()["chapters"], 4);
    assert_eq!(order(&outline)[..2], ["Alix Lorne", "Gardien"]);

    // He takes part in none of the events. Basile and Éloi do, in fewer chapters.
    let book = book.analyzed();
    let outline = book.outline(Value::Null);
    assert_eq!(row(&outline, "Gardien").unwrap()["chapters"], 4);
    let order = order(&outline);
    assert_eq!(order[..2], ["Alix Lorne", "Basile Fer"]);
    assert_eq!(order.last().unwrap(), "Gardien");
    assert_eq!(featured(&outline)[..2], ["Alix Lorne", "Basile Fer"]);
}

#[test]
fn nothing_told_later_shows_before_a_point_of_the_book() {
    let book = Book::new().analyzed();
    let holder = |until: Value| {
        let sheet = book.sheet("Cloche de cuivre", until);
        let rows = sheet["standing"].as_array().cloned().unwrap_or_default();
        let row = rows
            .iter()
            .find(|row| row["predicate"] == "holder")
            .cloned();
        row.map(|row| {
            row["value"]["entity"]["entity_id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
    };
    let id = |name: &str| Some(book.pages[name].to_string());
    // The bell is not even named when the second scene of the third chapter opens.
    let opening = book.until(3, Some(1), "start");
    assert_eq!(
        book.sheet("Cloche de cuivre", opening.clone())["outcome"],
        "withheld"
    );
    assert_eq!(holder(book.until(3, Some(1), "end")), id("Alix Lorne"));
    assert_eq!(holder(book.until(3, None, "end")), id("Alix Lorne"));
    assert_eq!(holder(book.until(5, None, "end")), id("Éloi"));
    assert_eq!(holder(Value::Null), id("Éloi"));

    // Neither a name, a count, an alias, an event nor a chapter of what comes later.
    for until in [book.until(3, None, "end"), book.until(5, None, "end")] {
        let outline = book.outline(until.clone());
        let sheets = ["Alix Lorne", "Basile Fer", "Cloche de cuivre"];
        let sheets = sheets.map(|name| book.sheet(name, until.clone()).to_string());
        let late = book.mentions("Alix Lorne", 6, until.clone());
        assert_eq!(
            (&late["mentions"], &late["events"]),
            (&json!(0), &json!([]))
        );
        for shown in sheets
            .iter()
            .chain([&outline.to_string(), &late.to_string()])
        {
            for later in [
                "Ombre",
                "vend",
                "vente",
                "FUTUR",
                &book.chapter(6).to_string(),
            ] {
                assert!(!shown.contains(later), "{later} in {shown}");
            }
        }
    }
    let third = book.outline(book.until(3, None, "end"));
    assert_eq!(third["chapters"].as_array().unwrap().len(), 3);
    assert!(row(&third, "Éloi").is_none() && row(&third, "Lou").is_none());
    assert_eq!(
        row(&third, "Basile Fer").unwrap()["aliases"],
        json!(["Le facteur"])
    );
    let first = book.outline(book.until(1, None, "start"));
    assert_eq!(
        (&first["pages"], &first["chapters"]),
        (&json!([]), &json!([]))
    );
}

#[test]
fn a_past_told_later_stays_unknown_wherever_the_story_puts_it() {
    let book = Book::new().analyzed();
    let until = book.until(3, None, "end");
    let before = (
        book.outline(until.clone()),
        book.sheet("Cloche de cuivre", until.clone()),
    );
    let line = book.ask(json!({ "operation": "storyline" }));
    let events = line["events"].as_array().unwrap();
    let id = |title: &str| {
        let mut events = events.iter();
        events.find(|event| event["title"] == title).unwrap()["id"].clone()
    };
    // The sale of the last chapter happened before everything else.
    let sale = id("La vente secrète");
    let first = json!({ "after": null, "before": id("Alix signe") });
    let preview = book.ask(
        json!({ "operation": "preview_event_move", "event_id": sale, "place": first.clone() }),
    );
    let moved = book.ask(
        json!({ "operation": "move_event", "event_id": sale, "place": first,
        "approval": preview["approval"] }),
    );
    assert_eq!(moved["events"][0]["title"], "La vente secrète");
    assert_eq!(book.outline(until.clone()), before.0);
    assert_eq!(book.sheet("Cloche de cuivre", until), before.1);
}

#[test]
fn a_page_that_joined_another_gives_it_its_place_and_its_notes() {
    let book = Book::new();
    let (lou, martin) = (book.pages["Lou"], book.pages["Lou Martin"]);
    book.arrange(json!([{ "change": "pin", "page": lou }]))
        .unwrap();
    let pages = book.project.catalog_entities(None).unwrap();
    let revision = |id| {
        let page = pages.iter().find(|page| page.id == id).unwrap();
        page.revision.clone()
    };
    let gone = revision(lou);
    book.project
        .retire_entity(lou, &gone, Some(martin))
        .unwrap();
    let outline = book.outline(Value::Null);
    assert_eq!(featured(&outline)[0], "Lou Martin");
    assert_eq!(outline["featured"][0]["pinned"], true);
    assert_eq!(outline["joined"], json!({ lou.to_string(): martin }));
    let bounded = book.outline(book.until(4, None, "end"));
    assert_eq!(bounded["joined"], json!({}));
    book.project.restore_entity(lou).unwrap();
    let outline = book.outline(Value::Null);
    assert_eq!(
        (featured(&outline)[0], &outline["joined"]),
        ("Lou", &json!({}))
    );
}

#[test]
fn a_point_that_is_gone_never_widens_the_reading() {
    let book = Book::new().analyzed();
    let gone = json!({ "document_id": book.chapter(3), "scene_id": Uuid::new_v4(), "edge": "end" });
    assert_eq!(
        book.outline(gone.clone()),
        json!({ "outcome": "no_boundary" })
    );
    assert_eq!(
        book.sheet("Alix Lorne", gone.clone()),
        json!({ "outcome": "no_boundary" })
    );
    assert_eq!(
        book.mentions("Alix Lorne", 1, gone),
        json!({ "outcome": "no_boundary" })
    );
    let gone = json!({ "document_id": Uuid::new_v4(), "edge": "end" });
    assert_eq!(book.outline(gone), json!({ "outcome": "no_boundary" }));
}

#[test]
fn what_the_author_puts_first_changes_no_page() {
    let book = Book::new();
    let pages = || {
        let request = serde_json::from_value(json!({ "operation": "list_entities" })).unwrap();
        book.editor.worldbuilding(request, None).unwrap()
    };
    let before = pages();
    let (bell, lou, basile) = (
        book.pages["Cloche de cuivre"],
        book.pages["Lou"],
        book.pages["Basile Fer"],
    );
    let (own, tides) = (Uuid::new_v4(), Uuid::new_v4());
    book.arrange(json!([
        { "change": "pin", "page": lou }, { "change": "pin", "page": bell, "at": 0 },
        { "change": "hide", "page": basile }, { "change": "favorite", "page": lou, "favorite": true },
        { "change": "add_category", "id": own, "name": "Reliques" },
        { "change": "classify", "page": bell, "category": own },
    ])).unwrap();
    let outline = book.outline(Value::Null);
    let first = featured(&outline);
    assert_eq!(first[..3], ["Cloche de cuivre", "Lou", "Alix Lorne"]);
    assert!(!first.contains(&"Basile Fer"));
    assert_eq!(outline["featured"][0]["pinned"], true);
    assert_eq!(row(&outline, "Cloche de cuivre").unwrap()["kind"], "object");
    let remove = json!([{ "change": "remove_category", "id": own }]);
    assert!(book.arrange(remove).is_err());
    assert!(
        book.arrange(json!([{ "change": "classify", "page": bell, "category": tides }]))
            .is_err()
    );
    assert!(
        book.arrange(json!([{ "change": "pin", "page": tides }]))
            .is_err()
    );
    assert_eq!(pages(), before);
    // A category can say what a page becomes, so a reading that stops earlier has none.
    let bounded = book.outline(book.until(3, None, "end"));
    assert!(!bounded.to_string().contains("Reliques"));
    assert_eq!(featured(&bounded)[0], "Cloche de cuivre");

    // A file of a later version is left as it is, and the pages still show.
    let path = book
        .temp
        .path()
        .join("Book")
        .join(".narrative/bible-view.json");
    let later = fs::read_to_string(&path)
        .unwrap()
        .replace("\"schema_version\": 1", "\"schema_version\": 2");
    fs::write(&path, &later).unwrap();
    assert!(
        book.arrange(json!([{ "change": "pin", "page": bell }]))
            .is_err()
    );
    let outline = book.outline(Value::Null);
    assert_eq!(
        (&outline["view"], outline["pages"].as_array().unwrap().len()),
        (&Value::Null, 7)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), later);
}

/// Dates every file a minute back, as in a project left alone. Only then is anything kept.
fn age(directory: &Path) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            age(&path);
        } else {
            let file = fs::File::options().write(true).open(&path).unwrap();
            let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            file.set_modified(before).unwrap();
        }
    }
}

#[test]
fn a_text_written_for_a_page_shows_at_once() {
    let book = Book::new().analyzed();
    let root = book.temp.path().join("Book");
    let alix = || {
        let outline = book.outline(Value::Null);
        let mut pages = outline["pages"].as_array().unwrap().iter();
        let alix = pages.find(|page| page["name"] == "Alix Lorne");
        alix.unwrap().clone()
    };
    age(&root);
    assert_eq!(alix()["written"], false);
    for text in ["La greffière du port.", "La gardienne du registre."] {
        let seen: Vec<_> = book
            .project
            .present_chapters()
            .unwrap()
            .iter()
            .flat_map(|chapter| {
                chapter
                    .revision()
                    .scenes
                    .iter()
                    .map(|scene| scene.sha256.clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        let article = json!({ "schema_version": 1, "page": book.pages["Alix Lorne"],
            "prompt_version": 1, "model": "fixture", "notes": [], "seen": seen, "quotes": [], "over": [],
            "parts": [{ "id": Uuid::new_v4(), "kind": "lead", "sentences": [{ "text": text, "sources": [] }] }] });
        let article = serde_json::from_value(article).unwrap();
        book.project.record_article(&article).unwrap();
        // The file dates from a moment ago, and then from a while.
        for is_old in [false, true] {
            if is_old {
                age(&root);
            }
            let alix = alix();
            assert_eq!(alix["written"], true);
            assert!(
                text.contains(alix["line"].as_str().unwrap().trim_end_matches('.')),
                "{alix}"
            );
        }
    }
}
