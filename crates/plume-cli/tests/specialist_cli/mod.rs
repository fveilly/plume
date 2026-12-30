use super::{Demo, Value, fs, json};
use narrative_core::ContentHash;
use narrative_project::{Project, SceneLayoutEdit};
use std::path::Path;

const ROLE: &[u8] = include_bytes!("../../../../fixtures/specialists/stylist.json");
const SOURCE: &str = "\u{feff}Maëlle attend près de l'horloge.\r\n\r\n— Encore, encore. 🦊\r\n\r\nUne autre réplique.\r\n\r\n***\r\n\r\nHIDDEN_LATER_SCENE\r\n";
const SELECTION: &str = "— Encore, encore. 🦊\r\n";

mod workflow;

#[test]
fn mcp_specialist_pins_one_review_and_only_stages_evidence_linked_findings() {
    let demo = Demo::new();
    let (project, mut spec) = setup(&demo);
    spec["intent"] = json!([decision(
        &demo,
        &project,
        "Keep dialogue sparse.",
        "reader_visible",
        true,
        json!({"kind": "book"}),
        json!([])
    )]);
    decision(
        &demo,
        &project,
        "PRIVATE_INTENT",
        "author_only",
        true,
        json!({"kind": "book"}),
        json!([]),
    );
    spec["audience"] = json!("reader");
    let path = demo._directory.path().join("mcp-specialist.json");
    save(&path, &spec);
    fs::write(demo.project.join("STYLE.md"), "PRIVATE_STYLE").unwrap();
    let packet = demo.json(&[&preview(&path)[..], &["--allow-intent"]].concat());
    let request = packet["request_sha256"].as_str().unwrap();
    let mut args = vec![
        "mcp",
        "serve-specialist",
        "--role",
        "editorial.stylist",
        "--spec",
        path.to_str().unwrap(),
        "--approve-request",
        request,
        "--allow-intent",
    ];
    let mut wrong = args.clone();
    let wrong_digest = ContentHash::of(b"wrong packet");
    wrong[7] = wrong_digest.as_str();
    assert!(failed(&demo, &wrong).contains("specialist preview changed"));
    let submit = json!({"request_sha256": request, "reply": {"schema_version": 1,
        "findings": [{"quote": "🦊", "comment": "Review this beat."}]}});
    let mut read = super::McpClient::start(&demo, &args);
    let tools = read.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 2);
    assert_eq!(tools[0]["name"], "list_specialists");
    assert_eq!(tools[1]["name"], "prepare_specialist_review");
    assert_eq!(
        read.call(
            "tools/call",
            json!({"name": "submit_editorial_findings", "arguments": submit})
        )["error"]["code"],
        -32602
    );
    let catalog = read.tool("list_specialists", json!({}));
    assert_eq!(
        catalog["structuredContent"]["roles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        catalog["structuredContent"]["roles"][0]["binding"],
        packet["request"]["role"]
    );
    assert_eq!(
        read.tool("prepare_specialist_review", json!({"max_bytes": 64}))["isError"],
        true
    );
    let response = read.tool("prepare_specialist_review", json!({}));
    assert_eq!(response["structuredContent"], packet);
    let text = response.to_string();
    assert!(text.contains("Keep dialogue sparse."));
    for hidden in [
        "PRIVATE_STYLE",
        "PRIVATE_INTENT",
        "PRIVATE_RATIONALE",
        "HIDDEN_LATER_SCENE",
        "Une autre réplique.",
    ] {
        assert!(!text.contains(hidden), "{hidden}");
    }
    assert!(read.finish().status.success());

    args.push("--allow-submit");
    let mut mcp = super::McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 3);
    assert_eq!(tools[2]["name"], "submit_editorial_findings");
    for tool in [
        "get_scene",
        "apply_patch",
        "approve_findings",
        "run_specialist",
    ] {
        assert_eq!(
            mcp.call("tools/call", json!({"name": tool}))["error"]["code"],
            -32602
        );
    }
    let mut bad = submit.clone();
    bad["reply"]["findings"][0]["quote"] = json!("re");
    assert_eq!(mcp.tool("submit_editorial_findings", bad)["isError"], true);
    let mut bad = submit.clone();
    bad["reply"]["findings"][0]["quote"] = json!("Une autre réplique.");
    assert_eq!(mcp.tool("submit_editorial_findings", bad)["isError"], true);
    let mut bad = submit.clone();
    bad["reply"]["findings"][0]["disposition"] = json!("accept");
    assert_eq!(mcp.tool("submit_editorial_findings", bad)["isError"], true);
    let mut bad = submit.clone();
    bad["max_bytes"] = json!(64);
    assert_eq!(mcp.tool("submit_editorial_findings", bad)["isError"], true);
    assert_eq!(demo.json(&["specialist", "list"]), json!([]));

    let receipt =
        mcp.tool("submit_editorial_findings", submit.clone())["structuredContent"].clone();
    assert_eq!(receipt["billing_mode"], "external_unknown");
    assert!(receipt["usage"].is_null());
    assert_eq!(
        mcp.tool("submit_editorial_findings", submit.clone())["structuredContent"],
        receipt
    );
    let run = receipt["run_id"].as_str().unwrap();
    let review = demo.json(&["specialist", "show", run]);
    assert_eq!(review["route"], "specialist-external-mcp-v1");
    assert_eq!(
        review["pending_findings"],
        json!([review["findings"][0]["id"]])
    );
    assert_eq!(review["decisions"], json!([]));
    assert_eq!(review["findings"][0]["finding"]["quote"], "🦊");
    let start = SOURCE.find('🦊').unwrap();
    assert_eq!(
        review["findings"][0]["source"]["byte_range"],
        json!({"start": start, "end": start + '🦊'.len_utf8()})
    );
    assert_eq!(
        review["findings"][0]["source"]["revision_id"],
        spec["scene"]["source"]["revision_id"]
    );

    let role = demo.project.join("specialists/editorial.stylist.json");
    let mut changed_role = ROLE.to_vec();
    changed_role.push(b'\n');
    fs::write(&role, changed_role).unwrap();
    assert_eq!(
        mcp.tool("prepare_specialist_review", json!({}))["isError"],
        true
    );
    fs::write(role, ROLE).unwrap();
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(revision.scenes[0].blocks[2].id),
        )
        .unwrap();
    let successor = project.canon_scene(1, 1).unwrap();
    assert_ne!(successor.source.revision_id, revision.id);
    assert_eq!(successor.source.sha256, revision.sha256);
    assert_eq!(
        mcp.tool("submit_editorial_findings", submit)["isError"],
        true
    );
    assert_eq!(mcp.tool("list_specialists", json!({}))["isError"], true);
    assert_eq!(demo.json(&["specialist", "show", run])["current"], false);
    assert_eq!(
        fs::read(demo.project.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
    let finished = mcp.finish();
    assert!(finished.status.success());
    let audit = String::from_utf8(finished.stderr).unwrap();
    assert!(audit.contains("result_sha256") && audit.contains("external_unknown"));
    assert!(!audit.contains("Review this beat.") && !audit.contains("PRIVATE_STYLE"));
}

#[test]
fn stylist_preview_pins_prose_intent_and_role_and_enforces_both_caps() {
    let demo = Demo::new();
    let (project, mut spec) = setup(&demo);
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    spec["intent"] = json!([decision(
        &demo,
        &project,
        "Keep the repeated words deliberate.",
        "author_only",
        true,
        json!({"kind":"book"}),
        json!([])
    )]);
    let example = revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    spec["voice_examples"] = json!([example]);
    let styling = "Keep the dialogue sparse.\r\n";
    fs::write(demo.project.join("STYLE.md"), styling).unwrap();
    let path = demo._directory.path().join("preview.json");
    save(&path, &spec);
    let args = preview(&path);
    assert!(failed(&demo, &args).contains("outside the effective grant"));
    let allowed = [
        &args[..],
        &["--allow-intent", "--allow-style", "--allow-prose-context"],
    ]
    .concat();
    let packet = demo.json(&allowed);
    assert_eq!(packet["dry_run"], true);
    assert_eq!(
        packet["request"]["role"]["sha256"],
        json!(ContentHash::of(ROLE))
    );
    assert_eq!(packet["request"]["scene"], spec["scene"]);
    assert_eq!(packet["request"]["range"], spec["selection"]);
    assert_eq!(
        packet["request"]["effective_permissions"],
        json!([
            "read_authorized_scope",
            "read_style",
            "read_approved_intent",
            "read_authorized_prose_context",
            "report_finding"
        ])
    );
    let context = packet["request"]["context"].as_array().unwrap();
    assert_eq!(context.len(), 4);
    assert_eq!(context[0]["items"][0]["text"], SELECTION);
    assert_eq!(
        context[1]["items"][0]["provenance"]["reference"],
        spec["intent"][0]
    );
    assert_eq!(
        context[1]["items"][0]["text"],
        "Keep the repeated words deliberate.\nLet silence stand."
    );
    assert_eq!(
        context[2]["items"][0]["provenance"]["sha256"],
        json!(ContentHash::of(styling.as_bytes()))
    );
    assert_eq!(
        context[3]["items"][0]["provenance"]["reference"],
        json!(example)
    );
    assert_eq!(
        packet["omitted"],
        json!([{"source":"neighbor_blocks","reason":"role_exclusion"}])
    );
    assert_eq!(demo.json(&allowed), packet);
    assert!(!packet.to_string().contains("PRIVATE_RATIONALE"));
    assert!(!packet.to_string().contains("HIDDEN_LATER_SCENE"));

    let bytes = serde_json::to_vec(&packet["request"]).unwrap().len();
    assert_eq!(packet["estimate"]["input_tokens"], bytes);
    assert_eq!(packet["input_cap"], 5000);
    fs::write(demo.project.join("STYLE.md"), "OPTIONAL_STYLE ".repeat(900)).unwrap();
    spec["budget"]["input_cap"] = json!(bytes);
    save(&path, &spec);
    let bounded = demo.json(&allowed);
    assert!(has_omission(&bounded, "applicable_style", "budget_limit"));
    assert!(!bounded.to_string().contains("OPTIONAL_STYLE"));
    spec["budget"]["input_cap"] = json!(10);
    save(&path, &spec);
    assert!(failed(&demo, &allowed).contains("cap is 10"));
    spec["budget"]["output_reserve"] = json!(1501);
    save(&path, &spec);
    assert!(failed(&demo, &allowed).contains("within the role limit"));
    assert_eq!(
        fs::read(demo.project.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn stylist_preview_refuses_unapproved_or_hidden_context_and_stale_scope() {
    let demo = Demo::new();
    let (project, mut spec) = setup(&demo);
    spec["audience"] = json!("reader");
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let future = revision.source_ref(chapter.chapter().document_id, &revision.scenes[1].blocks[0]);
    let past = revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    let book = json!({"kind":"book"});
    let locale = json!({"kind":"locale","locale":"en-GB"});
    let visible = decision(
        &demo,
        &project,
        "Visible editorial intent",
        "reader_visible",
        true,
        book.clone(),
        json!([past]),
    );
    let hidden = decision(
        &demo,
        &project,
        "SECRET_INTENT",
        "author_only",
        true,
        book.clone(),
        json!([]),
    );
    let planned = decision(
        &demo,
        &project,
        "SECRET_PLANNED",
        "planned",
        true,
        book.clone(),
        json!([]),
    );
    let later = decision(
        &demo,
        &project,
        "SECRET_SUPPORTED_LATER",
        "reader_visible",
        true,
        book.clone(),
        json!([future]),
    );
    let pending = decision(
        &demo,
        &project,
        "SECRET_PROPOSAL",
        "reader_visible",
        false,
        book,
        json!([]),
    );
    let wrong_locale = decision(
        &demo,
        &project,
        "SECRET_WRONG_LOCALE",
        "reader_visible",
        true,
        locale,
        json!([]),
    );
    let mut wrong_hash = visible.clone();
    wrong_hash["revision"]["sha256"] = json!(ContentHash::of(b"wrong revision hash"));
    let path = demo._directory.path().join("reader.json");
    let args = preview(&path);
    let allowed = [
        &args[..],
        &["--allow-intent", "--allow-style", "--allow-prose-context"],
    ]
    .concat();
    fs::write(demo.project.join("STYLE.md"), "SECRET_STYLE").unwrap();
    for (denied, diagnostic) in [
        (hidden, "AudienceExcluded"),
        (planned, "AudienceExcluded"),
        (later, "AudienceExcluded"),
        (pending, "Unavailable"),
        (wrong_locale, "Unavailable"),
        (wrong_hash, "Unavailable"),
    ] {
        spec["intent"] = json!([visible, denied]);
        save(&path, &spec);
        let error = failed(&demo, &allowed);
        assert!(error.contains(diagnostic), "{error}");
        assert!(!error.contains("SECRET_"));
    }
    spec["intent"] = json!([visible]);
    spec["voice_examples"] = json!([future]);
    save(&path, &spec);
    let reader = demo.json(&allowed);
    assert!(reader.to_string().contains("Visible editorial intent"));
    assert!(has_omission(
        &reader,
        "applicable_style",
        "audience_excluded"
    ));
    assert!(has_omission(&reader, "voice_examples", "unavailable"));
    assert!(!reader.to_string().contains("SECRET_"));
    assert!(!reader.to_string().contains("HIDDEN_LATER_SCENE"));

    let mut invalid_scope = spec.clone();
    invalid_scope["selection"]["start"] = json!(SOURCE.find("🦊").unwrap() + 1);
    save(&path, &invalid_scope);
    assert!(failed(&demo, &allowed).contains("nonempty selection or scene"));
    save(&path, &spec);
    project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(revision.scenes[0].blocks[2].id),
        )
        .unwrap();
    let current = project.canon_scene(1, 1).unwrap();
    assert_eq!(current.source.sha256, revision.sha256);
    assert_ne!(current.source.revision_id, revision.id);
    assert!(failed(&demo, &allowed).contains("revision is stale"));
}

fn setup(demo: &Demo) -> (Project, Value) {
    let input = demo._directory.path().join("dialogue.md");
    fs::write(&input, SOURCE).unwrap();
    demo.success(&["import", input.to_str().unwrap()]);
    let roles = demo.project.join("specialists");
    fs::create_dir(&roles).unwrap();
    fs::write(roles.join("editorial.stylist.json"), ROLE).unwrap();
    let project = Project::open(&demo.project).unwrap();
    let start = SOURCE.find(SELECTION).unwrap();
    let spec = json!({"schema_version":1,"project_id":project.config().project_id,
        "task":"review_selection","audience":"author","scene":project.canon_scene(1, 1).unwrap(),
        "selection":{"start":start,"end":start+SELECTION.len()},
        "instruction":"Check the dialogue rhythm.","budget":{"input_cap":8000,"context_window":9000,"output_reserve":500}});
    (project, spec)
}

fn decision(
    demo: &Demo,
    project: &Project,
    text: &str,
    visibility: &str,
    approved: bool,
    scope: Value,
    evidence: Value,
) -> Value {
    let path = demo._directory.path().join("intent.json");
    save(
        &path,
        &json!({"schema_version":1,"scope":scope,"decision":text,"rationale":"PRIVATE_RATIONALE",
        "visibility":visibility,"constraints":["Let silence stand."],"evidence":evidence}),
    );
    let mut result = project
        .propose_decision(&path, None, "Fixture author")
        .unwrap();
    if approved {
        result = project
            .approve_decision(
                result.summary.id,
                &result.version.revision,
                "Fixture author",
            )
            .unwrap();
    }
    json!({"id":result.summary.id,"revision":result.version.revision})
}

fn preview(spec: &Path) -> [&str; 7] {
    [
        "context",
        "specialist",
        "--role",
        "editorial.stylist",
        "--spec",
        spec.to_str().unwrap(),
        "--dry-run",
    ]
}

fn failed(demo: &Demo, args: &[&str]) -> String {
    let output = demo.run(args);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}

fn has_omission(packet: &Value, source: &str, reason: &str) -> bool {
    packet["omitted"]
        .as_array()
        .unwrap()
        .contains(&json!({"source":source,"reason":reason}))
}

fn save(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
