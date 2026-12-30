use super::{Demo, SOURCE, Value, decision, failed, fs, json, preview, save, setup};
use narrative_core::ContentHash;
use narrative_project::{Project, SceneLayoutEdit};
use std::path::Path;

const INTENTIONAL: &str = "— Encore, encore.";
const FIX: &str = "🦊";

#[test]
fn author_decisions_and_surgical_repairs_survive_reopening_the_stylist_run() {
    let demo = Demo::new();
    let (_project, spec) = prepare_run(&demo);
    let staged = run(&demo, &spec);
    let id = staged["run_id"].as_str().unwrap();
    let intentional = staged["findings"][0]["id"].as_str().unwrap();
    let fix = staged["findings"][1]["id"].as_str().unwrap();
    assert_eq!(staged["role"]["id"], "editorial.stylist");
    assert_eq!(staged["scene"], spec["scene"]);
    assert_eq!(staged["route"], "specialist-mock-v1");
    assert_eq!(
        staged["rejected_findings"],
        json!([
            {"index": 2, "reason":"quote_outside_selection"}, {"index": 4, "reason":"ambiguous_quote"}
        ])
    );
    assert_eq!(staged["pending_findings"], json!([intentional, fix]));
    let support = &staged["findings"][1]["source"];
    let offset = SOURCE.find(FIX).unwrap();
    assert_eq!(
        support["byte_range"],
        json!({"start":offset,"end":offset+FIX.len()})
    );
    assert_eq!(
        support["revision_id"],
        spec["scene"]["source"]["revision_id"]
    );
    assert_eq!(
        support["revision_sha256"],
        spec["scene"]["source"]["sha256"]
    );
    assert_eq!(demo.json(&["specialist", "list"]), json!([id]));

    let keep = decide(&demo, id, intentional, "intentional");
    assert_eq!(decide(&demo, id, intentional, "intentional"), keep);
    let mut equivalent = spec.clone();
    equivalent["budget"]["input_cap"] = json!(7000);
    let reopened = run(&demo, &equivalent);
    assert_eq!(reopened["run_id"], id);
    assert_eq!(reopened["review_sha256"], staged["review_sha256"]);
    assert_eq!(reopened["findings"], staged["findings"]);
    assert_eq!(reopened["pending_findings"], json!([fix]));
    assert_eq!(reopened["decisions"], json!([keep]));
    let replacement = demo._directory.path().join("replacement.md");
    fs::write(&replacement, "🐦").unwrap();
    assert!(
        failed(&demo, &proposal(id, intentional, &keep, &replacement))
            .contains("acceptance receipt")
    );

    let defer = decide(&demo, id, fix, "defer");
    let approve = decide(&demo, id, fix, "accept");
    assert_eq!(approve["previous"], defer["id"]);
    let propose = proposal(id, fix, &approve, &replacement);
    let repair = demo.json(&propose);
    assert_eq!(demo.json(&propose), repair);
    assert_eq!(
        repair["proposal"]["review"]["base_revision_id"],
        support["revision_id"]
    );
    assert_eq!(repair["proposal"]["review"]["hunks"][0]["before"], FIX);
    assert_eq!(repair["proposal"]["review"]["hunks"][0]["after"], "🐦");
    let path = demo.project.join("manuscript/dialogue.md");
    assert_eq!(fs::read(&path).unwrap(), SOURCE.as_bytes());
    let args = apply(id, &repair);
    assert!(!demo.run(&args[..args.len() - 1]).status.success());
    let dismiss = decide(&demo, id, fix, "dismiss");
    assert_eq!(dismiss["previous"], approve["id"]);
    assert!(failed(&demo, &args).contains("acceptance receipt"));
    let renewed = decide(&demo, id, fix, "accept");
    let replacement = demo.json(&proposal(id, fix, &renewed, &replacement));
    let apply = apply(id, &replacement);
    let mut wrong_result = apply;
    let wrong = ContentHash::of(b"wrong result");
    wrong_result[6] = wrong.as_str();
    assert!(failed(&demo, &wrong_result).contains("result digest"));
    assert_eq!(fs::read(&path).unwrap(), SOURCE.as_bytes());
    let applied = demo.json(&apply);
    assert_eq!(demo.json(&apply), applied);
    assert_eq!(
        fs::read(path).unwrap(),
        SOURCE.replace(FIX, "🐦").as_bytes()
    );
    let report = demo.json(&["specialist", "show", id]);
    assert_eq!(report["current"], false);
    assert_eq!(report["findings"], staged["findings"]);
    assert_eq!(
        report["decisions"],
        json!([keep, defer, approve, dismiss, renewed])
    );
    assert_eq!(report["repairs"], json!([repair, replacement]));
    assert!(!demo.project.join("bible/knowledge.json").exists());
    assert!(!demo.project.join(".narrative/usage").exists());
    assert_eq!(
        fs::read(demo.project.join(".narrative/specialist-runs/.gitignore")).unwrap(),
        b"*\n!.gitignore\n"
    );
}

#[test]
fn layout_only_successor_preserves_history_and_blocks_old_decisions_and_repairs() {
    let demo = Demo::new();
    let (project, spec) = prepare_run(&demo);
    let before = run(&demo, &spec);
    let id = before["run_id"].as_str().unwrap();
    let intentional = before["findings"][0]["id"].as_str().unwrap();
    let fix = before["findings"][1]["id"].as_str().unwrap();
    decide(&demo, id, intentional, "intentional");
    let approve = decide(&demo, id, fix, "accept");
    let replacement = demo._directory.path().join("replacement.md");
    fs::write(&replacement, "🐦").unwrap();
    let propose = proposal(id, fix, &approve, &replacement);
    let repair = demo.json(&propose);
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(revision.scenes[0].blocks[2].id),
        )
        .unwrap();
    let current = project.canon_scene(1, 1).unwrap();
    assert_ne!(current.source.revision_id, revision.id);
    assert_eq!(current.source.sha256, revision.sha256);
    assert!(
        failed(
            &demo,
            &[
                "specialist",
                "decide",
                id,
                "--finding",
                intentional,
                "--disposition",
                "dismiss"
            ]
        )
        .contains("historical")
    );
    assert!(failed(&demo, &propose).contains("historical"));
    assert!(failed(&demo, &apply(id, &repair)).contains("historical"));
    let history = demo.json(&["specialist", "show", id]);
    assert_eq!(history["current"], false);
    assert_eq!(history["findings"], before["findings"]);
    assert_eq!(history["decisions"].as_array().unwrap().len(), 2);
    assert_eq!(history["repairs"], json!([repair]));
    assert_eq!(
        fs::read(demo.project.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
    let mut successor = spec;
    successor["scene"] = json!(current);
    let fresh = run(&demo, &successor);
    assert_ne!(fresh["run_id"], id);
    assert_ne!(fresh["findings"][0]["id"], intentional);
    assert_eq!(fresh["decisions"], json!([]));
}

fn prepare_run(demo: &Demo) -> (Project, Value) {
    let (project, mut spec) = setup(demo);
    spec["intent"] = json!([decision(
        demo,
        &project,
        "Keep deliberate repetition.",
        "author_only",
        true,
        json!({"kind":"book"}),
        json!([])
    )]);
    (project, spec)
}

fn run(demo: &Demo, spec: &Value) -> Value {
    let path = demo._directory.path().join("stylist.json");
    save(&path, spec);
    let packet = demo.json(&[&preview(&path)[..], &["--allow-intent"]].concat());
    let fixture = demo._directory.path().join("stylist-reply.json");
    save(
        &fixture,
        &json!({"schema_version":1,"findings":[
            {"quote":INTENTIONAL,"comment":"Consider cutting the repetition."},
            {"quote":"HIDDEN_LATER_SCENE","comment":"This lies outside the selection."},
            {"quote":FIX,"comment":"Consider a different finishing image."},
            {"quote":"e","comment":"This quote is ambiguous."}
        ]}),
    );
    let request = packet["request_sha256"].as_str().unwrap();
    let args = [
        "specialist",
        "run-mock",
        "--role",
        "editorial.stylist",
        "--spec",
        path.to_str().unwrap(),
        "--allow-intent",
        "--approve-request",
        request,
        "--reply",
        fixture.to_str().unwrap(),
    ];
    let mut wrong = args;
    let bad_digest = ContentHash::of(b"wrong request");
    wrong[8] = bad_digest.as_str();
    assert!(failed(demo, &wrong).contains("approve the exact request"));
    demo.json(&args)
}

fn decide(demo: &Demo, run: &str, finding: &str, disposition: &str) -> Value {
    demo.json(&[
        "specialist",
        "decide",
        run,
        "--finding",
        finding,
        "--disposition",
        disposition,
        "--actor",
        "Fixture author",
        "--reason",
        "I reviewed the exact passage.",
    ])
}

fn proposal<'a>(
    run: &'a str,
    finding: &'a str,
    receipt: &'a Value,
    from: &'a Path,
) -> [&'a str; 9] {
    [
        "specialist",
        "propose-repair",
        run,
        "--finding",
        finding,
        "--decision",
        receipt["id"].as_str().unwrap(),
        "--from",
        from.to_str().unwrap(),
    ]
}

fn apply<'a>(run: &'a str, repair: &'a Value) -> [&'a str; 8] {
    [
        "specialist",
        "apply-repair",
        run,
        "--repair",
        repair["id"].as_str().unwrap(),
        "--result",
        repair["proposal"]["review"]["result_sha256"]
            .as_str()
            .unwrap(),
        "--accept",
    ]
}
