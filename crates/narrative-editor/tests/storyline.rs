//! Recording and moving events from the desktop.

use narrative_editor::{Editor, KnowledgeRequest};
use narrative_project::Project;
use serde_json::{Value, json};
use std::fs;

const TEXT: &str = "Ann waits.\n\nThe bus to Annecy leaves.\n\nAnn runs after Élodie Roux.\n";

fn ask(editor: &Editor, command: Value) -> Result<Value, String> {
    let command: KnowledgeRequest = serde_json::from_value(command).unwrap();
    editor.knowledge(command).map_err(|error| error.to_string())
}

fn titles(view: &Value) -> Vec<&str> {
    let events = view["events"].as_array().unwrap();
    events
        .iter()
        .map(|event| event["title"].as_str().unwrap())
        .collect()
}

#[test]
fn a_selected_passage_becomes_an_event_that_can_be_moved_and_removed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "en-GB".parse().unwrap()).unwrap();
    let file = temp.path().join("bus.md");
    fs::write(&file, TEXT).unwrap();
    let project = Project::open(&root).unwrap();
    project.import(&file).unwrap();
    let mut pages = Vec::new();
    for name in ["Ann", "Élodie"] {
        let page = project
            .propose_wiki_page(name.into(), "character".into(), "", None)
            .unwrap();
        let page = project
            .approve_entity_candidate(page.id, &page.revision)
            .unwrap();
        pages.push(page.id.to_string());
    }
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let saved = json!({ "document_id": chapter.chapter().document_id,
        "revision_id": revision.id, "sha256": revision.sha256 });
    let draft = |passage: &str| {
        let start = TEXT[..TEXT.find(passage).unwrap()].encode_utf16().count();
        let end = start + passage.encode_utf16().count();
        ask(
            &editor,
            json!({ "operation": "draft_event", "saved": saved, "scene_id": null,
                "selection_utf16": { "start": start, "end": end } }),
        )
        .unwrap()
    };
    let create = |draft: &Value, title: &str, place: Value| {
        ask(
            &editor,
            json!({ "operation": "create_event", "anchor": draft["anchor"], "event": {
                "title": title, "state": "occurred", "participants": draft["participants"], "place": place } }),
        )
    };

    // "Annecy" does not name Ann.
    let bus = draft("The bus to Annecy leaves.");
    assert_eq!(bus["participants"], json!([]));
    assert_eq!(bus["after"], Value::Null);
    let left = create(&bus, "The bus leaves", Value::Null).unwrap();
    let chase = draft("Ann runs after Élodie");
    let named: Vec<_> = chase["participants"].as_array().unwrap().iter().collect();
    assert!(named.len() == 2 && pages.iter().all(|page| named.contains(&&json!(page))));
    assert_eq!(chase["after"], left["event_id"]);
    assert_eq!(chase["line"][0]["title"], "The bus leaves");
    assert!(create(&chase, "  ", Value::Null).is_err());
    let place = json!({ "after": chase["after"], "before": null });
    let run = create(&chase, "Ann runs", place).unwrap();

    let view = ask(&editor, json!({ "operation": "storyline" })).unwrap();
    assert_eq!(titles(&view), ["The bus leaves", "Ann runs"]);
    assert_eq!(view["names"][&pages[0]], "Ann");

    let first = json!({ "after": null, "before": left["event_id"] });
    let preview = ask(
        &editor,
        json!({ "operation": "preview_event_move", "event_id": run["event_id"], "place": first }),
    )
    .unwrap();
    let moved = ask(
        &editor,
        json!({ "operation": "move_event", "event_id": run["event_id"], "place": first,
            "approval": preview["approval"] }),
    )
    .unwrap();
    assert_eq!(titles(&moved), ["Ann runs", "The bus leaves"]);
    let removed = ask(
        &editor,
        json!({ "operation": "remove_event", "event_id": run["event_id"],
            "revision": moved["events"][0]["revision"] }),
    )
    .unwrap();
    assert_eq!(titles(&removed), ["The bus leaves"]);
}
