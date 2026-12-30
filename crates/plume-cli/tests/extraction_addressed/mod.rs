use super::{Demo, McpClient, Value, fs, json};
use narrative_core::ContentHash;

const SOURCE: &str =
    "\u{feff}Maëlle attend. Maëlle entend le signal. 🦊\r\n\r\n***\r\n\r\nPRIVATE_LATER_SCENE\r\n";

#[test]
fn addressed_mock_checkpoints_valid_candidates_and_reports_partial_coverage() {
    let demo = Demo::new();
    import(&demo);
    let plan = demo.json(&["extract", "generate", "--output-cap", "10000"]);
    let (run, scene, request) = pins(&plan);
    let packet = demo.json(&[
        "extract",
        "prepare",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--output-cap",
        "10000",
    ]);
    assert_eq!(packet["request_sha256"], request);
    let block = &packet["request"]["blocks"][0];
    let text = block["text"].as_str().unwrap();
    let exact = "Maëlle";
    let start = text.rfind(exact).unwrap();
    let end = start + exact.len();
    let anchor = json!({"block":1, "start":start, "end":end});
    let valid = claim(&anchor);
    let mut broken_utf8 = valid.clone();
    broken_utf8["evidence"][0]["anchor"]["end"] = json!(start + "Ma".len() + 1);
    let mut outside_scene = valid.clone();
    outside_scene["evidence"][0]["anchor"]["block"] = json!(2);
    let mut invented_identity = valid.clone();
    invented_identity["finding"]["object"] = json!({"kind":"entity","identity":{"kind":"linked","target":{"kind":"local","candidate_id":"10000000-0000-4000-8000-000000000001"}}});
    let mut forged = valid.clone();
    forged["visibility"] = json!({"kind":"disclosed"});
    let duplicated_field = format!(
        "{{\"epistemic_status\":\"plan\",{}",
        &valid.to_string()[1..]
    );
    let raw = format!(
        "{{ \"schema_version\": 2,\r\n\"candidates\": [ {forged}, {broken_utf8}, {valid}, {outside_scene}, {invented_identity}, {valid}, {duplicated_field} ]\r\n}}\r\n"
    );
    let file = demo._directory.path().join("addressed.json");
    fs::write(&file, raw.as_bytes()).unwrap();
    let stage = stage_args(run, scene, request, file.to_str().unwrap());
    let staged = demo.json(&stage);
    assert_eq!(staged["billing_mode"], "offline_fixture");
    assert_eq!(staged["status"], "pending_author_review");
    assert_eq!(demo.json(&stage), staged);
    let coverage = demo.json(&["extract", "coverage", run]);
    assert_eq!(coverage["coverage"][0]["status"], "partial");
    assert_eq!(coverage["coverage"][1]["status"], "unscanned");
    assert_eq!(coverage["estimate"]["runnable_scenes"], 1);
    assert_eq!(
        coverage["coverage"][0]["rejected_records"],
        json!([
            {"record":1,"reason":"invalid_schema"},
            {"record":2,"reason":"invalid_evidence"},
            {"record":4,"reason":"invalid_evidence"},
            {"record":5,"reason":"invalid_evidence"},
            {"record":6,"reason":"duplicate"},
            {"record":7,"reason":"invalid_schema"}
        ])
    );
    let pending = coverage["coverage"][0]["pending_reviews"]
        .as_array()
        .unwrap();
    assert_eq!(pending.len(), 1);
    let candidate = pending[0]["sha256"].as_str().unwrap();
    let opened = demo.json(&["extract", "candidate", run, candidate]);
    assert_eq!(opened["review_status"], "pending");
    assert_eq!(opened["evidence"][0]["text"], exact);
    let support = &opened["candidate"]["supports"][0];
    assert_eq!(support["attribution"]["kind"], "unknown");
    assert_eq!(
        support["span_sha256"],
        json!(ContentHash::of(exact.as_bytes()))
    );
    let base = block["source"]["byte_range"]["start"].as_u64().unwrap() as usize;
    assert_eq!(
        support["source"]["byte_range"],
        json!({"start":base + start,"end":base + end})
    );
    assert_eq!(
        support["source"]["revision_id"],
        block["source"]["revision_id"]
    );
    assert_eq!(
        support["source"]["revision_sha256"],
        block["source"]["revision_sha256"]
    );
    assert_eq!(opened["candidate"]["visibility"], json!({"kind":"unknown"}));
    assert_eq!(
        opened["candidate"]["finding"]["subject"],
        json!({"kind":"unknown"})
    );
    let key = staged["dependency_fingerprint"].as_str().unwrap();
    let cache = demo
        .project
        .join(format!(".narrative/extraction/cache/{key}.json"));
    let saved: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    assert_eq!(saved["artifact"]["addressed_reply"]["raw_json"], raw);
    assert_eq!(
        demo.json(&[
            "extract",
            "status",
            "--chapter",
            "1",
            "--scene",
            "1",
            "--previous",
            key
        ])["progress"]["status"],
        "partial"
    );
    assert_eq!(demo.json(&["extract", "review", "history", run]), json!([]));

    let mut mcp = McpClient::start(
        &demo,
        &[
            "mcp",
            "serve-extraction",
            "--run",
            run,
            "--scene",
            scene,
            "--request",
            request,
        ],
    );
    mcp.initialize();
    let status = mcp.tool("get_extraction_coverage", json!({}));
    assert_eq!(status["structuredContent"]["status"], "partial");
    assert!(!status.to_string().contains("raw_json"));
    assert!(!status.to_string().contains("PRIVATE_LATER_SCENE"));
    assert!(mcp.finish().status.success());

    // A changed reply must not silently replace the accepted checkpoint.
    fs::write(&file, format!("{raw}\r\n")).unwrap();
    assert!(!demo.run(&stage).status.success());
    assert_eq!(demo.json(&["extract", "coverage", run]), coverage);

    let spec = demo._directory.path().join("review.json");
    fs::write(
        &spec,
        json!({"schema_version":1,"author":"Fixture author","actions":[
            {"candidate_sha256":candidate,"disposition":{"kind":"approve"}}
        ]})
        .to_string(),
    )
    .unwrap();
    let spec = spec.to_str().unwrap();
    let review = demo.json(&["extract", "review", "preview", run, "--spec", spec]);
    demo.success(&[
        "extract",
        "review",
        "apply",
        run,
        "--spec",
        spec,
        "--approve",
        review["approval_sha256"].as_str().unwrap(),
    ]);
    let reviewed = demo.json(&["extract", "coverage", run]);
    assert_eq!(reviewed["coverage"][0]["status"], "partial");
    assert_eq!(reviewed["coverage"][0]["pending_reviews"], json!([]));
    assert_eq!(
        reviewed["coverage"][0]["rejected_records"],
        coverage["coverage"][0]["rejected_records"]
    );
    let resumed = demo.json(&[
        "extract",
        "bootstrap",
        "run-mock",
        run,
        "--approve",
        plan["plan_sha256"].as_str().unwrap(),
        "--max-scenes",
        "1",
    ]);
    assert_eq!(resumed["coverage"][0], reviewed["coverage"][0]);
    assert_eq!(resumed["coverage"][1]["status"], "completed");
    let manuscript = demo.project.join("manuscript/addressed.md");
    assert_eq!(fs::read(&manuscript).unwrap(), SOURCE.as_bytes());
    assert!(!demo.project.join("bible/knowledge.json").exists());
    fs::write(manuscript, SOURCE.replace("signal", "vent")).unwrap();
    demo.success(&["index"]);
    assert!(!demo.run(&stage).status.success());
    assert_eq!(
        demo.json(&["extract", "coverage", run])["coverage"][0]["status"],
        "stale"
    );
    let historical = demo.json(&["extract", "candidate", run, candidate]);
    assert_eq!(historical["evidence"][0]["text"], exact);
}

#[test]
fn addressed_mock_rejects_bad_envelopes_and_caps_before_publication() {
    let demo = Demo::new();
    import(&demo);
    let plan = demo.json(&["extract", "generate", "--output-cap", "600"]);
    let (run, scene, request) = pins(&plan);
    let reply = demo._directory.path().join("reply.json");
    let stage = stage_args(run, scene, request, reply.to_str().unwrap());
    let too_many = json!({"schema_version":2,"candidates": vec![Value::Null; 65]}).to_string();
    let too_large = format!(
        "{{\"schema_version\":2,\"candidates\":[]}}{}",
        " ".repeat(601)
    );
    for (bad, expected) in [
        ("{", "cannot decode"),
        (r#"{"schema_version":1,"candidates":[]}"#, "cannot decode"),
        (&too_many, "64 candidate records"),
        (&too_large, "output units"),
    ] {
        fs::write(&reply, bad).unwrap();
        let output = demo.run(&stage);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
        assert_eq!(
            demo.json(&["extract", "coverage", run])["coverage"][0]["status"],
            "unscanned"
        );
    }
    assert!(!demo.project.join(".narrative/extraction/cache").exists());
    fs::write(&reply, r#"{"schema_version":2,"candidates":[]}"#).unwrap();
    demo.success(&stage);
    assert_eq!(
        demo.json(&["extract", "coverage", run])["coverage"][0]["status"],
        "completed"
    );
}

fn import(demo: &Demo) {
    let input = demo._directory.path().join("addressed.md");
    fs::write(&input, SOURCE).unwrap();
    demo.success(&["import", input.to_str().unwrap()]);
}

fn pins(plan: &Value) -> (&str, &str, &str) {
    let unit = &plan["plan"]["units"][0];
    (
        plan["plan"]["id"].as_str().unwrap(),
        unit["scene"]["scene_id"].as_str().unwrap(),
        unit["request_sha256"].as_str().unwrap(),
    )
}

fn stage_args<'a>(run: &'a str, scene: &'a str, request: &'a str, reply: &'a str) -> [&'a str; 10] {
    [
        "extract",
        "bootstrap",
        "stage-addressed-mock",
        run,
        "--scene",
        scene,
        "--request",
        request,
        "--reply",
        reply,
    ]
}

fn claim(anchor: &Value) -> Value {
    json!({
        "finding": {"kind":"claim","category":"characters_and_mentions","subject":anchor,
            "predicate":"presence","object":{"kind":"boolean","value":true},"negated":false},
        "epistemic_status":"observation","story_time":{"kind":"unknown"},
        "evidence":[{"anchor":anchor,"attribution":{"kind":"unknown"}}]
    })
}
