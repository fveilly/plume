use narrative_editor::Editor;
use narrative_project::{Project, change_impact};
use serde_json::{Value, json};
use std::fs;

fn request(editor: &Editor, command: Value) -> narrative_editor::ChangeImpactResponse {
    editor
        .change_impact(serde_json::from_value(command).unwrap())
        .unwrap()
}

#[test]
fn desktop_previews_supported_exact_candidates_and_reopens_a_stale_saved_report() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Drafts");
    let editor = Editor::create(&root, "en-GB".parse().unwrap()).unwrap();
    let project = Project::open(&root).unwrap();
    let chapter = temp.path().join("chapter.md");
    let source = "\u{feff}Mara watches the quay.\r\n";
    fs::write(&chapter, source).unwrap();
    editor.import(None, &[chapter]).unwrap();
    let entity_file = temp.path().join("entity.md");
    let original = "+++\r\nschema_version = 1\r\nkind = 'character'\r\nname = 'Mara'\r\n+++\r\n";
    fs::write(&entity_file, original).unwrap();
    let pending = project.propose_entity(&entity_file, None).unwrap();
    let active = project
        .approve_entity_candidate(pending.id, &pending.revision)
        .unwrap();
    project.propose_entity(&entity_file, None).unwrap();
    fs::write(&entity_file, original.replace("Mara", "Nora")).unwrap();
    let successor = project
        .propose_entity(&entity_file, Some((active.id, active.revision.clone())))
        .unwrap();
    fs::write(&entity_file, format!("{original}New notes.\r\n")).unwrap();
    project
        .propose_entity(&entity_file, Some((active.id, active.revision.clone())))
        .unwrap();
    let decision_file = temp.path().join("rule.json");
    let rule = json!({"schema_version":1,"scope":{"kind":"book"},"decision":"Close the gate at dawn.","rationale":"Keep the opening hours consistent."});
    fs::write(&decision_file, rule.to_string()).unwrap();
    let proposed = project
        .propose_decision(&decision_file, None, "Author")
        .unwrap();
    let decision = project
        .approve_decision(proposed.summary.id, &proposed.version.revision, "Author")
        .unwrap();
    let opened = project
        .reopen_decision(decision.summary.id, &decision.version.revision, "Author")
        .unwrap();
    let options = serde_json::to_value(request(&editor, json!({"operation":"options"}))).unwrap();
    assert_eq!(options["candidates"].as_array().unwrap().len(), 1);
    let entity_mutation = options["candidates"][0]["mutation"].clone();
    assert_eq!(entity_mutation["candidate_id"], json!(successor.id));
    assert_eq!(entity_mutation["revision"], json!(successor.revision));

    fs::write(&decision_file, rule.to_string().replace("dawn", "dusk")).unwrap();
    let changed = project
        .revise_decision(
            decision.summary.id,
            &opened.version.revision,
            &decision_file,
            "Author",
        )
        .unwrap();
    let options = serde_json::to_value(request(&editor, json!({"operation":"options"}))).unwrap();
    assert_eq!(options["candidates"].as_array().unwrap().len(), 2);
    let decision_mutation = &options["candidates"][1]["mutation"];
    assert_eq!(
        decision_mutation["revision"],
        json!(changed.version.revision)
    );
    let chapter = &options["chapters"][0]["id"];
    let operation = json!({"operation":"preview", "candidates":[entity_mutation, decision_mutation], "scan_documents":[chapter]});
    let preview = serde_json::to_value(request(&editor, operation.clone())).unwrap();
    let sha256: narrative_core::ContentHash =
        serde_json::from_value(preview["sha256"].clone()).unwrap();
    assert_eq!(preview["review"]["status"], "needs_review");
    let report = &preview["review"]["report"];
    assert_eq!(report["overlay"].as_array().unwrap().len(), 2);
    assert_eq!(report["labels"][0]["title"], "Mara");
    assert_eq!(report["mentions"][0]["matched_text"], "Mara");
    let frozen = project.chapter(1).unwrap();
    let revision = frozen.revision();
    let scene = &revision.scenes[0];
    let block = &scene.blocks[0];
    let plan = json!({"schema_version":1,"change_sha256":sha256,"groups":[{
        "id":uuid::Uuid::new_v4(),"title":"Repair the name","rationale":"Use the new name.","disposition":"selected",
        "patches":[{"document_id":frozen.chapter().document_id,"scene_id":scene.id,"proposal":{
            "schema_version":1,"base_revision_id":revision.id,"base_revision":revision.sha256,"operations":[{
                "op":"replace_block","block_id":block.id,"expected_before_hash":block.sha256,
                "text":block.byte_range.slice(source).unwrap().replace("Mara", "Nora")
            }]
        }}]
    }]});
    let staged = serde_json::to_value(request(
        &editor,
        json!({"operation":"repair_stage", "request":plan}),
    ))
    .unwrap();
    assert_eq!(staged["status"], "validated_with_open_issues");
    assert_eq!(
        fs::read(root.join("manuscript/chapter.md")).unwrap(),
        source.as_bytes()
    );
    assert_eq!(
        project.catalog_entity(active.id, None).unwrap().revision,
        active.revision
    );
    assert_eq!(
        project.review_change_impact(&sha256).unwrap().status,
        change_impact::ReviewStatus::NeedsReview
    );

    project
        .reject_decision(decision.summary.id, &changed.version.revision, "Author")
        .unwrap();
    assert!(
        editor
            .change_impact(serde_json::from_value(operation).unwrap())
            .is_err()
    );
    let reopened = Editor::open(&root).unwrap();
    let stage = serde_json::to_value(request(
        &reopened,
        json!({"operation":"repair_show", "sha256":staged["stage_sha256"]}),
    ))
    .unwrap();
    assert_eq!(stage["status"], "stale");
    assert_eq!(stage["stage"]["chapters"], staged["stage"]["chapters"]);
    let options = serde_json::to_value(request(&reopened, json!({"operation":"options"}))).unwrap();
    assert_eq!(options["recent"][0]["sha256"], preview["sha256"]);
    let stale = serde_json::to_value(request(
        &reopened,
        json!({"operation":"show", "sha256":sha256}),
    ))
    .unwrap();
    assert_eq!(stale["review"]["status"], "stale");
    assert_eq!(&stale["review"]["report"], report);

    let mut legacy = report.clone();
    legacy.as_object_mut().unwrap().remove("labels");
    let bytes = serde_json::to_vec_pretty(&legacy).unwrap();
    let legacy_hash = narrative_core::ContentHash::of(&bytes);
    fs::write(
        root.join(format!(".narrative/change-impact/{legacy_hash}.json")),
        bytes,
    )
    .unwrap();
    let historical = serde_json::to_value(request(
        &reopened,
        json!({"operation":"show", "sha256":legacy_hash}),
    ))
    .unwrap();
    assert_eq!(historical["review"]["status"], "stale");
    assert_eq!(historical["review"]["report"], legacy);
}
