use super::{Demo, McpClient, Value, approve_authoring_decision, fs, json};
use narrative_project::{Project, canon::EntityRef};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
struct ChapterFixture {
    file_name: String,
    source: String,
    reply: Value,
}

#[test]
fn import_to_reviewed_bible_acceptance_preserves_exact_evidence_and_reviews() {
    let demo = Demo::new();
    let project = Project::open(&demo.project).unwrap();
    let fixtures: Vec<ChapterFixture> = serde_json::from_str(include_str!(
        "../../../../fixtures/extraction/m3-acceptance.json"
    ))
    .unwrap();
    assert!(project.manifest().unwrap().chapters.is_empty());
    assert!(project.extraction_catalog().unwrap().is_empty());
    assert!(project.canon_records().unwrap().is_empty());
    for chapter in &fixtures {
        let input = demo._directory.path().join(&chapter.file_name);
        fs::write(&input, &chapter.source).unwrap();
        demo.success(&["import", input.to_str().unwrap()]);
    }
    let cold = demo.json(&["extract", "generate"]);
    assert_eq!(cold["estimate"]["runnable_scenes"], 3);
    assert_eq!(cold["estimate"]["cost"], 0);
    let scene_ids: Vec<_> = cold["plan"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|unit| unit["scene"]["scene_id"].as_str().unwrap())
        .collect();
    let replies: BTreeMap<_, _> = scene_ids
        .iter()
        .copied()
        .zip(fixtures.iter().map(|chapter| chapter.reply.clone()))
        .collect();
    let replies_file = demo._directory.path().join("bible-replies.json");
    fs::write(&replies_file, serde_json::to_vec(&replies).unwrap()).unwrap();

    let partial = run(&demo, &cold, &replies_file, "1");
    assert_eq!(partial["coverage"][0]["status"], "completed");
    assert_eq!(partial["coverage"][1]["status"], "unscanned");
    assert_eq!(partial["coverage"][2]["status"], "unscanned");
    assert_eq!(demo.json(&["extract", "reconcile", id(&cold)]), partial);
    let opened = run(&demo, &cold, &replies_file, "3");
    assert_eq!(opened["coverage"][0], partial["coverage"][0]);
    assert_eq!(opened["estimate"]["runnable_scenes"], 0);
    assert!(project.canon_records().unwrap().is_empty());
    let hypothesis = find_member(&opened, "prism_dreams", scene_ids[0], |entry| {
        entry["epistemic_status"] == "hypothesis"
    });
    assert_eq!(hypothesis["epistemic_status"], "hypothesis");
    assert_eq!(hypothesis["finding"]["qualification"], "pourrait");
    assert_eq!(
        hypothesis["supports"][0]["attribution"]["kind"],
        "character"
    );
    assert_eq!(
        hypothesis["supports"][0]["attribution"]["speaker"]["kind"],
        "unknown"
    );
    let counterclaim = find_member(&opened, "prism_dreams", scene_ids[0], |entry| {
        entry["epistemic_status"] == "belief"
    });
    assert_eq!(counterclaim["finding"]["negated"], true);
    assert_eq!(
        counterclaim["supports"][0]["attribution"]["kind"],
        "character"
    );
    let age = member(&opened, "age_estimate", scene_ids[0]);
    assert_eq!(age["finding"]["object"]["value"], 14);
    assert_eq!(age["finding"]["object"]["approximate"], true);
    assert_eq!(age["story_time"]["kind"], "unknown");
    assert_eq!(
        member(&opened, "carries_key", scene_ids[0])["finding"]["negated"],
        true
    );
    assert!(opened.to_string().contains("LUCIOLE_PRIVEE"));
    let mut scoped = start_external(&demo, &cold, 0);
    assert_eq!(scoped.initialize().as_array().unwrap().len(), 2);
    let source = scoped.tool("prepare_extraction", json!({}));
    assert!(
        source["structuredContent"]["blocks"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Maëlle")
    );
    assert!(!source.to_string().contains("LUCIOLE_PRIVEE"));
    assert!(
        !scoped
            .tool("get_extraction_coverage", json!({}))
            .to_string()
            .contains(scene_ids[2])
    );
    assert!(scoped.finish().status.success());

    let maelle = approve_character(&demo, &project, "Maëlle", Some("Veilleuse"));
    approve_character(&demo, &project, "Zoë", Some("Veilleuse"));
    let mina = approve_character(&demo, &project, "Mina", None);
    let reserved = approve_authoring_decision(
        &project,
        &demo._directory.path().join("rule.json"),
        "author_only",
        "Au quai, Maëlle porte la lanterne de service.",
    );
    let opening = project.chapter(1).unwrap();
    let first_source = opening.revision().source_ref(
        opening.chapter().document_id,
        &opening.revision().scenes[0].blocks[0],
    );
    let approved_rule = canon(
        &demo,
        &json!({
            "schema_version":1,
            "entry":{"kind":"claim","subject":maelle,"predicate":"carried_object","value":"lanterne",
                "assertion":{"kind":"fact"},"single_value":true},
            "authority":"decision","visibility":{"kind":"author_only"},"evidence":[first_source],
            "dependencies":[{"relation":"depends_on","target":{"kind":"decision","decision_id":reserved.summary.id,
                "revision":reserved.version.revision},"evidence":first_source}]
        }),
    );
    let enriched = demo.json(&["extract", "update", id(&cold)]);
    let ready = run(&demo, &enriched, &replies_file, "3");
    let alias = member(&ready, "veilleuse", scene_ids[0]);
    assert_eq!(
        alias["finding"]["identity"]["possibilities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let alias_hash = sha(alias);
    let ambiguous = show(&demo, &ready, alias_hash);
    assert_eq!(ambiguous["evidence"][0]["text"], "Veilleuse");
    assert_eq!(ambiguous["identity_choices"].as_array().unwrap().len(), 2);
    let linked = demo.json(&[
        "extract",
        "bootstrap",
        "review-identity",
        id(&ready),
        "--candidate",
        alias_hash,
        "--link-to",
        &maelle.entity_id.to_string(),
    ]);
    assert_eq!(
        member(&linked, "veilleuse", scene_ids[0])["identity_reviews"][0]["resolution"]["entity"],
        json!(maelle)
    );

    let shared = group(&ready, "carried_object");
    assert_eq!(shared["kind"], "equivalent_claim");
    assert_eq!(
        shared["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["current"] == true)
            .count(),
        2
    );
    let original_shared_key = shared["key_sha256"].clone();
    let independent = member(&ready, "carried_object", scene_ids[1]);
    let independent_hash = sha(independent);
    let event = member(&ready, "Mina closes the gate", scene_ids[1]);
    let event_hash = sha(event);
    let rejected_hash = sha(find_member(&ready, "prism_dreams", scene_ids[0], |entry| {
        entry["epistemic_status"] == "hypothesis"
    }));
    let outdated_hash = sha(member(&ready, "carries_key", scene_ids[0]));
    assert_eq!(
        member(&ready, "warns", scene_ids[1])["finding"]["object"]["identity"]["target"]["entity"],
        json!(maelle)
    );
    let conflicts = ready["reconciliation"]["possible_canon_conflicts"]
        .as_array()
        .unwrap();
    assert!(
        conflicts
            .iter()
            .any(|entry| entry["candidate"]["sha256"] == independent_hash
                && entry["approved"]["record_id"] == approved_rule["id"])
    );
    let event_evidence = show(&demo, &ready, event_hash)["evidence"][0].clone();
    assert_eq!(event_evidence["text"], "Mina ferme le portail.");
    assert_eq!(event_evidence["file_name"], "quay.md");
    assert_eq!(event_evidence["block_number"], 2);
    let other_plan = demo.json(&["extract", "generate", "--chapter", "1"]);
    let other_replies = demo._directory.path().join("opening-replies.json");
    fs::write(
        &other_replies,
        json!({scene_ids[0]:fixtures[0].reply}).to_string(),
    )
    .unwrap();
    let other_run = run(&demo, &other_plan, &other_replies, "1");
    let competing_file = write_review(
        &demo,
        "competing.json",
        json!([action(rejected_hash, "approve")]),
    );
    let competing = preview_review(&demo, &other_run, &competing_file);
    let group_file = write_review(
        &demo,
        "group.json",
        json!([
            action(alias_hash, "approve"),
            action(rejected_hash, "reject"),
            action(independent_hash, "approve"),
            action(event_hash, "approve")
        ]),
    );
    let preview = preview_review(&demo, &ready, &group_file);
    let receipt = apply_review(&demo, &ready, &group_file, &preview);
    assert_eq!(receipt["decisions"].as_array().unwrap().len(), 4);
    assert_eq!(receipt["decisions"][1]["status"], "rejected");
    assert_eq!(receipt["decisions"][2]["status"], "approved");
    assert_eq!(receipt["decisions"][3]["status"], "approved");
    assert!(
        !demo
            .run(&review_args(
                "apply",
                &other_run,
                &competing_file,
                Some(&competing)
            ))
            .status
            .success()
    );
    assert_eq!(
        demo.json(&["extract", "review", "history", id(&ready)]),
        json!([receipt])
    );
    let activated_event = canon(
        &demo,
        &json!({
            "schema_version":1,
            "entry":{"kind":"event","title":"Mina closes the gate","state":"occurred","participants":[mina]},
            "authority":"manuscript","visibility":{"kind":"unknown"},"evidence":[event_evidence["source"]]
        }),
    );
    assert_eq!(activated_event["status"], "approved");
    let canon_before = json!(project.canon_records().unwrap());
    let decisions_before = json!(project.decisions(false).unwrap());
    for chapter in &fixtures {
        assert_eq!(
            fs::read(demo.project.join("manuscript").join(&chapter.file_name)).unwrap(),
            chapter.source.as_bytes()
        );
    }

    let quay = project.chapter(2).unwrap();
    demo.success(&[
        "chapter",
        "move",
        &quay.chapter().document_id.to_string(),
        "--to",
        "1",
    ]);
    let new_plan = demo.json(&["extract", "generate"]);
    let rerun = run(&demo, &new_plan, &replies_file, "3");
    assert_eq!(rerun["plan"]["units"][0]["scene"]["scene_id"], scene_ids[1]);
    assert_eq!(
        member(&rerun, "veilleuse", scene_ids[0])["identity_reviews"][0]["resolution"]["entity"],
        json!(maelle)
    );
    assert_eq!(
        member(&rerun, "carried_object", scene_ids[1])["candidate"],
        independent["candidate"]
    );
    assert_eq!(
        member(&rerun, "carried_object", scene_ids[1])["review_status"],
        "approved"
    );
    assert_eq!(
        show(&demo, &rerun, rejected_hash)["review_status"],
        "rejected"
    );
    assert!(
        !coverage_scene(&rerun, scene_ids[0])["pending_reviews"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reference| reference["sha256"] == rejected_hash)
    );
    assert!(
        demo.json(&["extract", "review", "history", id(&rerun)])
            .as_array()
            .unwrap()
            .is_empty()
    );

    let late_file = write_review(
        &demo,
        "late.json",
        json!([action(outdated_hash, "approve")]),
    );
    let late_review = preview_review(&demo, &rerun, &late_file);
    let mut late_client = start_external(&demo, &new_plan, 1);
    late_client.initialize();
    let changed = fixtures[0]
        .source
        .replace("tient le prisme.", "tient l’étui.");
    let edited_file = demo.project.join("manuscript/opening.md");
    fs::write(&edited_file, &changed).unwrap();
    demo.success(&["index"]);
    assert_eq!(
        late_client.tool("prepare_extraction", json!({}))["isError"],
        true
    );
    assert!(late_client.finish().status.success());
    assert!(
        !demo
            .run(&[
                "extract",
                "bootstrap",
                "run-mock",
                id(&rerun),
                "--approve",
                rerun["plan_sha256"].as_str().unwrap()
            ])
            .status
            .success()
    );
    assert!(
        !demo
            .run(&review_args(
                "apply",
                &rerun,
                &late_file,
                Some(&late_review)
            ))
            .status
            .success()
    );
    let stale = demo.json(&["extract", "reconcile", id(&ready)]);
    assert_eq!(coverage_scene(&stale, scene_ids[0])["status"], "stale");
    assert_eq!(
        coverage_scene(&stale, scene_ids[1]),
        coverage_scene(&rerun, scene_ids[1])
    );
    let update = demo.json(&["extract", "update", id(&ready)]);
    assert_eq!(update["estimate"]["runnable_scenes"], 1);
    let mut replacement = fixtures[0].reply.clone();
    replacement["candidates"][0]["finding"]["object"]["text"] = json!("étui");
    replacement["candidates"][0]["evidence"][0]["anchor"]["quote"] = json!("Maëlle tient l’étui.");
    fs::write(&replies_file, json!({scene_ids[0]:replacement}).to_string()).unwrap();
    let refreshed = run(&demo, &update, &replies_file, "1");
    for scene in [scene_ids[1], scene_ids[2]] {
        assert_eq!(
            coverage_scene(&refreshed, scene),
            coverage_scene(&rerun, scene)
        );
    }
    assert_eq!(
        coverage_scene(&refreshed, scene_ids[0])["status"],
        "completed"
    );
    let prior = refreshed["reconciliation"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["key_sha256"] == original_shared_key)
        .unwrap();
    let current_members: Vec<_> = prior["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["current"] == true)
        .collect();
    assert_eq!(current_members.len(), 1);
    assert_eq!(current_members[0]["candidate"], independent["candidate"]);
    let historical = show(&demo, &refreshed, rejected_hash);
    assert_eq!(historical["current"], false);
    assert_eq!(historical["review_status"], "rejected");
    assert_eq!(
        historical["evidence"][0]["text"],
        "« Le prisme pourrait rêver », souffle Veilleuse."
    );
    assert_eq!(
        show(&demo, &refreshed, event_hash)["review_status"],
        "approved"
    );
    assert_eq!(json!(project.canon_records().unwrap()), canon_before);
    assert_eq!(json!(project.decisions(false).unwrap()), decisions_before);
    let verified = demo.json(&["extract", "validate", id(&refreshed)]);
    assert!(verified["current_candidates"].as_u64().unwrap() > 0);
    assert!(verified["historical_candidates"].as_u64().unwrap() > 0);
    assert_eq!(
        project.load_snapshot(opening.revision()).unwrap(),
        fixtures[0].source
    );
    assert_eq!(fs::read(edited_file).unwrap(), changed.as_bytes());
    assert!(!demo.project.join(".narrative/usage").exists());
}

fn approve_character(demo: &Demo, project: &Project, name: &str, alias: Option<&str>) -> EntityRef {
    let file = demo._directory.path().join("character.md");
    let aliases: Vec<_> = alias.into_iter().collect();
    fs::write(
        &file,
        format!(
            "+++\nschema_version=1\nkind='character'\nname='{name}'\naliases={}\n+++\n",
            json!(aliases)
        ),
    )
    .unwrap();
    let candidate = project.propose_entity(&file, None).unwrap();
    let approved = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    EntityRef {
        entity_id: approved.id,
        revision: approved.revision,
    }
}

fn canon(demo: &Demo, definition: &Value) -> Value {
    let file = demo._directory.path().join("canon.json");
    fs::write(&file, definition.to_string()).unwrap();
    let proposed = demo.json(&["canon", "propose", file.to_str().unwrap()]);
    demo.json(&[
        "canon",
        "approve",
        proposed["id"].as_str().unwrap(),
        "--revision",
        proposed["revision"]["id"].as_str().unwrap(),
        "--sha256",
        proposed["revision"]["sha256"].as_str().unwrap(),
        "--accept",
    ])
}

fn id(view: &Value) -> &str {
    view["plan"]["id"].as_str().unwrap()
}

fn sha(member: &Value) -> &str {
    member["candidate"]["sha256"].as_str().unwrap()
}

fn run(demo: &Demo, plan: &Value, replies: &Path, max_scenes: &str) -> Value {
    demo.json(&[
        "extract",
        "bootstrap",
        "run-mock",
        id(plan),
        "--approve",
        plan["plan_sha256"].as_str().unwrap(),
        "--replies",
        replies.to_str().unwrap(),
        "--max-scenes",
        max_scenes,
    ])
}

fn coverage_scene<'a>(view: &'a Value, scene_id: &str) -> &'a Value {
    view["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["scene"]["scene_id"] == scene_id)
        .unwrap()
}

fn group<'a>(view: &'a Value, label: &str) -> &'a Value {
    view["reconciliation"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| {
            group["label"] == label
                && group["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["current"] == true)
        })
        .unwrap()
}

fn member<'a>(view: &'a Value, label: &str, scene_id: &str) -> &'a Value {
    find_member(view, label, scene_id, |_| true)
}

fn find_member<'a>(
    view: &'a Value,
    label: &str,
    scene_id: &str,
    matches: impl Fn(&Value) -> bool,
) -> &'a Value {
    view["reconciliation"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["label"] == label)
        .flat_map(|group| group["members"].as_array().unwrap())
        .find(|member| {
            member["current"] == true && member["scene"]["scene_id"] == scene_id && matches(member)
        })
        .unwrap()
}

fn show(demo: &Demo, view: &Value, candidate: &str) -> Value {
    demo.json(&["extract", "candidate", id(view), candidate])
}

fn action(candidate: &str, kind: &str) -> Value {
    json!({"candidate_sha256":candidate, "disposition":{"kind":kind}})
}

fn write_review(demo: &Demo, name: &str, actions: Value) -> std::path::PathBuf {
    let file = demo._directory.path().join(name);
    fs::write(
        &file,
        json!({"schema_version":1,"author":"Fixture author","actions":actions}).to_string(),
    )
    .unwrap();
    file
}

fn review_args<'a>(
    command: &'a str,
    plan: &'a Value,
    file: &'a Path,
    preview: Option<&'a Value>,
) -> Vec<&'a str> {
    let mut args = vec![
        "extract",
        "review",
        command,
        id(plan),
        "--spec",
        file.to_str().unwrap(),
    ];
    if let Some(preview) = preview {
        args.extend(["--approve", preview["approval_sha256"].as_str().unwrap()]);
    }
    args
}

fn preview_review(demo: &Demo, plan: &Value, file: &Path) -> Value {
    demo.json(&review_args("preview", plan, file, None))
}

fn apply_review(demo: &Demo, plan: &Value, file: &Path, preview: &Value) -> Value {
    demo.json(&review_args("apply", plan, file, Some(preview)))
}

fn start_external(demo: &Demo, plan: &Value, unit: usize) -> McpClient {
    let scene = &plan["plan"]["units"][unit];
    McpClient::start(
        demo,
        &[
            "mcp",
            "serve-extraction",
            "--run",
            id(plan),
            "--scene",
            scene["scene"]["scene_id"].as_str().unwrap(),
            "--request",
            scene["request_sha256"].as_str().unwrap(),
        ],
    )
}
