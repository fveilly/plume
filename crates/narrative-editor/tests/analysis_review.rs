//! Accepting suggestions, with a scripted local server in place of a model.

use narrative_editor::{
    Editor, LocalPlan, PassageConnection,
    analysis::{AnalysisAnswered, PageConnections, StoryAnalysis},
};
use narrative_project::{
    Project,
    knowledge::{NarrativeScope, TimelineQuery},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const BOOK: &str = "# Le quai\n\nCamille prend le registre et quitte la gare.\n\nIl pleut.\n\n***\n\nLe lendemain, Nora arrive au quai.\n\nElle vole le registre à Camille.\n\n***\n\nDeux ans plus tôt, Camille promettait à Nora de revenir.\n";

fn script(replies: Vec<Value>) -> (String, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let (mut head, mut byte) = (Vec::new(), [0]);
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse::<usize>().unwrap());
            stream.read_exact(&mut vec![0; length]).unwrap();
            let reply = json!({"choices": [{"finish_reason": "stop",
                "message": {"role": "assistant", "content": reply.to_string()}}]})
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (origin, handle)
}

async fn analyze(editor: &Editor, replies: Vec<Value>) {
    read_scenes(editor, None, replies).await;
}

/// Reads the new and changed scenes, or `again` the whole of one.
async fn read_scenes(editor: &Editor, again: Option<usize>, replies: Vec<Value>) {
    let again = again.map(|scene| editor.story_analysis().unwrap().scenes[scene].scene_id);
    let (endpoint, server) = script(replies);
    let connection = PassageConnection::Local(LocalPlan {
        endpoint,
        model: "fixture".into(),
        context_window: 32_768,
        max_output_tokens: 1_024,
        effort: None,
        api_key: None,
    });
    let plan = editor.preview_story_analysis(&connection, again).unwrap();
    let run = editor
        .run_story_analysis(&connection, again, plan.run_id, &plan.approval)
        .await
        .unwrap();
    assert_eq!(run.failed, 0);
    server.join().unwrap();
}

fn change(subject: &str, kind: &str, value: &str) -> Value {
    json!({ "subject": subject, "kind": kind, "value": value, "believed_by": null })
}

fn event(title: &str, who: &[&str], paragraph: usize, quote: &str, changes: Vec<Value>) -> Value {
    json!({ "title": title, "state": "occurred", "who": who, "after": [], "changes": changes,
        "paragraph": paragraph, "quote": quote })
}

fn first_scene(quote: &str) -> Value {
    json!({
        "names": [{ "name": "Camille", "kind": "character" }, { "name": "registre", "kind": "object" }],
        "events": [event("Camille prend le registre", &["Camille"], 2, quote,
            vec![change("registre", "holder", "Camille"), change("Camille", "place", "la gare")])],
    })
}

fn second_scene() -> Value {
    let mut theft = event(
        "Nora vole le registre",
        &["Nora", "Camille"],
        2,
        "Elle vole le registre",
        vec![change("le registre", "holder", "Nora")],
    );
    theft["after"] = json!([1]);
    json!({
        "names": [{ "name": "Nora", "kind": "character" }, { "name": "quai", "kind": "location" },
            { "name": "registre", "kind": "object" }],
        "time": { "relation": "later", "amount": 1, "unit": "day", "paragraph": 1, "quote": "Le lendemain" },
        "events": [event("Nora arrive au quai", &["Nora"], 1, "Nora arrive",
            vec![change("Nora", "place", "le quai")]), theft],
    })
}

fn third_scene() -> Value {
    json!({
        "names": [{ "name": "Camille", "kind": "character" }, { "name": "Nora", "kind": "character" }],
        "time": { "relation": "earlier", "amount": 2, "unit": "year", "paragraph": 1, "quote": "Deux ans plus tôt" },
        "events": [event("Camille promet de revenir", &["Camille", "Nora"], 1, "Camille promettait à Nora",
            vec![change("Camille", "relationship", "fiancé de Nora"), change("Nora", "condition", "seule"),
                change("Nora", "condition", "rassurée")])],
    })
}

fn view(analysis: &StoryAnalysis) -> Value {
    serde_json::to_value(analysis).unwrap()
}

fn try_answer(editor: &Editor, answer: Value) -> Result<AnalysisAnswered, String> {
    editor
        .answer_story_analysis(serde_json::from_value(answer).unwrap())
        .map_err(|error| error.to_string())
}

fn answer(editor: &Editor, answer: Value) -> Value {
    let done = try_answer(editor, answer).unwrap();
    assert_eq!(done.conflicts, Vec::<String>::new());
    view(&done.analysis)
}

fn on(view: &Value, operation: &str, scene: usize, more: Value) -> Value {
    let run = json!({ "scene_id": view["scenes"][scene]["scene_id"],
        "run_id": view["scenes"][scene]["run_id"] });
    // The analysis records several scenes at once.
    let mut answer = match operation {
        "accept_ready" => json!({ "scenes": [run] }),
        _ => run,
    };
    answer["operation"] = json!(operation);
    answer
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    answer
}

fn statuses(view: &Value, scene: usize) -> Vec<&str> {
    view["scenes"][scene]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["status"].as_str().unwrap())
        .collect()
}

/// Each recorded event with the titles of the ones it comes before.
fn order(project: &Project) -> Vec<(String, Vec<String>)> {
    let events = project
        .story_events(
            TimelineQuery {
                at: None,
                character_id: None,
                limit: 100,
            },
            NarrativeScope::Author,
        )
        .unwrap()
        .events;
    let title = |id| {
        events
            .iter()
            .find(|event| event.id == id)
            .unwrap()
            .title
            .clone()
    };
    let mut order: Vec<_> = events
        .iter()
        .map(|event| {
            let mut later: Vec<_> = event
                .before
                .iter()
                .map(|link| title(link.event_id))
                .collect();
            later.sort();
            (event.title.clone(), later)
        })
        .collect();
    order.sort();
    order
}

#[tokio::test]
async fn a_small_change_is_read_alone_and_the_rest_of_the_scene_stays() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            third_scene(),
        ],
    )
    .await;
    let save = |text: &str| {
        let base = project.chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
    };
    let connection = PassageConnection::Local(LocalPlan {
        endpoint: "http://127.0.0.1:9".into(),
        model: "fixture".into(),
        context_window: 32_768,
        max_output_tokens: 1_024,
        effort: Some("low".into()),
        api_key: None,
    });
    let plan = || editor.preview_story_analysis(&connection, None).unwrap();

    // Correcting marks asks for nothing, and what was found keeps its place.
    save(&BOOK.replace("prend le registre et", "prend le « registre », et"));
    assert_eq!(plan().scenes, 0);
    let read = view(&editor.story_analysis().unwrap());
    assert_eq!(read["pending"], 0);
    assert_eq!(
        read["scenes"][0]["events"][0]["quote"],
        "Camille prend le « registre"
    );

    save(&BOOK.replace("Il pleut.", "Elle cache la clé."));
    let part = plan();
    assert_eq!((part.scenes, part.updated), (1, 1));
    let whole = view(&editor.story_analysis().unwrap())["scenes"][0]["scene_id"].clone();
    let whole = serde_json::from_value(whole).unwrap();
    let whole = editor
        .preview_story_analysis(&connection, Some(whole))
        .unwrap();
    assert_eq!((whole.scenes, whole.updated), (1, 0));
    analyze(
        &editor,
        vec![json!({
            "names": [{ "name": "clé", "kind": "object" }],
            "events": [
                event("Camille part", &["Camille"], 2, "quitte la gare", vec![]),
                event("Camille cache la clé", &["Camille"], 3, "Elle cache la clé",
                    vec![change("clé", "holder", "Camille")]),
            ],
        })],
    )
    .await;
    let read = view(&editor.story_analysis().unwrap());
    let titles: Vec<_> = read["scenes"][0]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["Camille prend le registre", "Camille cache la clé"]
    );

    // More than a third of the words are new.
    save(&BOOK.replace("Il pleut.", "Elle attend le train du soir sans rien dire."));
    let part = plan();
    assert_eq!((part.scenes, part.updated), (1, 0));
}

#[tokio::test]
async fn what_rested_on_rewritten_words_is_no_longer_told_to_the_assistant() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let tool = |name: &str, arguments: Value| -> Value {
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        };
        let project = project.reopen().unwrap();
        let result = narrative_editor::research::call_research_tool(&project, &call);
        serde_json::from_str(&result.text).unwrap()
    };
    let mut first = first_scene("Camille prend le registre");
    first["traits"] = json!([
        { "subject": "Camille", "kind": "temper", "value": "prudente", "paragraph": 2,
            "quote": "quitte la gare" },
    ]);
    analyze(&editor, vec![first, second_scene(), third_scene()]).await;
    let found = view(&editor.story_analysis().unwrap());
    for scene in [0, 1] {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }
    answer(&editor, json!({ "operation": "settle_traits" }));
    let state = |name: &str| tool("story_state", json!({ "name": name }));
    assert_eq!(state("registre")["standing"], json!(["holder: Nora (1.2)"]));
    assert_eq!(
        state("Camille")["traits"],
        json!(["temper: prudente (1.1)"])
    );
    let save = |text: &str| {
        let base = project.reopen().unwrap().chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
    };

    // The theft is written another way: it no longer counts, and the scene is named instead.
    let theft = BOOK.lines().find(|line| line.contains("vole")).unwrap();
    let changed = BOOK.replace(theft, "Nora rend le registre à Camille, qui le ferme.");
    save(&changed);
    let register = state("registre");
    assert_eq!(register["standing"], json!(["holder: Camille (1.1)"]));
    assert!(!register.to_string().contains("vole"), "{register}");
    let scenes = register["changed_scenes"]["scenes"].as_array().unwrap();
    assert_eq!(scenes.len(), 1);
    assert!(scenes[0].as_str().unwrap().starts_with("1.2"), "{scenes:?}");
    // The scene comes after this point of the story, and does not name everyone.
    let early = tool(
        "story_state",
        json!({ "name": "registre", "chapter": 1, "scene": 2 }),
    );
    assert!(early.get("changed_scenes").is_none());
    let search = tool("search_story_bible", json!({ "query": "Nora registre" }));
    assert!(!search["entries"].to_string().contains("vole"), "{search}");
    assert_eq!(search["changed_scenes"]["scenes"], json!(scenes));
    // The author still finds it, marked.
    let hits = ask(
        &editor,
        json!({ "operation": "search_bible", "query": "vole registre" }),
    );
    let mut hits = hits["entries"].as_array().unwrap().iter();
    assert!(hits.any(|hit| hit["outdated"] == true));
    // A name that only the changed text has leads to its scene.
    save(&changed.replace("qui le ferme", "qui le ferme devant Basile"));
    let unknown = state("Basile")["error"].as_str().unwrap().to_owned();
    assert!(unknown.contains("1.2"), "{unknown}");

    // So does a page that the changed text no longer names.
    save(&BOOK.replace(theft, "Elle attend."));
    let register = state("registre");
    let scene = &register["changed_scenes"]["scenes"][0];
    assert!(scene.as_str().unwrap().starts_with("1.2"), "{register}");

    // The passage of the trait goes too.
    save(&BOOK.replace("quitte la gare", "retrouve la gare"));
    assert_eq!(state("Camille")["traits"], json!([]));
    // The text is as it was. The reading is still there, and recording it needs no model.
    save(BOOK);
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(found["pending"], 0);
    let event = &found["scenes"][1]["events"][1];
    assert_eq!(
        (&event["status"], &event["ready"]),
        (&json!("outdated"), &json!(true))
    );
    assert!(state("registre")["changed_scenes"].is_object());
    for scene in [0, 1] {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }
    answer(&editor, json!({ "operation": "settle_traits" }));
    let register = state("registre");
    assert_eq!(register["standing"], json!(["holder: Nora (1.2)"]));
    assert!(register.get("changed_scenes").is_none(), "{register}");
    assert_eq!(
        state("Camille")["traits"],
        json!(["temper: prudente (1.1)"])
    );
}

fn open(root: &Path) -> (Editor, Project) {
    let editor = Editor::create(root, "fr-FR".parse().unwrap()).unwrap();
    let input = root.parent().unwrap().join("quai.md");
    fs::write(&input, BOOK).unwrap();
    let project = Project::open(root).unwrap();
    project.import(&input).unwrap();
    (editor, project)
}

/// What is known of a character once Nora has stolen the register.
fn state(project: &Project, name: &str) -> Value {
    let theft = project
        .recorded_events()
        .unwrap()
        .into_iter()
        .find(|event| event.title == "Nora vole le registre")
        .unwrap();
    let id = project.catalog_entities(Some(name)).unwrap()[0].id;
    let query = json!({ "at": project.canon_scene(1, 2).unwrap(), "character_id": id,
        "boundary": { "kind": "event", "event_id": theft.id }, "later_passages": true, "limit": 50 });
    serde_json::to_value(
        project
            .character_state_at(
                serde_json::from_value(query).unwrap(),
                NarrativeScope::Author,
            )
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn accepting_records_pages_events_order_and_changes_that_survive_other_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            third_scene(),
        ],
    )
    .await;
    let start = view(&editor.story_analysis().unwrap());
    assert_eq!(start["scenes"][0]["place"], Value::Null);
    assert_eq!(start["scenes"][1]["place"]["relation"], "after");
    assert_eq!(start["scenes"][2]["place"]["relation"], "before");

    // Two changes of one event about the same thing stop the acceptance before it writes.
    assert_eq!(
        start["scenes"][2]["events"][0]["change_states"],
        json!(["open", "clashing", "clashing"])
    );
    assert!(try_answer(&editor, on(&start, "accept", 2, json!({ "events": [0] }))).is_err());
    assert!(project.catalog_entities(None).unwrap().is_empty());
    let next = answer(
        &editor,
        on(&start, "refuse", 2, json!({ "event": 0, "change": 1 })),
    );
    assert_eq!(
        next["scenes"][2]["events"][0]["change_states"],
        json!(["open", "refused", "open"])
    );

    // Scenes are accepted in any order, and the links join up.
    answer(
        &editor,
        on(&start, "accept", 1, json!({ "events": [0, 1] })),
    );
    answer(&editor, on(&start, "accept", 0, json!({ "events": [0] })));
    let done = answer(&editor, on(&start, "accept", 2, json!({ "events": [0] })));
    for (scene, expected) in [(0, 1), (1, 2), (2, 1)] {
        assert_eq!(statuses(&done, scene), vec!["recorded"; expected]);
    }
    assert_eq!(done["scenes"][1]["place"]["settled"], true);
    let linked = |a: &str, b: &[&str]| {
        (
            a.to_owned(),
            b.iter()
                .map(|title| (*title).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    let expected = [
        linked("Camille prend le registre", &["Nora arrive au quai"]),
        linked("Camille promet de revenir", &["Nora arrive au quai"]),
        linked("Nora arrive au quai", &["Nora vole le registre"]),
        linked("Nora vole le registre", &[]),
    ];
    assert_eq!(order(&project), expected);
    let names: Vec<_> = project
        .catalog_entities(None)
        .unwrap()
        .into_iter()
        .map(|page| (page.metadata.name, page.metadata.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Camille", "character"),
            ("Nora", "character"),
            ("Registre", "object")
        ]
        .map(|(name, kind)| (name.to_owned(), kind.to_owned()))
    );

    // On one line, the two events that nothing orders are told apart.
    let line = editor.storyline().unwrap();
    let shown: Vec<_> = line
        .events
        .iter()
        .map(|event| (event.title.as_str(), event.follows_previous))
        .collect();
    assert_eq!(
        shown,
        [
            ("Camille prend le registre", false),
            ("Camille promet de revenir", false),
            ("Nora arrive au quai", true),
            ("Nora vole le registre", true),
        ]
    );
    let change = &line.changes[&line.events[3].id][0];
    assert_eq!(change.predicate, "holder");
    assert_eq!(line.names[&change.subject_id], "Registre");

    // Accepting again changes nothing.
    let heads = project.canon_records().unwrap().len();
    answer(
        &editor,
        on(&start, "accept", 1, json!({ "events": [0, 1] })),
    );
    assert_eq!(project.canon_records().unwrap().len(), heads);

    let nora = state(&project, "Nora");
    let holder = |state: &Value| {
        state["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["predicate"] == "holder")
            .cloned()
            .unwrap()
    };
    assert_eq!(holder(&nora)["resolution"], "resolved");
    assert_eq!(holder(&nora)["since"]["title"], "Nora vole le registre");
    let camille = state(&project, "Camille");
    assert_eq!(
        camille["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["predicate"] == "relationship")
            .unwrap()["argument_key"],
        "Nora"
    );

    // Another name for a page changes nothing that was recorded about it.
    let page = project.catalog_entities(Some("Camille")).unwrap()[0].id;
    project.add_entity_alias(page, "Cam").unwrap();
    project.add_entity_alias(page, "cam").unwrap();
    let named = project.catalog_entities(Some("Cam")).unwrap();
    assert_eq!(named[0].metadata.aliases, ["Cam"]);
    assert_eq!(order(&project), expected);
    assert_eq!(state(&project, "Nora")["properties"], nora["properties"]);

    // An edit to another paragraph of the scene leaves every record in force.
    let save = |text: &str| {
        let base = project.chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
    };
    save(&BOOK.replace("Il pleut.", "Il pleut depuis trois jours."));
    assert_eq!(order(&project), expected);
    assert_eq!(state(&project, "Nora")["properties"], nora["properties"]);
    analyze(&editor, vec![first_scene("Camille prend le registre")]).await;
    assert_eq!(
        statuses(&view(&editor.story_analysis().unwrap()), 0),
        ["recorded"]
    );

    // A rewritten passage asks the author again, and a new record takes its place.
    save(&BOOK.replace(
        "Camille prend le registre",
        "Camille prend vite le registre",
    ));
    analyze(&editor, vec![first_scene("Camille prend vite le registre")]).await;
    let moved = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&moved, 0), ["outdated"]);
    let done = answer(&editor, on(&moved, "accept", 0, json!({ "events": [0] })));
    assert_eq!(statuses(&done, 0), ["recorded"]);
    assert_eq!(order(&project), expected);
    assert_eq!(state(&project, "Nora")["properties"], nora["properties"]);
}

#[tokio::test]
async fn an_answer_can_be_taken_back_and_names_are_never_guessed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            json!({ "names": [{ "name": "Camille", "kind": "character" }] }),
        ],
    )
    .await;
    let start = view(&editor.story_analysis().unwrap());
    assert_eq!(start["scenes"][2]["place"]["assumed"], true);

    // A refused event stays out of the way until the author brings it back.
    let refused = answer(&editor, on(&start, "refuse", 0, json!({ "event": 0 })));
    assert_eq!(statuses(&refused, 0), ["refused"]);
    let back = answer(&editor, on(&start, "restore", 0, json!({ "event": 0 })));
    assert_eq!(statuses(&back, 0), ["open"]);

    // Withdrawing takes the event and its changes back. The pages stay.
    let done = answer(&editor, on(&start, "accept", 0, json!({ "events": [0] })));
    let recorded = &done["scenes"][0]["events"][0];
    let undone = answer(
        &editor,
        json!({ "operation": "withdraw", "event_id": recorded["event_id"], "revision": recorded["revision"] }),
    );
    assert_eq!(statuses(&undone, 0), ["open"]);
    assert_eq!(order(&project), []);
    assert_eq!(project.approved_facts().unwrap().all_active().count(), 0);
    assert_eq!(project.catalog_entities(None).unwrap().len(), 2);
    let done = answer(&editor, on(&start, "accept", 0, json!({ "events": [0] })));
    assert_eq!(statuses(&done, 0), ["recorded"]);
    assert_eq!(project.approved_facts().unwrap().all_active().count(), 2);

    // Two pages share a name: the author says which one the scene means.
    for _ in 0..2 {
        let page = project
            .propose_wiki_page("Nora".into(), "character".into(), "", None)
            .unwrap();
        project
            .approve_entity_candidate(page.id, &page.revision)
            .unwrap();
    }
    let shared = view(&editor.story_analysis().unwrap());
    let unclear = &shared["scenes"][1]["events"][0]["unclear"];
    assert_eq!(unclear[0]["name"], "Nora");
    let accept = |more| on(&start, "accept", 1, more);
    assert!(try_answer(&editor, accept(json!({ "events": [0] }))).is_err());
    let chosen = &unclear[0]["pages"][1]["id"];
    let done = answer(
        &editor,
        accept(json!({ "events": [0, 1], "pages": { "Nora": chosen } })),
    );
    assert_eq!(statuses(&done, 1), ["recorded", "recorded"]);

    // A name can be another name of a page, or need no page at all.
    let same = answer(
        &editor,
        json!({ "operation": "same_as", "name": "quai", "other": "registre" }),
    );
    let page = |view: &Value, name: &str| {
        view["names"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(page(&same, "Registre")["also"], json!(["quai"]));
    let apart = answer(&editor, json!({ "operation": "separate", "name": "quai" }));
    assert_eq!(page(&apart, "Registre")["also"], json!([]));
    assert_eq!(statuses(&apart, 1), ["recorded", "recorded"]);
    let ignored = answer(
        &editor,
        json!({ "operation": "ignore_name", "name": "Le Quai" }),
    );
    assert_eq!(page(&ignored, "quai")["ignored"], true);

    // Undoing an event between two others keeps them in order.
    let arrival = &done["scenes"][1]["events"][0];
    answer(
        &editor,
        json!({ "operation": "withdraw", "event_id": arrival["event_id"], "revision": arrival["revision"] }),
    );
    let titles = |later: &str| vec![later.to_owned()];
    assert_eq!(
        order(&project),
        [
            (
                "Camille prend le registre".to_owned(),
                titles("Nora vole le registre")
            ),
            ("Nora vole le registre".to_owned(), Vec::new()),
        ]
    );

    // An answer to an analysis that was replaced is refused.
    let mut stale = accept(json!({ "events": [0] }));
    stale["run_id"] = json!(uuid::Uuid::new_v4());
    assert!(try_answer(&editor, stale).is_err());
}

#[tokio::test]
async fn the_analysis_records_what_is_clear_and_leaves_doubts_to_the_author() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    let input = temp.path().join("retour.md");
    let more = "# Le retour\n\nOn était au 21 mai. Mme Roux ouvre la lettre.\n\nLe 3 mai, Camille Roux avait écrit cette lettre.\n\nPaul Roux ferme la porte.\n";
    fs::write(&input, more).unwrap();
    project.import(&input).unwrap();
    let mut first = first_scene("Camille prend le registre");
    first["names"][0]["name"] = json!("Camille");
    first["events"][0]["date"] = json!({ "month": 5, "day": 1 });
    let mut read = event(
        "Mme Roux ouvre la lettre",
        &["Mme Roux"],
        2,
        "Mme Roux ouvre",
        vec![],
    );
    read["date"] = json!({ "month": 5, "day": 21 });
    let mut written = event(
        "Camille Roux écrit la lettre",
        &["Camille Roux"],
        3,
        "Camille Roux avait écrit",
        vec![],
    );
    written["when"] = json!("earlier");
    written["date"] = json!({ "month": 5, "day": 3 });
    written["after"] = json!([1]);
    let shut = event(
        "Paul ferme la porte",
        &["Paul Roux"],
        4,
        "Paul Roux ferme",
        vec![],
    );
    analyze(
        &editor,
        vec![first, second_scene(), third_scene(), json!({
            "names": [{ "name": "Mme Roux", "kind": "character" }, { "name": "Camille Roux", "kind": "character" },
                { "name": "Paul Roux", "kind": "character" }],
            "events": [read, written, shut],
        }), json!({ "pairs": [{ "pair": 1, "same": null }] })],
    )
    .await;
    let ready = |view: &Value| -> Vec<Vec<bool>> {
        view["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scene| {
                scene["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|event| event["ready"].as_bool().unwrap())
                    .collect()
            })
            .collect()
    };
    let start = view(&editor.story_analysis().unwrap());
    // The date of the first event is not in its scene, so it is left out.
    assert_eq!(start["scenes"][0]["events"][0]["date"], Value::Null);
    // "Camille Roux" may be "Camille", and "Mme Roux" one of the two others.
    let alike = |view: &Value, name: &str| {
        let names = view["names"].as_array().unwrap();
        names.iter().find(|item| item["name"] == name).unwrap()["alike"].clone()
    };
    assert_eq!(alike(&start, "Camille Roux"), json!(["Camille"]));
    assert_eq!(
        alike(&start, "Mme Roux"),
        json!(["Camille Roux", "Paul Roux"])
    );
    assert_eq!(alike(&start, "Paul Roux"), json!([]));
    assert_eq!(
        ready(&start),
        [
            vec![true],
            vec![true, true],
            vec![true],
            vec![false, false, true]
        ]
    );

    let mut now = start.clone();
    for scene in 0..4 {
        now = answer(&editor, on(&start, "accept_ready", scene, json!({})));
    }
    // The change that contradicts itself waits, and its event does not.
    assert_eq!(statuses(&now, 2), ["partial"]);
    assert_eq!(statuses(&now, 3), ["open", "open", "recorded"]);
    assert_eq!(now["scenes"][1]["events"][0]["confirmed"], false);

    // Told who is who, the analysis can go on. What the scene looks back on comes first.
    let now = answer(
        &editor,
        json!({ "operation": "distinct", "name": "Mme Roux", "others": ["Paul Roux"] }),
    );
    assert_eq!(alike(&now, "Mme Roux"), json!(["Camille Roux"]));
    answer(
        &editor,
        json!({ "operation": "same_as", "name": "Camille Roux", "other": "Camille" }),
    );
    let now = view(&editor.story_analysis().unwrap());
    let camille = project.catalog_entities(Some("Camille")).unwrap()[0].id;
    answer(
        &editor,
        json!({ "operation": "same_as", "name": "Mme Roux", "other": camille }),
    );
    let names = now["names"].as_array().unwrap();
    let joined = names.iter().find(|item| item["name"] == "Camille").unwrap();
    assert_eq!(joined["also"], json!(["Camille Roux"]));
    let done = answer(&editor, on(&start, "accept_ready", 3, json!({})));
    assert_eq!(statuses(&done, 3), ["recorded"; 3]);
    let line = editor.storyline().unwrap();
    let titles: Vec<_> = line
        .events
        .iter()
        .map(|event| event.title.as_str())
        .collect();
    assert_eq!(
        titles[4..],
        [
            "Camille Roux écrit la lettre",
            "Mme Roux ouvre la lettre",
            "Paul ferme la porte"
        ]
    );
    assert!(line.moments[&line.events[4].id].recalled);
    assert_eq!(line.moments[&line.events[5].id].date.unwrap().day, 21);
    assert!(line.events.iter().all(|event| !event.confirmed));

    // The author confirms one event and removes another, which does not come back.
    let id = |view: &Value, scene: usize, event: usize| {
        view["scenes"][scene]["events"][event]["event_id"].clone()
    };
    let done = answer(
        &editor,
        json!({ "operation": "confirm", "events": [id(&done, 1, 1)] }),
    );
    assert_eq!(done["scenes"][1]["events"][1]["confirmed"], true);
    let removed = &done["scenes"][1]["events"][0];
    let done = answer(
        &editor,
        json!({ "operation": "withdraw", "event_id": removed["event_id"], "revision": removed["revision"] }),
    );
    assert_eq!(statuses(&done, 1), ["refused", "recorded"]);

    // Taking back what the analysis found keeps what the author confirmed.
    let events: Vec<_> = line.events.iter().map(|event| event.id).collect();
    let done = answer(
        &editor,
        json!({ "operation": "withdraw_found", "scenes": [events] }),
    );
    assert_eq!(statuses(&done, 1), ["refused", "recorded"]);
    assert_eq!(order(&project).len(), 1);
    assert_eq!(statuses(&done, 3), ["open"; 3]);
    let holder = project.approved_facts().unwrap().all_active().count();
    assert_eq!(holder, 1);

    // Nothing is recorded about a name the author ignores.
    let done = answer(
        &editor,
        json!({ "operation": "ignore_name", "name": "Paul Roux" }),
    );
    assert_eq!(statuses(&done, 3)[2], "open");
}

#[tokio::test]
async fn a_new_reading_replaces_what_nobody_confirmed_and_repeats_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    let nothing = || json!({ "names": [{ "name": "Camille", "kind": "character" }] });
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            nothing(),
            nothing(),
        ],
    )
    .await;
    let read = view(&editor.story_analysis().unwrap());
    answer(&editor, on(&read, "accept_ready", 0, json!({})));

    // The same fact comes back in other words, with another quote.
    let again = |title: &str, quote: &str| {
        json!({
            "names": [{ "name": "Camille", "kind": "character" }],
            "events": [event(title, &["Camille"], 2, quote, vec![change("Camille", "place", "la rue")])],
        })
    };
    let save = |text: &str| {
        let base = project.chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
    };
    save(&BOOK.replace("Il pleut.", "Il neige."));
    read_scenes(
        &editor,
        Some(0),
        vec![again("Camille s'en va", "quitte la gare")],
    )
    .await;
    let read = view(&editor.story_analysis().unwrap());
    assert_eq!(read["scenes"][0]["others"][0]["confirmed"], false);
    let done = answer(&editor, on(&read, "accept_ready", 0, json!({})));
    assert_eq!(statuses(&done, 0), ["recorded"]);
    assert_eq!(done["scenes"][0]["others"], json!([]));
    assert_eq!(order(&project), [("Camille s'en va".to_owned(), vec![])]);
    assert_eq!(project.approved_facts().unwrap().all_active().count(), 1);

    // Once the author confirmed it, the next reading leaves it alone and adds no double.
    let id = done["scenes"][0]["events"][0]["event_id"].clone();
    answer(&editor, json!({ "operation": "confirm", "events": [id] }));
    save(&BOOK.replace("Il pleut.", "Il vente."));
    read_scenes(
        &editor,
        Some(0),
        vec![again(
            "Camille emporte le registre",
            "Camille prend le registre",
        )],
    )
    .await;
    let read = view(&editor.story_analysis().unwrap());
    assert_eq!(read["scenes"][0]["others"][0]["confirmed"], true);
    assert_eq!(read["scenes"][0]["events"][0]["ready"], false);
    // It says where Camille ends up, as the confirmed one does. The author sees which it is.
    assert_eq!(
        read["scenes"][0]["events"][0]["resembles"],
        "Camille s'en va"
    );
    let done = answer(&editor, on(&read, "accept_ready", 0, json!({})));
    assert_eq!(statuses(&done, 0), ["open"]);
    assert_eq!(order(&project), [("Camille s'en va".to_owned(), vec![])]);
}

#[tokio::test]
async fn a_confirmed_event_in_other_words_is_known_and_a_new_one_is_added() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let nothing = || json!({ "names": [{ "name": "Camille", "kind": "character" }] });
    let titled = |titles: &[(&str, &str)]| {
        let events = titles.iter();
        let events: Vec<_> = events
            .map(|(title, quote)| event(title, &["Camille"], 2, quote, vec![]))
            .collect();
        json!({ "names": [{ "name": "Camille", "kind": "character" }], "events": events })
    };
    let first = titled(&[("Camille prend le registre de la gare", "prend le registre")]);
    analyze(&editor, vec![first, nothing(), nothing()]).await;
    let read = view(&editor.story_analysis().unwrap());
    let done = answer(&editor, on(&read, "accept_ready", 0, json!({})));
    let id = done["scenes"][0]["events"][0]["event_id"].clone();
    answer(&editor, json!({ "operation": "confirm", "events": [id] }));

    let base = project.chapter(1).unwrap().revision().id;
    let text = BOOK.replace("Il pleut.", "Il neige.");
    project.save_chapter(1, base, &text).unwrap();
    let again = titled(&[
        ("Camille emporte un registre de la gare", "quitte la gare"),
        ("La neige se met à tomber", "Il neige"),
    ]);
    read_scenes(&editor, Some(0), vec![again]).await;
    let read = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&read, 0), ["recorded", "open"]);
    assert_eq!(read["scenes"][0]["others"], json!([]));
    assert_eq!(read["scenes"][0]["events"][1]["ready"], true);
    let done = answer(&editor, on(&read, "accept_ready", 0, json!({})));
    assert_eq!(statuses(&done, 0), ["recorded", "recorded"]);
    // The author's event keeps its title, and the new one is the analysis's.
    let titles: Vec<_> = order(&project)
        .into_iter()
        .map(|(title, _)| title)
        .collect();
    assert!(titles.contains(&"Camille prend le registre de la gare".to_owned()));
    assert_eq!(titles.len(), 2);
    assert_eq!(done["scenes"][0]["events"][1]["confirmed"], false);
}

#[tokio::test]
async fn two_names_of_one_person_are_joined_and_can_be_separated() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    let input = temp.path().join("retour.md");
    let more = "# Le retour\n\nMme Camille ouvre la lettre.\n\nPaul Roux et Anne Roux ferment la porte.\n\nMlle Roux dort.\n";
    fs::write(&input, more).unwrap();
    project.import(&input).unwrap();
    let person = |name: &str| json!({ "name": name, "kind": "character" });
    let last = json!({
        "names": [person("Mme Camille"), person("Paul Roux"), person("Anne Roux"), person("Mlle Roux")],
        "events": [
            event("Mme Camille ouvre la lettre", &["Mme Camille"], 2, "Mme Camille ouvre",
                vec![change("Mme Camille", "place", "le salon")]),
            event("Mlle Roux s'endort", &["Mlle Roux"], 4, "Mlle Roux dort", vec![]),
        ],
    });
    // The pairs of Mlle Roux come first, then the one of Mme Camille.
    let same = |pair: usize, same: Value| json!({ "pair": pair, "same": same });
    let replies = vec![
        first_scene("Camille prend le registre"),
        second_scene(),
        third_scene(),
        last,
        json!({ "pairs": [same(1, json!(true)), same(2, json!(false)), same(3, json!(true))] }),
    ];
    analyze(&editor, replies).await;
    let start = view(&editor.story_analysis().unwrap());
    let named = |view: &Value, name: &str| {
        let names = view["names"].as_array().unwrap();
        names.iter().find(|item| item["name"] == name).cloned()
    };
    assert_eq!(named(&start, "Mme Camille"), None);
    let camille = named(&start, "Camille").unwrap();
    assert_eq!(camille["also"], json!(["Mme Camille"]));
    assert_eq!(camille["scenes"], 3);
    // With several candidates the author decides, whatever the model thinks.
    let candidates = named(&start, "Mlle Roux").unwrap()["alike"].clone();
    assert_eq!(candidates, json!(["Anne Roux", "Paul Roux"]));
    assert_eq!(start["scenes"][3]["events"][0]["ready"], true);
    assert_eq!(start["scenes"][3]["events"][1]["ready"], false);

    let mut now = start.clone();
    for scene in 0..4 {
        now = answer(&editor, on(&start, "accept_ready", scene, json!({})));
    }
    assert_eq!(statuses(&now, 3), ["recorded", "open"]);
    let page = &project.catalog_entities(Some("Mme Camille")).unwrap()[0];
    assert_eq!(page.metadata.name, "Camille");

    // The author knows better. What was recorded under that name moves to its own page.
    let now = answer(
        &editor,
        json!({ "operation": "separate", "name": "Mme Camille" }),
    );
    assert_eq!(statuses(&now, 3), ["open", "open"]);
    assert_eq!(statuses(&now, 0), ["recorded"]);
    assert_eq!(named(&now, "Camille").unwrap()["also"], json!([]));
    assert!(
        project
            .catalog_entities(Some("Mme Camille"))
            .unwrap()
            .is_empty()
    );
    let now = answer(&editor, on(&now, "accept_ready", 3, json!({})));
    assert_eq!(statuses(&now, 3), ["recorded", "open"]);
    let page = &project.catalog_entities(Some("Mme Camille")).unwrap()[0];
    assert_eq!(page.metadata.name, "Mme Camille");
    assert!(
        try_answer(
            &editor,
            json!({ "operation": "separate", "name": "Mme Camille" })
        )
        .is_err()
    );
}

#[tokio::test]
async fn a_shared_surname_alone_joins_nobody() {
    // Whether one scene writes both the surname alone and the full name.
    for (scene, joined) in [
        ("Un mécanicien nommé Forge arrête le train.", false),
        ("Forge arrête le train. Paul Forge en descend.", true),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let (editor, project) = open(&temp.path().join("Book"));
        let input = temp.path().join("suite.md");
        let more = format!("# La suite\n\nPaul Forge quitte la maison.\n\n***\n\n{scene}\n");
        fs::write(&input, more).unwrap();
        project.import(&input).unwrap();
        let reply = |name: &str, title: &str, paragraph: usize, quote: &str| {
            json!({
                "names": [{ "name": name, "kind": "character" }],
                "events": [event(title, &[name], paragraph, quote, vec![])],
            })
        };
        let replies = vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            third_scene(),
            reply("Paul Forge", "Paul Forge part", 2, "quitte la maison"),
            reply("Forge", "Forge arrête le train", 1, "arrête le train"),
            json!({ "pairs": [{ "pair": 1, "same": true }] }),
        ];
        analyze(&editor, replies).await;
        let now = view(&editor.story_analysis().unwrap());
        let waiting = &now["scenes"][4]["events"][0];
        assert_eq!(waiting["ready"], joined, "{now}");
        let names = now["names"].as_array().unwrap();
        let forge = names.iter().find(|name| name["name"] == "Forge");
        // The author is asked when nothing but the model says so.
        assert_eq!(forge.is_none(), joined);
        if let Some(forge) = forge {
            assert_eq!(forge["alike"], json!(["Paul Forge"]));
        }
    }
}

#[tokio::test]
async fn two_pages_about_one_person_are_offered_as_one() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let input = temp.path().join("retour.md");
    let more =
        "# Le retour\n\nMme Camille ouvre la lettre.\n\nMlle Nora dort.\n\nUn garde passe.\n";
    fs::write(&input, more).unwrap();
    project.import(&input).unwrap();
    let person = |name: &str| json!({ "name": name, "kind": "character" });
    let last = json!({
        "names": [person("Mme Camille"), person("Mlle Nora"), person("garde")],
        "events": [event("Mme Camille ouvre la lettre", &["Mme Camille"], 2, "Mme Camille ouvre", vec![])],
    });
    // The author gave them pages of their own before anything was compared.
    for name in ["Camille", "Mme Camille", "Nora", "Mlle Nora", "Garde"] {
        let page = project
            .propose_wiki_page(name.to_owned(), "character".to_owned(), "", None)
            .unwrap();
        project
            .approve_entity_candidate(page.id, &page.revision)
            .unwrap();
    }
    let same = |pair: usize, same: Value| json!({ "pair": pair, "same": same });
    let replies = vec![
        first_scene("Camille prend le registre"),
        second_scene(),
        third_scene(),
        last,
        json!({ "pairs": [same(1, json!(null)), same(2, json!(true))] }),
    ];
    analyze(&editor, replies).await;
    let start = view(&editor.story_analysis().unwrap());
    assert_eq!(start["uncompared"], 0);
    let twins = |view: &Value| -> Vec<(String, String, Value)> {
        let twins = view["twins"].as_array().unwrap().iter();
        let named = |page: &Value| page["name"].as_str().unwrap().to_owned();
        twins
            .map(|twin| {
                let other = &twin["others"][0];
                (named(&twin["page"]), named(other), other["same"].clone())
            })
            .collect()
    };
    let mut found = twins(&start);
    found.sort_by(|a, b| a.0.cmp(&b.0));
    // Even what the model is sure of waits for the author.
    let pair = |a: &str, b: &str, same| (a.to_owned(), b.to_owned(), same);
    let camille = pair("Mme Camille", "Camille", json!(true));
    let nora = pair("Mlle Nora", "Nora", Value::Null);
    assert_eq!(found, [nora, camille]);
    let twin = |view: &Value, name: &str| {
        let mut twins = view["twins"].as_array().unwrap().iter();
        twins
            .find(|twin| twin["page"]["name"] == name)
            .unwrap()
            .clone()
    };
    let asked = twin(&start, "Mme Camille");
    assert_eq!(asked["page"]["text"], "Mme Camille ouvre la lettre.");
    assert!(asked["others"][0]["source"].is_object());

    let id = |name: &str| {
        let pages = project.catalog_entities(Some(name)).unwrap();
        let page = pages.into_iter().find(|page| page.metadata.name == name);
        page.unwrap().id
    };
    // A page the book hardly comes back to is minor, unless the author wrote on it.
    let is_minor = |view: &Value, id| view["minor"].as_array().unwrap().contains(&json!(id));
    assert!(is_minor(&start, id("Garde")) && !is_minor(&start, id("Nora")));

    let now = answer(
        &editor,
        json!({ "operation": "distinct_pages", "page": id("Mlle Nora"), "others": [id("Nora")] }),
    );
    assert_eq!(twins(&now).len(), 1);
    let (mme, camille) = (id("Mme Camille"), id("Camille"));
    let now = answer(
        &editor,
        json!({ "operation": "join_pages", "page": mme, "into": camille }),
    );
    assert_eq!(twins(&now), []);
    let kept = project.catalog_entity(camille, None).unwrap();
    assert_eq!(kept.metadata.aliases, ["Mme Camille"]);

    // Bringing the page back asks again.
    world(&editor, json!({ "operation": "restore_page", "id": mme }));
    let now = view(&editor.story_analysis().unwrap());
    assert_eq!(twins(&now).len(), 1);
    // The main pages nobody wrote for, the most present first.
    let unwritten = || {
        let pages = ask(&editor, json!({ "operation": "unwritten_texts" }));
        let names = pages.as_array().unwrap().iter();
        names.map(|page| page["name"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(unwritten(), ["Camille", "Nora"]);
    let nora = project.catalog_entity(id("Nora"), None).unwrap();
    let page = project
        .propose_wiki_page(
            "Nora".to_owned(),
            "character".to_owned(),
            "Elle vole.",
            Some((nora.id, nora.revision)),
        )
        .unwrap();
    project
        .approve_entity_candidate(page.id, &page.revision)
        .unwrap();
    assert_eq!(unwritten(), ["Camille"]);
    let garde = project.catalog_entity(id("Garde"), None).unwrap();
    let page = project
        .propose_wiki_page(
            "Garde".to_owned(),
            "character".to_owned(),
            "Il garde la gare.",
            Some((garde.id, garde.revision)),
        )
        .unwrap();
    project
        .approve_entity_candidate(page.id, &page.revision)
        .unwrap();
    let now = view(&editor.story_analysis().unwrap());
    assert!(!is_minor(&now, garde.id));
}

/// The people of a scene with the lines of their sheet, as "what=value" from newest to oldest.
#[tokio::test]
async fn a_name_that_only_speaks_of_someone_is_no_other_person() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let input = temp.path().join("retour.md");
    let more =
        "# Le retour\n\nCamille Vale ouvre la lettre.\n\nMme Vale sourit.\n\nMme Vale sort.\n";
    fs::write(&input, more).unwrap();
    project.import(&input).unwrap();
    let person = |name: &str| json!({ "name": name, "kind": "character" });
    let last = json!({
        "names": [person("Camille Vale"), person("Actes de Camille Vale"), person("Mme Vale")],
        "events": [
            event("Camille Vale ouvre la lettre", &["Camille Vale"], 2, "Camille Vale ouvre", vec![]),
            event("Mme Vale sort", &["Mme Vale"], 4, "Mme Vale sort", vec![]),
        ],
    });
    let same = |pair: usize| json!({ "pair": pair, "same": true });
    let replies = vec![
        json!({ "names": [] }),
        json!({ "names": [] }),
        json!({ "names": [] }),
        last,
        json!({ "pairs": [same(1), same(2)] }),
    ];
    analyze(&editor, replies).await;
    let view = view(&editor.story_analysis().unwrap());
    let names = view["names"].as_array().unwrap();
    let camille = names
        .iter()
        .find(|it| it["name"] == "Camille Vale")
        .unwrap();
    assert!(
        camille["also"]
            .as_array()
            .unwrap()
            .contains(&json!("Mme Vale"))
    );
    assert_eq!(view["scenes"][3]["events"][1]["ready"], true);
}

fn people(editor: &Editor, project: &Project, ordinal: usize) -> Vec<(String, Vec<String>)> {
    let at = project.canon_scene(1, ordinal).unwrap();
    let sheet = ask(
        editor,
        json!({ "operation": "scene_sheet", "document_id": at.source.document_id, "scene_id": at.scene_id }),
    );
    let people = sheet["people"].as_array().unwrap();
    people
        .iter()
        .map(|person| {
            let name = sheet["names"][person["id"].as_str().unwrap()].as_str();
            (name.unwrap().to_owned(), lines(&sheet, &person["standing"]))
        })
        .collect()
}

fn lines(sheet: &Value, standing: &Value) -> Vec<String> {
    let name = |id: &Value| sheet["names"][id.as_str().unwrap()].as_str().unwrap();
    let rows = standing.as_array().unwrap().iter();
    rows.map(|row| {
        let value = match row["value"]["entity"]["entity_id"] {
            Value::Null => row["value"]["text"].as_str().unwrap(),
            ref id => name(id),
        };
        let what = row["predicate"].as_str().unwrap();
        format!("{} {what}={value}", name(&row["subject_id"]))
    })
    .collect()
}

fn ask(editor: &Editor, command: Value) -> Value {
    editor
        .knowledge(serde_json::from_value(command).unwrap())
        .unwrap()
}

#[tokio::test]
async fn a_sheet_shows_people_as_they_are_when_the_scene_opens() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let mut promise = third_scene();
    promise["events"][0]["changes"] = json!([change("Nora", "condition", "seule")]);
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            promise,
        ],
    )
    .await;
    let start = view(&editor.story_analysis().unwrap());
    // Before anything is recorded, no page exists and no one is known.
    assert_eq!(people(&editor, &project, 1), []);
    for (scene, events) in [(0, json!([0])), (1, json!([0, 1])), (2, json!([0]))] {
        answer(
            &editor,
            on(&start, "accept", scene, json!({ "events": events })),
        );
    }

    // The theft happens in the second scene: its sheet still shows the register with Camille.
    let second = people(&editor, &project, 2);
    let (_, camille) = second.iter().find(|(name, _)| name == "Camille").unwrap();
    assert!(
        camille.contains(&"Registre holder=Camille".to_owned()),
        "{camille:?}"
    );
    // Told last, the promise happens two years earlier, so Nora is already alone here.
    let (_, nora) = second.iter().find(|(name, _)| name == "Nora").unwrap();
    assert_eq!(nora, &["Nora condition=seule"]);
    // And the scene that tells it knows nothing of what follows.
    for (name, lines) in people(&editor, &project, 3) {
        assert!(
            !lines.iter().any(|line| line.contains("quai")),
            "{name}: {lines:?}"
        );
    }

    // A page shows where its story ends, and every event it takes part in.
    let page = |name: &str| {
        let id = project.catalog_entities(Some(name)).unwrap()[0].id;
        ask(&editor, json!({ "operation": "page_sheet", "id": id }))
    };
    let nora = page("Nora");
    let standing = lines(&nora, &nora["standing"]);
    assert_eq!(standing[0], "Registre holder=Nora");
    assert_eq!(nora["events"].as_array().unwrap().len(), 3);
    let camille = page("Camille");
    assert!(!lines(&camille, &camille["standing"]).contains(&"Registre holder=Camille".to_owned()));
    // An object takes part through what happens to it.
    let register = page("Registre");
    assert_eq!(
        lines(&register, &register["standing"]),
        ["Registre holder=Nora"]
    );
    assert_eq!(register["events"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_place_shows_who_was_there_and_where_they_went() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let page = |name: &str, kind: &str| json!({ "name": name, "kind": kind });
    let place = |name: &str| page(name, "location");
    let first = json!({
        "names": [page("Camille", "character"), place("gare")],
        "events": [event("Camille quitte la gare", &["Camille"], 1, "quitte la gare",
            vec![change("Camille", "place", "La Gare")])],
    });
    let mut second = second_scene();
    let names = second["names"].as_array_mut().unwrap();
    names.push(page("Camille", "character"));
    let changes = second["events"][1]["changes"].as_array_mut().unwrap();
    changes.push(change("Camille", "place", "le quai"));
    changes.push(change("Nora", "place", "le bout du quai"));
    let mut lie = change("Camille", "place", "la gare");
    lie["believed_by"] = json!("Nora");
    changes.push(lie);
    analyze(&editor, vec![first, second, json!({ "names": [] })]).await;
    let start = view(&editor.story_analysis().unwrap());
    for (scene, events) in [(0, json!([0])), (1, json!([0, 1]))] {
        answer(
            &editor,
            on(&start, "accept", scene, json!({ "events": events })),
        );
    }

    // A place gets its page after the events were recorded, and they count all the same.
    answer(
        &editor,
        json!({ "operation": "create_pages", "names": ["gare", "quai"] }),
    );
    let id = |name: &str| project.catalog_entities(Some(name)).unwrap()[0].id;
    let sheet = |name: &str| {
        ask(
            &editor,
            json!({ "operation": "page_sheet", "id": id(name) }),
        )
    };
    // Who was there, the event that led there, the next place and the event that led to it.
    let stays = |name: &str| -> Vec<[Value; 4]> {
        let sheet = sheet(name);
        let title = |event: &Value| match event.as_str() {
            Some(event) => sheet["passages"][event]["title"].clone(),
            None => Value::Null,
        };
        let stays = sheet["stays"].as_array().unwrap().iter();
        stays
            .map(|stay| {
                let next = &stay["next"];
                [
                    sheet["names"][stay["who"].as_str().unwrap()].clone(),
                    title(&stay["since"]),
                    next["value"]["text"].clone(),
                    title(&next["since"]),
                ]
            })
            .collect()
    };
    let theft = "Nora vole le registre";
    assert_eq!(
        stays("gare"),
        [["Camille", "Camille quitte la gare", "quai", theft].map(|text| json!(text))]
    );
    // Part of a name is another place: the end of the quay has no page of its own.
    assert_eq!(
        stays("quai"),
        [
            ["Nora", "Nora arrive au quai", "le bout du quai", theft].map(|text| json!(text)),
            [json!("Camille"), json!(theft), Value::Null, Value::Null],
        ]
    );
    let quay = sheet("quai");
    assert_eq!(
        lines(&quay, &quay["standing"]),
        ["Camille place=quai"],
        "the page says who is there in the end"
    );
    assert_eq!(quay["events"].as_array().unwrap().len(), 2);
    assert!(sheet("Camille")["stays"].as_array().unwrap().is_empty());

    // Another page with that name leaves nothing to choose from.
    let quay = id("quai");
    add_place(&project, temp.path(), "Quai");
    let sheet = ask(&editor, json!({ "operation": "page_sheet", "id": quay }));
    assert!(sheet["stays"].as_array().unwrap().is_empty());
    assert!(sheet["events"].as_array().unwrap().is_empty());
}

fn add_place(project: &Project, folder: &Path, name: &str) {
    let file = folder.join("place.md");
    let page = format!("+++\nschema_version = 1\nname = \"{name}\"\nkind = \"location\"\n+++\n");
    fs::write(&file, page).unwrap();
    let candidate = project.propose_entity(&file, None).unwrap();
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
}

#[tokio::test]
async fn a_part_of_a_place_leads_to_its_page_unless_the_author_says_otherwise() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let goes = |who: &str, to: &str| change(who, "place", to);
    add_place(&project, temp.path(), "Suez");
    let first = json!({
        "names": [{ "name": "Camille", "kind": "character" }],
        "events": [event("Camille quitte la gare", &["Camille"], 1, "quitte la gare",
            vec![goes("Camille", "le quai de Suez")])],
    });
    let mut second = second_scene();
    let names = second["names"].as_array_mut().unwrap();
    names.push(json!({ "name": "Camille", "kind": "character" }));
    second["events"][0]["changes"] = json!([
        goes("Nora", "un des quais de Suez"),
        goes("Camille", "Ismaïlia"),
        goes("registre", "Ismaïlia")
    ]);
    second["events"][1]["changes"] = json!([
        goes("Nora", "le train de Suez"),
        goes("Camille", "la villa"),
        goes("registre", "la villa")
    ]);
    // In the order of the names: one of the quays, the quay, the train.
    let said = json!({ "pairs": [
        { "pair": 1, "relation": "part" },
        { "pair": 2, "relation": null },
        { "pair": 3, "relation": "other" },
    ] });
    analyze(&editor, vec![first, second, json!({ "names": [] }), said]).await;
    let start = view(&editor.story_analysis().unwrap());
    assert_eq!(start["uncompared"], 0);
    let found = |name: &str| {
        let names = start["names"].as_array().unwrap();
        names.iter().find(|item| item["name"] == name).cloned()
    };
    // The story comes back to a town, while the villa could be any villa.
    assert_eq!(found("Ismaïlia").unwrap()["returns"], true);
    assert_eq!(found("Ismaïlia").unwrap()["kind"], "location");
    assert!(found("villa").is_none());
    for (scene, events) in [(0, json!([0])), (1, json!([0, 1]))] {
        answer(
            &editor,
            on(&start, "accept", scene, json!({ "events": events })),
        );
    }
    let done = answer(
        &editor,
        json!({ "operation": "create_pages", "names": ["Ismaïlia"] }),
    );
    // The model could not tell, and someone goes there, so the author is asked.
    let doubts = done["places"].as_array().unwrap();
    assert_eq!(doubts.len(), 1);
    assert_eq!(doubts[0]["name"], "quai de Suez");
    assert_eq!(doubts[0]["other"], "Suez");

    let id = project.catalog_entities(Some("Suez")).unwrap()[0].id;
    let stays = || -> Vec<(String, String)> {
        let sheet = ask(&editor, json!({ "operation": "page_sheet", "id": id }));
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let stays = sheet["stays"].as_array().unwrap().iter();
        stays
            .map(|stay| {
                (
                    text(&sheet["names"][stay["who"].as_str().unwrap()]),
                    text(&stay["at"]),
                )
            })
            .collect()
    };
    let row = |who: &str, at: &str| (who.to_owned(), at.to_owned());
    assert_eq!(stays(), [row("Nora", "un des quais de Suez")]);
    let settled = answer(
        &editor,
        json!({ "operation": "link_place", "name": "quai de Suez", "other": "Suez", "relation": "part" }),
    );
    assert_eq!(settled["places"], json!([]));
    assert_eq!(
        stays(),
        [
            row("Camille", "le quai de Suez"),
            row("Nora", "un des quais de Suez")
        ]
    );
    // The author has the last word over the model, and can take it back.
    let link = |relation: Value| {
        ask(
            &editor,
            json!({ "operation": "link_place", "place": "un des quais de Suez", "page": id, "relation": relation }),
        )
    };
    ask(
        &editor,
        json!({ "operation": "correct_story", "events": [], "changes": [],
            "elsewhere": [{ "place": "un des quais de Suez", "page": id }] }),
    );
    assert_eq!(stays(), [row("Camille", "le quai de Suez")]);
    assert_eq!(link(Value::Null), json!({ "before": "other" }));
    assert_eq!(stays().len(), 2);
}

#[tokio::test]
async fn a_wrong_line_of_a_sheet_goes_away_for_good_and_can_come_back() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            json!({ "names": [], "events": [] }),
        ],
    )
    .await;
    let record = || {
        let found = view(&editor.story_analysis().unwrap());
        for scene in [0, 1] {
            answer(&editor, on(&found, "accept_ready", scene, json!({})));
        }
    };
    record();
    let register = || {
        let id = project.catalog_entities(Some("Registre")).unwrap()[0].id;
        ask(&editor, json!({ "operation": "page_sheet", "id": id }))
    };
    let holders = || {
        let sheet = register();
        lines(&sheet, &sheet["standing"])
    };
    assert_eq!(holders(), ["Registre holder=Nora"]);
    let id = register()["standing"][0]["id"].clone();
    let remove = json!({ "operation": "remove_change", "id": id });
    let removed = ask(&editor, remove.clone());
    // What held before holds again, and the event itself stays.
    assert_eq!(holders(), ["Registre holder=Camille"]);
    assert_eq!(project.recorded_events().unwrap().len(), 3);
    assert_eq!(removed["refused"].as_array().unwrap().len(), 1);
    // The analysis records what is ready again after each reading.
    record();
    assert_eq!(holders(), ["Registre holder=Camille"]);
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&found, 1), ["recorded", "recorded"]);
    // Nothing answers twice.
    let again = editor.knowledge(serde_json::from_value(remove).unwrap());
    assert!(again.is_err());

    let restore = json!({ "operation": "restore_change", "id": id, "refused": removed["refused"] });
    ask(&editor, restore.clone());
    assert_eq!(holders(), ["Registre holder=Nora"]);
    assert_eq!(project.analysis_review().unwrap().refused, []);
    assert!(
        editor
            .knowledge(serde_json::from_value(restore).unwrap())
            .is_err()
    );
    record();
    assert_eq!(holders(), ["Registre holder=Nora"]);
    // The restored line can be removed like any other.
    let id = register()["standing"][0]["id"].clone();
    ask(&editor, json!({ "operation": "remove_change", "id": id }));
    assert_eq!(holders(), ["Registre holder=Camille"]);
}

#[tokio::test]
async fn the_assistant_reads_how_things_stand_at_any_point_of_the_story() {
    let temp = tempfile::tempdir().unwrap();
    let first_root = temp.path().join("Tome 1");
    let (first, first_project) = open(&first_root);
    let ask = |project: &Project, arguments: Value| -> Value {
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: "story_state".into(),
            arguments: arguments.to_string(),
        };
        let result = narrative_editor::research::call_research_tool(project, &call);
        assert!(result.sources.is_empty());
        serde_json::from_str(&result.text).unwrap()
    };
    let offered = |project: &Project| {
        let tools = narrative_editor::research::available_tools(project);
        tools.iter().any(|tool| tool.name == "story_state")
    };
    // A story without events has nothing to say.
    assert!(!offered(&first_project));
    analyze(
        &first,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            json!({ "names": [], "events": [] }),
        ],
    )
    .await;
    let found = view(&first.story_analysis().unwrap());
    for scene in [0, 1] {
        answer(&first, on(&found, "accept_ready", scene, json!({})));
    }
    assert!(offered(&first_project));

    // At the end Nora has the register, and Camille still did when the second scene opened.
    let end = ask(&first_project, json!({ "name": "registre" }));
    assert_eq!(end["as_of"], "the end of the book");
    assert_eq!(end["standing"], json!(["holder: Nora (1.2)"]));
    assert_eq!(
        end["latest_events"][0],
        "Nora vole le registre [with Camille] -> Registre · holder: Nora (1.2)"
    );
    assert!(end.get("changed_scenes").is_none());
    let opening = ask(
        &first_project,
        json!({ "name": "Camille", "chapter": 1, "scene": 2 }),
    );
    let held = opening["standing"].as_array().unwrap();
    assert!(held.contains(&json!("holder of Registre: Camille (1.1)")));
    assert_eq!(opening["latest_events"].as_array().unwrap().len(), 1);
    let one = ask(&first_project, json!({ "name": "Camille", "limit": 1 }));
    assert_eq!(one["latest_events"], json!(["Nora vole le registre (1.2)"]));
    assert_eq!(one["omitted"], 1);

    let project = first_project;
    // Nothing is guessed about a name that no page has, or that several have.
    let candidate = project
        .propose_wiki_page("Nora Vidal".into(), "character".into(), "", None)
        .unwrap();
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(
        ask(&project, json!({ "name": "vidal" }))["name"],
        "Nora Vidal"
    );
    let unknown = ask(&project, json!({ "name": "Mme Vidal" }));
    assert!(
        unknown["error"]
            .as_str()
            .unwrap()
            .ends_with("Close names: Nora Vidal.")
    );
    let candidate = project
        .propose_wiki_page("Camille".into(), "location".into(), "", None)
        .unwrap();
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    let shared = ask(&project, json!({ "name": "Camille" }));
    let shared = shared["error"].as_str().unwrap();
    assert!(shared.contains("Camille (location)") && shared.contains("Camille (character)"));
    for wrong in [
        json!({ "name": "Nora", "scene": 1 }),
        json!({ "name": "Nora", "chapter": 7 }),
        json!({ "name": " " }),
    ] {
        assert!(ask(&project, wrong)["error"].is_string());
    }
}

#[tokio::test]
async fn one_story_bible_covers_every_book_of_a_saga() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Saga");
    let titles = ["Tome 1", "Tome 2"].map(String::from);
    Project::init_saga(&root, "fr-FR".parse().unwrap(), "***".into(), &titles).unwrap();
    let editor = Editor::open(&root).unwrap();
    let books: Vec<_> = editor
        .workspace()
        .unwrap()
        .books
        .iter()
        .map(|book| book.id)
        .collect();
    for (book, text) in books.iter().zip([
        "# Le quai\n\nCamille prend le registre et quitte la gare.\n",
        "# Le retour\n\nLe lendemain, Nora arrive au quai.\n\nElle vole le registre à Camille.\n",
    ]) {
        let input = temp.path().join("01.md");
        fs::write(&input, text).unwrap();
        editor.import(Some(*book), &[input]).unwrap();
    }
    analyze(
        &editor,
        vec![first_scene("Camille prend le registre"), {
            let mut scene = second_scene();
            for event in scene["events"].as_array_mut().unwrap() {
                event["paragraph"] = json!(event["paragraph"].as_u64().unwrap() + 1);
            }
            scene["time"]["paragraph"] = json!(2);
            scene
        }],
    )
    .await;
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(found["scenes"].as_array().unwrap().len(), 2);
    for scene in [0, 1] {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }

    let project = Project::open(&root).unwrap();
    let register = |book: usize, arguments: Value| -> Value {
        let mut arguments = arguments;
        arguments["name"] = json!("registre");
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: "story_state".into(),
            arguments: arguments.to_string(),
        };
        let view = project.book(books[book]).unwrap();
        let result = narrative_editor::research::call_research_tool(&view, &call);
        serde_json::from_str(&result.text).unwrap()
    };
    // One page for both books. The second opens on what the first one left.
    let opening = register(1, json!({ "chapter": 1 }));
    assert_eq!(
        opening["standing"],
        json!(["holder: Camille (book 1, 1.1)"])
    );
    let end = register(1, json!({}));
    assert_eq!(end["standing"], json!(["holder: Nora (1.1)"]));
    assert_eq!(end["latest_events"].as_array().unwrap().len(), 2);
    // The end of the first book is not the end of the saga.
    let first = register(0, json!({}));
    assert_eq!(first["standing"], json!(["holder: Camille (1.1)"]));
    assert_eq!(first["latest_events"].as_array().unwrap().len(), 1);
    assert_eq!(
        register(1, json!({ "book": 1 }))["standing"],
        json!(["holder: Camille (book 1, 1.1)"])
    );

    // The first page of the second book says "the next day", but not after what.
    let line = |project: &Project| project.storyline().unwrap().events;
    let titles = |project: &Project| -> Vec<String> {
        line(project).into_iter().map(|event| event.title).collect()
    };
    let (taken, arrived, stolen) = (
        "Camille prend le registre",
        "Nora arrive au quai",
        "Nora vole le registre",
    );
    assert_eq!(titles(&project), [taken, arrived, stolen]);
    assert!(line(&project).iter().all(|event| event.placed));
    assert!(!line(&project)[1].follows_previous);
    // A new event is not placed after another book on its own.
    let draft = |book: usize, passage: &str| -> Value {
        let chapter = &project.manifest().unwrap().chapters[book];
        let frozen = project.chapter_by_id(chapter.document_id).unwrap();
        let source = frozen.source();
        let start = source[..source.find(passage).unwrap()]
            .encode_utf16()
            .count();
        let end = start + passage.encode_utf16().count();
        let request = json!({ "operation": "draft_event", "scene_id": null,
            "saved": { "document_id": chapter.document_id,
                "revision_id": chapter.latest().unwrap().id,
                "sha256": chapter.latest().unwrap().sha256 },
            "selection_utf16": { "start": start, "end": end } });
        editor
            .knowledge(serde_json::from_value(request).unwrap())
            .unwrap()
    };
    let events = line(&project);
    assert_eq!(draft(1, "Le lendemain")["after"], Value::Null);
    assert_eq!(draft(1, "à Camille")["after"], json!(events[2].id));
    assert_eq!(draft(0, "la gare")["after"], json!(events[0].id));

    // The second book turns out to be a prequel. Reading and numbering stay as they were.
    let workspace = editor.move_book_in_story(books[1], 1).unwrap();
    let places: Vec<_> = workspace
        .books
        .iter()
        .map(|book| book.story_place)
        .collect();
    assert_eq!(places, [2, 1]);
    let project = Project::open(&root).unwrap();
    assert_eq!(project.books()[0].id, books[0]);
    assert_eq!(titles(&project), [arrived, stolen, taken]);
    let register = |book: usize, arguments: Value| -> Value {
        let mut arguments = arguments;
        arguments["name"] = json!("registre");
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: "story_state".into(),
            arguments: arguments.to_string(),
        };
        let view = project.book(books[book]).unwrap();
        let result = narrative_editor::research::call_research_tool(&view, &call);
        serde_json::from_str(&result.text).unwrap()
    };
    assert_eq!(register(1, json!({ "chapter": 1 }))["standing"], json!([]));
    let opening = register(0, json!({ "chapter": 1 }));
    assert_eq!(opening["standing"], json!(["holder: Nora (book 2, 1.1)"]));
    assert_eq!(
        register(0, json!({}))["standing"],
        json!(["holder: Camille (1.1)"])
    );

    // The state of a character follows the story too. A prequel knows nothing of what comes next.
    let camille = project
        .catalog_entities(None)
        .unwrap()
        .into_iter()
        .find(|entity| entity.metadata.name == "Camille")
        .unwrap()
        .id;
    let scenes = |project: &Project| -> Vec<Value> {
        let chapters = project.manifest().unwrap().chapters;
        chapters
            .iter()
            .map(|chapter| {
                let revision = chapter.latest().unwrap();
                json!({ "source": { "document_id": chapter.document_id,
                        "revision_id": revision.id, "sha256": revision.sha256 },
                    "scene_id": revision.scenes[0].id })
            })
            .collect()
    };
    let known = |project: &Project, chapter: usize| {
        let query = json!({ "at": scenes(project)[chapter], "character_id": camille,
            "boundary": { "kind": "end" }, "limit": 50 });
        let state = project
            .character_state_at(
                serde_json::from_value(query).unwrap(),
                NarrativeScope::Author,
            )
            .unwrap();
        (state.observations.len(), state.later_omitted)
    };
    assert_eq!(known(&project, 1), (0, true));
    // What the prequel tells is already the past of the first book.
    assert_eq!(known(&project, 0), (3, false));

    // One event can still go anywhere: the theft happens after the first book.
    let events = line(&project);
    let place = narrative_project::storyline::Place {
        after: Some(events[2].id),
        before: None,
    };
    let preview = project
        .preview_event_move(events[1].id, Some(place))
        .unwrap();
    assert!(!preview.blocked);
    project
        .move_event(events[1].id, Some(place), &preview.approval, "author")
        .unwrap();
    assert_eq!(titles(&project), [arrived, taken, stolen]);
    assert!(line(&project)[2].follows_previous);
    // Its place holds when the books change places again.
    editor.move_book_in_story(books[1], 2).unwrap();
    assert_eq!(
        titles(&Project::open(&root).unwrap()),
        [taken, arrived, stolen]
    );
}

#[tokio::test]
async fn books_analyzed_apart_make_a_saga_that_needs_no_new_analysis() {
    let temp = tempfile::tempdir().unwrap();
    let mut second = second_scene();
    for event in second["events"].as_array_mut().unwrap() {
        event["paragraph"] = json!(event["paragraph"].as_u64().unwrap() + 1);
    }
    second["time"]["paragraph"] = json!(2);
    let mut books = Vec::new();
    for (title, text, reply) in [
        (
            "Le départ",
            "# Le quai\n\nCamille prend le registre et quitte la gare.\n",
            first_scene("Camille prend le registre"),
        ),
        (
            "Le retour",
            "# Le retour\n\nLe lendemain, Nora arrive au quai.\n\nElle vole le registre à Camille.\n",
            second,
        ),
    ] {
        let folder = temp.path().join(title);
        let editor = Editor::create(&folder, "fr-FR".parse().unwrap()).unwrap();
        let input = temp.path().join("01.md");
        fs::write(&input, text).unwrap();
        editor.import(None, &[input]).unwrap();
        analyze(&editor, vec![reply]).await;
        let found = view(&editor.story_analysis().unwrap());
        answer(&editor, on(&found, "accept_ready", 0, json!({})));
        // The page of Camille has its text in the second book only, and the author changed its lead.
        if title == "Le retour" {
            let project = Project::open(&folder).unwrap();
            let camille = json!(project.catalog_entities(Some("Camille")).unwrap()[0].id);
            let read = json!({ "notes": [
                { "text": "Nora vole Camille.", "weight": 2, "paragraph": 3, "quote": "vole le registre" },
                { "text": "Nora arrive au quai.", "weight": 2, "paragraph": 2, "quote": "arrive au quai" },
                { "text": "Le registre était à Camille.", "weight": 1, "paragraph": 3, "quote": "le registre à Camille" },
            ], "lines": [] });
            let said = json!([{ "text": "Nora vole le registre à Camille.", "from": [1] }]);
            let written = json!({ "lead": said, "history": [], "quotes": [], "over": [],
                "relations": [{ "name": "Nora", "sentences": said }] });
            let checked = json!({ "wrong": [] });
            let replies = vec![read, checked.clone(), written, checked];
            write_page(&editor, &camille, false, replies).await;
            let sheet = ask(&editor, json!({ "operation": "page_sheet", "id": camille }));
            let lead = &sheet["article"]["parts"][0];
            let texts = json!([{ "page": camille, "id": lead["id"], "title": null, "text": "Camille perd le registre." }]);
            ask(
                &editor,
                json!({ "operation": "correct_story", "events": [], "changes": [], "texts": texts }),
            );
        }
        books.push(folder);
    }
    let root = books.remove(0);
    let editor = Editor::open(&root).unwrap();
    let answers = std::collections::BTreeMap::new();
    let plan = view_of(&editor.plan_books(&books, &answers).unwrap());
    let mut asked: Vec<_> = plan["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|question| {
            assert_eq!(question["answer"]["kind"], "same");
            question["name"].as_str().unwrap()
        })
        .collect();
    asked.sort();
    assert_eq!(asked, ["Camille", "Registre"]);

    let workspace = editor.import_books(&books, &answers, "Le départ").unwrap();
    let titles: Vec<_> = workspace.books.iter().map(|book| &book.title).collect();
    assert_eq!(titles, ["Le départ", "Le retour"]);
    let project = Project::open(&root).unwrap();
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&found, 0), ["recorded"]);
    assert_eq!(statuses(&found, 1), ["recorded", "recorded"]);
    // The text came with its passages and what the author wrote. The scene of the other book that
    // names Camille is the only one left to read.
    let camille = project.catalog_entities(Some("Camille")).unwrap()[0].id;
    let sheet = ask(&editor, json!({ "operation": "page_sheet", "id": camille }));
    assert_eq!(
        told_parts(&sheet),
        [
            "lead||Camille perd le registre.|0|true",
            // Its note quotes the arrival. The paragraph of the theft is shown with it.
            "relation||Nora vole le registre à Camille.|2|false",
        ]
    );
    let shown = ask(
        &editor,
        json!({ "operation": "passage_texts", "sources": sheet["article"]["parts"][1]["sentences"][0]["sources"] }),
    );
    assert_eq!(shown[0]["words"], "arrive au quai");
    let theft = shown[1]["words"].as_str().unwrap();
    assert!(theft.contains("vole le registre à Camille"), "{theft}");
    let nora = json!(project.catalog_entities(Some("Nora")).unwrap()[0].id);
    assert_eq!(sheet["article"]["parts"][1]["about"], nora);
    assert_eq!(sheet["article"]["outdated"], true);
    let connection = page_connections("http://127.0.0.1:9", "http://127.0.0.1:9");
    let plan = editor.preview_article(&connection, camille, false).unwrap();
    assert_eq!(plan.scenes, 1);
    // One register, whose holder changes from one book to the next.
    let register = |book: usize| -> Value {
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: "story_state".into(),
            arguments: json!({ "name": "registre" }).to_string(),
        };
        let view = project.book(project.books()[book].id).unwrap();
        let result = narrative_editor::research::call_research_tool(&view, &call);
        serde_json::from_str(&result.text).unwrap()
    };
    assert_eq!(register(0)["standing"], json!(["holder: Camille (1.1)"]));
    assert_eq!(register(1)["standing"], json!(["holder: Nora (1.1)"]));
    // The author's approvals came along, and the records can still be taken back.
    let saved = project.load_knowledge().unwrap().unwrap().records;
    for assertion in &saved.assertions {
        let binding = saved.assertion_review_binding(assertion.revision_id);
        let binding = binding.unwrap();
        let reviews = project.knowledge_reviews().unwrap();
        assert!(reviews.iter().any(|review| review.binding == binding));
    }
    let theft = project
        .recorded_events()
        .unwrap()
        .into_iter()
        .find(|event| event.title == "Nora vole le registre")
        .unwrap();
    let found = answer(
        &editor,
        json!({ "operation": "withdraw", "event_id": theft.id, "revision": theft.revision }),
    );
    assert_ne!(statuses(&found, 1)[1], "recorded");
    assert_eq!(
        register(1)["standing"],
        json!(["holder: Camille (book 1, 1.1)"])
    );
}

fn view_of(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

fn world(editor: &Editor, command: Value) -> Value {
    let request = serde_json::from_value(command).unwrap();
    editor.worldbuilding(request, None).unwrap()
}

#[tokio::test]
async fn the_story_follows_a_page_that_joins_another_one_or_goes_away() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let mut promise = third_scene();
    promise["events"][0]["changes"] = json!([change("Nora", "condition", "seule")]);
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            promise,
        ],
    )
    .await;
    let start = view(&editor.story_analysis().unwrap());
    for (scene, events) in [(0, json!([0])), (1, json!([0, 1]))] {
        answer(
            &editor,
            on(&start, "accept", scene, json!({ "events": events })),
        );
    }
    let find = |name: &str| {
        let pages = project.catalog_entities(Some(name)).unwrap();
        pages.into_iter().find(|page| page.metadata.name == name)
    };
    let (nora, camille) = (find("Nora").unwrap(), find("Camille").unwrap());
    let register = find("Registre").unwrap().id;
    let story = || ask(&editor, json!({ "operation": "storyline" }));
    let sheet = |id| ask(&editor, json!({ "operation": "page_sheet", "id": id }));
    let titles = |id| -> Vec<Value> {
        let sheet = sheet(id);
        let events = sheet["events"].as_array().unwrap().iter();
        events
            .map(|event| sheet["passages"][event["id"].as_str().unwrap()]["title"].clone())
            .collect()
    };
    let who = |title: &str| {
        let story = story();
        let mut events = story["events"].as_array().unwrap().iter();
        events
            .find(|event| event["title"] == title)
            .unwrap()
            .clone()["participants"]
            .clone()
    };
    let retire = |into: Option<_>| {
        world(
            &editor,
            json!({ "operation": "retire_page", "id": nora.id, "expected": nora.revision, "into": into }),
        )
    };
    let before = story();

    retire(Some(camille.id));
    assert_eq!(who("Nora vole le registre"), json!([camille.id]));
    assert_eq!(
        titles(camille.id),
        [
            "Camille prend le registre",
            "Nora arrive au quai",
            "Nora vole le registre"
        ]
    );
    let held = sheet(register);
    assert_eq!(lines(&held, &held["standing"]), ["Registre holder=Camille"]);
    let known = state(&project, "Camille");
    let subjects = known["properties"].as_array().unwrap().iter();
    let places = subjects.filter(|row| row["predicate"] == "place");
    assert!(places.count() >= 2);
    // The analysis takes the name for the page it joined, and has nothing to add.
    let joined = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&joined, 1), ["recorded", "recorded"]);
    assert_eq!(
        joined["scenes"][2]["events"][0]["change_states"],
        json!(["open"])
    );
    let gone = world(&editor, json!({ "operation": "list_retired_pages" }));
    assert_eq!(gone[0]["name"], "Nora");
    assert_eq!(gone[0]["joined"], "Camille");

    world(
        &editor,
        json!({ "operation": "restore_page", "id": nora.id }),
    );
    assert_eq!(story(), before);

    // A name that turns out to be someone else's brings its page back too.
    retire(Some(camille.id));
    answer(&editor, json!({ "operation": "separate", "name": "Nora" }));
    assert_eq!(find("Nora").unwrap().id, nora.id);
    assert!(find("Camille").unwrap().metadata.aliases.is_empty());
    let apart = view(&editor.story_analysis().unwrap());
    answer(
        &editor,
        on(&apart, "accept", 1, json!({ "events": [0, 1] })),
    );
    assert_eq!(titles(nora.id).len(), 2);

    // Removed, it leaves its events in place and is only a name in what others hold.
    retire(None);
    assert_eq!(who("Nora vole le registre"), json!([camille.id]));
    assert_eq!(who("Nora arrive au quai"), json!([]));
    let held = sheet(register);
    assert_eq!(lines(&held, &held["standing"]), ["Registre holder=Nora"]);
    assert_eq!(titles(camille.id).len(), 2);
    let alone = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&alone, 1), ["recorded", "recorded"]);
    assert_eq!(
        alone["scenes"][2]["events"][0]["change_states"],
        json!(["refused"])
    );
    let ignored = |analysis: &Value| {
        let mut names = analysis["names"].as_array().unwrap().iter();
        names.find(|name| name["name"] == "Nora").unwrap()["ignored"].clone()
    };
    assert_eq!(ignored(&alone), true);
    // What the analysis records next does not bring the page back. The author can.
    answer(&editor, on(&alone, "accept", 2, json!({ "events": [0] })));
    assert!(find("Nora").is_none());
    assert_eq!(who("Camille promet de revenir"), json!([camille.id]));
    let back = answer(
        &editor,
        json!({ "operation": "restore_name", "name": "Nora" }),
    );
    assert_eq!(ignored(&back), false);
    assert_eq!(find("Nora").unwrap().id, nora.id);
    assert_eq!(titles(nora.id).len(), 2);
}

#[tokio::test]
async fn the_author_corrects_the_lines_of_a_sheet_and_no_reading_undoes_it() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let theft = |title: &str, holder: &str, news: &str| {
        let mut scene = second_scene();
        scene["events"][1]["title"] = json!(title);
        scene["events"][1]["when"] = json!("earlier");
        scene["events"][1]["changes"] = json!([
            change("le registre", "holder", holder),
            change("Nora", "knowledge", news),
            change("Nora", "condition", "blessée"),
        ]);
        scene
    };
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            theft("Nora vole le registre", "Nora", "le registre est vide"),
            json!({ "names": [], "events": [] }),
        ],
    )
    .await;
    let record = || {
        let found = view(&editor.story_analysis().unwrap());
        for scene in [0, 1] {
            answer(&editor, on(&found, "accept_ready", scene, json!({})));
        }
    };
    record();
    let id = |name: &str| project.catalog_entities(Some(name)).unwrap()[0].id;
    let (nora, camille, register) = (id("Nora"), id("Camille"), id("Registre"));
    let sheet = |page| ask(&editor, json!({ "operation": "page_sheet", "id": page }));
    let standing = |page| {
        let sheet = sheet(page);
        let mut lines = lines(&sheet, &sheet["standing"]);
        lines.sort();
        lines
    };
    let theft_on = |page| {
        let sheet = sheet(page);
        let mut events = sheet["events"].as_array().unwrap().iter();
        events
            .find(|event| event["recalled"] == true)
            .unwrap()
            .clone()
    };
    let try_correct = |events: Value, changes: Value| {
        let command = json!({ "operation": "correct_story", "events": events, "changes": changes });
        editor.knowledge(serde_json::from_value(command).unwrap())
    };
    let changed = |event: &Value, kind: &str| {
        let mut changes = event["changes"].as_array().unwrap().iter();
        changes
            .find(|change| change["predicate"] == kind)
            .unwrap()
            .clone()["id"]
            .clone()
    };
    assert_eq!(
        standing(nora),
        [
            "Nora condition=blessée",
            "Nora knowledge=le registre est vide",
            "Nora place=quai",
            "Registre holder=Nora"
        ]
    );

    let event = theft_on(nora);
    let title = json!([{ "id": event["id"], "revision": event["revision"],
        "title": "Camille reprend le registre", "participants": [camille] }]);
    // One line that cannot be written stops them all.
    let wrong =
        json!([{ "id": changed(&event, "holder"), "value": { "kind": "text", "text": "x" } }]);
    assert!(try_correct(title.clone(), wrong).is_err());
    assert_eq!(theft_on(nora)["revision"], event["revision"]);
    let values = json!([
        { "id": changed(&event, "holder"), "value": { "kind": "page", "id": camille } },
        { "id": changed(&event, "knowledge"), "value": { "kind": "text", "text": " le registre  est faux " } },
        { "id": changed(&event, "condition"), "value": null },
    ]);
    try_correct(title.clone(), values.clone()).unwrap();
    // What was seen is gone, so the same answer is not taken twice.
    assert!(try_correct(title, values).is_err());

    let check = || {
        assert_eq!(
            standing(nora),
            ["Nora knowledge=le registre est faux", "Nora place=quai"]
        );
        assert_eq!(standing(register), ["Registre holder=Camille"]);
        let story = ask(&editor, json!({ "operation": "storyline" }));
        let events = story["events"].as_array().unwrap();
        assert_eq!(events.len(), 3);
        let theft = events
            .iter()
            .find(|event| event["title"] == "Camille reprend le registre")
            .unwrap();
        assert_eq!(theft["participants"], json!([camille]));
        assert_eq!(theft["confirmed"], true);
        // It is still known for a memory under its new title.
        let moment = &story["moments"][theft["id"].as_str().unwrap()];
        assert_eq!(moment["recalled"], true);
    };
    check();
    // The passages did not change, so nothing is left to look at again.
    assert!(project.approved_facts().unwrap().outdated().is_empty());
    record();
    check();
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&found, 1), ["recorded", "recorded"]);

    // A new reading that says otherwise leaves the event to the author.
    let base = project.chapter(1).unwrap().revision().id;
    let text = BOOK.replace("arrive au quai", "arrive au vieux quai");
    project.save_chapter(1, base, &text).unwrap();
    let mut reading = theft("Nora emporte le registre", "Nora", "le registre est brûlé");
    reading["events"][0]["quote"] = json!("Nora arrive");
    analyze(&editor, vec![reading]).await;
    record();
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&found, 1)[1], "partial");
    check();

    // Taken back, it does not return under the title the analysis gave it.
    let event = theft_on(register);
    let remove = json!({ "operation": "remove_event", "event_id": event["id"], "revision": event["revision"] });
    ask(&editor, remove);
    record();
    assert_eq!(project.recorded_events().unwrap().len(), 2);
}

#[tokio::test]
async fn the_author_adds_events_and_facts_that_the_analysis_works_around() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            json!({ "names": [], "events": [] }),
        ],
    )
    .await;
    let record = || {
        let found = view(&editor.story_analysis().unwrap());
        for scene in [0, 1] {
            answer(&editor, on(&found, "accept_ready", scene, json!({})));
        }
    };
    record();
    let id = |name: &str| project.catalog_entities(Some(name)).unwrap()[0].id;
    let (nora, camille, register) = (id("Nora"), id("Camille"), id("Registre"));
    let sheet = |page| ask(&editor, json!({ "operation": "page_sheet", "id": page }));
    let standing = |page| {
        let sheet = sheet(page);
        let mut lines = lines(&sheet, &sheet["standing"]);
        lines.sort();
        lines
    };
    let line = || -> Vec<(String, String)> {
        let story = ask(&editor, json!({ "operation": "storyline" }));
        let events = story["events"].as_array().unwrap().iter();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        events
            .map(|event| (text(&event["title"]), text(&event["id"])))
            .collect()
    };
    let titles = || -> Vec<String> { line().into_iter().map(|(title, _)| title).collect() };
    let before = line();
    let [taken, arrival, theft] = &before[..] else {
        panic!("three events")
    };

    // Each paragraph of the scene comes with the event told before it. Its heading does not.
    let chapter = project.chapter(1).unwrap();
    let document = chapter.chapter().document_id;
    let scenes = &chapter.revision().scenes;
    let passages = |scene: usize| {
        let command = json!({ "operation": "scene_passages", "document_id": document, "scene_id": scenes[scene].id });
        ask(&editor, command)
    };
    let (first, second) = (passages(0), passages(1));
    let quotes: Vec<_> = first["passages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|passage| passage["anchor"]["quote"].as_str().unwrap().trim())
        .collect();
    assert_eq!(
        quotes,
        ["Camille prend le registre et quitte la gare.", "Il pleut."]
    );
    assert_eq!(first["passages"][0]["after"], Value::Null);
    assert_eq!(first["passages"][1]["after"], json!(taken.1));
    assert_eq!(second["passages"][1]["after"], json!(arrival.1));
    assert_eq!(first["line"].as_array().unwrap().len(), 3);

    let try_add = |events: &Value, changes: &Value| {
        let command = json!({ "operation": "correct_story", "events": [], "changes": [],
            "added_events": events, "added_changes": changes });
        editor.knowledge(serde_json::from_value(command).unwrap())
    };
    let event = |key: u128, title: &str, passage: &Value, place: Value| {
        json!({ "key": uuid::Uuid::from_u128(key), "anchor": passage["anchor"], "title": title,
            "state": "occurred", "participants": [camille], "place": place })
    };
    let after = |id: &str| json!({ "kind": "after", "id": id });
    let rain = &first["passages"][1];
    let events = json!([
        event(1, "La pluie tombe", rain, after(&taken.1)),
        event(2, "Camille s'abrite", rain, after(&taken.1)),
    ]);
    let text = |text: &str| json!({ "kind": "text", "text": text });
    let change = |event: Value, subject: uuid::Uuid, kind: &str, value: Value| {
        json!({ "event_id": event, "subject": subject, "kind": kind, "value": value,
            "believed_by": null })
    };
    let sheltered = json!(uuid::Uuid::from_u128(2));
    let mut belief = change(
        json!(theft.1),
        camille,
        "knowledge",
        text("le registre brûle"),
    );
    belief["believed_by"] = json!(camille);
    let changes = json!([
        change(sheltered, camille, "condition", text(" trempée ")),
        change(json!(theft.1), nora, "role", text("voleuse")),
        // The event says who holds the register: this is the author's answer to it.
        change(
            json!(theft.1),
            register,
            "holder",
            json!({ "kind": "page", "id": camille })
        ),
        belief,
    ]);

    // One line that cannot be written stops them all.
    let mut wrong = changes.clone();
    wrong[0]["value"] = text(" ");
    assert!(try_add(&events, &wrong).is_err());
    let mut wrong = events.clone();
    wrong[1]["anchor"]["quote"] = json!("Il neige.");
    assert!(try_add(&wrong, &changes).is_err());
    assert_eq!(line(), before);

    try_add(&events, &changes).unwrap();
    let check = || {
        assert_eq!(
            titles(),
            [
                "Camille prend le registre",
                "La pluie tombe",
                "Camille s'abrite",
                "Nora arrive au quai",
                "Nora vole le registre"
            ]
        );
        assert_eq!(standing(nora), ["Nora place=quai", "Nora role=voleuse"]);
        assert_eq!(
            standing(camille),
            [
                "Camille condition=trempée",
                "Camille knowledge=le registre brûle",
                "Camille place=la gare",
                "Registre holder=Camille"
            ]
        );
    };
    check();
    // Saving again after an interruption writes nothing twice.
    let facts = project.approved_facts().unwrap().all_active().count();
    try_add(&events, &changes).unwrap();
    check();
    assert_eq!(
        project.approved_facts().unwrap().all_active().count(),
        facts
    );

    // The analysis still knows its own events, and undoes nothing.
    record();
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(statuses(&found, 0), ["recorded"]);
    assert_eq!(statuses(&found, 1), ["recorded", "recorded"]);
    check();
}

fn told_trait(subject: &str, kind: &str, value: &str, quote: &str) -> Value {
    json!({ "subject": subject, "kind": kind, "value": value, "paragraph": 1, "quote": quote })
}

/// Makes every analysis one of the version before traits.
fn read_before_traits(root: &Path) {
    for entry in fs::read_dir(root.join(".narrative/analysis")).unwrap() {
        let path = entry.unwrap().path();
        let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        saved["prompt_version"] = json!(5);
        saved.as_object_mut().unwrap().remove("traits");
        fs::write(&path, saved.to_string()).unwrap();
    }
}

/// The traits of a page, each with whether a passage of the book tells it.
fn traits(sheet: &Value) -> Vec<String> {
    let rows = sheet["traits"].as_array().unwrap().iter();
    rows.map(|row| {
        let source = &sheet["passages"][row["id"].as_str().unwrap()]["source"];
        assert_eq!(source.is_null(), row["written"].as_bool().unwrap());
        let mark = if source.is_null() { "*" } else { "" };
        format!(
            "{}={}{mark}",
            row["predicate"].as_str().unwrap(),
            row["value"]["text"].as_str().unwrap()
        )
    })
    .collect()
}

#[tokio::test]
async fn traits_come_from_the_scenes_and_the_author_has_the_last_word() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    let mut first = first_scene("Camille prend le registre");
    first["traits"] = json!([
        told_trait("Camille", "trade", "greffière", "Camille prend"),
        told_trait("Camille", "looks", "yeux gris", "quitte la gare"),
        // No kind of trait, no such words in the scene, no page of its own.
        told_trait("Camille", "mood", "triste", "Camille prend"),
        told_trait("Camille", "temper", "patiente", "Camille attend"),
        told_trait("Le passant", "age", "vieux", "Camille prend"),
        json!({ "subject": "Camille", "kind": "age", "value": 41, "paragraph": 1, "quote": "Camille" }),
    ]);
    let mut second = second_scene();
    second["traits"] = json!([
        told_trait(
            "Camille",
            "looks",
            "grands yeux gris clair",
            "Nora arrive au quai"
        ),
        told_trait("Nora", "family", "sœur de Camille", "Nora arrive"),
    ]);
    let mut third = json!({ "names": [], "events": [] });
    // The same thing told again, in fewer words.
    third["traits"] = json!([told_trait("Camille", "trade", "Greffière", "Deux ans")]);
    analyze(&editor, vec![first, second, third]).await;
    let found = view(&editor.story_analysis().unwrap());
    for scene in [0, 1] {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }
    let settle = || answer(&editor, json!({ "operation": "settle_traits" }));
    assert_eq!(view(&editor.story_analysis().unwrap())["traits_ready"], 4);
    let after = settle();
    assert_eq!(after["traits_ready"], 0);
    assert_eq!(after["traits_pending"], 0);

    let id = |name: &str| project.catalog_entities(Some(name)).unwrap()[0].id;
    let (camille, nora) = (id("Camille"), id("Nora"));
    let sheet = |page| ask(&editor, json!({ "operation": "page_sheet", "id": page }));
    assert_eq!(
        traits(&sheet(camille)),
        [
            "age=41",
            "trade=greffière",
            // Its fullest words say it once.
            "looks=grands yeux gris clair"
        ]
    );
    assert_eq!(traits(&sheet(nora)), ["family=sœur de Camille"]);
    // A trait is no change of the story.
    let story = ask(&editor, json!({ "operation": "storyline" }));
    assert!(!story.to_string().contains("greffière"));

    // The model reads them, and finds them by their words, as the author does.
    let tool = |name: &str, arguments: Value| -> Value {
        let call = narrative_providers::ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        };
        let result = narrative_editor::research::call_research_tool(&project, &call);
        serde_json::from_str(&result.text).unwrap()
    };
    let state = tool("story_state", json!({ "name": "Nora" }));
    assert_eq!(state["traits"], json!(["family: sœur de Camille (1.2)"]));
    let entries = tool(
        "search_story_bible",
        json!({ "query": "greffière Camille" }),
    );
    assert_eq!(
        entries["entries"],
        json!([{ "page": "Camille", "what": "trade", "value": "greffière",
            "chapter": 1, "scene": 1, "paragraph": 2 }])
    );
    let search = |query: &str| {
        ask(
            &editor,
            json!({ "operation": "search_bible", "query": query }),
        )
    };
    let hit = &search("greffiere")["entries"][0];
    assert_eq!(
        (&hit["said"], &hit["name"], &hit["text"]),
        (&json!("trait"), &json!("Camille"), &json!("greffière"))
    );
    assert!(hit["source"].is_object());

    // The author corrects one, removes another and writes a third.
    let row = |page, text: &str| {
        let sheet = sheet(page);
        let mut rows = sheet["traits"].as_array().unwrap().iter();
        let row = rows.find(|row| row["value"]["text"] == text).unwrap();
        row["id"].clone()
    };
    ask(
        &editor,
        json!({ "operation": "correct_story", "events": [],
        "changes": [
            { "id": row(camille, "greffière"), "value": { "kind": "text", "text": "archiviste" } },
            { "id": row(camille, "grands yeux gris clair"), "value": null },
        ],
        "added_traits": [{ "subject": camille, "kind": "temper", "value": " têtue  et drôle" }] }),
    );
    let corrected = ["age=41", "trade=archiviste", "temper=têtue et drôle*"];
    assert_eq!(traits(&sheet(camille)), corrected);
    assert_eq!(settle()["traits_ready"], 0);
    assert_eq!(traits(&sheet(camille)), corrected);
    let state = tool("story_state", json!({ "name": "Camille" }));
    let known = state["traits"].as_array().unwrap();
    assert!(known.contains(&json!("temper: têtue et drôle (the author)")));

    // What is removed from the sheet comes back when the author changes their mind.
    let sister = row(nora, "sœur de Camille");
    let mut gone = ask(
        &editor,
        json!({ "operation": "remove_change", "id": sister }),
    );
    gone["id"] = sister;
    assert_eq!(settle()["traits_ready"], 0);
    assert!(traits(&sheet(nora)).is_empty());
    ask(
        &editor,
        json!({ "operation": "restore_change", "id": gone["id"], "refused": gone["refused"] }),
    );
    settle();
    assert_eq!(traits(&sheet(nora)), ["family=sœur de Camille"]);

    // A book analyzed before traits is only asked for them. The rest stays.
    read_before_traits(&root);
    let before = view(&editor.story_analysis().unwrap());
    assert_eq!(
        (&before["pending"], &before["traits_pending"]),
        (&json!(0), &json!(3))
    );
    // Nothing goes away while the scenes wait for their new reading.
    settle();
    assert_eq!(traits(&sheet(camille)), corrected);
    let events = ask(&editor, json!({ "operation": "storyline" }))["events"].clone();
    analyze(
        &editor,
        vec![
            json!({ "traits": [told_trait("Camille", "origin", "née à Brest", "Camille prend"),
                told_trait("Camille", "trade", "greffière", "Camille prend")] }),
            json!({ "traits": [] }),
            json!({ "traits": [] }),
        ],
    )
    .await;
    let after = settle();
    assert_eq!(
        (&after["pending"], &after["traits_pending"]),
        (&json!(0), &json!(0))
    );
    assert_eq!(after["scenes"][0]["events"].as_array().unwrap().len(), 1);
    assert_eq!(
        ask(&editor, json!({ "operation": "storyline" }))["events"],
        events
    );
    assert_eq!(
        traits(&sheet(camille)),
        [
            "origin=née à Brest",
            "trade=archiviste",
            "temper=têtue et drôle*"
        ]
    );
}

#[tokio::test]
async fn traits_that_repeat_each_other_are_grouped_with_every_passage() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let temper = |value: &str, quote: &str| told_trait("Camille", "temper", value, quote);
    let mut first = first_scene("Camille prend le registre");
    first["traits"] = json!([
        temper("calme", "Camille prend"),
        temper("ne s'émeut jamais", "quitte la gare"),
        temper("part en courant", "prend le registre"),
        told_trait("Camille", "origin", "née à Brest", "Camille prend"),
    ]);
    let mut second = second_scene();
    second["traits"] = json!([
        temper("impassible", "Nora arrive au quai"),
        temper("Calme", "Le lendemain")
    ]);
    let third = json!({ "names": [], "events": [] });
    // Lines 1 to 5: calme, ne s'émeut jamais, part en courant, née à Brest, impassible.
    let grouped = json!({ "lines": [
        { "kind": "temper", "value": "calme, impassible", "from": [1, 2, 5, 9] },
        { "kind": "temper", "value": "invented", "from": [] },
        { "kind": "mood", "value": "no such kind", "from": [3] },
    ] });
    analyze(&editor, vec![first, second, third, grouped]).await;
    let found = view(&editor.story_analysis().unwrap());
    assert_eq!(found["ungrouped"], 0);
    for scene in [0, 1] {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }
    let settle = || answer(&editor, json!({ "operation": "settle_traits" }));
    settle();
    let camille = project.catalog_entities(Some("Camille")).unwrap()[0].id;
    let sheet = || ask(&editor, json!({ "operation": "page_sheet", "id": camille }));
    // The action of one moment is gone. A birthplace is never one.
    let lines = ["origin=née à Brest", "temper=calme, impassible"];
    assert_eq!(traits(&sheet()), lines);
    let row = || {
        let sheet = sheet();
        let mut rows = sheet["traits"].as_array().unwrap().iter();
        let row = rows.find(|row| row["predicate"] == "temper").unwrap();
        (row.clone(), sheet["passages"].clone())
    };
    let (line, passages) = row();
    let first = passages[line["id"].as_str().unwrap()]["title"].clone();
    let also = line["also"].as_array().unwrap().iter();
    let mut quotes: Vec<_> = also
        .map(|passage| {
            assert!(passage["source"].is_object());
            passage["title"].clone()
        })
        .chain([first])
        .map(|quote| quote.as_str().unwrap().to_owned())
        .collect();
    quotes.sort();
    assert_eq!(
        quotes,
        [
            "Camille prend",
            "Le lendemain",
            "Nora arrive au quai",
            "quitte la gare"
        ]
    );
    // Nothing more to do, and the model is not asked again.
    assert_eq!(settle()["traits_ready"], 0);
    analyze(&editor, vec![]).await;

    // What the author removes does not come back through the words it stood for.
    let id = line["id"].clone();
    let gone = ask(&editor, json!({ "operation": "remove_change", "id": id }));
    assert_eq!(settle()["traits_ready"], 0);
    assert_eq!(traits(&sheet()), ["origin=née à Brest"]);
    ask(
        &editor,
        json!({ "operation": "restore_change", "id": id, "refused": gone["refused"] }),
    );
    settle();
    assert_eq!(traits(&sheet()), lines);
    assert_eq!(row().0["also"].as_array().unwrap().len(), 3);

    // A correction is the author's, and stays through another settling.
    ask(
        &editor,
        json!({ "operation": "correct_story", "events": [],
        "changes": [{ "id": row().0["id"], "value": { "kind": "text", "text": "flegmatique" } }] }),
    );
    let corrected = ["origin=née à Brest", "temper=flegmatique"];
    assert_eq!(traits(&sheet()), corrected);
    assert_eq!(settle()["traits_ready"], 0);
    assert_eq!(traits(&sheet()), corrected);
}

#[tokio::test]
async fn grouping_one_book_of_a_saga_keeps_the_groups_of_the_others() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, _) = open(&root);
    let words = |kind: &str, value: &str| json!({ "kind": kind, "value": value });
    // What an earlier run said of another book, about the same person.
    let known = json!({ "schema_version": 1, "prompt_version": 1, "verdicts": [{ "name": "camille",
        "groups": [{ "kind": "temper", "value": "réservée", "from": [words("temper", "parle peu"), words("temper", "douce")] }],
        "left_out": [words("temper", "éternue")], "model": "fixture" }] });
    fs::create_dir_all(root.join(".narrative/analysis")).unwrap();
    let path = root.join(".narrative/analysis/traits.json");
    fs::write(&path, known.to_string()).unwrap();
    let mut first = first_scene("Camille prend le registre");
    first["traits"] = ["calme", "posée", "fière", "douce", "vive"]
        .map(|value| told_trait("Camille", "temper", value, "Camille prend"))
        .to_vec()
        .into();
    let empty = || json!({ "names": [], "events": [] });
    // Lines: réservée, calme, posée, fière, vive.
    let grouped = json!({ "lines": [{ "kind": "temper", "value": "calme et posée", "from": [1, 2, 3] },
        { "kind": "temper", "value": "fière", "from": [4] }] });
    analyze(&editor, vec![first, empty(), empty(), grouped]).await;
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let digest = &saved["verdicts"][0];
    assert_eq!(saved["verdicts"].as_array().unwrap().len(), 1);
    assert_eq!(
        digest["groups"],
        json!([
            { "kind": "temper", "value": "calme et posée", "from": [words("temper", "douce"), words("temper", "calme"), words("temper", "posée")] },
            { "kind": "temper", "value": "fière", "from": [words("temper", "fière")] },
            { "kind": "temper", "value": "réservée", "from": [words("temper", "parle peu")] },
        ])
    );
    assert_eq!(
        digest["left_out"],
        json!([words("temper", "éternue"), words("temper", "vive")])
    );
}

/// A server that reads and another one that writes.
fn page_connections(reading: &str, writing: &str) -> PageConnections {
    let local = |endpoint: &str, model: &str| {
        PassageConnection::Local(LocalPlan {
            endpoint: endpoint.into(),
            model: model.into(),
            context_window: 32_768,
            max_output_tokens: 1_024,
            effort: None,
            api_key: None,
        })
    };
    PageConnections::new(local(reading, "reader"), local(writing, "writer"), None)
}

/// Writes the page of Camille with these replies, and returns what the preview announced.
async fn write_page(editor: &Editor, page: &Value, again: bool, replies: Vec<Value>) -> Value {
    let page = page.as_str().unwrap().parse().unwrap();
    let (endpoint, server) = script(replies);
    let connection = page_connections(&endpoint, &endpoint);
    let plan = editor.preview_article(&connection, page, again).unwrap();
    if !plan.up_to_date {
        let run = editor
            .run_article(&connection, page, again, plan.run_id, &plan.approval)
            .await
            .unwrap();
        assert!(run.written);
        assert_eq!(run.failed, 0);
    }
    server.join().unwrap();
    serde_json::to_value(plan).unwrap()
}

/// The parts of a text: kind, title, words, passages, and whether the author wrote them.
fn told_parts(sheet: &Value) -> Vec<String> {
    let parts = sheet["article"]["parts"].as_array().unwrap().iter();
    parts
        .map(|part| {
            let sentences = part["sentences"].as_array().unwrap().iter();
            let sources: usize = sentences
                .map(|said| said["sources"].as_array().unwrap().len())
                .sum();
            format!(
                "{}|{}|{}|{sources}|{}",
                part["kind"].as_str().unwrap(),
                part["title"].as_str().unwrap_or(""),
                part["text"].as_str().unwrap(),
                part["written"]
            )
        })
        .collect()
}

#[tokio::test]
async fn a_page_is_written_from_passages_and_only_what_changed_is_written_again() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let (editor, project) = open(&root);
    let mut first = first_scene("Camille prend le registre");
    first["events"][0]["changes"] = json!([change("Camille", "condition", "libre")]);
    first["traits"] = json!([told_trait("Camille", "trade", "greffière", "Camille prend")]);
    analyze(&editor, vec![first, second_scene(), third_scene()]).await;
    let found = view(&editor.story_analysis().unwrap());
    for scene in 0..3 {
        answer(&editor, on(&found, "accept_ready", scene, json!({})));
    }
    answer(&editor, json!({ "operation": "settle_traits" }));
    let id = |name: &str| json!(project.catalog_entities(Some(name)).unwrap()[0].id);
    let (camille, nora) = (id("Camille"), id("Nora"));
    let sheet = || ask(&editor, json!({ "operation": "page_sheet", "id": camille }));
    let conditions = || {
        let sheet = sheet();
        let rows = sheet["standing"].as_array().unwrap().iter();
        rows.filter(|row| row["predicate"] == "condition").count()
    };
    assert!(sheet()["article"].is_null());
    assert_eq!(conditions(), 1);

    // Paragraphs: 1 title, 2 and 3 of the first scene, 4 and 5 of the second, 6 of the third.
    let note = |text: &str, paragraph: usize, quote: &str| json!({ "text": text, "weight": 3, "paragraph": paragraph, "quote": quote });
    let read = json!({ "notes": [
        note("Camille part avec le registre.", 2, "quitte la gare"),
        note("Nora achète le registre à Camille.", 5, "vole le registre"),
        note("Camille cache le registre.", 2, "prend le registre"),
        note("Camille promet à Nora de revenir.", 6, "promettait à Nora"),
        note("Camille meurt.", 2, "words the scene does not have"),
        note("Camille attend.", 40, "quitte la gare"),
    ], "lines": [{ "paragraph": 6, "quote": "Camille promettait à Nora de revenir." }] });
    let said = |text: &str, from: &[usize]| json!({ "text": text, "from": from });
    // 1 is the trait. The notes follow from 2 to 4, and the states are "fiancé de Nora", which the same paragraph
    // begins, and "libre".
    let written = json!({
        "lead": [said("Camille est [major] greffière.", &[1]), said("Elle disparaît.", &[]), said("Elle pert le registre.", &[3, 9]),
            said("Camille vole Nora.", &[3])],
        "history": [
            { "title": "La promesse", "sentences": [said("Camille promet de revenir.", &[4])] },
            { "title": "Le départ", "sentences": [said("Camille quitte la gare.", &[2])] },
            { "title": "La fin", "sentences": [said("Camille meurt.", &[4])] },
        ],
        "relations": [
            // The second one quotes what the book never says.
            { "name": "nora", "sentences": [said("Nora vole Camille.", &[3]), said("Elle crie « I am the thief ! ».", &[3])] },
            { "name": "Someone", "sentences": [said("Nobody knows them.", &[3])] },
        ],
        "quotes": [1, 7], "over": [{ "state": 1, "note": 4 }, { "state": 2, "note": 4 }, { "state": 9, "note": 4 }],
    });
    // A note the scene does not bear out goes away, and another one is corrected.
    let noted = json!({ "wrong": [
        { "note": 1, "text": "" }, { "note": 3, "text": "Nora vole le registre à Camille." },
    ] });
    // The theft changes the story and the history leaves it out: it is asked for, and only it.
    let added = json!({ "add": [
        { "after": 2, "text": "Nora vole le registre.", "from": [3] },
        { "after": 1, "text": "Not missing.", "from": [2] },
        { "after": 9, "text": "Told twice.", "from": [3] },
    ] });
    // The sentences are numbered as they come: three in the lead, then the history. The last number is
    // of no sentence. A sentence that is wrong is corrected or goes away, with its part when it
    // was alone there.
    let checked = json!({ "wrong": [
        { "sentence": 2, "text": "Elle perd le registre." }, { "sentence": 3, "text": "" },
        { "sentence": 7, "text": null }, { "sentence": 40, "text": "Nothing." },
    ] });
    let plan = write_page(
        &editor,
        &camille,
        false,
        // The first writing gives nothing that can be read, and is asked for once more.
        vec![read, noted, json!("cut short"), written, added, checked],
    )
    .await;
    assert_eq!(plan["scenes"], 3);
    assert_eq!(
        (&plan["reading"]["requests"], &plan["writing"]["requests"]),
        (&json!(2), &json!(6))
    );
    let lines = [
        "lead||Camille est greffière. Elle perd le registre.|2|false",
        "history|Le départ|Camille quitte la gare. Nora vole le registre.|2|false",
        "history|La promesse|Camille promet de revenir.|1|false",
        "relation||Nora vole Camille.|1|false",
    ];
    let now = sheet();
    assert_eq!(told_parts(&now), lines);
    let path = root.join(format!(
        ".narrative/analysis/articles/{}.json",
        camille.as_str().unwrap()
    ));
    let stored = || -> Value { serde_json::from_slice(&fs::read(&path).unwrap()).unwrap() };
    let notes = stored();
    let scenes = notes["notes"].as_array().unwrap();
    assert!(scenes.iter().all(|scene| scene["checked"] == true));
    let notes = scenes
        .iter()
        .flat_map(|scene| scene["notes"].as_array().unwrap());
    let notes: Vec<_> = notes.map(|note| note["text"].as_str().unwrap()).collect();
    assert_eq!(
        notes,
        [
            "Camille part avec le registre.",
            "Nora vole le registre à Camille.",
            "Camille promet à Nora de revenir.",
        ]
    );
    let article = &now["article"];
    assert_eq!(article["outdated"], false);
    assert_eq!(article["parts"][3]["about"], nora);
    assert_eq!(
        article["quotes"][0]["text"],
        "Camille promettait à Nora de revenir."
    );
    assert_eq!(article["quotes"].as_array().unwrap().len(), 1);
    // Each passage is shown in its paragraph.
    let sources = article["parts"][1]["sentences"][0]["sources"].clone();
    let known = ask(
        &editor,
        json!({ "operation": "passage_texts", "sources": sources }),
    );
    assert_eq!(known.as_array().unwrap().len(), 1);
    assert_eq!(known[0]["words"], "quitte la gare");
    assert!(!known[0]["before"].as_str().unwrap().is_empty());
    // The state that the book leaves behind no longer stands.
    assert_eq!(conditions(), 0);
    let standing = sheet()["standing"].clone();
    assert_eq!(standing.as_array().unwrap().len(), 1);
    assert_eq!(standing[0]["predicate"], "relationship");
    // The page is up to date, and nothing is sent.
    let plan = write_page(&editor, &camille, false, vec![]).await;
    assert_eq!(plan["up_to_date"], true);

    // The author finds the text by its words. The model gets the facts it was written from.
    let search = ask(
        &editor,
        json!({ "operation": "search_bible", "query": "disparaît quitte gare" }),
    );
    let entries = search["entries"].as_array().unwrap().iter();
    let texts: Vec<_> = entries.filter(|row| row["said"] == "text").collect();
    assert_eq!(texts[0]["text"], "Camille quitte la gare.");
    assert!(texts[0]["source"].is_object());
    let state = |arguments: Value| {
        let project = project.reopen().unwrap();
        let call = narrative_providers::ToolCall {
            id: "1".into(),
            name: "story_state".into(),
            arguments: arguments.to_string(),
        };
        let result = narrative_editor::research::call_research_tool(&project, &call);
        serde_json::from_str::<Value>(&result.text).unwrap()
    };
    let whole = state(json!({ "name": "Camille" }));
    assert!(whole.get("author_text").is_none());
    let outdated = || ask(&editor, json!({ "operation": "outdated_texts" }));
    assert_eq!(outdated(), json!([]));
    let unwritten = ask(&editor, json!({ "operation": "unwritten_texts" }));
    let mut names = unwritten.as_array().unwrap().iter();
    assert!(names.all(|page| page["page"] != camille), "{unwritten}");

    // The author writes one part again and takes another one out.
    let part = |index: usize| now["article"]["parts"][index]["id"].clone();
    let correct = |texts: Value| {
        ask(
            &editor,
            json!({ "operation": "correct_story", "events": [], "changes": [], "texts": texts }),
        )
    };
    correct(json!([
        { "page": camille, "id": part(1), "title": "Le vol", "text": "Camille quitte la gare. Il pleut." },
        { "page": camille, "id": part(3), "text": "" },
    ]));
    let mine = [
        lines[0],
        "history|Le vol|Camille quitte la gare. Il pleut.|1|true",
        lines[2],
        "relation|||0|true",
    ];
    assert_eq!(told_parts(&sheet()), mine);
    // The words of the author count, once the story has reached the passage they keep.
    let whole = state(json!({ "name": "Camille" }));
    assert_eq!(
        whole["author_text"],
        json!(["Le vol: Camille quitte la gare. Il pleut."])
    );
    let first = state(json!({ "name": "Camille", "chapter": 1, "scene": 1 }));
    assert!(first.get("author_text").is_none());
    let stale = editor.knowledge(
        serde_json::from_value(
            json!({ "operation": "correct_story", "events": [], "changes": [],
            "texts": [{ "page": camille, "id": uuid::Uuid::new_v4(), "text": "x" }] }),
        )
        .unwrap(),
    );
    assert!(stale.is_err());

    // The last scene changes: the lead and the part that tells it are written again, from one
    // scene. The words of the author and what they took out stay.
    let base = project.chapter(1).unwrap().revision().id;
    let changed = BOOK.replace("de revenir", "de ne plus partir");
    project.save_chapter(1, base, &changed).unwrap();
    assert_eq!(sheet()["article"]["outdated"], true);
    // The list of pages to update has it, and the model gets no text a model wrote.
    let changes = outdated();
    assert_eq!(changes.as_array().unwrap().len(), 1);
    assert_eq!(changes[0], json!({ "page": camille, "name": "Camille" }));
    let told = state(json!({ "name": "Camille" }));
    assert_eq!(told["author_text"], whole["author_text"]);
    assert!(!told.to_string().contains("fidèle"), "{told}");
    let project_now = project.reopen().unwrap();
    let call = narrative_providers::ToolCall {
        id: "1".into(),
        name: "search_story_bible".into(),
        arguments: json!({ "query": "Camille greffière" }).to_string(),
    };
    let found = narrative_editor::research::call_research_tool(&project_now, &call).text;
    let found: Value = serde_json::from_str(&found).unwrap();
    let rows = found["entries"].as_array().unwrap().iter();
    let kinds: Vec<_> = rows.map(|row| row["what"].as_str()).collect();
    assert_eq!(kinds, [Some("trade")]);
    let rewritten = now["article"]["parts"][2]["sentences"][0]["sources"].clone();
    let gone = ask(
        &editor,
        json!({ "operation": "passage_texts", "sources": rewritten }),
    );
    assert_eq!(gone, json!([null]));
    let read = json!({ "notes": [note("Camille promet de rester.", 1, "de ne plus partir")] });
    let written = json!({
        "lead": [said("Camille est une greffière fidèle.", &[1, 4])],
        "history": [{ "title": "La parole", "sentences": [said("Camille promet de rester.", &[4])] }],
        "relations": [{ "name": "Nora", "sentences": [said("Not wanted.", &[4])] }],
        "over": [{ "state": 1, "note": 4 }],
    });
    let right = json!({ "wrong": [] });
    let plan = write_page(
        &editor,
        &camille,
        false,
        vec![read, right.clone(), written, right.clone()],
    )
    .await;
    assert_eq!(plan["scenes"], 1);
    let after = [
        "lead||Camille est une greffière fidèle.|2|false",
        mine[1],
        "history|La parole|Camille promet de rester.|1|false",
        mine[3],
    ];
    assert_eq!(told_parts(&sheet()), after);
    // The passage that ended a state was rewritten, so the model was asked about it again.
    assert_eq!(conditions(), 0);
    assert_eq!(sheet()["article"]["outdated"], false);
    assert_eq!(outdated(), json!([]));

    // Given back, a part is the model's again once the page is written again.
    correct(json!([{ "page": camille, "id": part(3), "text": null }]));
    let written = json!({
        "lead": [said("Camille part.", &[2])],
        "relations": [{ "name": "Nora", "sentences": [said("Nora vole Camille.", &[3])] }],
    });
    let plan = write_page(&editor, &camille, true, vec![written, right]).await;
    assert_eq!(
        (&plan["scenes"], &plan["reading"]),
        (&json!(0), &json!(null))
    );
    assert_eq!(plan["writing"]["requests"], 6);
    assert_eq!(
        told_parts(&sheet()),
        ["lead||Camille part.|1|false", mine[1], lines[3]]
    );
    // A state that ended is not asked about again, and stays over.
    assert_eq!(conditions(), 0);

    // Notes checked by older rules are checked again when the author has the page written again. An
    // update leaves them alone.
    let mut old = stored();
    for scene in old["notes"].as_array_mut().unwrap() {
        scene.as_object_mut().unwrap().remove("rules");
    }
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let plan = write_page(&editor, &camille, false, vec![]).await;
    assert_eq!(
        (&plan["up_to_date"], &plan["scenes"]),
        (&json!(true), &json!(0))
    );
    let noted = json!({ "wrong": [{ "note": 1, "text": "Camille part." }] });
    let written = json!({ "lead": [said("Camille part.", &[1])] });
    let right = json!({ "wrong": [] });
    let plan = write_page(&editor, &camille, true, vec![noted, written, right]).await;
    assert_eq!(
        (&plan["scenes"], &plan["reading"]["requests"]),
        (&json!(3), &json!(1))
    );
    let scenes = stored()["notes"].clone();
    assert_eq!(scenes[0]["notes"][0]["text"], "Camille part.");
    assert!(
        scenes
            .as_array()
            .unwrap()
            .iter()
            .all(|scene| scene["rules"] == 1)
    );
    let plan = write_page(&editor, &camille, false, vec![]).await;
    assert_eq!(plan["up_to_date"], true);

    // One connection checks the notes and another one writes the text from them.
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let (reader, reading) = script(vec![json!({ "wrong": [] })]);
    let written = json!({ "lead": [said("Camille quitte la gare.", &[1])] });
    let (writer, writing) = script(vec![written, json!({ "wrong": [] })]);
    let connections = page_connections(&reader, &writer);
    let page = camille.as_str().unwrap().parse().unwrap();
    let plan = editor.preview_article(&connections, page, true).unwrap();
    assert_eq!(plan.reading.unwrap().model, "reader");
    assert_eq!(plan.writing.model, "writer");
    let run = editor
        .run_article(&connections, page, true, plan.run_id, &plan.approval)
        .await
        .unwrap();
    assert!(run.written);
    reading.join().unwrap();
    writing.join().unwrap();
    assert_eq!(stored()["model"], "writer");
    // Each receipt names the model that answered.
    let asked = |number: u8| -> Value {
        let receipt = format!(".narrative/usage/{}-{number}.json", plan.run_id);
        serde_json::from_slice(&fs::read(root.join(receipt)).unwrap()).unwrap()
    };
    let models = [1, 2, 3].map(|number| asked(number)["requested_model"].clone());
    assert_eq!(models, ["reader", "writer", "writer"]);
    // An approval holds for these two connections only.
    let plan = editor.preview_article(&connections, page, true).unwrap();
    let swapped = page_connections(&writer, &reader);
    let refused = editor.run_article(&swapped, page, true, plan.run_id, &plan.approval);
    assert!(refused.await.is_err());
}

#[tokio::test]
async fn a_text_that_mixes_two_people_of_one_name_is_written_again_without_the_other_one() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let project = Project::open(&root).unwrap();
    for (name, text) in [
        (
            "un.md",
            "# Un\n\nJames Forster apporte l'eau trop froide. James Forster est congédié.\n",
        ),
        (
            "deux.md",
            "# Deux\n\nLe mécanicien, un Yankee nommé Forster, lance le train.\n",
        ),
    ] {
        fs::write(temp.path().join(name), text).unwrap();
        project.import(&temp.path().join(name)).unwrap();
    }
    let page = |name: &str, aliases: &str, base: Option<&narrative_project::Entity>| {
        let file = temp.path().join("page.md");
        let text = format!(
            "+++\nschema_version = 1\nname = \"{name}\"\nkind = \"character\"\naliases = [{aliases}]\n+++\n"
        );
        fs::write(&file, text).unwrap();
        let base = base.map(|entity| (entity.id, entity.revision.clone()));
        let candidate = project.propose_entity(&file, base).unwrap();
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    };
    let james = page("James Forster", "\"Forster\"", None);
    let id = json!(james.id);
    let outdated = || ask(&editor, json!({ "operation": "outdated_texts" }));
    let sheet = || ask(&editor, json!({ "operation": "page_sheet", "id": id }));
    let note = |text: &str, paragraph: usize, quote: &str| json!({ "text": text, "weight": 2, "paragraph": paragraph, "quote": quote });
    let said = |text: &str, from: usize| json!({ "text": text, "from": [from] });
    let right = json!({ "wrong": [] });
    let plan = write_page(
        &editor,
        &id,
        false,
        vec![
            json!({ "notes": [
                note("James Forster apporte l'eau trop froide.", 2, "trop froide"),
                note("James Forster est congédié.", 2, "Forster est congédié"),
                note("Forster lance le train.", 4, "lance le train"),
            ], "lines": [{ "paragraph": 4, "quote": "Le mécanicien, un Yankee nommé Forster, lance le train." }] }),
            right.clone(),
            json!({ "lead": [said("James Forster est un valet et un mécanicien.", 3)],
                "history": [{ "title": "Le congé", "sentences": [said("James Forster est congédié.", 2)] },
                    { "title": "Le train", "sentences": [said("James Forster lance le train.", 3)] }], "quotes": [1] }),
            right.clone(),
        ],
    )
    .await;
    assert_eq!(plan["scenes"], 2);
    assert_eq!(told_parts(&sheet()).len(), 3);
    assert_eq!(outdated(), json!([]));

    // The driver is someone else, so his scene tells nothing of James.
    page("James Forster", "", Some(&james));
    page("Forster", "", None);
    assert_eq!(sheet()["article"]["outdated"], true);
    assert_eq!(outdated()[0]["name"], "James Forster");
    // No scene is read again. Only what rested on the other one is written.
    let lead = json!({ "lead": [said("James Forster est un valet.", 1)] });
    let plan = write_page(&editor, &id, false, vec![lead, right]).await;
    assert_eq!(plan["scenes"], 0);
    let now = sheet();
    assert_eq!(
        told_parts(&now),
        [
            "lead||James Forster est un valet.|1|false",
            "history|Le congé|James Forster est congédié.|1|false",
        ]
    );
    assert_eq!(now["article"]["quotes"], json!([]));
    assert_eq!(now["article"]["outdated"], false);
    assert_eq!(outdated(), json!([]));
    assert_eq!(
        write_page(&editor, &id, false, vec![]).await["up_to_date"],
        true
    );
}

/// A book of four scenes, the last of which calls Camille by another name.
async fn read_book(root: &Path, scratch: &Path) -> (Editor, Project) {
    let (editor, project) = open(root);
    let input = scratch.join("retour.md");
    fs::write(
        &input,
        "# Le retour\n\nCamille Roux ferme la porte. Camille dort.\n",
    )
    .unwrap();
    project.import(&input).unwrap();
    let last = json!({
        "names": [{ "name": "Camille Roux", "kind": "character" }],
        "events": [event("Camille Roux ferme la porte", &["Camille Roux"], 2, "Camille Roux ferme",
            vec![change("Camille Roux", "place", "la maison")])],
    });
    analyze(
        &editor,
        vec![
            first_scene("Camille prend le registre"),
            second_scene(),
            third_scene(),
            last,
            json!({ "pairs": [{ "pair": 1, "same": true }] }),
        ],
    )
    .await;
    (editor, project)
}

#[tokio::test]
async fn scenes_recorded_together_read_like_scenes_recorded_one_by_one() {
    let temp = tempfile::tempdir().unwrap();
    let (one, one_project) = read_book(&temp.path().join("One"), temp.path()).await;
    let (all, all_project) = read_book(&temp.path().join("All"), temp.path()).await;
    let start = view(&one.story_analysis().unwrap());
    let mut step = Value::Null;
    for scene in 0..4 {
        step = answer(&one, on(&start, "accept_ready", scene, json!({})));
    }

    let start = view(&all.story_analysis().unwrap());
    let runs: Vec<_> = (0..4)
        .map(|scene| on(&start, "accept_ready", scene, json!({}))["scenes"][0].clone())
        .collect();
    // An analysis that was replaced stops everything before anything is recorded.
    let mut stale = runs.clone();
    stale[2]["run_id"] = json!(uuid::Uuid::new_v4());
    let refused = json!({ "operation": "accept_ready", "scenes": stale });
    assert!(try_answer(&all, refused).is_err());
    assert_eq!(order(&all_project), []);
    assert!(all_project.catalog_entities(None).unwrap().is_empty());

    let whole = json!({ "operation": "accept_ready", "scenes": runs });
    let done = try_answer(&all, whole.clone()).unwrap();
    assert_eq!(done.done, Some(4));
    let whole_view = view(&done.analysis);
    for scene in 0..4 {
        assert_eq!(statuses(&whole_view, scene), statuses(&step, scene));
    }
    assert_eq!(statuses(&whole_view, 3), ["recorded"]);
    assert_eq!(order(&all_project), order(&one_project));
    let facts = |project: &Project| -> Vec<String> {
        let events = project.recorded_events().unwrap();
        let known = project.approved_facts().unwrap();
        let mut facts: Vec<_> = known
            .all_active()
            .map(|fact| {
                let property = known.property(fact.property_id).unwrap();
                let narrative_project::knowledge::StoryScope::Since { event_id } = fact.story_scope
                else {
                    panic!("every fact starts with an event");
                };
                let event = events.iter().find(|event| event.id == event_id).unwrap();
                let subject = project.catalog_entity(property.subject_id, None).unwrap();
                let value = match &fact.value {
                    narrative_project::knowledge::Value::Entity { entity } => {
                        let page = project.catalog_entity(entity.entity_id, None).unwrap();
                        page.metadata.name
                    }
                    other => format!("{other:?}"),
                };
                let (event, subject) = (&event.title, subject.metadata.name);
                format!("{event}: {subject} {} {value}", property.predicate)
            })
            .collect();
        facts.sort();
        facts
    };
    assert_eq!(facts(&all_project).len(), 6);
    assert_eq!(facts(&all_project), facts(&one_project));
    let pages = |project: &Project| -> Vec<(String, Vec<String>)> {
        let pages = project.catalog_entities(None).unwrap().into_iter();
        pages
            .map(|page| (page.metadata.name, page.metadata.aliases))
            .collect()
    };
    assert_eq!(pages(&all_project), pages(&one_project));
    assert!(pages(&all_project).contains(&("Camille".into(), vec!["Camille Roux".into()])));

    // Repeating the request finds everything done.
    let known = order(&all_project);
    try_answer(&all, whole).unwrap();
    assert_eq!(order(&all_project), known);
    assert_eq!(facts(&all_project).len(), 6);

    // Taken back together, they leave what the author confirmed, with its changes.
    let events: Vec<Vec<_>> = (0..4)
        .map(|scene| {
            let events = whole_view["scenes"][scene]["events"].as_array().unwrap();
            events.iter().map(|it| it["event_id"].clone()).collect()
        })
        .collect();
    let kept = facts(&all_project)
        .iter()
        .filter(|fact| fact.starts_with("Camille Roux ferme la porte"))
        .count();
    assert_eq!(kept, 1);
    answer(
        &all,
        json!({ "operation": "confirm", "events": [events[3][0]] }),
    );
    let gone = json!({ "operation": "withdraw_found", "scenes": events });
    let done = try_answer(&all, gone.clone()).unwrap();
    assert_eq!(done.done, Some(4));
    let left = all_project.recorded_events().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].title, "Camille Roux ferme la porte");
    assert_eq!(facts(&all_project).len(), kept);
    assert_eq!(pages(&all_project), pages(&one_project));
    // Repeating the request changes nothing.
    try_answer(&all, gone).unwrap();
    assert_eq!(all_project.recorded_events().unwrap().len(), 1);
}

#[tokio::test]
async fn one_request_records_no_more_than_the_author_can_wait_for() {
    let temp = tempfile::tempdir().unwrap();
    let (editor, project) = open(&temp.path().join("Book"));
    let input = temp.path().join("retour.md");
    fs::write(&input, "# Le retour\n\nCamille revient.\n").unwrap();
    project.import(&input).unwrap();
    let busy = |quote: &str, count: usize| {
        let events =
            (0..count).map(|index| event(&format!("{quote} {index}"), &[], 1, quote, vec![]));
        json!({ "names": [], "events": events.collect::<Vec<_>>() })
    };
    analyze(
        &editor,
        vec![
            busy("Camille prend", 30),
            busy("Nora arrive", 30),
            busy("Camille promettait", 30),
            busy("Camille revient", 30),
        ],
    )
    .await;
    let mut now = view(&editor.story_analysis().unwrap());
    let mut left: Vec<_> = (0..4)
        .map(|scene| on(&now, "accept_ready", scene, json!({}))["scenes"][0].clone())
        .collect();
    let mut taken = Vec::new();
    while !left.is_empty() {
        let rest = json!({ "operation": "accept_ready", "scenes": left });
        let done = try_answer(&editor, rest).unwrap();
        left.drain(..done.done.unwrap());
        taken.push(done.done.unwrap());
        now = view(&done.analysis);
    }
    assert_eq!(taken, [3, 1]);
    assert_eq!(project.recorded_events().unwrap().len(), 120);
    assert!((0..4).all(|scene| {
        statuses(&now, scene)
            .iter()
            .all(|status| *status == "recorded")
    }));
}
