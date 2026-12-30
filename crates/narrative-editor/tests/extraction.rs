use narrative_editor::Editor;
use narrative_project::Project;
use serde_json::{Value, json};
use std::fs;

#[test]
fn desktop_extraction_reopens_review_and_checked_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let project = Project::open(&root).unwrap();
    let input = temp.path().join("opening.md");
    let source = "\u{feff}La lune 🌕 brille.\r\n\r\nMaëlle sourit.\r\n";
    fs::write(&input, source).unwrap();
    project.import(&input).unwrap();
    let lore = temp.path().join("maelle.md");
    fs::write(
        &lore,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n",
    )
    .unwrap();
    let pending = project.propose_entity(&lore, None).unwrap();
    project
        .approve_entity_candidate(pending.id, &pending.revision)
        .unwrap();
    let command = |editor: &Editor, request: Value| {
        editor
            .extraction(serde_json::from_value(request).unwrap())
            .unwrap()
    };
    let plan = command(
        &editor,
        json!({"operation":"generate","chapters":[1],"limits":{"input_cap":6000,"output_cap":4000}}),
    );
    let id = &plan["plan"]["id"];
    let run = command(
        &editor,
        json!({"operation":"resume","id":id,"approve":plan["plan_sha256"]}),
    );
    let candidate = &run["coverage"][0]["pending_reviews"][0]["sha256"];
    let inspect = json!({"operation":"candidate","id":id,"sha256":candidate});
    let view = command(&editor, inspect.clone());
    assert_eq!(view["evidence"][0]["text"], "Maëlle");
    let word = &view["evidence"][0]["source"]["byte_range"];
    let start = word["start"].as_u64().unwrap() as usize;
    let end = word["end"].as_u64().unwrap() as usize;
    assert_eq!(&source[start..end], "Maëlle");
    let spec = json!({"schema_version":1,"author":"Fixture author","actions":[
        {"candidate_sha256":candidate,"disposition":{"kind":"approve"}}
    ]});
    let preview = command(
        &editor,
        json!({"operation":"preview_review","id":id,"spec":spec}),
    );
    command(
        &editor,
        json!({"operation":"apply_review","id":id,"approve":preview["approval_sha256"],"spec":spec}),
    );
    let reopened = Editor::open(&root).unwrap();
    assert_eq!(command(&reopened, json!({"operation":"list"})), json!([id]));
    let saved = command(&reopened, inspect);
    assert_eq!(saved["review_status"], "approved");
    assert_eq!(saved["evidence"], view["evidence"]);
    assert_eq!(
        fs::read(root.join("manuscript/opening.md")).unwrap(),
        source.as_bytes()
    );
}
