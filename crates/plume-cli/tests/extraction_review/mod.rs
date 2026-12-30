use super::{Demo, McpClient, Value, fs, json};
use narrative_project::Project;

const SOURCE: &str = "\u{feff}Maëlle attend.\r\n\r\nUn prisme bleu brille. 🦊\r\n\r\nLa lumière pourrait venir du quai.\r\n\r\nLe carnet reste fermé.\r\n";

#[test]
fn extraction_review_checks_and_records_exact_grouped_dispositions() {
    let demo = Demo::new();
    import(&demo, SOURCE);
    let scoped = demo.json(&["extract", "generate", "--chapter", "1"]);
    assert_eq!(scoped["plan"]["units"].as_array().unwrap().len(), 1);
    let id = scoped["plan"]["id"].as_str().unwrap();
    let scene = scoped["plan"]["units"][0]["scene"]["scene_id"]
        .as_str()
        .unwrap();
    let file = demo._directory.path().join("replies.json");
    fs::write(
        &file,
        json!({scene: {"schema_version":1,"candidates":[
            claim(1, "Maëlle attend.", "action", "attend"),
            claim(2, "Un prisme bleu brille. 🦊", "artefact", "brille"),
            claim(3, "La lumière pourrait venir du quai.", "possible_origin", "quai"),
            claim(4, "Le carnet reste fermé.", "state", "fermé")
        ]}})
        .to_string(),
    )
    .unwrap();
    demo.success(&[
        "extract",
        "bootstrap",
        "run-mock",
        id,
        "--approve",
        scoped["plan_sha256"].as_str().unwrap(),
        "--replies",
        file.to_str().unwrap(),
    ]);
    let report = demo.json(&["extract", "reconcile", id]);
    let find = |name| {
        report["reconciliation"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["label"] == name)
            .unwrap()["members"][0]["candidate"]["sha256"]
            .as_str()
            .unwrap()
    };
    let artefact = find("artefact");
    let candidate = demo.json(&["extract", "candidate", id, artefact]);
    assert_eq!(
        candidate["evidence"][0]["text"],
        "Un prisme bleu brille. 🦊"
    );
    assert_eq!(candidate["evidence"][0]["block_number"], 2);
    assert_eq!(candidate["review_status"], "pending");
    let spec_file = demo._directory.path().join("review.json");
    let spec = json!({"schema_version":1,"author":"Fixture author","actions":[
        {"candidate_sha256":find("action"),"disposition":{"kind":"approve"}},
        {"candidate_sha256":artefact,"reason":"Record the observed colour.",
            "disposition":{"kind":"edit_and_approve","replacement":claim(2,"Un prisme bleu","colour","bleu")}},
        {"candidate_sha256":find("possible_origin"),"reason":"Leave the origin open.","disposition":{"kind":"reject"}},
        {"candidate_sha256":find("state"),"disposition":{"kind":"defer"}}
    ]});
    let preview_args = [
        "extract",
        "review",
        "preview",
        id,
        "--spec",
        spec_file.to_str().unwrap(),
    ];
    let mut invalid = spec.clone();
    invalid["actions"][3]["candidate_sha256"] = json!("0".repeat(64));
    fs::write(&spec_file, invalid.to_string()).unwrap();
    assert!(!demo.run(&preview_args).status.success());
    assert_eq!(demo.json(&["extract", "review", "history", id]), json!([]));
    fs::write(&spec_file, spec.to_string()).unwrap();
    let preview = demo.json(&preview_args);
    assert_eq!(
        preview["changes"][1]["before"]["candidate"]["finding"]["predicate"],
        "artefact"
    );
    assert_eq!(
        preview["changes"][1]["after"]["edited"]["finding"]["predicate"],
        "colour"
    );
    assert_eq!(
        preview["changes"][1]["replacement_evidence"][0]["text"],
        "Un prisme bleu"
    );
    let apply = [
        "extract",
        "review",
        "apply",
        id,
        "--spec",
        spec_file.to_str().unwrap(),
        "--approve",
        preview["approval_sha256"].as_str().unwrap(),
    ];
    invalid = spec.clone();
    invalid["actions"][3]["reason"] = json!("Changed after preview.");
    fs::write(&spec_file, invalid.to_string()).unwrap();
    assert!(!demo.run(&apply).status.success());
    fs::write(&spec_file, spec.to_string()).unwrap();
    let receipt = demo.json(&apply);
    assert_eq!(
        receipt["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["approved", "edited_and_approved", "rejected", "deferred"]
    );
    assert_eq!(demo.json(&apply), receipt);
    assert_eq!(
        demo.json(&["extract", "review", "history", id]),
        json!([receipt])
    );
    let edited = demo.json(&["extract", "candidate", id, artefact]);
    assert_eq!(edited["review_status"], "edited_and_approved");
    assert_eq!(edited["approved_edit"]["finding"]["predicate"], "colour");
    assert_eq!(
        edited["approved_edit_evidence"][0]["text"],
        "Un prisme bleu"
    );
    assert_eq!(
        demo.json(&["extract", "coverage", id])["coverage"][0]["pending_reviews"],
        json!([])
    );
    assert_eq!(
        demo.json(&["extract", "validate", id])["verified_supports"],
        5
    );

    fs::write(
        &spec_file,
        json!({"schema_version":1,"author":"Fixture author","actions":[
            {"candidate_sha256":find("state"),"disposition":{"kind":"approve"}}
        ]})
        .to_string(),
    )
    .unwrap();
    let pending = demo.json(&preview_args);
    let path = demo.project.join("manuscript/review.md");
    let updated = SOURCE.replace("fermé", "ouvert");
    assert_eq!(fs::read(&path).unwrap(), SOURCE.as_bytes());
    fs::write(&path, &updated).unwrap();
    demo.success(&["index"]);
    assert!(
        !demo
            .run(&[
                "extract",
                "review",
                "apply",
                id,
                "--spec",
                spec_file.to_str().unwrap(),
                "--approve",
                pending["approval_sha256"].as_str().unwrap()
            ])
            .status
            .success()
    );
    let successor = demo.json(&["extract", "update", id]);
    let new_id = successor["plan"]["id"].as_str().unwrap();
    let historical = demo.json(&["extract", "candidate", new_id, artefact]);
    assert_eq!(historical["current"], false);
    assert_eq!(
        historical["approved_edit_evidence"],
        edited["approved_edit_evidence"]
    );
    assert_eq!(
        demo.json(&["extract", "validate", new_id])["historical_candidates"],
        4
    );
    assert_eq!(fs::read(&path).unwrap(), updated.as_bytes());
    assert!(
        Project::open(&demo.project)
            .unwrap()
            .canon_records()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn mcp_extraction_limits_reads_and_only_stages_exact_scene_candidates() {
    let demo = Demo::new();
    let source = format!(
        "Maëlle attend. {}\n\nLe quai se vide. {}\n\n***\n\nPRIVATE_LATER_SCENE\n",
        "Silence. ".repeat(20),
        "Pas un souffle. ".repeat(11)
    );
    import(&demo, &source);
    let plan = demo.json(&["extract", "generate"]);
    let id = plan["plan"]["id"].as_str().unwrap();
    let unit = &plan["plan"]["units"][0];
    let scene = unit["scene"]["scene_id"].as_str().unwrap();
    let sha = unit["request_sha256"].as_str().unwrap();
    let args = [
        "mcp",
        "serve-extraction",
        "--run",
        id,
        "--scene",
        scene,
        "--request",
        sha,
        "--budget",
        "1550",
    ];
    let mut read = McpClient::start(&demo, &args);
    assert_eq!(read.initialize().as_array().unwrap().len(), 2);
    assert!(
        read.call(
            "tools/call",
            json!({"name":"submit_extraction_candidates","arguments":{}})
        )
        .get("error")
        .is_some()
    );
    let first = read.tool("prepare_extraction", json!({}));
    let data = &first["structuredContent"];
    assert!(serde_json::to_vec(data).unwrap().len() <= 1550, "{first}");
    assert!(
        data["blocks"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Maëlle attend.")
    );
    let cursor = data["next_cursor"].as_u64().unwrap();
    let tail =
        read.tool("prepare_extraction", json!({"cursor":cursor}))["structuredContent"].clone();
    assert!(
        tail["blocks"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Le quai se vide.")
    );
    assert!(tail["next_cursor"].is_null());
    assert!(
        !json!([first, tail])
            .to_string()
            .contains("PRIVATE_LATER_SCENE")
    );
    let coverage = read.tool("get_extraction_coverage", json!({}))["structuredContent"].clone();
    assert_eq!(coverage["status"], "unscanned");
    assert!(coverage["blocks"][0].get("text").is_none());
    assert_eq!(
        read.tool("prepare_extraction", json!({"cursor":100}))["isError"],
        true
    );
    assert!(read.finish().status.success());

    let mut submit = McpClient::start(&demo, &[args.as_slice(), &["--allow-submit"]].concat());
    assert_eq!(submit.initialize().as_array().unwrap().len(), 3);
    let valid = json!({"request_sha256":sha,"reply":{"schema_version":1,"candidates":[claim(1,"Maëlle attend.","witness","attend")]}});
    let mut out_of_scope = valid.clone();
    out_of_scope["reply"]["candidates"][0]["evidence"][0]["anchor"]["quote"] =
        json!("PRIVATE_LATER_SCENE");
    assert_eq!(
        submit.tool("submit_extraction_candidates", out_of_scope)["isError"],
        true
    );
    let mut too_small = valid.clone();
    too_small["max_bytes"] = json!(1);
    assert_eq!(
        submit.tool("submit_extraction_candidates", too_small)["isError"],
        true
    );
    assert_eq!(
        demo.json(&["extract", "coverage", id])["coverage"][0]["status"],
        "unscanned"
    );
    let accepted =
        submit.tool("submit_extraction_candidates", valid.clone())["structuredContent"].clone();
    assert_eq!(accepted["status"], "pending_author_review");
    assert_eq!(accepted["billing_mode"], "external_unknown");
    assert_eq!(
        submit.tool("submit_extraction_candidates", valid)["structuredContent"],
        accepted
    );
    let local = demo.json(&["extract", "coverage", id]);
    assert_eq!(local["coverage"][0]["status"], "completed");
    assert_eq!(
        local["coverage"][0]["dependency_fingerprint"],
        accepted["dependency_fingerprint"]
    );
    assert_eq!(
        local["coverage"][0]["pending_reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(local["coverage"][1]["status"], "unscanned");
    let path = demo.project.join("manuscript/review.md");
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    fs::write(&path, source.replace("attend", "part")).unwrap();
    demo.success(&["index"]);
    assert_eq!(
        submit.tool("get_extraction_coverage", json!({}))["isError"],
        true
    );
    let finished = submit.finish();
    assert!(finished.status.success());
    let log = String::from_utf8_lossy(&finished.stderr);
    assert!(log.contains("external_unknown"));
    assert!(!log.contains("PRIVATE_LATER_SCENE"));
    assert!(
        Project::open(&demo.project)
            .unwrap()
            .canon_records()
            .unwrap()
            .is_empty()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

fn import(demo: &Demo, text: &str) {
    let file = demo._directory.path().join("review.md");
    fs::write(&file, text).unwrap();
    demo.success(&["import", file.to_str().unwrap()]);
}

fn claim(block: usize, quote: &str, predicate: &str, text: &str) -> Value {
    json!({"finding":{"kind":"claim","category":"objects_and_resources","predicate":predicate,
        "object":{"kind":"text","text":text},"negated":false},
        "epistemic_status":"observation","story_time":{"kind":"unknown"},
        "evidence":[{"anchor":{"block":block,"quote":quote},"attribution":{"kind":"narrator"}}]})
}
