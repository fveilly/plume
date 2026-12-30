use narrative_editor::{Editor, Error};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const ENTITY: &str = "+++\r\nschema_version = 1\r\nkind = \"character\"\r\nname = \"Maëlle\"\r\naliases = [\"La voyageuse\"]\r\n+++\r\n\r\nAttends près du quai.\r\n";

struct Fixture {
    scratch: tempfile::TempDir,
    root: PathBuf,
    editor: Editor,
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Drafts");
        let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
        Self {
            scratch,
            root,
            editor,
        }
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.scratch.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

fn command(editor: &Editor, request: Value, source: Option<&Path>) -> Result<Value, Error> {
    editor.worldbuilding(serde_json::from_value(request).unwrap(), source)
}

#[test]
fn desktop_catalog_reviews_exact_candidate_bytes_and_keeps_history_visible() {
    let fixture = Fixture::new();
    let editor = &fixture.editor;
    assert!(matches!(
        command(editor, json!({"operation":"propose_entity"}), None),
        Err(Error::MissingWorldbuildingSource)
    ));
    let path = fixture.file("maelle.md", ENTITY);
    let candidate = command(editor, json!({"operation":"propose_entity"}), Some(&path)).unwrap();
    assert_eq!(candidate["status"], "pending");
    assert_eq!(candidate["markdown"], ENTITY);
    assert_eq!(
        command(editor, json!({"operation":"list_entities"}), None).unwrap(),
        json!([])
    );
    let change = fixture.file("successor.md", ENTITY.replace("Attends", "Observe"));
    let revised = command(editor, json!({"operation":"revise_candidate", "id":candidate["id"], "expected":candidate["revision"]}), Some(&change)).unwrap();
    let stale = json!({"operation":"review_candidate", "id":candidate["id"], "expected":candidate["revision"], "disposition":"approve"});
    assert!(command(editor, stale, None).is_err());
    let old = command(editor, json!({"operation":"candidate", "id":candidate["id"], "revision":candidate["revision"]["id"]}), None).unwrap();
    assert_eq!(old["markdown"], ENTITY);
    assert_eq!(old["current_revision"], revised["revision"]);
    let accepted = command(editor, json!({"operation":"review_candidate", "id":revised["id"], "expected":revised["revision"], "disposition":"approve"}), None).unwrap();
    assert_eq!(accepted["status"], "approved");

    let reopened = Editor::open(&fixture.root).unwrap();
    let rows = command(
        &reopened,
        json!({"operation":"list_entities", "query":"VOYAGEUSE"}),
        None,
    )
    .unwrap();
    assert_eq!(
        rows,
        json!([{"id":accepted["entity_id"], "name":"Maëlle", "kind":"character"}])
    );
    let rows = command(&reopened, json!({"operation":"list_candidates"}), None).unwrap();
    assert_eq!(rows[0]["status"], "approved");
    let draft = command(
        &reopened,
        json!({"operation":"propose_entity", "base":{
            "id":accepted["entity_id"], "revision":accepted["approved_revision"]
        }}),
        Some(&path),
    )
    .unwrap();
    assert_eq!(draft["status"], "pending");
    let active = command(
        &reopened,
        json!({"operation":"entity", "id":accepted["entity_id"]}),
        None,
    )
    .unwrap();
    assert_eq!(active["revision"], accepted["approved_revision"]);
    assert_eq!(active["markdown"], revised["markdown"]);
}

#[test]
fn desktop_decision_resumes_review_and_keeps_the_impact_preview_read_only() {
    let fixture = Fixture::new();
    let first = "Maëlle attend le second signal.";
    let second = "Maëlle attend l’aube.";
    let definition = |decision| {
        json!({"schema_version":1,"scope":{"kind":"book"},"decision":decision,"rationale":"Garder l’attente cohérente."}).to_string()
    };
    let path = fixture.file("decision.json", definition(first));
    let editor = &fixture.editor;
    let proposed = command(editor, json!({"operation":"propose_decision"}), Some(&path)).unwrap();
    let id = &proposed["id"];
    assert!(proposed["active_revision"].is_null());
    let accepted = command(editor, json!({"operation":"review_decision", "id":id, "expected":proposed["version"]["revision"], "disposition":"approve"}), None).unwrap();
    let active = &accepted["active_revision"];
    let opened = command(
        editor,
        json!({"operation":"reopen_decision", "id":id, "expected":active}),
        None,
    )
    .unwrap();
    let revised_path = fixture.file("successor.json", definition(second));
    let revised = command(
        editor,
        json!({"operation":"revise_decision", "id":id, "expected":opened["candidate_revision"]}),
        Some(&revised_path),
    )
    .unwrap();
    let candidate = &revised["candidate_revision"];
    let reopened = Editor::open(&fixture.root).unwrap();
    let rows = command(&reopened, json!({"operation":"list_decisions"}), None).unwrap();
    assert_eq!(
        rows,
        json!([{"id":id, "entities":[], "decision":first, "status":"approved", "candidate_open":true}])
    );
    let registry_path = fixture.root.join("bible/decisions/index.json");
    let before = fs::read(&registry_path).unwrap();
    let impact = command(
        &reopened,
        json!({"operation":"impact", "id":id, "expected":candidate}),
        None,
    )
    .unwrap();
    assert_eq!(impact["before"]["decision"], first);
    assert_eq!(impact["after"]["decision"], second);
    assert_eq!(fs::read(registry_path).unwrap(), before);
    let drafted = command(
        &reopened,
        json!({"operation":"decision", "id":id, "revision":candidate["id"]}),
        None,
    )
    .unwrap();
    assert_eq!(drafted["active_revision"], *active);
    let successor = command(&reopened, json!({"operation":"review_decision", "id":id, "expected":candidate, "disposition":"approve"}), None).unwrap();
    assert_eq!(successor["active_revision"], *candidate);
    let historical = command(
        &reopened,
        json!({"operation":"decision", "id":id, "revision":active["id"]}),
        None,
    )
    .unwrap();
    assert_eq!(historical["status"], "superseded");
    assert_eq!(historical["definition"]["decision"], first);
}
#[test]
fn wiki_pages_keep_approval_boundaries_render_safe_links_and_export_wikitext() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Wiki Fixture");
    let editor = narrative_editor::Editor::create(&root, "en-GB".parse().unwrap()).unwrap();
    let project = narrative_project::Project::open(&root).unwrap();
    let page = |title: &str, kind: &str, body: &str| {
        project
            .propose_wiki_page(title.into(), kind.into(), body, None)
            .unwrap()
    };
    let place = page("Lantern & Gate", "Place", "A harbour building.");
    let place_entity = project
        .approve_entity_candidate(place.id, &place.revision)
        .unwrap();
    let duplicate_person = page("Robin", "Character", "A pilot.");
    project
        .approve_entity_candidate(duplicate_person.id, &duplicate_person.revision)
        .unwrap();
    let duplicate_place = page("Robin", "Place", "An island.");
    project
        .approve_entity_candidate(duplicate_place.id, &duplicate_place.revision)
        .unwrap();
    let unpublished = page("Sealed Letter", "Object", "Pending details.");
    let source = "## Arrival\n\n**Mara** went to [[Lantern & Gate|the gate]] with [[Robin]].\n\n<script>alert(1)</script>\n\n![remote](https://example.invalid/x.png)";
    let proposed = page("Mara", "Character", source);
    let before = editor.export_story_bible("2026-12-06T12:00:00Z").unwrap();
    assert!(!before.contains("<title>Mara</title>"));
    let entity = project
        .approve_entity_candidate(proposed.id, &proposed.revision)
        .unwrap();
    let request = narrative_editor::WorldbuildingRequest::WikiPage {
        id: entity.id,
        revision: None,
    };
    let wiki = editor.worldbuilding(request, None).unwrap();
    assert_eq!(wiki["body"], source);
    let html = wiki["html"].as_str().unwrap();
    assert!(html.contains(&format!("data-wiki-page=\"{}\">the gate", place_entity.id)));
    assert!(html.contains("Ambiguous page name"));
    assert!(html.contains("<strong>Mara</strong>"));
    assert_eq!(wiki["outgoing"].as_array().unwrap().len(), 1);
    assert_eq!(wiki["outgoing"][0]["id"], place_entity.id.to_string());
    let place_view = editor
        .worldbuilding(
            narrative_editor::WorldbuildingRequest::WikiPage {
                id: place_entity.id,
                revision: None,
            },
            None,
        )
        .unwrap();
    assert_eq!(place_view["backlinks"].as_array().unwrap().len(), 1);
    assert_eq!(place_view["backlinks"][0]["id"], entity.id.to_string());
    assert!(!html.contains("<script>"));
    assert!(!html.contains("<img"));

    let xml = editor.export_story_bible("2026-12-06T12:00:00Z").unwrap();
    assert!(xml.contains("xmlns=\"http://www.mediawiki.org/xml/export-0.11/\""));
    assert!(xml.contains("<title>Story Bible</title>"));
    assert!(xml.contains("<title>Robin (Character)</title>"));
    assert!(xml.contains("<title>Robin (Place)</title>"));
    assert!(xml.contains("[[Category:Character]]"));
    assert!(xml.contains("[[Lantern Gate|the gate]]"));
    assert!(xml.contains("ambiguous page link"));
    assert!(!xml.contains("<title>Sealed Letter</title>"));
    assert!(project.catalog_candidate(unpublished.id, None).is_ok());

    let updated = project
        .propose_wiki_page(
            "Mara".into(),
            "Character".into(),
            "New notes.",
            Some((entity.id, entity.revision)),
        )
        .unwrap();
    assert_eq!(
        project
            .catalog_entity(entity.id, None)
            .unwrap()
            .body()
            .unwrap(),
        source
    );
    project
        .approve_entity_candidate(updated.id, &updated.revision)
        .unwrap();
    assert_eq!(
        project
            .catalog_entity(entity.id, None)
            .unwrap()
            .body()
            .unwrap(),
        "New notes."
    );
}

#[test]
fn page_images_are_listed_without_their_bytes_and_read_one_by_one() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Images");
    let editor = narrative_editor::Editor::create(&root, "en-GB".parse().unwrap()).unwrap();
    let project = narrative_project::Project::open(&root).unwrap();
    let page = project
        .propose_wiki_page("Mara".into(), "character".into(), "", None)
        .unwrap();
    let page = project
        .approve_entity_candidate(page.id, &page.revision)
        .unwrap();
    // The bytes of an empty GIF, "GIF89a".
    let set = |image: serde_json::Value| {
        let images = json!([{ "image": image, "caption": "At the helm" }]);
        let request =
            json!({ "operation": "set_page_images", "id": page.id, "shown": [], "images": images });
        command(&editor, request, None)
    };
    set(json!({ "data": "R0lGODlh" })).unwrap();
    let read = json!({ "operation": "page_images", "id": page.id });
    let images = command(&editor, read, None).unwrap();
    assert_eq!(images.as_array().unwrap().len(), 1);
    assert_eq!(images[0]["caption"], "At the helm");
    let file = &images[0]["file"];
    let one = json!({ "operation": "page_image", "file": file });
    let shown = command(&editor, one.clone(), None).unwrap();
    assert_eq!(shown, "data:image/gif;base64,R0lGODlh");
    set(json!({ "file": file })).unwrap();
    assert!(set(json!({ "data": "not base64" })).is_err());

    std::fs::remove_file(root.join("bible/images").join(file.as_str().unwrap())).unwrap();
    assert!(command(&editor, one, None).unwrap().is_null());
}
