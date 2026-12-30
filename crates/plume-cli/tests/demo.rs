use serde_json::{Value, json};
mod extraction_addressed;
mod extraction_bootstrap;
mod extraction_refactor;
mod extraction_review;
mod knowledge_cli;
mod post_edit_approval;
mod refactoring_locales;
mod reviewed_bible_acceptance;
mod specialist_cli;
mod target_authoring_acceptance;
mod translation_facts;
mod translation_roles;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Demo {
    _directory: tempfile::TempDir,
    project: PathBuf,
}

#[test]
fn authoring_session_refines_compares_and_undoes_an_exact_unsaved_selection() {
    let demo = Demo::new();
    let selected = "Attends, Mae\u{308}lle 🦊";
    let source =
        format!("\u{feff}# Gare\r\n\r\n« {selected} », dit Zoë.\r\n\r\nIl ne bouge pas.\r\n");
    let unsaved = source.replace("Il ne bouge pas.", "Sous la pluie, il ne bouge pas.");
    let (pin, original) = session_pin(&demo, &source, &unsaved, selected);
    let spec = demo._directory.path().join("session.json");
    let mut options = session_options(&pin);
    options["constraints"] = json!([
        "Keep the French guillemets.",
        "Preserve the following line."
    ]);
    options["target_read_sha256"] = Value::Null;
    fs::write(&spec, options.to_string()).unwrap();
    let start = ["author", "start", "--spec", spec.to_str().unwrap()];
    assert!(!demo.run(&start).status.success());
    options["target_read_sha256"] = pin["scope_sha256"].clone();
    options["references"] = json!(["@selection"]);
    fs::write(&spec, options.to_string()).unwrap();
    let view = demo.json(&start);
    let id = view["session"]["id"].as_str().unwrap();
    let first = session_stage(&demo, id, "draft", None, "Patiente, Mae\u{308}lle 🦊");
    let second = session_stage(
        &demo,
        id,
        "refine",
        Some("Make the voice quieter."),
        "Tout doux, Mae\u{308}lle 🦊",
    );
    let third = session_stage(
        &demo,
        id,
        "refine",
        Some("Keep it short."),
        "Doucement, Mae\u{308}lle 🦊",
    );
    assert_eq!(second["proposal"]["parents"][0], first["reference"]);
    assert_eq!(third["proposal"]["parents"][0], second["reference"]);
    assert_eq!(third["diff"]["hunks"][0]["before"], selected);
    let sibling = session_stage(&demo, id, "regenerate", None, "REJECTED_SIBLING");
    assert_eq!(sibling["proposal"]["parents"], third["proposal"]["parents"]);
    let rejected = sibling["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "reject", id, rejected]);
    assert!(
        !demo
            .run(&["author", "select", id, rejected])
            .status
            .success()
    );
    let chosen = third["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "select", id, chosen]);
    let preview = demo.json(&["author", "preview", id, "--mode", "manual"]);
    assert_eq!(preview["base"], third["reference"]);
    let serialized = serde_json::to_string(&preview).unwrap();
    assert!(serialized.contains("Keep the French guillemets."));
    assert!(serialized.contains("Doucement, Mae"));
    assert!(!serialized.contains("REJECTED_SIBLING"));
    let refined = session_stage(&demo, id, "manual", None, "Chut, Mae\u{308}lle 🦊");
    assert_eq!(refined["proposal"]["parents"][0], third["reference"]);
    let choice = refined["reference"]["sha256"].as_str().unwrap();
    let result_hash = refined["diff"]["result_sha256"].as_str().unwrap();
    let path = demo.project.join("manuscript/dialogue.md");
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    let buffer_file = demo._directory.path().join("buffer.json");
    let mut drift = original.clone();
    drift["text"] = json!(format!("{unsaved}Une frappe de plus."));
    fs::write(&buffer_file, drift.to_string()).unwrap();
    let apply = [
        "author",
        "apply",
        id,
        "--proposal",
        choice,
        "--result",
        result_hash,
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ];
    assert!(!demo.run(&apply).status.success());
    drift = original.clone();
    drift["saved"]["document_id"] = json!(uuid::Uuid::new_v4());
    fs::write(&buffer_file, drift.to_string()).unwrap();
    assert!(!demo.run(&apply).status.success());
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    fs::write(&buffer_file, original.to_string()).unwrap();
    let applied = demo.json(&apply);
    assert_eq!(demo.json(&apply), applied);
    let accepted = unsaved.replace(selected, "Chut, Mae\u{308}lle 🦊");
    assert_eq!(fs::read(&path).unwrap(), accepted.as_bytes());
    let reopened = demo.json(&["author", "inspect", id]);
    assert_eq!(
        reopened["session"]["reviews"][0]["disposition"]["status"],
        "rejected"
    );
    assert_eq!(
        reopened["session"]["working_revision"]["revision_id"],
        applied["revision_id"]
    );
    assert_eq!(reopened["candidates"].as_array().unwrap().len(), 5);
    let clean = json!({
        "saved": reopened["session"]["working_revision"],
        "scene_id": null, "text": accepted,
    });
    fs::write(&buffer_file, clean.to_string()).unwrap();
    demo.success(&[
        "author",
        "undo",
        id,
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ]);
    assert_eq!(fs::read(path).unwrap(), unsaved.as_bytes());
    assert!(demo.json(&["author", "inspect", id])["undone_revision"].is_object());
}

#[test]
fn authoring_caret_reads_only_explicit_current_references() {
    let demo = Demo::new();
    let source = "Elle attend.\n\nLa lampe s’allume.\n";
    let (pin, original) = session_pin(&demo, source, source, "");
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let decision_file = demo._directory.path().join("decision.json");
    let public = approve_authoring_decision(
        &project,
        &decision_file,
        "reader_visible",
        "The harbor lamp is green.",
    );
    let private =
        approve_authoring_decision(&project, &decision_file, "author_only", "PRIVATE_DECISION");
    let entity_file = demo._directory.path().join("entity.md");
    let approve_entity = |name| {
        fs::write(&entity_file, format!(
            "+++\nschema_version=1\nkind='character'\nname='{name}'\naliases=['Camille']\n+++\n\nPRIVATE_ENTITY_BODY"
        )).unwrap();
        let candidate = project.propose_entity(&entity_file, None).unwrap();
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    };
    let entity = approve_entity("Camille Rive");
    approve_entity("Camille Vau");
    let mut options = session_options(&pin);
    let spec = demo._directory.path().join("session.json");
    let start = ["author", "start", "--spec", spec.to_str().unwrap()];
    for (token, error) in [
        (format!("@decision:{}", private.summary.id), "unavailable"),
        ("@character:Camille".into(), "ambiguous"),
        ("@scene".into(), "unavailable"),
    ] {
        options["references"] = json!([token]);
        fs::write(&spec, options.to_string()).unwrap();
        let output = demo.run(&start);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(error));
    }
    let scene = project.canon_scene(1, 1).unwrap();
    options["read_scope"] = json!({"scenes":[scene],"cutoff":scene,"audience":{"kind":"reader"},"story_time":null,"references":[]});
    options["references"] = json!([
        format!("@decision:{}", public.summary.id),
        format!("@character-id:{}", entity.id),
        "@scene"
    ]);
    fs::write(&spec, options.to_string()).unwrap();
    let view = demo.json(&start);
    let id = view["session"]["id"].as_str().unwrap();
    let preview = demo.json(&["author", "preview", id]);
    assert_eq!(preview["context"]["request"]["profile"], "continue");
    let wire = serde_json::to_string(&preview).unwrap();
    assert!(wire.contains("The harbor lamp is green."));
    assert!(!wire.contains("PRIVATE_"));
    let constraints = demo._directory.path().join("constraints.json");
    fs::write(
        &constraints,
        json!(["Keep both following sentences."]).to_string(),
    )
    .unwrap();
    demo.success(&[
        "author",
        "constraints",
        id,
        "--from",
        constraints.to_str().unwrap(),
    ]);
    let reply = demo._directory.path().join("replacement.md");
    let insertion = "Un pas résonne. ";
    fs::write(&reply, insertion).unwrap();
    assert!(
        !demo
            .run(&[
                "author",
                "stage",
                id,
                "--from",
                reply.to_str().unwrap(),
                "--approve",
                preview["approval_sha256"].as_str().unwrap()
            ])
            .status
            .success()
    );
    let draft = session_stage(&demo, id, "draft", None, insertion);
    let buffer = demo._directory.path().join("buffer.json");
    fs::write(&buffer, original.to_string()).unwrap();
    let apply = |id: &str, draft: &Value| {
        demo.run(&[
            "author",
            "apply",
            id,
            "--proposal",
            draft["reference"]["sha256"].as_str().unwrap(),
            "--result",
            draft["diff"]["result_sha256"].as_str().unwrap(),
            "--buffer",
            buffer.to_str().unwrap(),
            "--accept",
        ])
    };
    fs::write(&decision_file, json!({
        "schema_version": 1, "scope": {"kind":"book"},
        "visibility": "reader_visible", "decision": "The harbor lamp is blue.", "rationale": "PRIVATE_RATIONALE",
    }).to_string()).unwrap();
    let successor = project
        .propose_decision(
            &decision_file,
            Some((public.summary.id, Some(public.version.revision))),
            "Fixture author",
        )
        .unwrap();
    project
        .approve_decision(
            successor.summary.id,
            &successor.version.revision,
            "Fixture author",
        )
        .unwrap();
    let stale = apply(id, &draft);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("approved revision changed"));
    assert_eq!(
        fs::read(demo.project.join("manuscript/dialogue.md")).unwrap(),
        source.as_bytes()
    );
    let fresh = demo.json(&start);
    let id = fresh["session"]["id"].as_str().unwrap();
    let draft = session_stage(&demo, id, "draft", None, insertion);
    let applied = apply(id, &draft);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/dialogue.md")).unwrap(),
        format!("{insertion}{source}").as_bytes()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

fn approve_authoring_decision(
    project: &narrative_project::Project,
    file: &Path,
    visibility: &str,
    text: &str,
) -> narrative_project::Decision {
    fs::write(
        file,
        json!({
            "schema_version": 1, "scope": {"kind":"book"},
            "visibility": visibility, "decision": text, "rationale": "PRIVATE_RATIONALE",
        })
        .to_string(),
    )
    .unwrap();
    let draft = project
        .propose_decision(file, None, "Fixture author")
        .unwrap();
    project
        .approve_decision(draft.summary.id, &draft.version.revision, "Fixture author")
        .unwrap()
}

fn session_pin(demo: &Demo, source: &str, working: &str, selected: &str) -> (Value, Value) {
    let path = demo._directory.path().join("dialogue.md");
    fs::write(&path, source).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    pin_working_selection(demo, working, selected)
}

fn pin_working_selection(demo: &Demo, working: &str, selected: &str) -> (Value, Value) {
    let file = demo._directory.path().join("working.md");
    fs::write(&file, working).unwrap();
    let editor = working.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let selected = selected
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let offset = editor.find(&selected).unwrap();
    let start = editor[..offset].encode_utf16().count();
    let end = start + selected.encode_utf16().count();
    let pin = demo.json(&[
        "patch",
        "pin-range",
        "--chapter",
        "1",
        "--start-utf16",
        &start.to_string(),
        "--end-utf16",
        &end.to_string(),
        "--buffer",
        file.to_str().unwrap(),
    ]);
    let buffer =
        json!({"saved":pin["scope"]["target"]["base"]["saved"],"scene_id":null,"text":working});
    (pin, buffer)
}

fn session_options(pin: &Value) -> Value {
    json!({
        "scope": pin["scope_sha256"], "target_read_sha256": pin["scope_sha256"],
        "instruction": "Preserve the surrounding manuscript.",
        "budget": {"input_cap":6000,"context_window":8192,"output_reserve":1024},
    })
}

fn session_stage(
    demo: &Demo,
    id: &str,
    mode: &str,
    instruction: Option<&str>,
    text: &str,
) -> Value {
    let mut preview = vec!["author", "preview", id, "--mode", mode];
    if let Some(instruction) = instruction {
        preview.extend(["--instruction", instruction]);
    }
    let packet = demo.json(&preview);
    let input = demo._directory.path().join("replacement.md");
    fs::write(&input, text).unwrap();
    preview[1] = "stage";
    preview.extend([
        "--approve",
        packet["approval_sha256"].as_str().unwrap(),
        "--from",
        input.to_str().unwrap(),
    ]);
    demo.json(&preview)["candidates"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone()
}

#[test]
fn direct_generation_stages_a_chapter_and_a_scene_with_exact_acceptance() {
    let demo = Demo::new();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/authoring/direct-generation.json"
    ))
    .unwrap();
    let chapter_text = fixture["draft_text"].as_str().unwrap();
    let grant = demo.json(&["create", "chapter", "--file-name", "light.md", "--first"]);
    let plan = prepare_generation(&demo, &grant, None);
    let id = plan["id"].as_str().unwrap();
    let approval = preview_generation(&demo, id);
    let first = demo.json(&["generate", "preview", id]);
    assert_eq!(first["max_new_output_units"], 160);
    let wire = json!({
        "context": first["context"]["request"],
        "inherited_rules": first["inherited_rules"],
        "preceding_draft_excerpt": first["preceding_draft_excerpt"],
        "incomplete_draft_excerpt": first["incomplete_draft_excerpt"],
    });
    assert_eq!(
        first["input_units"],
        serde_json::to_vec(&wire).unwrap().len()
    );
    let too_large = generation_events(&demo, &[json!({"event": "delta", "text": "a".repeat(161)})]);
    let failed = demo.run(&[
        "generate",
        "run-mock",
        id,
        "--approve",
        &approval,
        "--from",
        too_large.to_str().unwrap(),
    ]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("approved output reserve"));
    let incomplete = demo.json(&["generate", "inspect", id]);
    assert_eq!(
        incomplete["checkpoint"]["stages"][0]["progress"]["status"],
        "incomplete"
    );
    assert!(incomplete["staged"][0].is_null());
    assert_eq!(incomplete["checkpoint"]["remaining_tokens"], 300);
    assert!(!demo.run(&["generate", "review", id]).status.success());

    let split = chapter_text.find("Maëlle").unwrap();
    let partial = generation_events(
        &demo,
        &[json!({"event": "delta", "text": &chapter_text[..split]})],
    );
    let resumed = demo.json(&[
        "generate",
        "run-mock",
        id,
        "--approve",
        &preview_generation(&demo, id),
        "--from",
        partial.to_str().unwrap(),
    ]);
    assert_eq!(
        resumed["checkpoint"]["stages"][0]["progress"]["status"],
        "incomplete"
    );
    assert_eq!(resumed["staged"][0], &chapter_text[..split]);
    assert!(resumed["active_run"].is_null());
    assert!(!demo.project.join("manuscript/light.md").exists());
    let complete = finish_generation(&demo, id, &chapter_text[split..]);
    assert_eq!(complete["staged"][0], chapter_text);
    assert_eq!(
        complete["checkpoint"]["remaining_tokens"],
        300 - chapter_text.len()
    );
    let (review, applied) = accept_generation(&demo, id, true);
    let repeat = demo.json(&[
        "generate",
        "apply",
        id,
        "--proposal",
        review["proposal_sha256"].as_str().unwrap(),
        "--accept",
    ]);
    assert_eq!(repeat, applied);
    let path = demo.project.join("manuscript/light.md");
    assert_eq!(fs::read(path).unwrap(), chapter_text.as_bytes());
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let first_scene = &chapter["revisions"][0]["scenes"][0];
    let scene_grant = demo.json(&[
        "create",
        "scene",
        "--document",
        chapter["document_id"].as_str().unwrap(),
        "--revision",
        applied["revision_id"].as_str().unwrap(),
        "--sha256",
        applied["revision_sha256"].as_str().unwrap(),
        "--after",
        first_scene["id"].as_str().unwrap(),
    ]);
    let plan = prepare_generation(&demo, &scene_grant, None);
    let scene_session = plan["id"].as_str().unwrap();
    finish_generation(&demo, scene_session, "La lampe s’éteint.\n");
    let (_, scene) = accept_generation(&demo, scene_session, false);
    assert_eq!(
        scene["scene_id"],
        scene_grant["scope"]["target"]["scene_id"]
    );
    let plan = demo.json(&[
        "generate",
        "reextract",
        scene_session,
        "--proposal",
        scene["proposal_sha256"].as_str().unwrap(),
    ]);
    let units = plan["plan"]["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0]["scene"]["scene_id"], scene["scene_id"]);
    assert_eq!(
        fs::read(demo.project.join("manuscript/light.md")).unwrap(),
        format!("{chapter_text}\n***\n\nLa lampe s’éteint.\n").as_bytes()
    );
    let original = demo.project.join(format!(
        ".narrative/snapshots/{}.md",
        applied["revision_sha256"].as_str().unwrap()
    ));
    assert_eq!(fs::read(original).unwrap(), chapter_text.as_bytes());
}

#[test]
fn plan_first_generation_cancels_scene_three_and_resumes_without_regenerating_accepted_scenes() {
    let demo = Demo::new();
    let grant = demo.json(&["create", "chapter", "--file-name", "volley.md", "--first"]);
    let plan = prepare_generation(
        &demo,
        &grant,
        Some(&["Watch the lamp.", "Wait for the ferry.", "Read its signal."]),
    );
    let id = plan["id"].as_str().unwrap();
    let original_style = demo.project.join("STYLE.md");
    let first = "Maëlle regarde la lampe.\r\n";
    let second = "Le ferry tarde.\r\n";
    finish_generation(&demo, id, first);
    accept_generation(&demo, id, false);
    let after_first = demo.json(&["generate", "preview", id]);
    assert_eq!(after_first["stage"], 2);
    assert_eq!(after_first["preceding_draft_excerpt"], first);
    finish_generation(&demo, id, second);
    accept_generation(&demo, id, false);
    let manus = demo.project.join("manuscript/volley.md");
    let accepted_prefix = fs::read(&manus).unwrap();
    let previous = demo.json(&["generate", "inspect", id]);
    let approval = preview_generation(&demo, id);
    let mut child = Command::new(env!("CARGO_BIN_EXE_plume"))
        .arg("--project")
        .arg(&demo.project)
        .args([
            "generate",
            "run-mock",
            id,
            "--approve",
            &approval,
            "--from",
            "-",
        ])
        .env_remove("OPENAI_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let third_start = "Il approche ";
    writeln!(
        &mut input,
        "{}",
        json!({"event":"delta", "text":third_start})
    )
    .unwrap();
    input.flush().unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let current = demo.json(&["generate", "inspect", id]);
        if current["staged"][2] == third_start {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stream checkpoint did not appear before EOF"
        );
        thread::sleep(Duration::from_millis(25));
    }
    let canceled = demo.json(&["generate", "cancel", id]);
    assert!(canceled["active_run"].is_null());
    assert_eq!(
        canceled["checkpoint"]["stages"][2]["progress"]["status"],
        "incomplete"
    );
    assert_eq!(canceled["accepted"], previous["accepted"]);
    assert_eq!(
        canceled["checkpoint"]["stages"][0],
        previous["checkpoint"]["stages"][0]
    );
    assert_eq!(
        canceled["checkpoint"]["stages"][1],
        previous["checkpoint"]["stages"][1]
    );
    assert_eq!(fs::read(&manus).unwrap(), accepted_prefix);
    let preview = demo.json(&["generate", "preview", id]);
    assert_ne!(preview["approval_sha256"], approval);
    assert_eq!(preview["incomplete_draft_excerpt"], third_start);
    let tail = generation_events(
        &demo,
        &[
            json!({"event":"delta", "text":"sans bruit.\r\n"}),
            json!({"event":"complete"}),
        ],
    );
    let run = |hash| {
        [
            "generate",
            "run-mock",
            id,
            "--approve",
            hash,
            "--from",
            tail.to_str().unwrap(),
        ]
    };
    assert!(!demo.run(&run(&approval)).status.success());
    fs::write(&original_style, "Changed rules.\n").unwrap();
    assert!(
        !demo
            .run(&run(preview["approval_sha256"].as_str().unwrap()))
            .status
            .success()
    );
    assert_eq!(fs::read(&manus).unwrap(), accepted_prefix);
    fs::write(&original_style, "Gardez la voix du texte.\n").unwrap();
    let completed = demo.json(&run(preview["approval_sha256"].as_str().unwrap()));
    assert_eq!(completed["staged"][2], "Il approche sans bruit.\r\n");
    assert_eq!(completed["accepted"], canceled["accepted"]);

    writeln!(&mut input, "{}", json!({"event":"delta", "text":" LATE"})).unwrap();
    drop(input);
    let old = child.wait_with_output().unwrap();
    assert!(
        old.status.success(),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );
    assert_eq!(
        demo.json(&["generate", "inspect", id])["staged"],
        completed["staged"]
    );
    let review = demo.json(&["generate", "review", id]);
    let proposal = review["proposal_sha256"].as_str().unwrap();
    fs::write(&original_style, "Changed before acceptance.\n").unwrap();
    assert!(
        !demo
            .run(&["generate", "apply", id, "--proposal", proposal, "--accept"])
            .status
            .success()
    );
    assert_eq!(fs::read(&manus).unwrap(), accepted_prefix);
    fs::write(&original_style, "Gardez la voix du texte.\n").unwrap();
    let applied = demo.json(&["create", "apply", proposal, "--accept"]);
    // The creation journal can already be committed when generation reopens.
    assert_eq!(
        demo.json(&["generate", "apply", id, "--proposal", proposal, "--accept"]),
        applied
    );
    let current = demo.json(&["generate", "inspect", id]);
    assert_eq!(current["accepted"].as_array().unwrap().len(), 3);
    assert_eq!(
        current["checkpoint"]["remaining_tokens"],
        300 - first.len() - second.len() - "Il approche sans bruit.\r\n".len()
    );
    let manuscript = fs::read(manus).unwrap();
    assert!(manuscript.starts_with(&accepted_prefix));
    assert!(manuscript.ends_with("Il approche sans bruit.\r\n".as_bytes()));
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn plan_first_generation_assembles_only_complete_scenes_for_whole_chapter_review() {
    let demo = Demo::new();
    let grant = demo.json(&[
        "create",
        "chapter",
        "--file-name",
        "assembled.md",
        "--first",
    ]);
    let plan = prepare_generation(
        &demo,
        &grant,
        Some(&["Watch the lamp.", "Wait for the ferry."]),
    );
    let id = plan["id"].as_str().unwrap();
    finish_generation(&demo, id, "La lampe s’allume.");
    assert!(
        !demo
            .run(&["generate", "review", id, "--whole-chapter"])
            .status
            .success()
    );
    let invalid = "A stray scene.\n\n***\n\nA second stray scene.";
    let stream = generation_events(
        &demo,
        &[
            json!({"event": "delta", "text": invalid}),
            json!({"event": "complete"}),
        ],
    );
    let failed = demo.run(&[
        "generate",
        "run-mock",
        id,
        "--approve",
        &preview_generation(&demo, id),
        "--from",
        stream.to_str().unwrap(),
    ]);
    assert!(!failed.status.success());
    let blocked = demo.json(&["generate", "inspect", id]);
    assert_eq!(blocked["staged"][1], invalid);
    let reset = demo.json(&["generate", "restart", id]);
    assert_eq!(reset["staged"][0], blocked["staged"][0]);
    assert!(reset["staged"][1].is_null());
    assert_eq!(
        reset["checkpoint"]["remaining_tokens"],
        blocked["checkpoint"]["remaining_tokens"]
    );
    finish_generation(&demo, id, "Le ferry arrive.");
    let (review, applied) = accept_generation(&demo, id, true);
    assert_eq!(
        review["inserted_text"],
        "La lampe s’allume.\n\n***\n\nLe ferry arrive."
    );
    let view = demo.json(&["generate", "inspect", id]);
    let stages = view["checkpoint"]["stages"].as_array().unwrap();
    for stage in stages {
        assert_eq!(
            stage["progress"]["accepted_revision"]["revision_id"],
            applied["revision_id"]
        );
    }
    let manifest = demo.json(&["inspect", "--json"]);
    let revisions = manifest["chapters"][0]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0]["scenes"].as_array().unwrap().len(), 2);
}

fn prepare_generation(demo: &Demo, grant: &Value, scenes: Option<&[&str]>) -> Value {
    let brief = demo._directory.path().join("brief.md");
    fs::write(&brief, "Maëlle regarde la lampe.").unwrap();
    fs::write(demo.project.join("STYLE.md"), "Gardez la voix du texte.\n").unwrap();
    let mut args = vec![
        "generate",
        "prepare",
        "--grant",
        grant["grant_sha256"].as_str().unwrap(),
        "--brief",
        brief.to_str().unwrap(),
        "--output-cap",
        "160",
        "--total-output",
        "300",
    ];
    let outline = demo._directory.path().join("outline.json");
    if let Some(scenes) = scenes {
        let entries: Vec<_> = scenes
            .iter()
            .map(|brief| json!({"brief": brief, "target_words": 40}))
            .collect();
        fs::write(&outline, serde_json::to_vec(&entries).unwrap()).unwrap();
        args.extend([
            "--strategy",
            "plan-first",
            "--outline",
            outline.to_str().unwrap(),
        ]);
    }
    demo.json(&args)
}

fn preview_generation(demo: &Demo, id: &str) -> String {
    demo.json(&["generate", "preview", id])["approval_sha256"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn generation_events(demo: &Demo, events: &[Value]) -> PathBuf {
    let path = demo._directory.path().join("draft.jsonl");
    let mut file = fs::File::create(&path).unwrap();
    for event in events {
        writeln!(&mut file, "{event}").unwrap();
    }
    path
}

fn finish_generation(demo: &Demo, id: &str, text: &str) -> Value {
    let stream = generation_events(
        demo,
        &[
            json!({"event":"delta", "text":text}),
            json!({"event":"complete"}),
        ],
    );
    demo.json(&[
        "generate",
        "run-mock",
        id,
        "--approve",
        &preview_generation(demo, id),
        "--from",
        stream.to_str().unwrap(),
    ])
}

fn accept_generation(demo: &Demo, id: &str, whole_chapter: bool) -> (Value, Value) {
    let mut args = vec!["generate", "review", id];
    if whole_chapter {
        args.push("--whole-chapter");
    }
    let review = demo.json(&args);
    let applied = demo.json(&[
        "generate",
        "apply",
        id,
        "--proposal",
        review["proposal_sha256"].as_str().unwrap(),
        "--accept",
    ]);
    (review, applied)
}

#[test]
fn offline_authoring_acceptance_preserves_exact_drafts_and_updates_dependent_work() {
    let demo = Demo::new();
    let project = narrative_project::Project::open(&demo.project).unwrap();
    assert!(project.manifest().unwrap().chapters.is_empty());
    assert!(project.extraction_catalog().unwrap().is_empty());
    assert!(project.canon_records().unwrap().is_empty());
    let original = generate_acceptance_chapter(&demo);
    assert!(!demo.project.join(".narrative/extraction").exists());

    let independent_source = demo._directory.path().join("anchorage.md");
    fs::write(&independent_source, "Le veilleur ferme la porte.\r\n").unwrap();
    demo.success(&["import", independent_source.to_str().unwrap()]);
    let before = project.chapter(1).unwrap();
    verify_acceptance_scene_permissions(&demo, &project, &before);
    let record_path = demo._directory.path().join("canon.json");
    let evidence = before.revision().source_ref(
        before.chapter().document_id,
        &before.revision().scenes[0].blocks[0],
    );
    let independent_chapter = project.chapter(2).unwrap();
    let independent_evidence = independent_chapter.revision().source_ref(
        independent_chapter.chapter().document_id,
        &independent_chapter.revision().scenes[0].blocks[0],
    );
    let canon = json!({
        "schema_version":1,
        "entry":{"kind":"event","state":"occurred","title":"PRIVATE_QUAY_REVELATION"},
        "authority":"manuscript","evidence":[evidence,independent_evidence],"visibility":{"kind":"author_only"}
    });
    fs::write(&record_path, canon.to_string()).unwrap();
    let pending = project.propose_canon(&record_path, None, "Author").unwrap();
    let active = project
        .review_canon(pending.id, &pending.revision, "Author", true)
        .unwrap();
    fs::write(&record_path, json!({"schema_version":1,
        "entry":{"kind":"event","state":"occurred","title":"The watchman closes the door"},
        "authority":"manuscript","evidence":[independent_evidence],
        "dependencies":[{"relation":"depends_on","target":{"kind":"record","record_id":active.id,"revision":active.revision},"evidence":independent_evidence}]
    }).to_string()).unwrap();
    let pending = project.propose_canon(&record_path, None, "Author").unwrap();
    let downstream = project
        .review_canon(pending.id, &pending.revision, "Author", true)
        .unwrap();
    let authority = json!(project.canon_records().unwrap());

    let track = demo.project.join("translations/en-GB");
    fs::create_dir(&track).unwrap();
    fs::write(
        track.join("track.json"),
        include_str!("../../../fixtures/translation/track.json"),
    )
    .unwrap();
    fs::write(
        track.join("glossary.json"),
        r#"{"schema_version":1,"source_locale":"fr-FR","target_locale":"en-GB","entries":[]}"#,
    )
    .unwrap();
    write_drafting_rules(&track);
    let dependent_target = "‘Wait, Maëlle,’ whispers Zoë.\r\n\n\n***\n\n‘I’ll stay on the quay,’ says Mina.\r\n\n\n***\n\nThe boat moves.\r\n";
    let independent_target = "The watchman shuts the door.\r\n";
    let dependent = approve_blockwise_translation(&demo, &project, 1, dependent_target);
    let independent = approve_blockwise_translation(&demo, &project, 2, independent_target);
    let dependent_path = demo.project.join(dependent["path"].as_str().unwrap());
    let independent_path = demo.project.join(independent["path"].as_str().unwrap());
    let dependent_bytes = fs::read(&dependent_path).unwrap();
    let independent_bytes = fs::read(&independent_path).unwrap();
    let publish = |approval: &Value, name: &str| {
        let output = demo._directory.path().join(name);
        let mut args = pilot_args("publish");
        args.extend([
            output.to_str().unwrap(),
            "--approval",
            approval["sha256"].as_str().unwrap(),
            "--accept",
        ]);
        (demo.run(&args), output)
    };
    let (published, historical_output) = publish(&dependent, "historical.md");
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );

    let affected_result = acceptance_extract(&demo, "1", None);
    let independent_result = acceptance_extract(&demo, "2", None);
    let affected_key = extraction_fingerprint(&affected_result);
    let independent_key = extraction_fingerprint(&independent_result);
    let status = |chapter, key| {
        demo.json(&[
            "extract",
            "status",
            "--chapter",
            chapter,
            "--scene",
            "1",
            "--previous",
            key,
        ])
    };
    let affected_current = status("1", affected_key);
    let independent_current = status("2", independent_key);
    for current in [&affected_current, &independent_current] {
        assert_eq!(current["evidence_pending"], false);
        assert_eq!(current["progress"]["status"], "completed");
    }
    let cache_path = demo
        .project
        .join(format!(".narrative/extraction/cache/{affected_key}.json"));
    let historical_extraction = fs::read(&cache_path).unwrap();

    let replacement = "La lampe est bleue, Mae\u{308}lle 🦊";
    let session = refine_acceptance_dialogue(&demo, &original, replacement);
    assert_eq!(project.load_snapshot(before.revision()).unwrap(), original);
    let impact = demo.json(&["author", "impact", &session]);
    assert_eq!(impact["current"], true);
    assert_eq!(impact["previous_source_approved"], true);
    assert_eq!(impact["source_approved"], false);
    assert_eq!(impact["changed_scenes"].as_array().unwrap().len(), 1);
    assert_eq!(
        impact["changed_scenes"][0]["scene_id"],
        json!(before.revision().scenes[0].id)
    );
    assert!(!impact.to_string().contains("PRIVATE_QUAY_REVELATION"));
    let private = demo.json(&["author", "impact", &session, "--allow-private"]);
    assert_eq!(private["canon"].as_array().unwrap().len(), 1);
    assert_eq!(
        private["canon"][0]["entry"]["title"],
        "PRIVATE_QUAY_REVELATION"
    );
    assert_eq!(private["canon"][0]["affected_sources"][0]["state"], "stale");
    assert_eq!(private["canon"][0]["current_supports"], 1);
    assert_eq!(
        private["dependencies"]["records"][0]["affected"]["node"]["id"],
        json!(downstream.id)
    );
    let plan = demo.json(&["author", "reextract", &session]);
    assert_eq!(plan["plan"]["units"].as_array().unwrap().len(), 1);
    assert_eq!(
        plan["plan"]["units"][0]["scene"],
        impact["changed_scenes"][0]
    );
    let run = plan["plan"]["id"].as_str().unwrap();
    let plan_sha = plan["plan_sha256"].as_str().unwrap();

    let stale = status("1", affected_key);
    assert_eq!(stale["progress"]["status"], "stale");
    assert_eq!(stale["evidence_pending"], true);
    assert_eq!(stale["previous_scene"], affected_current["scene"]);
    assert_eq!(
        stale["scene"]["scene_id"],
        affected_current["scene"]["scene_id"]
    );
    assert_ne!(stale["scene"]["source"], stale["previous_scene"]["source"]);
    assert_eq!(
        stale["progress"]["previous_artifact"],
        affected_current["progress"]["artifact"]
    );
    assert_eq!(status("2", independent_key), independent_current);
    let warm = acceptance_extract(&demo, "2", None);
    assert_eq!(warm["cache_hit"], true);
    assert_eq!(warm["artifact"], independent_result["artifact"]);
    assert_eq!(fs::read(cache_path).unwrap(), historical_extraction);
    assert!(
        !demo
            .run(&[
                "extract",
                "status",
                "--chapter",
                "2",
                "--scene",
                "1",
                "--previous",
                affected_key
            ])
            .status
            .success()
    );

    let reply = json!({"schema_version":1,"candidates":[{
        "finding":{"kind":"claim","category":"objects_and_resources",
            "subject":{"block":1,"quote":"La lampe"},"predicate":"lamp_colour",
            "object":{"kind":"text","text":"bleue"},"negated":false},
        "epistemic_status":"assertion","story_time":{"kind":"unknown"},
        "evidence":[{"anchor":{"block":1,"quote":replacement},"attribution":{"kind":"character","speaker":null}}]
    }]});
    let replies = demo._directory.path().join("post-edit-replies.json");
    fs::write(
        &replies,
        json!({(before.revision().scenes[1].id.to_string()): &reply}).to_string(),
    )
    .unwrap();
    let resume = [
        "extract",
        "bootstrap",
        "run-mock",
        run,
        "--approve",
        plan_sha,
        "--replies",
        replies.to_str().unwrap(),
    ];
    assert!(!demo.run(&resume).status.success());
    fs::write(
        &replies,
        json!({(before.revision().scenes[0].id.to_string()): &reply}).to_string(),
    )
    .unwrap();
    let reextracted = demo.json(&resume);
    assert_eq!(reextracted["coverage"].as_array().unwrap().len(), 1);
    assert_eq!(reextracted["coverage"][0]["status"], "completed");
    let refreshed = acceptance_extract(&demo, "1", Some(reply));
    assert_eq!(refreshed["cache_hit"], true);
    assert_ne!(extraction_fingerprint(&refreshed), affected_key);
    assert_eq!(
        status("1", extraction_fingerprint(&refreshed))["evidence_pending"],
        false
    );
    let proposed = &refreshed["artifact"]["candidates"][0];
    assert_eq!(proposed["finding"]["predicate"], "lamp_colour");
    assert_eq!(
        refreshed["artifact"]["coverage"]["pending_reviews"][0]["id"],
        proposed["id"]
    );
    let support = &proposed["supports"][0];
    assert_eq!(
        support["source"]["revision_id"],
        stale["scene"]["source"]["revision_id"]
    );
    assert_eq!(
        support["span_sha256"],
        narrative_core::ContentHash::of(replacement.as_bytes()).as_str()
    );
    assert_eq!(json!(project.canon_records().unwrap()), authority);
    let candidate = &refreshed["artifact"]["result"]["candidates"][0]["sha256"];
    let spec = demo._directory.path().join("post-edit-review.json");
    fs::write(
        &spec,
        json!({"schema_version":1,"author":"Author","actions":[{
            "candidate_sha256":candidate,"disposition":{"kind":"approve"}
        }]})
        .to_string(),
    )
    .unwrap();
    let review = demo.json(&[
        "extract",
        "review",
        "preview",
        run,
        "--spec",
        spec.to_str().unwrap(),
    ]);
    let receipt_sha = review["approval_sha256"].as_str().unwrap();
    demo.success(&[
        "extract",
        "review",
        "apply",
        run,
        "--spec",
        spec.to_str().unwrap(),
        "--approve",
        receipt_sha,
    ]);
    let mut definition = canon;
    definition["evidence"] = json!([support["source"], independent_evidence]);
    fs::write(&spec, json!({"schema_version":1,"author":"Author","record_id":active.id,"base":active.revision,
        "evidence":[{"candidate_sha256":candidate,"review_sha256":receipt_sha}],"definition":definition}).to_string()).unwrap();
    let successor = demo.json(&[
        "extract",
        "refactor-propose",
        run,
        "--spec",
        spec.to_str().unwrap(),
        "--allow-private",
    ]);
    assert_eq!(successor["status"], "proposed");
    let request = demo._directory.path().join("post-edit-impact.json");
    fs::write(&request, json!({"schema_version":1,"candidates":[{"kind":"canon","record_id":active.id,"revision":successor["revision"]}]}).to_string()).unwrap();
    let preview = demo.json(&[
        "change-impact",
        "preview",
        request.to_str().unwrap(),
        "--allow-private",
    ]);
    assert_eq!(preview["dependent_records"], 1);
    assert!(!preview.to_string().contains("PRIVATE_QUAY_REVELATION"));

    let mut prepare = pilot_args("prepare");
    prepare.extend([
        "--alignment",
        dependent["artifact"]["binding"]["alignment_sha256"]
            .as_str()
            .unwrap(),
    ]);
    let old_alignment = demo.run(&prepare);
    assert!(!old_alignment.status.success());
    assert!(
        String::from_utf8_lossy(&old_alignment.stderr)
            .contains("source or target revision is stale")
    );
    let (denied, output) = publish(&dependent, "denied.md");
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("publication candidate is stale"));
    assert!(!output.exists());
    let (published, output) = publish(&independent, "current.md");
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );
    assert_eq!(fs::read(output).unwrap(), independent_target.as_bytes());
    assert_eq!(
        fs::read(historical_output).unwrap(),
        dependent_target.as_bytes()
    );
    assert_eq!(fs::read(dependent_path).unwrap(), dependent_bytes);
    assert_eq!(fs::read(independent_path).unwrap(), independent_bytes);
    let working = demo.project.join("manuscript/opening.md");
    let newer = fs::read_to_string(&working)
        .unwrap()
        .replace("La barque avance.", "La barque revient.");
    fs::write(working, newer).unwrap();
    demo.success(&["index"]);
    assert_eq!(demo.json(&["author", "impact", &session])["current"], false);
    assert!(
        !demo
            .run(&["author", "reextract", &session])
            .status
            .success()
    );
    assert!(
        !demo
            .run(&["extract", "bootstrap", "refresh", run])
            .status
            .success()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

fn generate_acceptance_chapter(demo: &Demo) -> String {
    let scenes = [
        "\u{feff}« Attends, Mae\u{308}lle 🦊 », souffle Zoë.\r\n",
        "« Je reste au quai », dit Mina.\r\n",
        "La barque avance.\r\n",
    ];
    let grant = demo.json(&["create", "chapter", "--file-name", "opening.md", "--first"]);
    let plan = prepare_generation(
        demo,
        &grant,
        Some(&["Warn Maëlle", "Have Mina stay", "Depart by boat"]),
    );
    let id = plan["id"].as_str().unwrap();
    finish_generation(demo, id, scenes[0]);
    finish_generation(demo, id, scenes[1]);
    let stream = generation_events(demo, &[json!({"event":"delta","text":"La barque "})]);
    let first_approval = preview_generation(demo, id);
    demo.success(&[
        "generate",
        "run-mock",
        id,
        "--approve",
        &first_approval,
        "--from",
        stream.to_str().unwrap(),
    ]);
    let interrupted = demo.json(&["generate", "inspect", id]);
    assert_eq!(
        interrupted["checkpoint"]["stages"][2]["progress"]["status"],
        "incomplete"
    );
    assert_eq!(
        interrupted["staged"],
        json!([scenes[0], scenes[1], "La barque "])
    );
    assert!(
        !demo
            .run(&["generate", "review", id, "--whole-chapter"])
            .status
            .success()
    );
    assert_ne!(preview_generation(demo, id), first_approval);
    let completed = finish_generation(demo, id, "avance.\r\n");
    assert_eq!(completed["staged"], json!(scenes));
    let review = demo.json(&["generate", "review", id, "--whole-chapter"]);
    let proposal = review["proposal_sha256"].as_str().unwrap();
    assert!(
        !demo
            .run(&["generate", "reextract", id, "--proposal", proposal])
            .status
            .success()
    );
    let accepted = demo.json(&["generate", "apply", id, "--proposal", proposal, "--accept"]);
    let impact = demo.json(&["generate", "impact", id, "--proposal", proposal]);
    assert_eq!(impact["changed_scenes"].as_array().unwrap().len(), 3);
    assert_eq!(impact["after"]["revision_id"], accepted["revision_id"]);
    let original = scenes.join("\n\n***\n\n");
    assert_eq!(review["inserted_text"], original);
    assert_eq!(
        demo.json(&[
            "generate",
            "apply",
            id,
            "--proposal",
            review["proposal_sha256"].as_str().unwrap(),
            "--accept"
        ]),
        accepted
    );
    let manifest = demo.json(&["inspect", "--json"]);
    let revisions = manifest["chapters"][0]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0]["scenes"].as_array().unwrap().len(), 3);
    assert_eq!(
        fs::read(demo.project.join("manuscript/opening.md")).unwrap(),
        original.as_bytes()
    );
    original
}

fn refine_acceptance_dialogue(demo: &Demo, original: &str, replacement: &str) -> String {
    let selected = "Attends, Mae\u{308}lle 🦊";
    let (pin, buffer) = pin_working_selection(demo, original, selected);
    let spec = demo._directory.path().join("session.json");
    let mut options = session_options(&pin);
    options["constraints"] = json!(["Keep the French guillemets.", "Preserve Mina's dialogue."]);
    fs::write(&spec, options.to_string()).unwrap();
    let view = demo.json(&["author", "start", "--spec", spec.to_str().unwrap()]);
    let id = view["session"]["id"].as_str().unwrap();
    let first = session_stage(
        demo,
        id,
        "draft",
        None,
        "Regarde la lampe, Mae\u{308}lle 🦊",
    );
    let second = session_stage(
        demo,
        id,
        "refine",
        Some("Have Zoë notice the colour."),
        "La lampe est d’un bleu profond, Mae\u{308}lle 🦊",
    );
    let third = session_stage(demo, id, "refine", Some("Keep it short."), replacement);
    assert_eq!(second["proposal"]["parents"][0], first["reference"]);
    assert_eq!(third["proposal"]["parents"][0], second["reference"]);
    let sibling = session_stage(demo, id, "regenerate", None, "REJECTED_SIBLING");
    assert_eq!(sibling["proposal"]["parents"], third["proposal"]["parents"]);
    assert_eq!(third["diff"]["hunks"][0]["before"], selected);
    assert_eq!(third["diff"]["hunks"][0]["after"], replacement);
    assert_eq!(sibling["diff"]["hunks"][0]["after"], "REJECTED_SIBLING");
    let rejected = sibling["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "reject", id, rejected]);
    let chosen = third["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "select", id, chosen]);
    let reopened = demo.json(&["author", "inspect", id]);
    assert_eq!(
        reopened["session"]["reviews"][0]["disposition"]["status"],
        "rejected"
    );
    assert_eq!(
        reopened["candidates"][2]["proposal"]["parents"][0],
        second["reference"]
    );
    let preview = demo.json(&["author", "preview", id, "--mode", "manual"]);
    assert_eq!(preview["base"], third["reference"]);
    assert!(preview.to_string().contains("Preserve Mina's dialogue."));
    assert!(!preview.to_string().contains("REJECTED_SIBLING"));
    assert!(!demo.run(&["author", "reextract", id]).status.success());
    assert!(
        !demo
            .project
            .join(".narrative/extraction/bootstrap")
            .exists()
    );
    let buffer_file = demo._directory.path().join("buffer.json");
    fs::write(&buffer_file, buffer.to_string()).unwrap();
    let applied = demo.json(&[
        "author",
        "apply",
        id,
        "--proposal",
        chosen,
        "--result",
        third["diff"]["result_sha256"].as_str().unwrap(),
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ]);
    let resumed = demo.json(&["author", "inspect", id]);
    assert_eq!(
        resumed["session"]["working_revision"]["revision_id"],
        applied["revision_id"]
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/opening.md")).unwrap(),
        original.replace(selected, replacement).as_bytes()
    );
    id.to_owned()
}

fn verify_acceptance_scene_permissions(
    demo: &Demo,
    project: &narrative_project::Project,
    chapter: &narrative_project::FrozenChapter,
) {
    let scene = &chapter.revision().scenes[0];
    let text = scene.byte_range.slice(chapter.source()).unwrap();
    let (pin, buffer) = pin_working_selection(demo, chapter.source(), text);
    let decision_file = demo._directory.path().join("decision.json");
    let ruling = "Mina stays on the quay.";
    let public = approve_authoring_decision(project, &decision_file, "reader_visible", ruling);
    let private =
        approve_authoring_decision(project, &decision_file, "author_only", "PRIVATE_DECISION");
    let approved_reference = format!("@decision:{}", public.summary.id);
    let mut options = session_options(&pin);
    options["references"] = json!([
        approved_reference,
        format!("@decision:{}", private.summary.id)
    ]);
    let spec = demo._directory.path().join("scene-session.json");
    fs::write(&spec, options.to_string()).unwrap();
    let start = ["author", "start", "--spec", spec.to_str().unwrap()];
    let denied = demo.run(&start);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let error = String::from_utf8_lossy(&denied.stderr);
    assert!(error.contains("unavailable"));
    assert!(!error.contains("PRIVATE_"));

    options["references"] = json!([approved_reference]);
    fs::write(&spec, options.to_string()).unwrap();
    let view = demo.json(&start);
    let id = view["session"]["id"].as_str().unwrap();
    let preview = demo.json(&["author", "preview", id]);
    assert!(preview.to_string().contains(ruling));
    assert!(!preview.to_string().contains("PRIVATE_"));
    let replacement = text
        .trim_start_matches('\u{feff}')
        .replacen("souffle", "murmure", 1);
    let draft = session_stage(demo, id, "draft", None, &replacement);
    let buffer_file = demo._directory.path().join("scene-buffer.json");
    fs::write(&buffer_file, buffer.to_string()).unwrap();
    let block = scene.blocks[0].id;
    project.set_passage_lock(1, block, true).unwrap();
    let refused = demo.run(&[
        "author",
        "apply",
        id,
        "--proposal",
        draft["reference"]["sha256"].as_str().unwrap(),
        "--result",
        draft["diff"]["result_sha256"].as_str().unwrap(),
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("is locked"));
    assert_eq!(
        fs::read(demo.project.join("manuscript/opening.md")).unwrap(),
        chapter.source().as_bytes()
    );
    project.set_passage_lock(1, block, false).unwrap();
}

fn acceptance_extract(demo: &Demo, chapter: &str, reply: Option<Value>) -> Value {
    let scope = ["--chapter", chapter, "--scene", "1"];
    let preview = demo.json(&[&["extract", "prepare"], scope.as_slice()].concat());
    let mut run = vec!["extract", "run-mock"];
    run.extend(scope);
    run.extend(["--request", preview["request_sha256"].as_str().unwrap()]);
    let file = demo._directory.path().join("acceptance-reply.json");
    if let Some(reply) = reply {
        fs::write(&file, reply.to_string()).unwrap();
        run.extend(["--reply", file.to_str().unwrap()]);
    }
    demo.json(&run)
}

fn extraction_fingerprint(run: &Value) -> &str {
    run["artifact"]["result"]["dependency_fingerprint"]
        .as_str()
        .unwrap()
}

#[test]
fn extraction_baseline_preserves_the_annotated_candidates() {
    let demo = Demo::new();
    let report = demo.json(&["benchmark", "run", "--suite", "extraction", "--json"]);
    assert_eq!(report["run_mode"], "offline_fixture");
    assert_eq!(report["passed"], true);
    for (case, id) in report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .zip(["X01", "X02"])
    {
        assert_eq!(case["id"], id);
        assert_eq!(case["passed"], true);
        assert_eq!(case["cache_reused"], true);
        assert_eq!(case["candidate_count"], 4);
    }
    assert_eq!(report["cases"].as_array().unwrap().len(), 2);
    assert!(!demo.project.join(".narrative/usage").exists());
    assert!(!demo.project.join(".narrative/extraction").exists());
}

#[test]
fn extraction_pins_scope_supports_and_cache_to_exact_inputs() {
    let demo = Demo::new();
    let original = "Camille, Camille ! MAE\u{308}LLE rentre à la Gare des Vents.\r\n\r\n***\r\n\r\nFUTURE_SCENE\r\n";
    let input = demo._directory.path().join("extraction.md");
    fs::write(&input, original).unwrap();
    demo.success(&["import", input.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let entity_path = demo._directory.path().join("entity.md");
    let approve_entity = |kind, name, aliases| {
        fs::write(&entity_path, format!(
            "+++\nschema_version = 1\nkind = '{kind}'\nname = '{name}'\naliases = [{aliases}]\n+++\n\nPRIVATE_ENTITY_BODY\n"
        )).unwrap();
        let candidate = project.propose_entity(&entity_path, None).unwrap();
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap();
    };
    approve_entity("character", "Camille Rive", "'Camille'");
    approve_entity("character", "Camille Vau", "'Camille'");
    approve_entity("character", "Maëlle", "");
    approve_entity("location", "Gare des Vents", "'Gare'");
    let prepare = ["extract", "prepare", "--chapter", "1", "--scene", "1"];
    let preview = demo.json(&prepare);
    let matches = preview["request"]["matched_mentions"].as_array().unwrap();
    assert_eq!(matches.len(), 4);
    assert_eq!(matches[0]["options"].as_array().unwrap().len(), 2);
    assert_eq!(matches[2]["text"], "MAE\u{308}LLE");
    assert_eq!(matches[3]["text"], "Gare des Vents");
    let wire_len = serde_json::to_vec(&preview["request"]).unwrap().len();
    assert_eq!(preview["estimate"]["input_tokens"], wire_len);
    let mut budget = prepare.to_vec();
    let small = (wire_len - 1).to_string();
    budget.extend(["--budget", &small]);
    let overflow = demo.run(&budget);
    assert!(!overflow.status.success());
    assert!(overflow.stdout.is_empty());
    assert!(String::from_utf8_lossy(&overflow.stderr).contains("estimated input units"));
    let serialized = serde_json::to_string(&preview).unwrap();
    assert!(!serialized.contains("FUTURE_SCENE"));
    assert!(!serialized.contains("PRIVATE_ENTITY_BODY"));
    let digest = preview["request_sha256"].as_str().unwrap();
    let run = [
        "extract",
        "run-mock",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--request",
        digest,
    ];
    let reply_file = demo._directory.path().join("reply.json");
    let mut with_reply = run.to_vec();
    with_reply.extend(["--reply", reply_file.to_str().unwrap()]);
    for quote in ["Camille", "FUTURE_SCENE"] {
        let anchor = json!({"block": 1, "quote": quote});
        let reply = json!({
            "schema_version": 1,
            "candidates": [{
                "finding": {"kind": "mention", "entity_kind": "character", "anchor": anchor},
                "epistemic_status": "observation",
                "story_time": {"kind": "unknown"},
                "evidence": [{"anchor": anchor, "attribution": {"kind": "unknown"}}]
            }]
        });
        fs::write(&reply_file, reply.to_string()).unwrap();
        let rejected = demo.run(&with_reply);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&rejected.stderr)
                .contains("invalid, ambiguous or out-of-scope evidence")
        );
    }
    fs::write(&reply_file, " ".repeat(4001)).unwrap();
    let overflow = demo.run(&with_reply);
    assert!(!overflow.status.success());
    assert!(String::from_utf8_lossy(&overflow.stderr).contains("output units"));
    let cache = demo.project.join(".narrative/extraction/cache");
    assert!(!cache.exists());

    let cold = demo.json(&run);
    let artifact = &cold["artifact"];
    assert_eq!(cold["cache_hit"], false);
    let candidates = artifact["candidates"].as_array().unwrap();
    assert_eq!(candidates[0]["finding"]["identity"]["kind"], "ambiguous");
    assert_eq!(artifact["coverage"]["issues"].as_array().unwrap().len(), 2);
    assert_eq!(candidates[2]["finding"]["identity"]["kind"], "linked");
    assert_eq!(candidates[3]["category"], "locations_and_geography");
    for candidate in candidates {
        let support = &candidate["supports"][0];
        let start = support["source"]["byte_range"]["start"].as_u64().unwrap() as usize;
        let end = support["source"]["byte_range"]["end"].as_u64().unwrap() as usize;
        let exact = &original[start..end];
        assert_eq!(candidate["finding"]["surface"], exact);
        assert_eq!(
            support["span_sha256"],
            narrative_core::ContentHash::of(exact.as_bytes()).to_string()
        );
    }

    let unrelated = demo._directory.path().join("other.md");
    fs::write(&unrelated, "Une autre page.\n").unwrap();
    demo.success(&["import", unrelated.to_str().unwrap()]);
    let warm = demo.json(&run);
    assert_eq!(warm["cache_hit"], true);
    assert_eq!(warm["artifact"], *artifact);
    assert!(!demo.project.join(".narrative/usage").exists());
    let manuscript = demo.project.join("manuscript/extraction.md");
    assert_eq!(fs::read(&manuscript).unwrap(), original.as_bytes());
    fs::write(&manuscript, original.replace("rentre", "revient")).unwrap();
    demo.success(&["index"]);
    let stale = demo.run(&run);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("preview the exact scene again"));
    assert_eq!(fs::read_dir(cache).unwrap().count(), 1);
    let snapshot = demo.project.join(format!(
        ".narrative/snapshots/{}.md",
        narrative_core::ContentHash::of(original.as_bytes())
    ));
    assert_eq!(fs::read(snapshot).unwrap(), original.as_bytes());
}

struct McpClient {
    child: Child,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn start(demo: &Demo, grant: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_plume"))
            .arg("--project")
            .arg(&demo.project)
            .args(grant)
            .env_remove("OPENAI_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            output,
            next_id: 0,
        }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        assert_ne!(
            self.output.read_line(&mut line).unwrap(),
            0,
            "MCP server closed stdout"
        );
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        let answer = self.receive();
        assert_eq!(answer["id"], id);
        answer
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        self.call(
            "tools/call",
            serde_json::json!({"name": name, "arguments": arguments}),
        )["result"]
            .clone()
    }

    fn initialize(&mut self) -> Value {
        let response = self.call("initialize", json!({
            "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "fixture", "version": "1"}
        }));
        assert_eq!(response["result"]["protocolVersion"], "2025-11-25");
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        self.call("tools/list", json!({}))["result"]["tools"].clone()
    }

    fn finish(mut self) -> Output {
        drop(self.child.stdin.take());
        self.child.wait_with_output().unwrap()
    }
}

fn fixture_scene_grant(manifest: &Value, scene_index: usize) -> Vec<&str> {
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    vec![
        "mcp",
        "serve",
        "--document",
        chapter["document_id"].as_str().unwrap(),
        "--revision",
        revision["id"].as_str().unwrap(),
        "--sha256",
        revision["sha256"].as_str().unwrap(),
        "--scene",
        revision["scenes"][scene_index]["id"].as_str().unwrap(),
    ]
}

#[test]
fn mcp_authoring_grant_exposes_only_the_chosen_range_and_records_an_unselected_candidate() {
    let demo = Demo::new();
    let source = "\u{feff}Maëlle attend.\r\n\r\n***\r\n\r\nPRIVATE_LATER_SCENE\r\n";
    let (pin, original) = session_pin(&demo, source, source, "attend");
    let spec = demo._directory.path().join("mcp-range.json");
    fs::write(&spec, session_options(&pin).to_string()).unwrap();
    let session = demo.json(&["author", "start", "--spec", spec.to_str().unwrap()]);
    let id = session["session"]["id"].as_str().unwrap();
    let chosen = session_stage(&demo, id, "draft", None, "patiente");
    let rejected = session_stage(&demo, id, "regenerate", None, "PRIVATE_REJECTED_DRAFT");
    demo.success(&[
        "author",
        "reject",
        id,
        rejected["reference"]["sha256"].as_str().unwrap(),
    ]);
    demo.success(&[
        "author",
        "select",
        id,
        chosen["reference"]["sha256"].as_str().unwrap(),
    ]);
    let manifest = demo.json(&["inspect", "--json"]);
    let mut scene = McpClient::start(&demo, &fixture_scene_grant(&manifest, 0));
    let tools = scene.initialize();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["name"] != "prepare_authoring")
    );
    scene.finish();

    let instruction = "Make the current action direct.";
    let preview = demo.json(&[
        "author",
        "preview",
        id,
        "--mode",
        "refine",
        "--instruction",
        instruction,
    ]);
    let approval = preview["approval_sha256"].as_str().unwrap();
    let grant = format!("range:{id}@{approval}");
    let server = [
        "mcp",
        "serve-authoring",
        "--grant",
        &grant,
        "--mode",
        "refine",
        "--instruction",
        instruction,
    ];
    let mut reader = McpClient::start(&demo, &server);
    assert_eq!(reader.initialize().as_array().unwrap().len(), 2);
    assert_eq!(reader.call("tools/call", json!({
        "name": "submit_draft_proposal",
        "arguments": {"session_id": id, "approval_sha256": approval, "markdown": "forbidden"},
    }))["error"]["code"], -32602);
    reader.finish();
    let mut server = server.to_vec();
    server.push("--allow-submit");
    let mut client = McpClient::start(&demo, &server);
    assert_eq!(
        client
            .initialize()
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "prepare_authoring",
            "get_authoring_session",
            "submit_draft_proposal"
        ],
    );
    let summary =
        client.tool("get_authoring_session", json!({"session_id": id}))["structuredContent"]
            .clone();
    assert_eq!(summary["authoring"]["target"], pin["scope"]);
    assert_eq!(summary["authoring"]["base_proposal"], chosen["reference"]);
    assert_eq!(summary["authoring"]["instruction"], instruction);
    let prepared =
        client.tool("prepare_authoring", json!({"session_id": id}))["structuredContent"].clone();
    assert_eq!(
        prepared["authoring"]["request"],
        preview["context"]["request"]
    );
    let text = prepared.to_string();
    assert!(text.contains("patiente"));
    assert!(!text.contains("PRIVATE_"));
    for arguments in [
        json!({"session_id": uuid::Uuid::nil()}),
        json!({"session_id": id, "max_bytes": 64}),
        json!({"session_id": id, "mode": "draft"}),
    ] {
        assert_eq!(client.tool("prepare_authoring", arguments)["isError"], true);
    }

    let proposed = "écoute";
    let submission = json!({"session_id": id, "approval_sha256": approval, "markdown": proposed});
    let mut too_small = submission.clone();
    too_small["max_bytes"] = json!(64);
    assert_eq!(
        client.tool("submit_draft_proposal", too_small)["isError"],
        true
    );
    let mut forged = submission.clone();
    forged["approval_sha256"] = json!(narrative_core::ContentHash::of(b"other preview"));
    assert_eq!(
        client.tool("submit_draft_proposal", forged)["isError"],
        true
    );
    let mut oversized = submission.clone();
    oversized["markdown"] = json!("é".repeat(513));
    assert_eq!(
        client.tool("submit_draft_proposal", oversized)["isError"],
        true
    );
    let receipt =
        client.tool("submit_draft_proposal", submission.clone())["structuredContent"].clone();
    assert_eq!(receipt["status"], "recorded");
    assert_eq!(
        client.tool("submit_draft_proposal", submission.clone())["structuredContent"],
        receipt
    );
    let mut late = submission;
    late["markdown"] = json!("late");
    assert_eq!(client.tool("submit_draft_proposal", late)["isError"], true);
    assert_eq!(
        client.tool("get_authoring_session", json!({"session_id": id}))["isError"],
        true
    );
    let close = client.finish();
    assert!(close.status.success());
    let audit = String::from_utf8_lossy(&close.stderr);
    assert!(audit.contains("external_unknown") && audit.contains("result_sha256"));
    for hidden in ["Maëlle", "patiente", "PRIVATE_", proposed, instruction] {
        assert!(!audit.contains(hidden), "{audit}");
    }
    let reopened = demo.json(&["author", "inspect", id]);
    assert_eq!(reopened["session"]["active_candidate"], chosen["reference"]);
    assert_eq!(reopened["candidates"].as_array().unwrap().len(), 3);
    assert_eq!(reopened["candidates"][2]["reference"], receipt["proposal"]);
    assert_eq!(
        reopened["candidates"][2]["proposal"]["parents"][0],
        chosen["reference"]
    );
    assert!(reopened["session"]["working_revision"].is_null());
    assert!(!demo.run(&server).status.success());
    let path = demo.project.join("manuscript/dialogue.md");
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    let buffer = demo._directory.path().join("mcp-buffer.json");
    fs::write(&buffer, original.to_string()).unwrap();
    let proposal = receipt["proposal"]["sha256"].as_str().unwrap();
    let result_hash = receipt["result_sha256"].as_str().unwrap();
    let apply = [
        "author",
        "apply",
        id,
        "--proposal",
        proposal,
        "--result",
        result_hash,
        "--buffer",
        buffer.to_str().unwrap(),
        "--accept",
    ];
    assert!(!demo.run(&apply).status.success());
    demo.success(&["author", "select", id, proposal]);
    demo.success(&apply);
    assert_eq!(
        fs::read(path).unwrap(),
        source.replace("attend", proposed).as_bytes()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn mcp_authoring_generation_uses_reserved_chapter_and_scene_targets_and_rejects_stale_revisions() {
    let demo = Demo::new();
    let chapter_grant = demo.json(&[
        "create",
        "chapter",
        "--file-name",
        "authorized.md",
        "--first",
    ]);
    let chapter_plan = prepare_generation(&demo, &chapter_grant, None);
    let id = chapter_plan["id"].as_str().unwrap();
    let approval = preview_generation(&demo, id);
    let grant = format!("generation:{id}@{approval}");
    let args = [
        "mcp",
        "serve-authoring",
        "--grant",
        &grant,
        "--allow-submit",
    ];
    let mut client = McpClient::start(&demo, &args);
    client.initialize();
    let prepared = client.tool("prepare_authoring", json!({"session_id": id}));
    assert_eq!(
        prepared["structuredContent"]["authoring"]["session"]["target"],
        chapter_grant["scope"]
    );
    assert_eq!(
        prepared["structuredContent"]["authoring"]["session"]["stage_target"]["kind"],
        "chapter"
    );
    let source = "Elle attend le ferry.\r\n";
    let submission = json!({"session_id": id,"approval_sha256": approval,"markdown": source});
    let mut forged = submission.clone();
    forged["file_name"] = json!("other.md");
    assert_eq!(
        client.tool("submit_draft_proposal", forged)["isError"],
        true
    );
    let result =
        client.tool("submit_draft_proposal", submission.clone())["structuredContent"].clone();
    assert_eq!(
        client.tool("submit_draft_proposal", submission)["structuredContent"],
        result
    );
    let completed = demo.json(&["generate", "inspect", id]);
    assert_eq!(
        completed["checkpoint"]["stages"][0]["progress"]["candidate"],
        result["proposal"]
    );
    assert!(completed["accepted"].as_array().unwrap().is_empty());
    assert!(
        completed["checkpoint"]["usage_run_ids"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let path = demo.project.join("manuscript/authorized.md");
    assert!(!path.exists());
    client.finish();
    let (_, applied) = accept_generation(&demo, id, true);
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());

    let scene_grant = |demo: &Demo| {
        let manifest = demo.json(&["inspect", "--json"]);
        let revisions = manifest["chapters"][0]["revisions"].as_array().unwrap();
        let revision = revisions.last().unwrap();
        demo.json(&[
            "create",
            "scene",
            "--document",
            applied["document_id"].as_str().unwrap(),
            "--revision",
            revision["id"].as_str().unwrap(),
            "--sha256",
            revision["sha256"].as_str().unwrap(),
            "--after",
            revision["scenes"][0]["id"].as_str().unwrap(),
        ])
    };
    let pinned = scene_grant(&demo);
    let scene_plan = prepare_generation(&demo, &pinned, None);
    let session = scene_plan["id"].as_str().unwrap();
    let approval = preview_generation(&demo, session);
    let grant = format!("generation:{session}@{approval}");
    let args = [
        "mcp",
        "serve-authoring",
        "--grant",
        &grant,
        "--allow-submit",
    ];
    let mut client = McpClient::start(&demo, &args);
    client.initialize();
    let preview =
        client.tool("prepare_authoring", json!({"session_id": session}))["structuredContent"]
            .clone();
    assert_eq!(preview["authoring"]["session"]["target"], pinned["scope"]);
    assert_eq!(
        preview["authoring"]["session"]["stage_target"]["kind"],
        "scene"
    );
    let new_scene = "La corne retentit.\r\n";
    fs::write(&path, "Elle guette le ferry.\r\n").unwrap();
    demo.success(&["index"]);
    fs::write(&path, source).unwrap();
    demo.success(&["index"]);
    let submission =
        json!({"session_id": session,"approval_sha256": approval,"markdown": new_scene});
    assert_eq!(
        client.tool("prepare_authoring", json!({"session_id": session}))["isError"],
        true
    );
    assert_eq!(
        client.tool("submit_draft_proposal", submission)["isError"],
        true
    );
    assert_eq!(
        demo.json(&["generate", "inspect", session])["checkpoint"]["stages"][0]["progress"]["status"],
        "pending"
    );
    client.finish();
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());

    let pinned = scene_grant(&demo);
    let plan = prepare_generation(&demo, &pinned, None);
    let session = plan["id"].as_str().unwrap();
    let approval = preview_generation(&demo, session);
    let grant = format!("generation:{session}@{approval}");
    let mut client = McpClient::start(
        &demo,
        &[
            "mcp",
            "serve-authoring",
            "--grant",
            &grant,
            "--allow-submit",
        ],
    );
    client.initialize();
    let submission =
        json!({"session_id": session,"approval_sha256": approval,"markdown": new_scene});
    assert_eq!(
        client.tool("submit_draft_proposal", submission)["structuredContent"]["status"],
        "recorded"
    );
    client.finish();
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    let (_, applied) = accept_generation(&demo, session, false);
    assert_eq!(applied["scene_id"], pinned["scope"]["target"]["scene_id"]);
    assert_eq!(
        fs::read(path).unwrap(),
        format!("{source}\r\n***\r\n\r\n{new_scene}").as_bytes()
    );
}

#[test]
fn change_impact_cli_freezes_restricted_rename_report_for_exact_review() {
    let demo = Demo::new();
    let manuscript = demo._directory.path().join("change.md");
    let original = "\u{feff}Maëlle attend.\r\n";
    fs::write(&manuscript, original).unwrap();
    demo.success(&["import", manuscript.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let entity_file = demo._directory.path().join("entity.md");
    let markdown = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n";
    fs::write(&entity_file, markdown).unwrap();
    let initial = project.propose_entity(&entity_file, None).unwrap();
    let entity = project
        .approve_entity_candidate(initial.id, &initial.revision)
        .unwrap();
    let renamed = markdown.replace("Maëlle", "Nora");
    fs::write(&entity_file, &renamed).unwrap();
    let candidate = project
        .propose_entity(&entity_file, Some((entity.id, entity.revision)))
        .unwrap();
    let request = demo._directory.path().join("change.json");
    fs::write(
        &request,
        json!({"schema_version": 1, "candidates": [{
            "kind":"entity", "candidate_id":candidate.id, "revision":candidate.revision,
        }]})
        .to_string(),
    )
    .unwrap();
    let path = request.to_str().unwrap();
    assert!(
        !demo
            .run(&["change-impact", "preview", path])
            .status
            .success()
    );
    assert!(!demo.project.join(".narrative/change-impact").exists());
    let receipt = demo.json(&["change-impact", "preview", path, "--allow-private"]);
    let sha256 = receipt["change_sha256"].as_str().unwrap();
    assert_eq!(receipt["candidate_mentions"], 1);
    assert!(receipt.get("overlay").is_none());
    let denied = demo.run(&["change-impact", "show", sha256]);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let review = demo.json(&["change-impact", "show", sha256, "--allow-private"]);
    assert_eq!(review["status"], "needs_review");
    assert_eq!(review["report"]["overlay"][0]["after"], renamed);
    assert_eq!(
        review["report"]["mentions"][0]["classification"],
        "possible_impact"
    );
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let scene = &revision.scenes[0];
    let block = &scene.blocks[0];
    let repair_path = demo._directory.path().join("group.json");
    fs::write(&repair_path, json!({"schema_version":1, "change_sha256":sha256, "groups":[{
        "id":uuid::Uuid::new_v4(),"title":"Update the first mention","rationale":"Use the pending name.","disposition":"selected",
        "patches":[{"document_id":chapter.chapter().document_id,"scene_id":scene.id,"proposal":{
            "schema_version":1,"base_revision_id":revision.id,"base_revision":revision.sha256,"operations":[{
                "op":"replace_block","block_id":block.id,"expected_before_hash":block.sha256,
                "text":block.byte_range.slice(original).unwrap().replace("Maëlle", "Nora")
            }]
        }}]
    }]}).to_string()).unwrap();
    let repair_file = repair_path.to_str().unwrap();
    assert!(
        !demo
            .run(&["change-impact", "repair-stage", repair_file])
            .status
            .success()
    );
    let staged = demo.json(&[
        "change-impact",
        "repair-stage",
        repair_file,
        "--allow-private",
    ]);
    let stage_hash = staged["stage_sha256"].as_str().unwrap();
    assert_eq!(staged["status"], "validated_with_open_issues");
    assert_eq!(
        demo.json(&[
            "change-impact",
            "repair-show",
            stage_hash,
            "--allow-private"
        ]),
        staged
    );
    assert_eq!(
        demo.json(&[
            "change-impact",
            "repair-cancel",
            stage_hash,
            "--allow-private"
        ])["status"],
        "cancelled"
    );
    let staged = demo.json(&[
        "change-impact",
        "repair-stage",
        repair_file,
        "--allow-private",
    ]);
    let stage_hash = staged["stage_sha256"].as_str().unwrap();
    assert!(
        !demo
            .run(&[
                "change-impact",
                "repair-commit",
                stage_hash,
                "--author",
                "Author",
                "--allow-private"
            ])
            .status
            .success()
    );
    let commit = demo.json(&[
        "change-impact",
        "repair-commit",
        stage_hash,
        "--author",
        "Author",
        "--accept-open-issues",
        "--allow-private",
    ]);
    assert_eq!(commit["transaction"]["operation"]["kind"], "commit");
    assert_eq!(
        fs::read(demo.project.join("manuscript/change.md")).unwrap(),
        original.replace("Maëlle", "Nora").as_bytes()
    );
    assert_eq!(
        project
            .catalog_entity(entity.id, None)
            .unwrap()
            .metadata
            .name,
        "Maëlle"
    );
    let receipt = commit["receipt_sha256"].as_str().unwrap();
    let revert = demo.json(&[
        "change-impact",
        "repair-revert",
        stage_hash,
        "--commit",
        receipt,
        "--author",
        "Author",
        "--accept",
        "--allow-private",
    ]);
    assert_eq!(revert["transaction"]["operation"]["commit_sha256"], receipt);
    assert_eq!(
        demo.json(&[
            "change-impact",
            "repair-show",
            stage_hash,
            "--allow-private"
        ])["status"],
        "reverted"
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/change.md")).unwrap(),
        original.as_bytes()
    );
    assert_eq!(
        project
            .catalog_entity(entity.id, None)
            .unwrap()
            .metadata
            .name,
        "Maëlle"
    );
}

#[test]
fn change_impact_revelation_details_require_local_private_review() {
    let demo = Demo::new();
    let manuscript = demo._directory.path().join("change.md");
    fs::write(
        &manuscript,
        "La lampe reste éteinte.\r\n\r\n***\r\n\r\nMaëlle sourit.\r\n",
    )
    .unwrap();
    demo.success(&["import", manuscript.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let chapter = project.chapter(1).unwrap();
    let evidence = chapter.revision().source_ref(
        chapter.chapter().document_id,
        &chapter.revision().scenes[1].blocks[0],
    );
    let secret = "PRIVATE_SYNTHETIC_LANTERN_SIGNAL";
    let mut definition = json!({"schema_version":1, "entry":{"kind":"event", "state":"occurred", "title":secret}, "authority":"manuscript", "evidence":[evidence],
        "visibility":{"kind":"disclosed", "reader_from":project.canon_scene(1, 2).unwrap()}});
    let record_path = demo._directory.path().join("canon.json");
    fs::write(&record_path, definition.to_string()).unwrap();
    let pending = project.propose_canon(&record_path, None, "Author").unwrap();
    let active = project
        .review_canon(pending.id, &pending.revision, "Author", true)
        .unwrap();
    definition["visibility"]["reader_from"] = json!(project.canon_scene(1, 1).unwrap());
    fs::write(&record_path, definition.to_string()).unwrap();
    let candidate = project
        .propose_canon(&record_path, Some((active.id, active.revision)), "Author")
        .unwrap();
    let request = demo._directory.path().join("revelation.json");
    fs::write(&request, json!({"schema_version":1,"candidates":[{"kind":"canon","record_id":candidate.id,"revision":candidate.revision}]}).to_string()).unwrap();
    let receipt = demo.json(&[
        "change-impact",
        "preview",
        request.to_str().unwrap(),
        "--allow-private",
    ]);
    assert!(!receipt.to_string().contains(secret));
    let hash = receipt["change_sha256"].as_str().unwrap();
    let denied = demo.run(&["change-impact", "show", hash]);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let checked = demo.json(&["change-impact", "show", hash, "--allow-private"]);
    assert_eq!(
        checked["report"]["continuity"]["audiences"][0]["manuscript_order"],
        "earlier"
    );
    assert!(checked.to_string().contains(secret));
    let document = chapter.chapter().document_id.to_string();
    assert!(
        !demo
            .run(&[
                "change-impact",
                "semantic-plan",
                hash,
                "--document",
                &document,
                "--model",
                "synthetic"
            ])
            .status
            .success()
    );
    let plan = demo.json(&[
        "change-impact",
        "semantic-plan",
        hash,
        "--document",
        &document,
        "--model",
        "synthetic",
        "--max-scenes",
        "1",
        "--allow-private",
    ]);
    assert_eq!(plan["plan"]["requests"].as_array().unwrap().len(), 1);
    assert!(!plan.to_string().contains(secret));
    assert!(
        !demo
            .run(&["change-impact", "semantic-run", "--allow-private"])
            .status
            .success()
    );
    let query = demo.json(&["canon", "query", "--chapter", "1", "--scene", "1"]);
    assert_eq!(query["records"], json!([]));
}

#[test]
fn canon_separates_reader_and_character_knowledge_from_restricted_authority_conflicts() {
    let demo = Demo::new();
    let source = demo._directory.path().join("flashback.md");
    let original =
        "\u{feff}Maëlle attend aujourd'hui.\r\n\r\n***\r\n\r\nPlus tôt, elle observe le quai.\r\n";
    fs::write(&source, original).unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let manuscript = project.chapter(1).unwrap();
    let revision = manuscript.revision();
    let doc = manuscript.chapter().document_id;
    let early = revision.source_ref(doc, &revision.scenes[0].blocks[0]);
    let future = revision.source_ref(doc, &revision.scenes[1].blocks[0]);
    let before_reveal = project.canon_scene(1, 1).unwrap();
    let after_reveal = project.canon_scene(1, 2).unwrap();
    let entity_file = demo._directory.path().join("entity.md");
    fs::write(
        &entity_file,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n",
    )
    .unwrap();
    let draft = project.propose_entity(&entity_file, None).unwrap();
    let entity = project
        .approve_entity_candidate(draft.id, &draft.revision)
        .unwrap();
    let character = entity.id.to_string();
    let subject = json!({"entity_id": entity.id, "revision": entity.revision});

    let path = demo._directory.path().join("fact.json");
    let propose = |definition: &Value| {
        fs::write(&path, definition.to_string()).unwrap();
        demo.json(&["canon", "propose", path.to_str().unwrap()])
    };
    let review = |action: &str, record: &Value, flag: Option<&str>| {
        let mut args = vec![
            "canon",
            action,
            record["id"].as_str().unwrap(),
            "--revision",
            record["revision"]["id"].as_str().unwrap(),
            "--sha256",
            record["revision"]["sha256"].as_str().unwrap(),
        ];
        args.extend(flag);
        demo.run(&args)
    };
    let claim = |value: &str, predicate: &str, assertion: Value, visibility: Value| {
        json!({"schema_version": 1,
            "entry": {"kind": "claim", "subject": subject, "predicate": predicate, "value": value, "assertion": assertion, "single_value": true},
            "authority": "world_bible", "story_time": {"kind": "interval", "start": 1, "end": 20},
            "visibility": visibility, "evidence": [future]
        })
    };
    let disclosure = json!({"kind": "disclosed", "reader_from": after_reveal, "narrator_from": before_reveal,
        "characters": [{"character": subject, "from": before_reveal, "learned_at": 10}]});
    let private = propose(&claim(
        "PRIVATE_KEY_IS_IN_THE_LANTERN",
        "key_location",
        json!({"kind": "fact"}),
        json!({"kind": "author_only"}),
    ));
    assert!(
        review("approve", &private, Some("--accept"))
            .status
            .success()
    );
    let revealed = propose(&claim(
        "The ferry leaves at dawn",
        "ferry_schedule",
        json!({"kind": "fact"}),
        disclosure.clone(),
    ));
    assert!(!review("approve", &revealed, None).status.success());
    assert!(
        review("approve", &revealed, Some("--accept"))
            .status
            .success()
    );
    let belief = propose(&claim(
        "The ferry leaves at midnight",
        "ferry_schedule",
        json!({"kind": "belief", "holder": subject}),
        disclosure.clone(),
    ));
    assert!(
        review("approve", &belief, Some("--accept"))
            .status
            .success()
    );
    let planned = propose(
        &json!({"schema_version": 1, "entry": {"kind": "event", "state": "planned", "title": "PRIVATE_PLANNED_EVENT", "participants": [subject]},
        "authority": "world_bible", "visibility": disclosure, "story_time": {"kind": "exact", "tick": 4}, "evidence": [early]}),
    );
    assert!(
        review("approve", &planned, Some("--accept"))
            .status
            .success()
    );

    let query = |scene: &str, flags: &[&str]| {
        let mut args = vec!["canon", "query", "--chapter", "1", "--scene", scene];
        args.extend_from_slice(flags);
        demo.json(&args)
    };
    assert_eq!(query("1", &[])["records"], json!([]));
    let visible = query("2", &[]);
    assert_eq!(visible["records"].as_array().unwrap().len(), 2);
    assert!(
        visible["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["entry"]["assertion"]["kind"] == "belief")
    );
    assert!(!visible.to_string().contains("PRIVATE_"));
    let grant = demo.json(&[
        "create",
        "chapter",
        "--file-name",
        "Suite.md",
        "--after",
        &doc.to_string(),
    ]);
    let spec_path = demo._directory.path().join("author-context.json");
    let flags = [
        "context",
        "author",
        "--spec",
        spec_path.to_str().unwrap(),
        "--dry-run",
    ];
    let mut authoring = json!({
        "schema_version": 1, "project_id": project.config().project_id, "profile": "generate", "instruction": "Draft an arrival.",
        "grant": {"kind": "creation", "sha256": grant["grant_sha256"]},
        "read_scope": {"scenes": [], "audience": {"kind": "reader"}, "cutoff": after_reveal, "references": [revealed["revision"]]},
        "budget": {"input_cap": 6000, "context_window": 7000, "output_reserve": 800},
    });
    fs::write(&spec_path, authoring.to_string()).unwrap();
    let packet = demo.json(&flags);
    let packet_text = packet.to_string();
    assert!(packet_text.contains("The ferry leaves at dawn"));
    assert!(!packet_text.contains("PRIVATE_"));
    assert!(!packet_text.contains("The ferry leaves at midnight"));
    authoring["read_scope"]["cutoff"] = json!(before_reveal);
    fs::write(&spec_path, authoring.to_string()).unwrap();
    assert!(!demo.run(&flags).status.success());
    authoring["read_scope"]["cutoff"] = json!(after_reveal);
    authoring["read_scope"]["references"] = json!([private["revision"]]);
    fs::write(&spec_path, authoring.to_string()).unwrap();
    let denied = demo.run(&flags);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let narrator = query("1", &["--audience", "narrator"]);
    assert_eq!(narrator["records"].as_array().unwrap().len(), 2);
    assert!(
        narrator["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["evidence"] == json!([]) && entry.get("visibility").is_none())
    );
    assert!(!narrator.to_string().contains(&future.block_id.to_string()));
    let earlier_in_story = query(
        "2",
        &[
            "--audience",
            "character",
            "--character",
            &character,
            "--from",
            "5",
            "--through",
            "5",
        ],
    );
    assert_eq!(earlier_in_story["records"], json!([]));
    let later_in_story = query(
        "1",
        &[
            "--audience",
            "character",
            "--character",
            &character,
            "--from",
            "12",
            "--through",
            "12",
        ],
    );
    assert_eq!(later_in_story["records"].as_array().unwrap().len(), 2);

    let mut conflicting = claim(
        "The key is in the bell",
        "key_location",
        json!({"kind": "fact"}),
        json!({"kind": "author_only"}),
    );
    conflicting["authority"] = json!("manuscript");
    let candidate = propose(&conflicting);
    assert!(!review("audit", &candidate, None).status.success());
    assert!(!demo.project.join(".narrative/restricted-canon").exists());
    let result = review("audit", &candidate, Some("--allow-private"));
    assert!(result.status.success());
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(receipt["needs_review"], true);
    assert!(!receipt.to_string().contains("PRIVATE_"));
    assert!(
        !receipt
            .to_string()
            .contains(private["id"].as_str().unwrap())
    );
    let audit = receipt["audit_sha256"].as_str().unwrap();
    assert!(!demo.run(&["canon", "audit-show", audit]).status.success());
    let restricted = demo.json(&["canon", "audit-show", audit, "--allow-private"]);
    assert_eq!(
        restricted["findings"][0]["competing_value"],
        "PRIVATE_KEY_IS_IN_THE_LANTERN"
    );
    assert_eq!(restricted["findings"][0]["evidence"], json!([future]));
    let rejected_approval = review("approve", &candidate, Some("--accept"));
    assert!(!rejected_approval.status.success());
    assert!(!String::from_utf8_lossy(&rejected_approval.stderr).contains("PRIVATE_"));
    assert!(review("reject", &candidate, None).status.success());
    assert!(
        !review("approve", &candidate, Some("--accept"))
            .status
            .success()
    );
    assert_eq!(query("2", &[])["records"], visible["records"]);
    let ordinary_intake = demo.json(&[
        "translation",
        "intake",
        "--chapter",
        "1",
        "--target",
        "en-GB",
    ]);
    assert!(
        !ordinary_intake
            .to_string()
            .contains("PRIVATE_KEY_IS_IN_THE_LANTERN")
    );
    assert_eq!(project.chapter(1).unwrap().source(), original);
}

#[test]
fn mcp_translation_freezes_one_scene_and_track_while_reporting_current_workflow_status() {
    use narrative_project::{RevisionBinding, TermStatus, TranslationTrack};
    use narrative_translation::alignment::{self, AlignmentGroup, AlignmentPlan};
    use uuid::Uuid;

    let demo = Demo::new();
    let original = "\u{feff}Maëlle attend Néréide près du Quai. MAE\u{308}LLE revient.\r\n\r\n***\r\n\r\nNyx ouvre la porte. FUTURE_SCENE_TEXT\r\n";
    let source = demo._directory.path().join("bilingual.md");
    fs::write(&source, original).unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let frozen = project.chapter(1).unwrap();
    let revision = frozen.revision();
    let binding = RevisionBinding::new(frozen.chapter().document_id, revision);
    project
        .approve_translation_source(
            binding.document_id,
            binding.revision_id,
            &binding.sha256,
            "Fixture author",
        )
        .unwrap();

    let default_track: TranslationTrack = "en-GB".parse::<narrative_core::Locale>().unwrap().into();
    let edition = TranslationTrack {
        target: default_track.target.clone(),
        name: Some("fixture-edition".parse().unwrap()),
    };
    let directory = demo
        .project
        .join("translations/en-GB/editions/fixture-edition");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("track.json"),
        include_bytes!("../../../fixtures/translation/track.json"),
    )
    .unwrap();
    fs::write(directory.join("POLICY.md"), "PRIVATE_POLICY_PROSE").unwrap();
    fs::write(directory.join("STYLE.md"), "PRIVATE_STYLE_PROSE").unwrap();
    let make_term = |source_form: &str, target_form: &str| {
        json!({
            "entry_id": Uuid::new_v4(), "revision_id": Uuid::new_v4(), "source_forms": [source_form], "target_forms": [target_form],
            "kind": "proper_name", "scope": {"kind": "book"}, "policy": "case_by_case", "priority": "P0", "rationale": "PRIVATE_GLOSSARY_RATIONALE",
        })
    };
    let glossary = |entries: Vec<Value>| json!({"schema_version": 1, "source_locale": "fr-FR", "target_locale": "en-GB", "entries": entries});
    let mut edition_glossary = glossary(vec![
        make_term("Maëlle", "Authorised spelling"),
        make_term("Néréide", "PRIVATE_PROPOSED_TERM"),
        make_term("Nyx", "PRIVATE_FUTURE_TERM"),
        make_term("Quai", "PRIVATE_AMBIGUOUS_A"),
        make_term("Quai", "PRIVATE_AMBIGUOUS_B"),
    ]);
    let authorized_id = edition_glossary["entries"][0]["entry_id"].clone();
    let proposed_id = edition_glossary["entries"][1]["entry_id"].clone();
    let future_id = edition_glossary["entries"][2]["entry_id"].clone();
    let ambiguous_id = edition_glossary["entries"][3]["entry_id"].clone();
    edition_glossary["entries"][0]["source_forms"] = json!(["Maëlle", "Quai"]);
    fs::write(
        directory.join("glossary.json"),
        edition_glossary.to_string(),
    )
    .unwrap();
    for term in project
        .translation_terms(&edition)
        .unwrap()
        .unwrap()
        .iter()
        .filter(|term| {
            matches!(
                term.definition.source_forms[0].as_str(),
                "Maëlle" | "Nyx" | "Quai"
            )
        })
    {
        project
            .approve_translation_term(
                &edition,
                term.definition.entry_id,
                &term.revision,
                "Fixture author",
            )
            .unwrap();
    }
    let default_path = demo.project.join("translations/en-GB/glossary.json");
    let mut default_term = edition_glossary["entries"][0].clone();
    default_term["target_forms"] = json!(["PRIVATE_DEFAULT_TERM"]);
    fs::write(&default_path, glossary(vec![default_term]).to_string()).unwrap();
    let default_entry = project
        .translation_terms(&default_track)
        .unwrap()
        .unwrap()
        .remove(0);
    project
        .approve_translation_term(
            &default_track,
            default_entry.definition.entry_id,
            &default_entry.revision,
            "Fixture author",
        )
        .unwrap();
    let draft_file = demo._directory.path().join("target.md");
    fs::write(&draft_file, "PRIVATE_DEFAULT_DRAFT\r\n").unwrap();
    project
        .import_translation_draft(&default_track, binding.clone(), None, &draft_file)
        .unwrap();

    let base = fixture_scene_grant(&manifest, 0);
    let mut read_only = McpClient::start(&demo, &base);
    assert_eq!(read_only.initialize().as_array().unwrap().len(), 3);
    for name in ["translation_status", "prepare_translation", "get_term"] {
        assert_eq!(
            read_only.call("tools/call", json!({"name": name}))["error"]["code"],
            -32602
        );
    }
    assert!(read_only.finish().status.success());

    let mut default_args = base.clone();
    default_args.extend(["--allow-translation", "en-GB"]);
    let mut default_mcp = McpClient::start(&demo, &default_args);
    default_mcp.initialize();
    let default_lookup = default_mcp.tool("get_term", json!({"entry_id": authorized_id}));
    let default_lookup = &default_lookup["structuredContent"];
    assert_eq!(default_lookup["target_locale"], "en-GB");
    assert!(default_lookup["edition"].is_null());
    assert_eq!(default_lookup["revision"], json!(default_entry.revision));
    assert_eq!(
        default_lookup["approved_target_forms"],
        json!(["PRIVATE_DEFAULT_TERM"])
    );
    assert!(default_mcp.finish().status.success());

    let other_track: TranslationTrack = "en-US".parse::<narrative_core::Locale>().unwrap().into();
    let other_folder = demo.project.join("translations/en-US");
    fs::create_dir(&other_folder).unwrap();
    let mut other_term = edition_glossary["entries"][0].clone();
    other_term["target_forms"] = json!(["US spelling"]);
    let mut other_glossary = glossary(vec![other_term]);
    other_glossary["target_locale"] = json!("en-US");
    fs::write(
        other_folder.join("glossary.json"),
        other_glossary.to_string(),
    )
    .unwrap();
    let other_entry = project
        .translation_terms(&other_track)
        .unwrap()
        .unwrap()
        .remove(0);
    project
        .approve_translation_term(
            &other_track,
            other_entry.definition.entry_id,
            &other_entry.revision,
            "Fixture author",
        )
        .unwrap();
    let mut other_args = base.clone();
    other_args.extend(["--allow-translation", "en-US"]);
    let mut other_mcp = McpClient::start(&demo, &other_args);
    other_mcp.initialize();
    let other_lookup = other_mcp.tool("get_term", json!({"entry_id": authorized_id}));
    let other_lookup = &other_lookup["structuredContent"];
    assert_eq!(other_lookup["target_locale"], "en-US");
    assert_eq!(
        other_lookup["approved_target_forms"],
        json!(["US spelling"])
    );
    assert!(other_mcp.finish().status.success());

    let mut args = base;
    args.extend([
        "--allow-translation",
        "en-GB",
        "--translation-edition",
        "fixture-edition",
    ]);
    let mut mcp = McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 6);
    assert_eq!(tools[3]["name"], "translation_status");
    assert_eq!(tools[4]["name"], "prepare_translation");
    assert_eq!(tools[4]["annotations"]["readOnlyHint"], true);
    assert_eq!(tools[5]["name"], "get_term");
    assert_eq!(tools[5]["annotations"]["readOnlyHint"], true);
    let status = mcp.tool("translation_status", json!({}))["structuredContent"].clone();
    assert_eq!(status["chapter_stage"], "no_draft");
    assert!(status["current_target"].is_null());
    assert_eq!(status["intake"]["source"]["status"], "approved");
    assert_eq!(status["intake"]["edition"], "fixture-edition");
    assert_eq!(status["intake"]["scene_blockers"], 2);
    let exact_lookup = json!({"entry_id": authorized_id});
    let exact = mcp.tool("get_term", exact_lookup.clone())["structuredContent"].clone();
    assert_eq!(exact["target_locale"], "en-GB");
    assert_eq!(exact["edition"], "fixture-edition");
    assert_eq!(exact["packet_sha256"], status["packet_sha256"]);
    assert_eq!(exact["entry_id"], authorized_id);
    assert_eq!(exact["revision"]["id"], json!(default_entry.revision.id));
    assert_ne!(
        exact["revision"]["sha256"],
        json!(default_entry.revision.sha256)
    );
    assert_ne!(exact["packet_sha256"], default_lookup["packet_sha256"]);
    assert_eq!(
        exact["approved_target_forms"],
        json!(["Authorised spelling"])
    );
    assert_eq!(exact["occurrences"].as_array().unwrap().len(), 2);
    for occurrence in exact["occurrences"].as_array().unwrap() {
        let source_ref: narrative_core::SourceRef =
            serde_json::from_value(occurrence["source_ref"].clone()).unwrap();
        assert_eq!(
            source_ref.byte_range.slice(original),
            occurrence["text"].as_str()
        );
        assert_eq!(source_ref.revision_id, revision.id);
        assert_eq!(occurrence["scene_id"], json!(revision.scenes[0].id));
    }
    let lookup = json!({"source_form": "mae\u{308}lle", "limit": 1, "max_bytes": 1250});
    let first_term = mcp.tool("get_term", lookup.clone());
    assert!(first_term["content"][0]["text"].as_str().unwrap().len() <= 1250);
    let first_term = &first_term["structuredContent"];
    assert_eq!(first_term["next_cursor"], 1);
    assert_eq!(first_term["occurrences"][0], exact["occurrences"][0]);
    let mut page = lookup;
    page["cursor"] = first_term["next_cursor"].clone();
    let second_term = mcp.tool("get_term", page)["structuredContent"].clone();
    assert_eq!(second_term["occurrences"][0], exact["occurrences"][1]);
    assert!(second_term["next_cursor"].is_null());

    let unavailable = mcp.tool("get_term", json!({"entry_id": Uuid::new_v4()}));
    assert_eq!(unavailable["isError"], true);
    for denied in [
        json!({"entry_id": proposed_id}),
        json!({"entry_id": future_id}),
        json!({"entry_id": ambiguous_id}),
        json!({"source_form": "Quai"}),
        json!({"source_form": "Nyx"}),
        json!({"source_form": "Maë"}),
    ] {
        assert_eq!(mcp.tool("get_term", denied), unavailable);
    }
    for invalid in [
        json!({}),
        json!({"entry_id": authorized_id, "source_form": "Maëlle"}),
        json!({"entry_id": authorized_id, "target_locale": "de-DE"}),
        json!({"entry_id": authorized_id, "edition": null}),
        json!({"entry_id": authorized_id, "scene_id": revision.scenes[1].id}),
        json!({"entry_id": authorized_id, "cursor": 3}),
        json!({"entry_id": authorized_id, "max_bytes": 64}),
    ] {
        assert_eq!(mcp.tool("get_term", invalid)["isError"], true);
    }
    assert!(!exact.to_string().contains("PRIVATE_"));
    assert_eq!(
        mcp.tool("translation_status", json!({"target": "de-DE"}))["isError"],
        true
    );
    assert_eq!(
        mcp.tool(
            "prepare_translation",
            json!({"scene_id": revision.scenes[1].id})
        )["isError"],
        true
    );
    assert_eq!(
        mcp.tool("prepare_translation", json!({"cursor": 30000}))["isError"],
        true
    );
    assert_eq!(
        mcp.tool("prepare_translation", json!({"max_bytes": 64}))["isError"],
        true
    );

    let mut cursor = 0;
    let mut items = Vec::new();
    loop {
        let response = mcp.tool(
            "prepare_translation",
            json!({"cursor": cursor, "limit": 2, "max_bytes": 1700}),
        );
        let page = &response["structuredContent"];
        assert_eq!(page["packet_sha256"], status["packet_sha256"], "{response}");
        assert_eq!(page["intake"], status["intake"]);
        assert!(response["content"][0]["text"].as_str().unwrap().len() <= 1700);
        items.extend(page["items"].as_array().unwrap().iter().cloned());
        let Some(next) = page["next_cursor"].as_u64() else {
            break;
        };
        assert!(next > cursor);
        cursor = next;
    }
    assert!(cursor > 0);
    let blocks: Vec<_> = items
        .iter()
        .filter(|item| item["type"] == "block")
        .collect();
    assert_eq!(blocks.len(), 1);
    assert_eq!(
        blocks[0]["segment"]["source_ref"]["block_id"],
        json!(revision.scenes[0].blocks[0].id)
    );
    for item in items
        .iter()
        .filter(|item| item["type"] == "term_occurrence")
    {
        assert_eq!(item["occurrence"]["scene_id"], json!(revision.scenes[0].id));
        let reference: narrative_core::SourceRef =
            serde_json::from_value(item["occurrence"]["source_ref"].clone()).unwrap();
        assert_eq!(
            reference.byte_range.slice(original),
            item["occurrence"]["text"].as_str()
        );
    }
    let disclosed: Vec<_> = items
        .iter()
        .filter_map(|item| item.get("approved_target_forms"))
        .cloned()
        .collect();
    assert_eq!(disclosed, [json!(["Authorised spelling"])]);
    assert!(
        items
            .iter()
            .any(|item| item["blocker"]["reason"] == "ambiguous_term")
    );
    assert!(
        items
            .iter()
            .any(|item| item["status"] == json!(TermStatus::Candidate))
    );
    assert!(!format!("{items:?}{status}").contains("PRIVATE_"));
    assert!(!format!("{items:?}{status}").contains("FUTURE_SCENE_TEXT"));
    assert!(!directory.join("packets").exists());

    fs::write(&default_path, "PRIVATE_CHANGED_DEFAULT_GLOSSARY").unwrap();
    assert_eq!(
        mcp.tool("translation_status", json!({}))["structuredContent"]["packet_sha256"],
        status["packet_sha256"]
    );
    assert_eq!(
        mcp.tool("get_term", exact_lookup.clone())["structuredContent"],
        exact
    );
    fs::write(
        &draft_file,
        "Authorised spelling waits. PRIVATE_TARGET_PROSE\r\n\r\n***\r\n\r\nNyx opens the door.\r\n",
    )
    .unwrap();
    let draft = project
        .import_translation_draft(&edition, binding.clone(), None, &draft_file)
        .unwrap();
    let draft_status = mcp.tool("translation_status", json!({}))["structuredContent"].clone();
    assert_eq!(draft_status["chapter_stage"], "draft");
    assert_eq!(draft_status["current_target"], json!(draft.target));
    assert!(!draft_status.to_string().contains("PRIVATE_TARGET_PROSE"));
    let record = || {
        alignment::record(
            &project,
            &edition,
            AlignmentPlan {
                schema_version: 1,
                source: binding.clone(),
                target: draft.target.clone(),
                groups: revision
                    .scenes
                    .iter()
                    .zip(&draft.revision.scenes)
                    .map(|(source, target)| AlignmentGroup {
                        group_id: Uuid::new_v4(),
                        source_blocks: source.blocks.iter().map(|block| block.id).collect(),
                        target_blocks: target.blocks.iter().map(|block| block.id).collect(),
                        reordered: false,
                        rationale: String::new(),
                    })
                    .collect(),
            },
            None,
        )
        .unwrap()
    };
    record();
    assert_eq!(
        mcp.tool("translation_status", json!({}))["structuredContent"]["chapter_stage"],
        "translated"
    );
    record();
    assert_eq!(
        mcp.tool("translation_status", json!({}))["structuredContent"]["chapter_stage"],
        "alignment_choice_required"
    );

    fs::write(directory.join("STYLE.md"), "Revised style.").unwrap();
    for (name, arguments) in [
        ("translation_status", json!({})),
        ("prepare_translation", json!({})),
        ("get_term", exact_lookup.clone()),
    ] {
        let stale = mcp.tool(name, arguments);
        assert_eq!(stale["isError"], true);
        assert!(
            stale["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("inputs have changed")
        );
    }
    assert!(mcp.tool("get_scene", json!({}))["structuredContent"].is_object());
    fs::write(directory.join("STYLE.md"), "PRIVATE_STYLE_PROSE").unwrap();
    assert_eq!(
        mcp.tool("get_term", exact_lookup.clone())["structuredContent"],
        exact
    );
    edition_glossary["entries"][0]["target_forms"] = json!(["PRIVATE_NEW_UNAPPROVED_FORM"]);
    fs::write(
        directory.join("glossary.json"),
        edition_glossary.to_string(),
    )
    .unwrap();
    assert_eq!(mcp.tool("get_term", exact_lookup.clone())["isError"], true);
    let finished = mcp.finish();
    assert!(finished.status.success());
    assert!(!String::from_utf8_lossy(&finished.stderr).contains("PRIVATE_"));
    assert!(!directory.join("packets").exists());
    let mut rebound = McpClient::start(&demo, &args);
    rebound.initialize();
    assert_eq!(rebound.tool("get_term", exact_lookup), unavailable);
    assert!(rebound.finish().status.success());
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/bilingual.md")).unwrap(),
        original
    );
}

#[test]
fn mcp_canon_returns_only_pinned_approved_entries_and_refuses_changed_revisions() {
    let demo = Demo::new();
    let source = demo._directory.path().join("canon.md");
    fs::write(&source, "Maëlle arrive au quai.\n").unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let markdown = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\naliases = ['La garde']\n[properties]\nrole = 'Capitaine'\n+++\n\nPRIVATE_ENTITY_BODY\n";
    let entity_path = demo._directory.path().join("entity.md");
    fs::write(&entity_path, markdown).unwrap();
    let candidate = project.propose_entity(&entity_path, None).unwrap();
    let entity = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    let candidate_only = project.propose_entity(&entity_path, None).unwrap();
    let choice_path = demo._directory.path().join("choice.json");
    let decision = |visibility: &str, choice: &str| {
        fs::write(
            &choice_path,
            json!({"schema_version": 1, "scope": {"kind": "book"},
            "decision": choice, "rationale": "PRIVATE_RATIONALE", "visibility": visibility})
            .to_string(),
        )
        .unwrap();
        let draft = project
            .propose_decision(&choice_path, None, "Fixture author")
            .unwrap();
        project
            .approve_decision(draft.summary.id, &draft.version.revision, "Fixture author")
            .unwrap()
    };
    let public = decision("reader_visible", "La garde attend au quai.");
    let private = decision("author_only", "PRIVATE_DECISION");
    let entity_id = entity.id.to_string();
    let entity_grant = format!(
        "{}@{}@{}",
        entity.id, entity.revision.id, entity.revision.sha256
    );
    let public_grant = format!(
        "{}@{}@{}",
        public.summary.id, public.version.revision.id, public.version.revision.sha256
    );
    let private_grant = format!(
        "{}@{}@{}",
        private.summary.id, private.version.revision.id, private.version.revision.sha256
    );
    let pending_grant = format!(
        "{}@{}@{}",
        candidate_only.entity_id, candidate_only.revision.id, candidate_only.revision.sha256
    );
    let mut invalid = fixture_scene_grant(&manifest, 0);
    invalid.extend(["--allow-decision", &private_grant]);
    assert!(!demo.run(&invalid).status.success());
    let mut invalid = fixture_scene_grant(&manifest, 0);
    invalid.extend(["--allow-entity", &pending_grant]);
    assert!(!demo.run(&invalid).status.success());

    let mut args = fixture_scene_grant(&manifest, 0);
    args.extend([
        "--allow-entity",
        &entity_grant,
        "--allow-decision",
        &public_grant,
    ]);
    let mut mcp = McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 4);
    assert_eq!(tools[3]["name"], "query_canon");
    assert_eq!(
        mcp.call("tools/call", json!({"name": "report_issue"}))["error"]["code"],
        -32602
    );
    let first = &mcp.tool("query_canon", json!({"limit": 1}))["structuredContent"];
    assert_eq!(first["entries"][0]["id"], entity_id);
    assert_eq!(first["entries"][0]["revision"], json!(entity.revision));
    assert_eq!(first["entries"][0]["properties"]["role"], "Capitaine");
    assert_eq!(first["next_cursor"], 1);
    let next =
        &mcp.tool("query_canon", json!({"cursor": first["next_cursor"]}))["structuredContent"];
    assert_eq!(next["entries"][0]["decision"], "La garde attend au quai.");
    assert!(next["next_cursor"].is_null());
    assert!(!format!("{first}{next}").contains("PRIVATE_"));
    assert_eq!(
        mcp.tool("query_canon", json!({"query": "MAE\u{0308}LLE"}))["structuredContent"]["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        mcp.tool("query_canon", json!({"max_bytes": 40}))["isError"],
        true
    );
    assert_eq!(
        mcp.tool("query_canon", json!({"entity_id": private.summary.id}))["isError"],
        true
    );

    fs::write(&entity_path, markdown.replace("Capitaine", "Commandante")).unwrap();
    let successor = project
        .propose_entity(&entity_path, Some((entity.id, entity.revision)))
        .unwrap();
    project
        .approve_entity_candidate(successor.id, &successor.revision)
        .unwrap();
    let stale = mcp.tool("query_canon", json!({"query": "quai", "cursor": 1}));
    assert_eq!(stale["isError"], true);
    assert!(!stale.to_string().contains("Commandante"));
    assert!(mcp.finish().status.success());
    assert!(!demo.run(&args).status.success());
}

#[test]
fn mcp_submissions_preserve_source_until_an_author_accepts_an_exact_patch() {
    let demo = Demo::new();
    let original =
        "\u{feff}Le secret attend.\r\n\r\n***\r\n\r\nMaëlle veille.\r\n\r\nLa cloche sonne.\r\n";
    let source = demo._directory.path().join("report.md");
    fs::write(&source, original).unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let frozen = project.chapter(1).unwrap();
    let revision = frozen.revision();
    let chapter_id = frozen.chapter().document_id;
    let other = &revision.scenes[0].blocks[0];
    let target = &revision.scenes[1].blocks[0];
    let mut args = fixture_scene_grant(&manifest, 1);
    args.extend(["--allow-patch", "--allow-issue"]);
    let mut mcp = McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 5);
    assert_eq!(tools[3]["name"], "propose_patch");
    assert_eq!(tools[3]["annotations"]["destructiveHint"], false);
    assert_eq!(tools[4]["name"], "report_issue");
    assert_eq!(
        mcp.call("tools/call", json!({"name": "apply_patch"}))["error"]["code"],
        -32602
    );

    let hit =
        &mcp.tool("search_manuscript", json!({"query": "Maëlle"}))["structuredContent"]["hits"][0];
    assert_eq!(hit["block_sha256"], json!(target.sha256));
    assert_eq!(
        mcp.tool("get_scene", json!({}))["structuredContent"]["scene_sha256"],
        json!(revision.scenes[1].sha256)
    );
    let patch = |block, hash| {
        json!({"operations": [{"op": "replace_block", "block_id": block,
        "expected_before_hash": hash, "text": "Maëlle attend.\r\n"}]})
    };
    let valid_patch = patch(
        hit["source_ref"]["block_id"].clone(),
        hit["block_sha256"].clone(),
    );
    let mut tiny_patch = valid_patch.clone();
    tiny_patch["max_bytes"] = json!(20);
    assert_eq!(mcp.tool("propose_patch", tiny_patch)["isError"], true);
    assert_eq!(
        mcp.tool("propose_patch", patch(json!(other.id), json!(other.sha256)))["isError"],
        true
    );
    assert_eq!(
        mcp.tool(
            "propose_patch",
            patch(json!(target.id), json!(other.sha256))
        )["isError"],
        true
    );
    assert_eq!(
        mcp.tool(
            "propose_patch",
            json!({"operations": [{"op": "replace_document", "text": "Unscoped"}]})
        )["isError"],
        true
    );
    project.set_passage_lock(1, target.id, true).unwrap();
    assert_eq!(
        mcp.tool("propose_patch", valid_patch.clone())["isError"],
        true
    );
    project.set_passage_lock(1, target.id, false).unwrap();
    assert!(!demo.project.join(".narrative/patches").exists());

    let issue = json!({"title": "Check the character’s action", "description": "PRIVATE_ISSUE_NOTE", "source_ref": hit["source_ref"]});
    let mut out_of_scope = issue.clone();
    out_of_scope["source_ref"] = json!(revision.source_ref(chapter_id, other));
    assert_eq!(mcp.tool("report_issue", out_of_scope)["isError"], true);
    let mut inside_codepoint = issue.clone();
    inside_codepoint["source_ref"]["byte_range"]["start"] = json!(target.byte_range.start + 3);
    assert_eq!(mcp.tool("report_issue", inside_codepoint)["isError"], true);
    let mut tiny_issue = issue.clone();
    tiny_issue["max_bytes"] = json!(20);
    assert_eq!(mcp.tool("report_issue", tiny_issue)["isError"], true);
    assert_eq!(demo.json(&["mcp", "issues", "list"]), json!([]));

    let submitted = mcp.tool("propose_patch", valid_patch.clone());
    assert_eq!(mcp.tool("propose_patch", valid_patch.clone()), submitted);
    let patch_id = submitted["structuredContent"]["patch_id"].as_str().unwrap();
    let diff = demo.json(&["patch", "inspect", patch_id, "--json"]);
    assert_eq!(diff["hunks"][0]["before"], "Maëlle veille.\r\n");
    assert_eq!(diff["hunks"][0]["after"], "Maëlle attend.\r\n");
    assert_eq!(
        diff["result_sha256"],
        submitted["structuredContent"]["result_sha256"]
    );
    let reported = mcp.tool("report_issue", issue.clone());
    assert_eq!(mcp.tool("report_issue", issue.clone()), reported);
    assert!(!reported.to_string().contains("PRIVATE_ISSUE_NOTE"));
    let issue_id = reported["structuredContent"]["issue_id"].as_str().unwrap();
    let mut second = issue.clone();
    second["title"] = json!("Review the pacing");
    let second_report = mcp.tool("report_issue", second);
    let second_id = second_report["structuredContent"]["issue_id"]
        .as_str()
        .unwrap();
    assert_eq!(
        demo.json(&["mcp", "issues", "inspect", issue_id])["status"],
        "pending"
    );
    assert_eq!(
        demo.json(&["mcp", "issues", "accept", issue_id])["status"],
        "accepted"
    );
    assert!(
        !demo
            .run(&["mcp", "issues", "reject", issue_id])
            .status
            .success()
    );
    assert!(!demo.run(&["patch", "apply", patch_id]).status.success());
    let working = demo.project.join("manuscript/report.md");
    assert_eq!(fs::read_to_string(&working).unwrap(), original);
    demo.success(&["patch", "apply", patch_id, "--accept"]);
    assert_eq!(
        fs::read_to_string(working).unwrap(),
        original.replace("veille", "attend")
    );
    assert_eq!(project.load_snapshot(revision).unwrap(), original);
    assert_eq!(mcp.tool("propose_patch", valid_patch)["isError"], true);
    assert_eq!(mcp.tool("report_issue", issue)["isError"], true);
    assert!(
        !demo
            .run(&["mcp", "issues", "accept", second_id])
            .status
            .success()
    );
    assert_eq!(
        demo.json(&["mcp", "issues", "reject", second_id])["status"],
        "rejected"
    );
    let finished = mcp.finish();
    assert!(finished.status.success());
    assert!(!String::from_utf8_lossy(&finished.stderr).contains("PRIVATE_ISSUE_NOTE"));
}

#[test]
fn local_mcp_returns_bounded_exact_scene_evidence_and_rejects_stale_grants() {
    let demo = Demo::new();
    let manuscript = demo._directory.path().join("scope.md");
    let selected = format!(
        "\r\n# Le quai\r\n\r\nMaëlle lit « le signal ». {}\r\n\r\nMaëlle attend.\r\n\r\n",
        "Éclats ".repeat(90)
    );
    let source = format!(
        "\u{feff}CHAPTER_SECRET_BEFORE\r\n\r\n***\r\n{selected}***\r\n\r\nSCENE_SECRET_AFTER\r\n"
    );
    fs::write(&manuscript, &source).unwrap();
    demo.success(&["import", manuscript.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "STYLE_PRIVATE_CONTENT").unwrap();
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let scene = &revision["scenes"][1];
    let start = scene["byte_range"]["start"].as_u64().unwrap() as usize;
    let end = scene["byte_range"]["end"].as_u64().unwrap() as usize;
    let exact = &source[start..end];
    let grant = [
        "mcp",
        "serve",
        "--document",
        chapter["document_id"].as_str().unwrap(),
        "--revision",
        revision["id"].as_str().unwrap(),
        "--sha256",
        revision["sha256"].as_str().unwrap(),
        "--scene",
        scene["id"].as_str().unwrap(),
        "--budget",
        "2400",
    ];
    let mut mcp = McpClient::start(&demo, &grant);
    assert_eq!(
        mcp.call("tools/list", serde_json::json!({}))["error"]["code"],
        -32000
    );
    writeln!(mcp.child.stdin.as_mut().unwrap(), "not valid JSON").unwrap();
    assert_eq!(mcp.receive()["error"]["code"], -32700);
    let handshake = mcp.call("initialize", serde_json::json!({
        "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "fixture", "version": "1"}
    }));
    assert_eq!(handshake["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(handshake["result"]["serverInfo"]["name"], "plume");
    mcp.send(&serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let list = mcp.call("tools/list", serde_json::json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["search_manuscript", "get_scene", "build_context"]
    );
    assert!(
        tools
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(
        mcp.call(
            "tools/call",
            serde_json::json!({"name": "apply_patch", "arguments": {}})
        )["error"]["code"],
        -32602
    );
    assert_eq!(
        mcp.tool(
            "get_scene",
            serde_json::json!({"scene_id": revision["scenes"][0]["id"]})
        )["isError"],
        true
    );
    assert_eq!(
        mcp.tool("get_scene", serde_json::json!({"max_bytes": 2401}))["isError"],
        true
    );

    let mut joined = String::new();
    let mut pages = 0;
    let mut cursor = 0;
    loop {
        let response = mcp.tool(
            "get_scene",
            serde_json::json!({"cursor": cursor, "max_bytes": 590}),
        );
        let page = &response["structuredContent"];
        assert_eq!(page["scope"]["scene_id"], scene["id"]);
        assert_eq!(page["scope"]["revision_id"], revision["id"]);
        assert_eq!(page["scope"]["revision_sha256"], revision["sha256"]);
        assert_eq!(page["byte_range"]["start"], start + joined.len());
        let text = page["text"].as_str().unwrap();
        joined.push_str(text);
        assert_eq!(page["byte_range"]["end"], start + joined.len());
        let wire = response["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(wire).unwrap(), *page);
        assert!(wire.len() <= 590);
        pages += 1;
        let Some(next) = page["next_cursor"].as_u64() else {
            break;
        };
        assert!(next as usize > cursor && pages <= 8);
        cursor = next as usize;
    }
    assert!(pages > 1);
    assert_eq!(joined, exact);

    let first = mcp.tool(
        "search_manuscript",
        serde_json::json!({"query": "MAE\u{0308}LLE", "limit": 1}),
    );
    let first = &first["structuredContent"];
    assert_eq!(first["hits"][0]["text"], "Maëlle");
    let range = &first["hits"][0]["source_ref"]["byte_range"];
    let span_start = range["start"].as_u64().unwrap() as usize;
    let span_end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(&source[span_start..span_end], "Maëlle");
    let second = mcp.tool(
        "search_manuscript",
        serde_json::json!({"query": "Maëlle", "limit": 1, "cursor": first["next_cursor"]}),
    );
    assert_eq!(second["structuredContent"]["hits"][0]["text"], "Maëlle");
    assert!(second["structuredContent"]["next_cursor"].is_null());
    for query in ["CHAPTER_SECRET_BEFORE", "SCENE_SECRET_AFTER"] {
        assert_eq!(
            mcp.tool("search_manuscript", serde_json::json!({"query": query}))["structuredContent"]
                ["hits"],
            serde_json::json!([])
        );
    }

    let context = mcp.tool("build_context", serde_json::json!({}));
    assert_eq!(
        context["structuredContent"]["request"]["exact_scene"],
        exact
    );
    assert!(!context.to_string().contains("STYLE_PRIVATE_CONTENT"));
    assert_eq!(
        mcp.tool("build_context", serde_json::json!({"max_bytes": 120}))["isError"],
        true
    );
    assert!(!demo.project.join(".narrative/index.sqlite").exists());
    assert!(!demo.project.join(".narrative/usage").exists());
    assert_eq!(demo.json(&["inspect", "--json"]), manifest);
    assert_eq!(
        fs::read(demo.project.join("manuscript/scope.md")).unwrap(),
        source.as_bytes()
    );

    fs::write(
        demo.project.join("manuscript/scope.md"),
        source.replace("attend", "repart"),
    )
    .unwrap();
    let refused = mcp.tool("get_scene", serde_json::json!({}));
    assert_eq!(refused["isError"], true);
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("exact revision is unavailable or has changed")
    );
    demo.success(&["index"]);
    fs::write(demo.project.join("manuscript/scope.md"), &source).unwrap();
    demo.success(&["index"]);
    let restored = demo.json(&["inspect", "--json"]);
    let restored = restored["chapters"][0]["revisions"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(restored["sha256"], revision["sha256"]);
    assert_ne!(restored["id"], revision["id"]);
    assert_eq!(
        mcp.tool("get_scene", serde_json::json!({}))["isError"],
        true
    );
    mcp.child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&vec![b' '; 64 * 1024 + 1])
        .unwrap();
    let oversized = mcp.receive();
    assert_eq!(oversized["error"]["code"], -32700);
    assert_eq!(
        oversized["error"]["message"],
        "MCP frame exceeds the input limit"
    );
    drop(mcp.child.stdin.take());
    let finished = mcp.child.wait_with_output().unwrap();
    assert!(finished.status.success());
    let audit = String::from_utf8(finished.stderr).unwrap();
    assert!(!audit.contains("Maëlle"));
    assert!(!audit.contains("PRIVATE_CONTENT"));
    for line in audit.lines() {
        let receipt: Value = serde_json::from_str(line).unwrap();
        assert_eq!(receipt["billing_mode"], "external_unknown");
        assert_eq!(receipt["scope"]["scene_id"], scene["id"]);
    }
    assert!(audit.contains("result_sha256"));
    assert!(audit.contains("rejected"));
}

impl Demo {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let demo = Self {
            project: directory.path().join("Book"),
            _directory: directory,
        };
        demo.success(&["init", demo.project.to_str().unwrap(), "--source", "fr-FR"]);
        demo
    }

    fn run(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_plume"))
            .arg("--project")
            .arg(&self.project)
            .args(arguments)
            .env_remove("OPENAI_API_KEY")
            .output()
            .unwrap()
    }

    fn success(&self, arguments: &[&str]) -> Output {
        let output = self.run(arguments);
        assert!(
            output.status.success(),
            "plume {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_slice(&self.success(arguments).stdout).unwrap()
    }
}

fn prepare_local_review(demo: &Demo, origin: &str) -> Value {
    let source = demo._directory.path().join("local.md");
    fs::write(&source, "Maëlle attend.\r\n").unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Gardez la voix du texte.").unwrap();

    demo.json(&[
        "workflow",
        "prepare",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--model",
        "fixture-local",
        "--context-window",
        "4096",
        "--budget",
        "3000",
        "--local-endpoint",
        origin,
    ])
}

#[test]
fn local_workflow_previews_the_connection_and_requires_approval() {
    let demo = Demo::new();
    let planned = prepare_local_review(&demo, "http://127.0.0.1:8080");
    assert_eq!(planned["route"]["provider"], "llama_cpp");
    assert_eq!(planned["route"]["auth_mode"], "none");
    assert_eq!(planned["route"]["billing_mode"], "local");
    let id = planned["workflow"]["id"].as_str().unwrap();
    let denied = demo.run(&["workflow", "run", id]);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("approve its exact plan digest"));
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
#[ignore = "requires opening a loopback socket for the synthetic HTTP server"]
fn local_workflow_approves_the_exact_request_and_records_local_usage() {
    let demo = Demo::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let planned = prepare_local_review(&demo, &origin);
    let id = planned["workflow"]["id"].as_str().unwrap();
    let approval = planned["workflow"]["plan_sha256"].as_str().unwrap();

    let request_hash = planned["plan"]["request_sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "POST /v1/chat/completions HTTP/1.1");
        let mut length = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            let header = line.trim_end().to_ascii_lowercase();
            if header.is_empty() {
                break;
            }
            assert!(!header.starts_with("authorization:"));
            if let Some(value) = header.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        assert_eq!(
            narrative_core::ContentHash::of(&body).to_string(),
            request_hash
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["model"], "fixture-local");
        assert_eq!(body["response_format"]["type"], "json_object");
        assert_eq!(body["stream"], false);
        let evidence: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert!(
            evidence["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["text"] == "Maëlle attend.\r\n")
        );
        let result = r#"{"id":"fixture","model":"fixture-local","choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"{\"findings\":[]}"}}],"usage":{"prompt_tokens":51,"completion_tokens":5,"total_tokens":56}}"#;
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{result}", result.len()).unwrap();
    });
    let output = demo.run(&["workflow", "run", id, "--approve-plan", approval]);
    let completed: Value = serde_json::from_slice(&output.stdout).unwrap();
    let run = completed["workflow"]["provider_run_id"].as_str().unwrap();
    let ledger = fs::read(demo.project.join(format!(".narrative/usage/{run}-1.json"))).unwrap();
    let receipt: Value = serde_json::from_slice(&ledger).unwrap();
    assert!(
        output.status.success(),
        "{}\n{receipt}",
        String::from_utf8_lossy(&output.stderr)
    );
    server.join().unwrap();
    assert_eq!(completed["workflow"]["status"], "succeeded");
    assert_eq!(receipt["billing_mode"], "local");
    assert_eq!(receipt["result"]["usage"]["input_tokens"], 51);
    assert_eq!(receipt["request_sha256"], planned["plan"]["request_sha256"]);
    assert!(!String::from_utf8_lossy(&ledger).contains("Maëlle"));
}

#[test]
fn cli_metered_recovery_only_previews_and_refuses_the_subscription_digest() {
    use narrative_providers::SubscriptionPreview;
    use narrative_workflows::{Model, ReviewOptions, prepare_review};

    let demo = Demo::new();
    let source = demo._directory.path().join("resume.md");
    fs::write(&source, "Maëlle attend.\n").unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Gardez la voix du texte.").unwrap();
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let connection_id = uuid::Uuid::new_v4();
    let preview = prepare_review(
        &project,
        1,
        1,
        ReviewOptions {
            input_cap: 4000,
            pins: vec![],
            excludes: vec![],
            query: None,
        },
        Model::Subscription {
            connection_id,
            model: "fixture".into(),
        },
        &SubscriptionPreview {
            model: "fixture",
            connection: &connection_id.to_string(),
        },
    )
    .unwrap();
    let id = preview.workflow.id.to_string();
    let blocked = demo.run(&["workflow", "run", &id]);
    assert!(!blocked.status.success());
    let blocked: Value = serde_json::from_slice(&blocked.stdout).unwrap();
    assert_eq!(
        blocked["workflow"]["pause_reason"],
        "entitlement_unavailable"
    );

    let recovery = demo.json(&[
        "workflow",
        "prepare-metered-recovery",
        &id,
        "--model",
        "fixture",
        "--context-window",
        "8000",
    ]);
    assert_eq!(recovery["route"]["billing_mode"], "metered_api");
    assert_eq!(recovery["workflow"]["status"], "pending");
    assert_eq!(recovery["previous_checkpoint"], blocked["workflow"]);
    let stale_digest = demo.run(&[
        "workflow",
        "run",
        &id,
        "--approve-plan",
        &preview.workflow.plan_sha256.to_string(),
    ]);
    assert!(!stale_digest.status.success());
    assert!(
        String::from_utf8_lossy(&stale_digest.stderr).contains("approve its exact plan digest")
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn cli_save_undo_and_restore_record_revision_history() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let original = "\u{feff}# Gare\r\n\r\nLe quai dort.";
    fs::write(&source_path, original).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);

    let manifest = demo.json(&["inspect", "--json"]);
    let imported = &manifest["chapters"][0]["revisions"][0];
    let base_id = imported["id"].as_str().unwrap();
    let edited_path = demo._directory.path().join("edited.md");
    let revised = original.replace("dort", "se remplit");
    fs::write(&edited_path, &revised).unwrap();
    let saved = demo.json(&[
        "save",
        "--chapter",
        "1",
        "--base",
        base_id,
        "--from",
        edited_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(saved["changed"], true);
    let saved_id = saved["revision_id"].as_str().unwrap();
    let working = demo.project.join("manuscript/chapter.md");
    assert_eq!(fs::read(&working).unwrap(), revised.as_bytes());
    assert_eq!(
        demo.run(&["undo", "--chapter", "1", "--base", saved_id])
            .status
            .code(),
        Some(2)
    );
    let undone = demo.json(&[
        "undo",
        "--chapter",
        "1",
        "--base",
        saved_id,
        "--accept",
        "--json",
    ]);
    assert_eq!(undone["revision_sha256"], imported["sha256"]);
    assert_eq!(fs::read(&working).unwrap(), original.as_bytes());

    let current_id = undone["revision_id"].as_str().unwrap();
    let restore = [
        "restore",
        "--chapter",
        "1",
        "--base",
        current_id,
        "--revision",
        saved_id,
    ];
    assert_eq!(demo.run(&restore).status.code(), Some(2));
    let mut accepted = restore.to_vec();
    accepted.extend(["--accept", "--json"]);
    let restored = demo.json(&accepted);
    assert_eq!(restored["revision_sha256"], saved["revision_sha256"]);
    assert_eq!(fs::read(&working).unwrap(), revised.as_bytes());
    let history = demo.json(&["inspect", "--json"]);
    let revisions = history["chapters"][0]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 4);
    assert_eq!(revisions[2]["restored_from_revision_id"], base_id);
    assert_eq!(revisions[3]["restored_from_revision_id"], saved_id);
    assert!(demo.json(&["recover", "--json"]).is_null());
}

#[test]
fn cli_reconciled_identity_keeps_old_patches_stale_and_locks_exact() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let original = "# Gare\n\nLa cloche du quai sonne trois fois.\n\nLe train repart.\n";
    fs::write(&source_path, original).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let base = &manifest["chapters"][0]["revisions"][0];
    let block = &base["scenes"][0]["blocks"][1];
    let id = block["id"].as_str().unwrap();
    let proposal_path = demo._directory.path().join("patch.json");
    let write_proposal = |revision: &Value, target: &Value, text| {
        fs::write(
            &proposal_path,
            serde_json::to_vec(&serde_json::json!({
                "schema_version": 1,
                "base_revision_id": revision["id"],
                "base_revision": revision["sha256"],
                "operations": [{
                    "op": "replace_block",
                    "block_id": target["id"],
                    "expected_before_hash": target["sha256"],
                    "text": text
                }]
            }))
            .unwrap(),
        )
        .unwrap();
    };
    let propose = [
        "patch",
        "propose",
        proposal_path.to_str().unwrap(),
        "--chapter",
        "1",
        "--scene",
        "1",
        "--json",
    ];
    write_proposal(base, block, "La cloche du quai ne sonne plus.\n");
    let patch = demo.json(&propose);
    demo.success(&["patch", "lock", "--chapter", "1", "--block", id]);

    let changed = original.replace("trois", "deux");
    let working = demo.project.join("manuscript/chapter.md");
    fs::write(&working, &changed).unwrap();
    demo.success(&["index"]);
    let manifest = demo.json(&["inspect", "--json"]);
    let next = &manifest["chapters"][0]["revisions"][1];
    let edited = &next["scenes"][0]["blocks"][1];
    assert_eq!(edited["id"], id);
    assert_ne!(edited["sha256"], block["sha256"]);

    let stale = demo.run(&[
        "patch",
        "apply",
        patch["patch_id"].as_str().unwrap(),
        "--accept",
    ]);
    assert_eq!(stale.status.code(), Some(1));
    assert!(
        std::str::from_utf8(&stale.stderr)
            .unwrap()
            .contains("base revision is stale")
    );
    write_proposal(
        next,
        &next["scenes"][0]["blocks"][2],
        "Le train s'arrête.\n",
    );
    let locked = demo.run(&propose);
    assert_eq!(locked.status.code(), Some(1));
    assert!(
        std::str::from_utf8(&locked.stderr)
            .unwrap()
            .contains("locked block")
    );
    assert_eq!(fs::read_to_string(working).unwrap(), changed);
}

#[test]
fn patch_cli_requires_acceptance_and_publishes_the_reviewed_revision() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let source = "# Gare\n\nLa porte grince.\n\nLe quai reste vide.\n";
    fs::write(&source_path, source).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);

    let manifest = demo.json(&["inspect", "--json"]);
    let base = &manifest["chapters"][0]["revisions"][0];
    let block = &base["scenes"][0]["blocks"][1];
    let proposal_path = demo._directory.path().join("patch.json");
    fs::write(
        &proposal_path,
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "base_revision_id": base["id"],
            "base_revision": base["sha256"],
            "operations": [{
                "op": "replace_block",
                "block_id": block["id"],
                "expected_before_hash": block["sha256"],
                "text": "La porte claque.\n"
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let review = demo.json(&[
        "patch",
        "propose",
        proposal_path.to_str().unwrap(),
        "--chapter",
        "1",
        "--scene",
        "1",
        "--json",
    ]);
    let patch_id = review["patch_id"].as_str().unwrap();
    let inspection = demo.success(&["patch", "inspect", patch_id]);
    let diff = std::str::from_utf8(&inspection.stdout).unwrap();
    assert!(diff.contains("- La porte grince."));
    assert!(diff.contains("+ La porte claque."));
    let working = demo.project.join("manuscript/chapter.md");
    assert_eq!(fs::read_to_string(&working).unwrap(), source);

    let refused = demo.run(&["patch", "apply", patch_id]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--accept"));
    assert_eq!(fs::read_to_string(&working).unwrap(), source);
    let applied = demo.json(&["patch", "apply", patch_id, "--accept", "--json"]);
    assert_eq!(applied["revision_sha256"], review["result_sha256"]);
    assert_eq!(
        fs::read_to_string(&working).unwrap(),
        source.replace("grince", "claque")
    );
    let search = demo.json(&["search", "porte claque", "--json"]);
    assert_eq!(
        search["hits"][0]["source_ref"]["revision_id"],
        applied["revision_id"]
    );
}

#[test]
fn patch_cli_requires_explicit_scope_for_a_whole_document_replacement() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let source = "# Gare\n\nLa porte grince.\n";
    fs::write(&source_path, source).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);

    let manifest = demo.json(&["inspect", "--json"]);
    let base = &manifest["chapters"][0]["revisions"][0];
    let proposal_path = demo._directory.path().join("patch.json");
    let replacement = "# Quai\n\nLa pendule retarde.\n";
    fs::write(
        &proposal_path,
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "base_revision_id": base["id"],
            "base_revision": base["sha256"],
            "operations": [{ "op": "replace_document", "text": replacement }]
        }))
        .unwrap(),
    )
    .unwrap();

    let mut args = vec![
        "patch",
        "propose",
        proposal_path.to_str().unwrap(),
        "--chapter",
        "1",
    ];
    assert_eq!(demo.run(&args).status.code(), Some(2));
    args.extend(["--scene", "1", "--whole-document"]);
    assert_eq!(demo.run(&args).status.code(), Some(2));
    args.truncate(5);
    args.extend(["--whole-document", "--json"]);
    let review = demo.json(&args);
    assert!(review["scene_id"].is_null());
    assert_eq!(review["hunks"][0]["operation"], "replace_document");
    assert_eq!(review["hunks"][0]["before"], source);
    assert_eq!(review["hunks"][0]["after"], replacement);
    let patch_id = review["patch_id"].as_str().unwrap();
    let result = demo.json(&["patch", "apply", patch_id, "--accept", "--json"]);
    assert_eq!(result["revision_sha256"], review["result_sha256"]);
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/chapter.md")).unwrap(),
        replacement
    );
}

#[test]
fn cli_proofreading_requires_rules_and_budgets_the_full_serialized_request() {
    let demo = Demo::new();
    let path = demo._directory.path().join("proof.md");
    let original = "# Gare\r\n\r\nLa cloche du quai sonne trois fois.\r\n\r\n« Le train part », dit Maëlle.\r\n\r\nLe quai se vide.\r\n";
    fs::write(&path, original).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let revision = &manifest["chapters"][0]["revisions"][0];
    let records = revision["scenes"][0]["blocks"].as_array().unwrap();
    let selected = records[2]["id"].as_str().unwrap();
    let pinned = records[0]["id"].as_str().unwrap();
    let excluded = records[3]["id"].as_str().unwrap();
    let args = [
        "context",
        "build",
        "--task",
        "proofread",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--block",
        selected,
        "--pin",
        pinned,
        "--pin",
        pinned,
        "--exclude",
        excluded,
        "--dry-run",
    ];
    let mut ample = args.to_vec();
    ample.extend(["--budget", "6000"]);
    let missing = demo.run(&ample);
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("STYLE.md"));

    fs::write(demo.project.join("STYLE.md"), "Use French guillemets.\r\n").unwrap();
    fs::write(demo.project.join("BOOK.md"), "Keep Maëlle's spelling.\n").unwrap();
    let packet = demo.json(&ample);
    assert_eq!(packet["task"], "proofread");
    assert_eq!(
        packet["selection"]["block_ids"],
        serde_json::json!([selected])
    );
    assert_eq!(packet["selection"]["revision_id"], revision["id"]);
    let items = packet["items"].as_array().unwrap();
    let evidence = packet["request"]["evidence"].as_array().unwrap();
    assert_eq!(items.len(), evidence.len());
    assert_eq!(items[0]["sources"][0]["path"], "BOOK.md");
    assert_eq!(items[1]["sources"][0]["path"], "STYLE.md");
    assert_eq!(evidence[2]["role"], "selection");
    assert_eq!(evidence[2]["text"], "« Le train part », dit Maëlle.\r\n");
    assert_eq!(items[2]["sources"][0]["block_id"], selected);
    assert_eq!(
        items
            .iter()
            .filter(|item| item["kind"] == "pinned_block")
            .count(),
        1
    );
    assert_eq!(
        items
            .iter()
            .filter(|item| item["kind"] == "neighbor_block")
            .count(),
        1
    );
    assert!(!packet["request"].to_string().contains("Le quai se vide"));
    let excluded_items = packet["excluded"].as_array().unwrap();
    assert!(
        excluded_items
            .iter()
            .any(|item| item["reason"] == "exact span already included")
    );
    assert!(
        excluded_items
            .iter()
            .any(|item| item["reason"] == "excluded by the author")
    );
    assert_eq!(
        packet["estimate"]["input_tokens"].as_u64().unwrap() as usize,
        serde_json::to_vec(&packet["request"]).unwrap().len()
    );

    let mut required_only = packet["request"].clone();
    required_only["evidence"] = Value::Array(
        items
            .iter()
            .zip(evidence)
            .filter(|(item, _)| item["required"] == true)
            .map(|(_, payload)| payload.clone())
            .collect(),
    );
    let needed = serde_json::to_vec(&required_only).unwrap().len();
    let exact = needed.to_string();
    let mut tight = args.to_vec();
    tight.extend(["--budget", &exact]);
    let tight = demo.json(&tight);
    assert_eq!(tight["request"], required_only);
    assert!(
        tight["excluded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["reason"] == "input budget")
    );
    let insufficient = (needed - 1).to_string();
    let mut small = args.to_vec();
    small.extend(["--budget", &insufficient]);
    let failure = demo.run(&small);
    assert_eq!(failure.status.code(), Some(1));
    assert!(failure.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&failure.stderr)
            .contains(&format!("needs {needed} estimated input tokens"))
    );

    let mut forbidden = ample;
    forbidden.extend(["--exclude", pinned]);
    assert!(String::from_utf8_lossy(&demo.run(&forbidden).stderr).contains("cannot be excluded"));
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/proof.md")).unwrap(),
        original
    );
    assert_eq!(demo.json(&["inspect", "--json"]), manifest);
}

#[test]
fn cli_literary_review_uses_scoped_lexical_evidence_and_source_linked_summary() {
    let demo = Demo::new();
    let one = demo._directory.path().join("book.md");
    let another = demo._directory.path().join("unrelated.md");
    let past = format!(
        "Mina trouve un billet. {} Fin exacte du passage.\n",
        "Une ligne dans le registre. ".repeat(14)
    );
    let selected = "Le train glisse sur les rails.\n\nMaëlle garde le silence.\n";
    let source = format!(
        "{past}\nDeuxième mention de Mina à omettre.\n\n***\n\n# La gare\n\nLe personnel a fermé les grilles.\n\n***\n\n{selected}\n***\n\nMina révèle le secret du dernier acte.\n"
    );
    fs::write(&one, &source).unwrap();
    fs::write(&another, "Mina Mina Mina. Un autre chapitre.\n").unwrap();
    demo.success(&["import", one.to_str().unwrap(), another.to_str().unwrap()]);
    fs::write(
        demo.project.join("STYLE.md"),
        "Keep the narration understated.\n",
    )
    .unwrap();
    fs::create_dir(demo.project.join("planning")).unwrap();
    fs::write(
        demo.project.join("planning/private.md"),
        "Hidden planning conclusion.",
    )
    .unwrap();

    let manifest = demo.json(&["inspect", "--json"]);
    let revision = &manifest["chapters"][0]["revisions"][0];
    let scenes = revision["scenes"].as_array().unwrap();
    let exclusion = scenes[0]["blocks"][1]["id"].as_str().unwrap();
    let base_args = [
        "context",
        "build",
        "--task",
        "literary_review",
        "--chapter",
        "1",
        "--scene",
        "3",
        "--query",
        "MINA",
        "--exclude",
        exclusion,
        "--dry-run",
        "--budget",
        "6000",
    ];
    let packet = demo.json(&base_args);
    let evidence = packet["request"]["evidence"].as_array().unwrap();
    let items = packet["items"].as_array().unwrap();
    let payload = |kind: &str| {
        items
            .iter()
            .zip(evidence)
            .find(|(item, _)| item["kind"] == kind)
            .unwrap()
    };
    let (selected_item, text) = payload("selected_scene");
    let range = &scenes[2]["byte_range"];
    let start = range["start"].as_u64().unwrap() as usize;
    let end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(text["text"], &source[start..end]);
    assert_eq!(selected_item["sources"][0]["scene_id"], scenes[2]["id"]);
    let (lexical, raw) = payload("lexical_match");
    assert_eq!(raw["text"], past);
    assert!(raw["text"].as_str().unwrap().len() > 240);
    assert_eq!(
        lexical["sources"][0]["block_id"],
        scenes[0]["blocks"][0]["id"]
    );
    let (summary, _) = payload("scene_summary");
    assert_eq!(summary["representation"], "structural_summary");
    assert_eq!(summary["sources"][0]["scene_id"], scenes[1]["id"]);
    assert_eq!(
        summary["sources"][1]["block_id"],
        scenes[1]["blocks"][0]["id"]
    );
    let rendered = packet["request"].to_string();
    for outside_scope in [
        "secret du dernier acte",
        "Un autre chapitre",
        "Hidden planning conclusion",
        "à omettre",
    ] {
        assert!(!rendered.contains(outside_scope));
    }

    let mut future_pin = base_args.to_vec();
    future_pin.extend(["--pin", scenes[3]["blocks"][0]["id"].as_str().unwrap()]);
    let refusal = demo.run(&future_pin);
    assert_eq!(refusal.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refusal.stderr).contains("at or before the selected scene"));
}

#[test]
fn catalog_cli_requires_author_acceptance_and_survives_restart() {
    let demo = Demo::new();
    let draft = demo._directory.path().join("guard.md");
    let original = "+++\r\nschema_version = 1\r\nkind = \"character\"\r\nname = \"Maëlle\"\r\naliases = [\"La garde\"]\r\n+++\r\n\r\nElle attend sous la marquise.\r\n";
    fs::write(&draft, original).unwrap();
    let candidate = demo.json(&["catalog", "propose", draft.to_str().unwrap()]);
    assert_eq!(candidate["status"], "pending");
    assert_eq!(demo.json(&["catalog", "list"]), serde_json::json!([]));
    assert_eq!(
        demo.json(&["catalog", "resolve", "La garde"])["status"],
        "missing"
    );
    let id = candidate["id"].as_str().unwrap();
    let revision = candidate["revision"]["id"].as_str().unwrap();
    let sha256 = candidate["revision"]["sha256"].as_str().unwrap();
    let approve = [
        "catalog",
        "approve",
        id,
        "--revision",
        revision,
        "--sha256",
        sha256,
    ];
    assert_eq!(demo.run(&approve).status.code(), Some(2));
    let mut approve = approve.to_vec();
    approve.push("--accept");
    let entity = demo.json(&approve);
    let entity_id = entity["id"].as_str().unwrap();
    assert_eq!(entity["id"], candidate["entity_id"]);
    assert_eq!(
        demo.json(&["catalog", "show", entity_id])["markdown"],
        original
    );
    let result = demo.json(&["catalog", "resolve", "LA GARDE"]);
    assert_eq!(result["status"], "unique");
    assert_eq!(result["entity_id"], entity_id);
    assert_eq!(
        demo.json(&["catalog", "candidate", id])["status"],
        "approved"
    );
    assert_eq!(
        demo.json(&["catalog", "list", "--query", "MAËLLE"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn decision_cli_requires_acceptance_and_reopens_a_separate_revision() {
    let demo = Demo::new();
    let path = demo._directory.path().join("decision.json");
    let definition = |decision: &str| serde_json::json!({"schema_version":1,"scope":{"kind":"book"},"decision":decision,"rationale":"Keep the scene consistent."});
    let first = "The letter opens at the second signal.";
    let second = "The letter opens at dawn.";
    fs::write(&path, definition(first).to_string()).unwrap();
    let proposal = demo.json(&[
        "decision",
        "propose",
        path.to_str().unwrap(),
        "--actor",
        "Test author",
    ]);
    assert_eq!(proposal["status"], "proposed");
    assert_eq!(demo.json(&["decision", "list"]), serde_json::json!([]));
    let id = proposal["id"].as_str().unwrap();
    let revision = proposal["version"]["revision"]["id"].as_str().unwrap();
    let sha256 = proposal["version"]["revision"]["sha256"].as_str().unwrap();
    let approve = [
        "decision",
        "approve",
        id,
        "--revision",
        revision,
        "--sha256",
        sha256,
    ];
    assert_eq!(demo.run(&approve).status.code(), Some(2));
    let mut approved_args = approve.to_vec();
    approved_args.extend(["--accept", "--actor", "Test author"]);
    assert_eq!(demo.json(&approved_args)["status"], "approved");

    let opened = demo.json(&[
        "decision",
        "reopen",
        id,
        "--revision",
        revision,
        "--sha256",
        sha256,
    ]);
    assert_eq!(opened["status"], "reopened");
    assert_eq!(opened["active_revision"]["id"], revision);
    assert_ne!(opened["version"]["revision"]["id"], revision);
    assert_eq!(opened["version"]["revision"]["sha256"], sha256);
    let opened_id = opened["version"]["revision"]["id"].as_str().unwrap();
    fs::write(&path, definition(second).to_string()).unwrap();
    let candidate = demo.json(&[
        "decision",
        "revise",
        id,
        path.to_str().unwrap(),
        "--revision",
        opened_id,
        "--sha256",
        sha256,
    ]);
    let successor = candidate["version"]["revision"]["id"].as_str().unwrap();
    let successor_sha = candidate["version"]["revision"]["sha256"].as_str().unwrap();
    let preview = demo.json(&[
        "decision",
        "impact",
        id,
        "--revision",
        successor,
        "--sha256",
        successor_sha,
    ]);
    assert_eq!(preview["before"]["decision"], first);
    assert_eq!(preview["after"]["decision"], second);
    assert_eq!(
        demo.json(&["decision", "show", id])["definition"]["decision"],
        first
    );
    let accepted = demo.json(&[
        "decision",
        "approve",
        id,
        "--revision",
        successor,
        "--sha256",
        successor_sha,
        "--accept",
    ]);
    assert_eq!(accepted["active_revision"]["id"], successor);
    assert_eq!(
        demo.json(&["decision", "show", id])["definition"]["decision"],
        second
    );
    assert_eq!(
        demo.json(&["decision", "show", id, "--revision", revision])["status"],
        "superseded"
    );
}

#[test]
fn workflow_review_persists_the_mock_result_across_commands() {
    let demo = Demo::new();
    let path = demo._directory.path().join("chapter.md");
    let manuscript = "La gare est vide.\r\n";
    fs::write(&path, manuscript).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Gardez une voix simple.").unwrap();
    let legacy = demo.run(&[
        "context",
        "build",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "6000",
        "--query",
        "gare",
    ]);
    assert_eq!(legacy.status.code(), Some(2));
    let prepare = [
        "workflow",
        "prepare",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "6000",
        "--query",
        "gare",
    ];
    let planned = demo.json(&prepare);
    let id = planned["workflow"]["id"].as_str().unwrap();
    assert_eq!(planned["workflow"]["status"], "pending");
    assert_eq!(planned["plan"]["model"]["provider"], "mock");
    assert_eq!(
        planned["context"]["request"]["evidence"][1]["text"],
        manuscript
    );
    let completed = demo.json(&["workflow", "run", id]);
    assert_eq!(completed["workflow"]["status"], "succeeded");
    assert_eq!(completed["review"]["findings"], serde_json::json!([]));
    assert_eq!(
        completed["review"]["selection"],
        planned["plan"]["selection"]
    );
    assert_eq!(demo.json(&["workflow", "run", id]), completed);
    let inspected = demo.json(&["workflow", "inspect", id, "--context"]);
    assert_eq!(inspected["context"], planned["context"]);
    assert_eq!(inspected["review"], completed["review"]);
    assert_eq!(
        fs::read(demo.project.join("manuscript/chapter.md")).unwrap(),
        manuscript.as_bytes()
    );

    let pending = demo.json(&prepare);
    let cancelled_id = pending["workflow"]["id"].as_str().unwrap();
    assert_eq!(
        demo.json(&["workflow", "cancel", cancelled_id])["status"],
        "cancelled"
    );
    let cancelled = demo.json(&["workflow", "run", cancelled_id]);
    assert_eq!(cancelled["workflow"]["status"], "cancelled");
    assert!(cancelled["review"].is_null());
}

#[test]
fn workflow_proofread_hands_an_exact_proposal_to_patch_review_and_acceptance() {
    let demo = Demo::new();
    let path = demo._directory.path().join("chapter.md");
    let source = "Les voyageur attendent.\r\n\r\nMaëlle garde la lettre.\r\n";
    fs::write(&path, source).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Gardez une voix simple.").unwrap();
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let frozen = project.chapter(1).unwrap();
    let block = frozen.revision().scenes[0].blocks[0].id.to_string();
    let planned = demo.json(&[
        "workflow",
        "prepare",
        "--task",
        "proofread",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--block",
        &block,
        "--budget",
        "6000",
    ]);
    let id = planned["workflow"]["id"].as_str().unwrap();
    let provider = narrative_providers::MockProvider;
    let narrative_workflows::Begin::Started(execution) =
        narrative_workflows::begin(&project, id.parse().unwrap(), &provider, None).unwrap()
    else {
        panic!("expected a pending patch workflow");
    };
    let correction = "Les voyageurs attendent.\r\n";
    let simulated =
        serde_json::json!({"replacements":[{"selection_index":1,"text":correction}]}).to_string();
    execution
        .finish(
            &project,
            &provider,
            narrative_workflows::Completion::Response(&simulated),
            None,
        )
        .unwrap();
    let workflow = demo.json(&["workflow", "run", id]);
    assert_eq!(workflow["workflow"]["status"], "needs_review");
    let patch = &workflow["patch"];
    let patch_id = patch["patch_id"].as_str().unwrap();
    assert_eq!(demo.json(&["patch", "inspect", patch_id, "--json"]), *patch);
    assert_eq!(patch["hunks"][0]["after"], correction);
    let working = demo.project.join("manuscript/chapter.md");
    assert_eq!(
        demo.run(&["patch", "apply", patch_id]).status.code(),
        Some(2)
    );
    assert_eq!(fs::read_to_string(&working).unwrap(), source);
    let accepted = demo.json(&["patch", "apply", patch_id, "--accept", "--json"]);
    assert_eq!(accepted["revision_sha256"], patch["result_sha256"]);
    assert_eq!(
        fs::read_to_string(working).unwrap(),
        source.replace("Les voyageur attendent.\r\n", correction)
    );
    assert_eq!(demo.json(&["workflow", "inspect", id])["patch"], *patch);
}

#[test]
fn remote_context_preview_binds_approval_to_wire_body_and_revision_evidence() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    fs::write(
        &source_path,
        "« Où ? »\r\n\r\n***\r\n\r\nLe train arrive.\r\n",
    )
    .unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);
    let style = demo.project.join("STYLE.md");
    fs::write(&style, "Use guillemets.\n").unwrap();
    let args = [
        "context",
        "run",
        "--task",
        "literary_review",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--model",
        "fixture-model",
        "--context-window",
        "4096",
        "--max-output-tokens",
        "1024",
        "--budget",
        "6000",
    ];
    let mut dry_run = args.to_vec();
    dry_run.push("--dry-run");
    let preview = demo.json(&dry_run);
    assert_eq!(preview, demo.json(&args));
    assert_eq!(preview["packet"]["input_cap"], 2944);
    assert_eq!(
        preview["packet"]["estimate"]["method"],
        "one_per_responses_json_utf8_byte"
    );
    assert_eq!(
        preview["packet"]["request"]["evidence"][1]["text"],
        "« Où ? »\r\n\r\n"
    );
    let approved = preview["approve_request"].as_str().unwrap();
    assert_eq!(approved.len(), 64);
    let ledger = demo.project.join(".narrative/usage");
    assert!(!ledger.exists());

    fs::write(&style, "Keep French guillemets.\n").unwrap();
    let new_preview = demo.json(&args);
    assert_ne!(new_preview["approve_request"], approved);
    let mut send = args.to_vec();
    send.extend(["--approve-request", approved]);
    let rejected = demo.run(&send);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("evidence changed since preview"));
    assert!(!ledger.exists());

    fs::write(style, "Use guillemets.\n").unwrap();
    fs::write(
        demo.project.join("manuscript/chapter.md"),
        "« Où ? »\r\n\r\n***\r\n\r\nLe train repart.\r\n",
    )
    .unwrap();
    demo.success(&["index"]);
    let updated = demo.json(&args);
    assert_eq!(updated["request_sha256"], preview["request_sha256"]);
    assert_ne!(
        updated["packet"]["selection"]["revision_id"],
        preview["packet"]["selection"]["revision_id"]
    );
    assert_ne!(updated["approve_request"], approved);
    let rejected = demo.run(&send);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("evidence changed since preview"));
    assert!(!ledger.exists());
}

#[test]
fn benchmark_pairs_exact_selections_and_distinguishes_overflow_from_actual_usage() {
    let demo = Demo::new();
    let args = ["benchmark", "run", "--suite", "editorial", "--json"];
    let report = demo.json(&args);
    assert_eq!(report["run_mode"], "offline_estimate");
    let cases = report["cases"].as_array().unwrap();
    assert_eq!(
        cases
            .iter()
            .map(|case| case["task"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["proofread", "rewrite_scene"]
    );
    for case in cases {
        let rows = case["variants"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row["baseline"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["B0", "B1", "B2"]
        );
        let full = rows[0]["estimate"]["input_tokens"].as_u64().unwrap();
        let rolling = rows[1]["estimate"]["input_tokens"].as_u64().unwrap();
        let lexical = rows[2]["estimate"]["input_tokens"].as_u64().unwrap();
        assert!(full > rolling && full > lexical);
        let lexical_ranges = rows[2]["context_byte_ranges"].as_array().unwrap();
        assert_eq!(lexical_ranges.len(), 3);
        let scene_start = case["selection"]["scene_byte_range"]["start"]
            .as_u64()
            .unwrap();
        assert!(
            lexical_ranges
                .iter()
                .all(|range| range["end"].as_u64().unwrap() <= scene_start)
        );
        for row in rows {
            assert_eq!(row["status"], "estimated");
            assert!(row["final_attempt"].is_null());
            assert!(row["output"].is_null());
        }
    }
    let mut tight = args.to_vec();
    tight.extend(["--budget", "32"]);
    let tight = demo.json(&tight);
    let rows = tight["cases"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|case| case["variants"].as_array().unwrap());
    assert!(
        rows.into_iter()
            .all(|row| row["status"] == "overflow" && row["final_attempt"].is_null())
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn cli_scene_rewrite_requires_and_budgets_exact_lock_and_state_evidence() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let locked_text = "« J'attends ici », dit Maëlle.\r\n";
    let source = format!(
        "Maëlle arrive à la gare.\r\n\r\n***\r\n\r\nL'été se termine.\r\n\r\n{locked_text}\r\nLe quai se vide.\r\n\r\n***\r\n\r\nMaëlle lit la lettre perdue.\r\n"
    );
    fs::write(&source_path, &source).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Use French guillemets.\r\n").unwrap();
    fs::write(demo.project.join("BOOK.md"), "Keep third person.\n").unwrap();
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let earlier = &revision["scenes"][0]["blocks"][0];
    let scene = &revision["scenes"][1];
    let locked = &scene["blocks"][1];
    for block in [earlier, locked] {
        demo.success(&[
            "patch",
            "lock",
            "--chapter",
            "1",
            "--block",
            block["id"].as_str().unwrap(),
        ]);
    }
    let state_path = demo._directory.path().join("state.json");
    let state = format!(
        "\u{feff}{}\r\n",
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": 1,
            "document_id": chapter["document_id"],
            "revision_id": revision["id"],
            "revision_sha256": revision["sha256"],
            "scene_id": scene["id"],
            "characters": [{ "name": "Maëlle", "state": "Knows the platform number. Has yet to read the letter." }]
        }))
        .unwrap()
    );
    fs::write(&state_path, &state).unwrap();
    let base_args = [
        "context",
        "build",
        "--task",
        "rewrite_scene",
        "--chapter",
        "1",
        "--scene",
        "2",
        "--query",
        "Maëlle",
        "--character-state",
        state_path.to_str().unwrap(),
        "--dry-run",
        "--budget",
    ];
    let manifest_path = demo.project.join(".narrative/manifest.json");
    let old_manifest = fs::read(&manifest_path).unwrap();
    let mut args = base_args.to_vec();
    args.push("12000");
    let packet = demo.json(&args);
    let items = packet["items"].as_array().unwrap();
    let evidence = packet["request"]["evidence"].as_array().unwrap();
    assert_eq!(packet["task"], "rewrite_scene");
    assert_eq!(packet["selection"]["revision_id"], revision["id"]);
    assert_eq!(packet["selection"]["scene_id"], scene["id"]);
    assert_eq!(items.len(), evidence.len());
    assert_eq!(items[0]["sources"][0]["path"], "BOOK.md");
    assert_eq!(items[1]["sources"][0]["path"], "STYLE.md");
    let payload = |kind: &str| {
        items
            .iter()
            .zip(evidence)
            .find(|(item, _)| item["kind"] == kind)
            .unwrap()
    };
    let (state_item, state_payload) = payload("character_state");
    assert_eq!(state_item["required"], true);
    let state_ref = &state_item["sources"][0];
    assert_eq!(state_ref["revision_id"], revision["id"]);
    assert_eq!(state_ref["scene_id"], scene["id"]);
    assert_eq!(state_ref["byte_range"]["end"], state.len());
    let hash = narrative_core::ContentHash::of(state.as_bytes());
    assert_eq!(state_ref["sha256"], hash.as_str());
    assert_eq!(state_payload["role"], "character_state");
    assert_eq!(state_payload["text"], state);

    let (scene_item, scene_payload) = payload("selected_scene");
    assert_eq!(scene_item["required"], true);
    let start = scene["byte_range"]["start"].as_u64().unwrap() as usize;
    let end = scene["byte_range"]["end"].as_u64().unwrap() as usize;
    let exact_scene = scene_payload["text"].as_str().unwrap();
    assert_eq!(exact_scene, &source[start..end]);
    let (lock_item, lock_payload) = payload("passage_locks");
    assert_eq!(lock_item["required"], true);
    assert_eq!(lock_item["sources"][0]["scene_id"], scene["id"]);
    assert_eq!(lock_item["sources"][1]["block_id"], locked["id"]);
    assert_eq!(lock_item["sources"][1]["byte_range"], locked["byte_range"]);
    assert_eq!(lock_payload["role"], "passage_locks");
    let locks: Value = serde_json::from_str(lock_payload["text"].as_str().unwrap()).unwrap();
    assert_eq!(locks.as_array().unwrap().len(), 1);
    let constraint = &locks[0];
    assert_eq!(constraint["block_id"], locked["id"]);
    assert_eq!(constraint["sha256"], locked["sha256"]);
    let range = &constraint["byte_range_in_scene"];
    let lock_start = range["start"].as_u64().unwrap() as usize;
    let lock_end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(&exact_scene[lock_start..lock_end], locked_text);
    assert_eq!(
        evidence
            .iter()
            .filter(|item| item["text"].as_str().unwrap().contains(locked_text))
            .count(),
        1
    );
    assert!(
        items
            .iter()
            .any(|item| item["kind"] == "previous_scene_ending")
    );
    assert!(
        !packet["request"]
            .to_string()
            .contains("lit la lettre perdue")
    );
    assert_eq!(
        packet["estimate"]["input_tokens"],
        serde_json::to_vec(&packet["request"]).unwrap().len()
    );

    let mut required = packet["request"].clone();
    required["evidence"] = Value::Array(
        items
            .iter()
            .zip(evidence)
            .filter(|(item, _)| item["required"] == true)
            .map(|(_, payload)| payload.clone())
            .collect(),
    );
    let minimum = serde_json::to_vec(&required).unwrap().len();
    let tight = minimum.to_string();
    let mut args = base_args.to_vec();
    args.push(&tight);
    let exact_budget = demo.json(&args);
    assert_eq!(exact_budget["request"], required);
    assert!(
        exact_budget["excluded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| {
                item["kind"] == "previous_scene_ending" && item["reason"] == "input budget"
            })
    );
    let low = (minimum - 1).to_string();
    let mut args = base_args.to_vec();
    args.push(&low);
    let refusal = demo.run(&args);
    assert_eq!(refusal.status.code(), Some(1));
    assert!(refusal.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refusal.stderr).contains(&format!("needs {minimum}")));
    assert_eq!(fs::read(manifest_path).unwrap(), old_manifest);
    assert_eq!(
        fs::read(demo.project.join("manuscript/chapter.md")).unwrap(),
        source.as_bytes()
    );
}

#[test]
fn cli_scene_rewrite_rejects_missing_stale_or_invalid_state_and_drifted_locks() {
    let demo = Demo::new();
    let path = demo._directory.path().join("chapter.md");
    let source = "# Gare\n\nLa cloche du quai sonne trois fois.\n\nLe train repart.\n\n***\n\nLa nuit tombe.\n";
    fs::write(&path, source).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    fs::write(demo.project.join("STYLE.md"), "Follow house style.\n").unwrap();
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let scene = &revision["scenes"][0];
    let mut state = serde_json::json!({
        "schema_version": 1,
        "document_id": chapter["document_id"],
        "revision_id": revision["id"],
        "revision_sha256": revision["sha256"],
        "scene_id": scene["id"],
        "characters": []
    });
    let base_args = [
        "context",
        "build",
        "--task",
        "rewrite_scene",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "6000",
    ];
    let reject = |args: &[&str], message: &str| {
        let output = demo.run(args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{stderr}");
    };
    reject(&base_args, "requires --character-state");
    let state_path = demo._directory.path().join("state.json");
    let write = |state: &Value| fs::write(&state_path, state.to_string()).unwrap();
    let mut args = base_args.to_vec();
    args.extend(["--character-state", state_path.to_str().unwrap()]);
    write(&state);
    let mut review = args.clone();
    review[3] = "literary_review";
    reject(&review, "--character-state is available for rewrite_scene");
    let empty = demo.json(&args);
    assert!(
        empty["request"]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["role"] == "passage_locks" && item["text"] == "[]" })
    );

    state["scene_id"] = revision["scenes"][1]["id"].clone();
    write(&state);
    reject(
        &args,
        "must match the selected document, exact revision and scene",
    );
    state["scene_id"] = scene["id"].clone();
    state["revision_id"] = serde_json::json!(uuid::Uuid::nil());
    write(&state);
    reject(
        &args,
        "must match the selected document, exact revision and scene",
    );
    state["revision_id"] = revision["id"].clone();
    state["characters"] = serde_json::json!([{ "name": "Maëlle", "state": "  " }]);
    write(&state);
    reject(&args, "must have a nonempty name and state");

    let locked = &scene["blocks"][1];
    let locked_id = locked["id"].as_str().unwrap();
    demo.success(&["patch", "lock", "--chapter", "1", "--block", locked_id]);
    fs::write(
        demo.project.join("manuscript/chapter.md"),
        source.replace("trois", "deux"),
    )
    .unwrap();
    demo.success(&["index"]);
    let newer = demo.json(&["inspect", "--json"]);
    let next = &newer["chapters"][0]["revisions"][1];
    assert_eq!(next["scenes"][0]["blocks"][1]["id"], locked_id);
    assert_ne!(next["scenes"][0]["blocks"][1]["sha256"], locked["sha256"]);
    state["characters"] = serde_json::json!([]);
    state["revision_id"] = next["id"].clone();
    state["revision_sha256"] = next["sha256"].clone();
    state["scene_id"] = next["scenes"][0]["id"].clone();
    write(&state);
    reject(
        &args,
        &format!("locked block {locked_id} cannot be identified"),
    );
}

#[test]
fn cli_manual_scenes_are_shared_by_search_context_and_translation() {
    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    let source = "Arrivée au quai.\n\nLa cloche sonne.\n\nLe train repart.\n";
    fs::write(&source_path, source).unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);

    let manifest = demo.json(&["inspect", "--json"]);
    let before = &manifest["chapters"][0]["revisions"][0];
    let base = before["id"].as_str().unwrap();
    let anchor = &before["scenes"][0]["blocks"][1];
    let block = anchor["id"].as_str().unwrap();
    let split = demo.json(&[
        "scene",
        "split",
        "--chapter",
        "1",
        "--base",
        base,
        "--before",
        block,
        "--json",
    ]);
    assert_eq!(split["revision_sha256"], before["sha256"]);
    let split_id = split["revision_id"].as_str().unwrap();
    assert_ne!(split_id, base);
    let result = demo.json(&["search", "cloche sonne", "--json"]);
    let hit = &result["hits"][0];
    assert_eq!(hit["scene"], 2);
    assert_eq!(hit["scene_layout_resolved"], true);
    let preview = demo.json(&[
        "context",
        "build",
        "--chapter",
        "1",
        "--scene",
        "2",
        "--budget",
        "6000",
    ]);
    assert_eq!(
        preview["request"]["exact_scene"],
        "La cloche sonne.\n\nLe train repart.\n"
    );
    assert_eq!(preview["scene_id"], hit["scene_id"]);
    assert_eq!(preview["blocks"][0], hit["source_ref"]);
    let intake = demo.json(&[
        "translation",
        "intake",
        "--chapter",
        "1",
        "--target",
        "en-GB",
    ]);
    assert_eq!(
        intake["chapter_packet"]["scenes"][1]["scene_id"],
        hit["scene_id"]
    );

    let joined = demo.json(&[
        "scene",
        "join",
        "--chapter",
        "1",
        "--base",
        split_id,
        "--scene",
        "2",
        "--json",
    ]);
    let joined_id = joined["revision_id"].as_str().unwrap();
    let after = demo.json(&["inspect", "--json"]);
    assert_eq!(
        after["chapters"][0]["revisions"][2]["scenes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        demo.json(&[
            "scene",
            "reset",
            "--chapter",
            "1",
            "--base",
            joined_id,
            "--json"
        ])["changed"],
        true
    );
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/chapter.md")).unwrap(),
        source
    );
}

#[test]
fn cli_chapter_organization_updates_search_order_without_reindexing_text() {
    let demo = Demo::new();
    let one = demo._directory.path().join("one.md");
    let two = demo._directory.path().join("two.md");
    let source = "Signal.\n";
    fs::write(&one, source).unwrap();
    fs::write(&two, source).unwrap();
    demo.success(&["import", one.to_str().unwrap(), two.to_str().unwrap()]);
    let before = demo.json(&["search", "signal", "--json"]);
    let first = &before["hits"][0];
    let second = &before["hits"][1];
    assert_eq!(first["file_name"], "one.md");
    assert_eq!(second["file_name"], "two.md");
    let id = first["source_ref"]["document_id"].as_str().unwrap();

    let renamed = demo.json(&["chapter", "rename", id, "--to", "signal.md", "--json"]);
    assert_eq!(renamed["file_name"], "signal.md");
    assert_eq!(renamed["document_id"], id);
    let moved = demo.json(&["chapter", "move", id, "--to", "2", "--json"]);
    assert_eq!(moved["chapter"], 2);
    let indexing = demo.success(&["index"]);
    assert!(
        std::str::from_utf8(&indexing.stdout)
            .unwrap()
            .contains("Refreshed search for 0 chapter(s)")
    );

    let after = demo.json(&["search", "signal", "--json"]);
    assert_eq!(after["hits"][0]["file_name"], "two.md");
    assert_eq!(after["hits"][0]["source_ref"], second["source_ref"]);
    assert_eq!(after["hits"][1]["file_name"], "signal.md");
    assert_eq!(after["hits"][1]["source_ref"], first["source_ref"]);
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/signal.md")).unwrap(),
        source
    );
    assert!(!demo.project.join("manuscript/one.md").exists());
}

#[test]
fn cli_watch_records_an_external_edit_and_refreshes_search() {
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Stdio},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    struct WatchProcess(Child);

    impl Drop for WatchProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let demo = Demo::new();
    let source_path = demo._directory.path().join("chapter.md");
    fs::write(&source_path, "Le quai est vide.\r\n").unwrap();
    demo.success(&["import", source_path.to_str().unwrap()]);

    let child = Command::new(env!("CARGO_BIN_EXE_plume"))
        .arg("--project")
        .arg(&demo.project)
        .args(["watch", "--interval-ms", "30"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut watch = WatchProcess(child);
    let stdout = watch.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let expect_line = |expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = receiver
                .recv_timeout(remaining)
                .unwrap_or_else(|error| panic!("watch did not print {expected:?}: {error}"));
            if line == expected {
                break;
            }
        }
    };
    expect_line("Refreshed search for 1 chapter(s)");
    let changed = "La cloche sonne.\r\n";
    fs::write(demo.project.join("manuscript/chapter.md"), changed).unwrap();
    expect_line("Recorded revisions for 1 chapter(s)");
    expect_line("Refreshed search for 1 chapter(s)");
    drop(watch);
    reader.join().unwrap();

    let current = demo.json(&["inspect", "--json"]);
    let revisions = current["chapters"][0]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 2);
    let results = demo.json(&["search", "cloche sonne", "--json"]);
    assert_eq!(
        results["hits"][0]["source_ref"]["revision_id"],
        revisions[1]["id"]
    );
    assert_eq!(results["hits"][0]["preview"], changed);
}

#[test]
fn search_cli_returns_recorded_manuscript_references_and_refreshes_after_index() {
    let demo = Demo::new();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/manuscript/01-le-quai.md");
    demo.success(&["import", fixture.to_str().unwrap()]);

    let matches = demo.json(&["search", "ECOUTEZ PLUTOT", "--limit", "1", "--json"]);
    assert_eq!(matches["schema_version"], 1);
    let hits = matches["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit["chapter"], 1);
    assert_eq!(hit["scene"], 2);
    assert!(hit["preview"].as_str().unwrap().contains("Écoutez plutôt"));
    let preview = demo.json(&[
        "context",
        "build",
        "--chapter",
        "1",
        "--scene",
        "2",
        "--budget",
        "6000",
    ]);
    assert_eq!(hit["source_ref"], preview["blocks"][1]);

    let working = demo.project.join("manuscript/01-le-quai.md");
    fs::write(&working, "La sonnerie retentit.\n").unwrap();
    assert!(
        demo.json(&["search", "sonnerie", "--json"])["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    demo.success(&["index"]);
    let after = demo.json(&["search", "sonnerie", "--json"]);
    assert_ne!(
        after["hits"][0]["source_ref"]["revision_id"],
        hit["source_ref"]["revision_id"]
    );
    assert!(
        demo.json(&["search", "ecoutez", "--json"])["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn authoring_dry_run_uses_pinned_text_independent_read_grants_and_output_reserve() {
    let demo = Demo::new();
    let path = demo._directory.path().join("Draft.md");
    let saved = "\u{feff}Le signal arrive.\r\n\r\n***\r\n\r\nMaëlle 🌕 parle, puis se tait.\r\n\r\n***\r\n\r\nFuture secret.\r\n";
    fs::write(&path, saved).unwrap();
    demo.success(&["import", path.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let scene = |index: usize| {
        json!({
            "source": {"document_id": chapter["document_id"], "revision_id": revision["id"], "sha256": revision["sha256"]},
            "scene_id": revision["scenes"][index]["id"],
        })
    };
    let working = "\r\nMaëlle 🌕 chuchote, puis se tait.\r\n\r\n";
    fs::write(&path, working).unwrap();
    let start = "\nMaëlle 🌕 ".encode_utf16().count();
    let end = start + "chuchote".encode_utf16().count();
    let pin = |end: usize| {
        demo.json(&[
            "patch",
            "pin-range",
            "--chapter",
            "1",
            "--scene",
            "2",
            "--buffer",
            path.to_str().unwrap(),
            "--start-utf16",
            &start.to_string(),
            "--end-utf16",
            &end.to_string(),
        ])
    };
    let pinned = pin(end);
    let grant = &pinned["scope_sha256"];
    let spec_file = demo._directory.path().join("spec.json");
    let args = [
        "context",
        "author",
        "--spec",
        spec_file.to_str().unwrap(),
        "--dry-run",
    ];
    let write = |spec: &Value| fs::write(&spec_file, serde_json::to_vec(spec).unwrap()).unwrap();
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let mut spec = json!({
        "schema_version": 1, "project_id": project.config().project_id,
        "profile": "selection", "instruction": "Adoucir le verbe.",
        "grant": {"kind": "range", "sha256": grant}, "target_read_sha256": grant,
        "read_scope": {"scenes": [scene(0)], "audience": {"kind": "reader"}, "cutoff": scene(1), "references": []},
        "budget": {"input_cap": 6000, "context_window": 7000, "output_reserve": 800},
    });
    write(&spec);
    let packet = demo.json(&args);
    assert_eq!(packet["request"]["evidence"][0]["text"], "chuchote");
    assert!(
        packet["request"]["evidence"][1]["text"]
            .as_str()
            .unwrap()
            .contains("Le signal arrive.")
    );
    assert!(!packet.to_string().contains("Future secret"));
    assert_eq!(
        packet["estimate"]["input_tokens"],
        serde_json::to_vec(&packet["request"]).unwrap().len()
    );
    assert_eq!(packet, demo.json(&args));
    assert!(!demo.run(&args[..args.len() - 1]).status.success());

    spec["target_read_sha256"] = Value::Null;
    write(&spec);
    assert!(!demo.run(&args).status.success());
    spec["target_read_sha256"] = grant.clone();
    spec["read_scope"]["scenes"] = json!([scene(2)]);
    write(&spec);
    assert!(!demo.run(&args).status.success());
    spec["read_scope"]["scenes"] = json!([]);
    write(&spec);
    let mandatory = demo.json(&args)["estimate"]["input_tokens"]
        .as_u64()
        .unwrap();
    spec["read_scope"]["scenes"] = json!([scene(0)]);
    spec["budget"]["context_window"] = json!(mandatory + 800 + 128);
    write(&spec);
    let limited = demo.json(&args);
    assert_eq!(limited["input_cap"], mandatory);
    assert_eq!(limited["omitted_for_budget"].as_array().unwrap().len(), 1);
    assert_eq!(limited["request"]["evidence"].as_array().unwrap().len(), 1);
    spec["budget"]["context_window"] = json!(mandatory + 800 + 127);
    write(&spec);
    assert!(!demo.run(&args).status.success());

    let caret = pin(start);
    spec["profile"] = json!("continue");
    spec["grant"]["sha256"] = caret["scope_sha256"].clone();
    spec["target_read_sha256"] = caret["scope_sha256"].clone();
    spec["read_scope"]["scenes"] = json!([]);
    spec["budget"]["context_window"] = json!(7000);
    write(&spec);
    let continuation = demo.json(&args);
    assert_eq!(
        continuation["request"]["evidence"][0]["text"],
        "\r\nMaëlle 🌕 "
    );
    assert!(!continuation.to_string().contains("puis se tait"));

    let creation = demo.json(&["create", "chapter", "--file-name", "New.md", "--first"]);
    spec["profile"] = json!("generate");
    spec["grant"] = json!({"kind": "creation", "sha256": creation["grant_sha256"]});
    spec["target_read_sha256"] = Value::Null;
    write(&spec);
    let generation = demo.json(&args);
    assert_eq!(generation["request"]["target_id"], creation["scope"]["id"]);
    assert_eq!(generation["request"]["evidence"], json!([]));
    assert!(!generation["request"].to_string().contains("New.md"));
    assert!(!demo.project.join("manuscript/New.md").exists());
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/Draft.md")).unwrap(),
        saved
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn authoring_refinement_reuses_only_current_draft_lineage_and_exact_constraints() {
    use narrative_core::ContentHash;
    use narrative_project::authoring::{DraftProposal, RangePatch};
    use uuid::Uuid;

    let demo = Demo::new();
    let source = demo._directory.path().join("Draft.md");
    fs::write(&source, "Elle attend ici.\n").unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let target = demo.json(&[
        "patch",
        "pin-range",
        "--chapter",
        "1",
        "--start-utf16",
        "5",
        "--end-utf16",
        "11",
    ]);
    let grant = target["scope_sha256"].as_str().unwrap();
    let range = target["scope"]["target"]["ranges"][0]["id"]
        .as_str()
        .unwrap();
    fs::write(&source, "écoute").unwrap();
    let staged = demo.json(&[
        "patch",
        "propose-range",
        "--scope",
        grant,
        "--range",
        range,
        "--from",
        source.to_str().unwrap(),
    ]);
    let patch: RangePatch = serde_json::from_value(staged["patch"].clone()).unwrap();
    let session_id = Uuid::new_v4();
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let reference =
        |text: &str| json!({"id": Uuid::new_v4(), "sha256": ContentHash::of(text.as_bytes())});
    let oldest = reference("oldest");
    let old = reference("older");
    let parent = reference("parent");
    let rejected = reference("rejected sibling");
    let draft = json!({
        "schema_version": 1, "id": Uuid::new_v4(), "session_id": session_id,
        "scope_id": target["scope"]["id"], "label": null, "parents": [parent], "run_id": Uuid::new_v4(),
        "dependencies": [], "content": {"kind": "range_patch", "sha256": ContentHash::of(&serde_json::to_vec(&patch).unwrap())},
    });
    let typed: DraftProposal = serde_json::from_value(draft.clone()).unwrap();
    let active =
        json!({"id": typed.id, "sha256": ContentHash::of(&serde_json::to_vec(&typed).unwrap())});
    let read = json!({"scenes": [], "references": [], "audience": {"kind": "reader"}});
    let turn = |instruction: &str, base: Value, result: &Value, run: Uuid| json!({"instruction": instruction, "base": base, "result": result, "run_id": run});
    let mut spec = json!({
        "schema_version": 1, "project_id": project.config().project_id, "profile": "refine", "instruction": "Adoucir le rythme.",
        "grant": {"kind": "range", "sha256": grant}, "read_scope": read,
        "budget": {"input_cap": 6000, "context_window": 7000, "output_reserve": 800},
        "refinement": {"proposal": draft, "staged_sha256": staged["review"]["patch_id"]},
        "session": {
            "schema_version": 1, "id": session_id,
            "request": {"schema_version": 1, "project_id": project.config().project_id, "action": "rewrite", "instruction": "First request", "read_scope": read, "edit_scope": target["scope"]},
            "effective_constraints": ["Conserver la voix de Maëlle."], "active_candidate": active,
            "turns": [
                turn("Beyond history limit", Value::Null, &oldest, Uuid::new_v4()),
                turn("Older wording", oldest, &old, Uuid::new_v4()),
                turn("Retain the last beat", old, &parent, Uuid::new_v4()),
                turn("Rejected branch text", parent.clone(), &rejected, Uuid::new_v4()),
                turn("Prefer a quiet verb", parent, &active, typed.run_id),
            ],
            "reviews": [{"proposal": rejected, "actor": "Author", "disposition": {"status": "rejected"}}],
        },
    });
    let spec_file = demo._directory.path().join("spec.json");
    let args = [
        "context",
        "author",
        "--spec",
        spec_file.to_str().unwrap(),
        "--dry-run",
    ];
    let write = |spec: &Value| fs::write(&spec_file, serde_json::to_vec(spec).unwrap()).unwrap();
    write(&spec);
    let packet = demo.json(&args);
    assert_eq!(
        packet["request"]["effective_constraints"],
        json!(["Conserver la voix de Maëlle."])
    );
    let items = packet["request"]["evidence"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "écoute",
            "Prefer a quiet verb",
            "Retain the last beat",
            "Older wording"
        ]
    );
    assert!(!packet.to_string().contains("Rejected branch text"));
    assert!(!packet.to_string().contains("Beyond history limit"));
    assert_eq!(packet, demo.json(&args));
    spec["session"]["reviews"][0]["proposal"] = active;
    write(&spec);
    assert!(!demo.run(&args).status.success());
    assert!(!demo.project.join(".narrative/usage").exists());
    assert_eq!(
        fs::read_to_string(demo.project.join("manuscript/Draft.md")).unwrap(),
        "Elle attend ici.\n"
    );
}

#[test]
fn creation_cli_requires_explicit_placement_and_acceptance() {
    let demo = Demo::new();
    let draft = demo._directory.path().join("Draft.md");
    fs::write(&draft, "# Gare\n\nLa lampe brille.").unwrap();
    let path = draft.to_str().unwrap();
    let phase = [
        "create",
        "chapter",
        "--file-name",
        "Gare.md",
        "--from",
        path,
    ];
    assert!(!demo.run(&phase).status.success());
    let chapter = demo.json(&[&phase[..], &["--first"]].concat());
    let id = chapter["proposal_sha256"].as_str().unwrap();
    assert_eq!(demo.json(&["create", "inspect", id]), chapter);
    assert!(!demo.run(&["create", "apply", id]).status.success());
    assert!(!demo.project.join("manuscript/Gare.md").exists());
    let created = demo.json(&["create", "apply", id, "--accept"]);
    let manifest = demo.json(&["inspect", "--json"]);
    let first = &manifest["chapters"][0]["revisions"][0]["scenes"][0];
    fs::write(&draft, "La lettre arrive.\n").unwrap();
    let scene = demo.json(&[
        "create",
        "scene",
        "--document",
        created["document_id"].as_str().unwrap(),
        "--revision",
        created["revision_id"].as_str().unwrap(),
        "--sha256",
        created["revision_sha256"].as_str().unwrap(),
        "--after",
        first["id"].as_str().unwrap(),
        "--from",
        path,
    ]);
    let id = scene["proposal_sha256"].as_str().unwrap();
    assert_eq!(scene["scene"], 2);
    let accepted = demo.json(&["create", "apply", id, "--accept"]);
    assert_eq!(accepted["scene_id"], scene["scope"]["target"]["scene_id"]);
    assert_eq!(demo.json(&["create", "apply", id, "--accept"]), accepted);
    let text = fs::read_to_string(demo.project.join("manuscript/Gare.md")).unwrap();
    assert_eq!(
        text,
        format!(
            "# Gare\n\nLa lampe brille.{}",
            scene["inserted_text"].as_str().unwrap()
        )
    );
}

#[test]
fn import_preview_and_translation_intake_preserve_exact_source() {
    let demo = Demo::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let expected: Value =
        serde_json::from_slice(&fs::read(fixtures.join("expected-demo.json")).unwrap()).unwrap();
    let chapters = expected["chapters"].as_array().unwrap();
    let inputs: Vec<_> = chapters
        .iter()
        .map(|chapter| {
            fixtures
                .join("manuscript")
                .join(chapter["file_name"].as_str().unwrap())
        })
        .collect();
    let mut import = vec!["import"];
    import.extend(inputs.iter().map(|path| path.to_str().unwrap()));
    let mut dry_run = import.clone();
    dry_run.push("--dry-run");
    let preview = demo.json(&dry_run);
    assert_eq!(preview, demo.json(&dry_run));
    assert!(
        demo.json(&["inspect", "--json"])["chapters"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_dir(demo.project.join("manuscript"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        fs::read_dir(demo.project.join(".narrative/snapshots"))
            .unwrap()
            .count(),
        0
    );
    let proposed = preview["chapters"].as_array().unwrap();
    assert_eq!(proposed.len(), chapters.len());
    for (index, chapter) in proposed.iter().enumerate() {
        assert_eq!(chapter["chapter"], index + 1);
        assert_eq!(chapter["file_name"], chapters[index]["file_name"]);
        assert_eq!(chapter["source_status"], "unknown");
        assert_eq!(chapter["disposition"], "copy");
        let block_counts: Vec<_> = chapter["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scene| scene["block_count"].as_u64().unwrap())
            .collect();
        assert_eq!(json!(block_counts), chapters[index]["blocks_per_scene"]);
    }
    import.extend([
        "--approve-preview",
        preview["preview_sha256"].as_str().unwrap(),
    ]);
    demo.success(&import);

    let manifest = demo.json(&["inspect", "--json"]);
    assert_eq!(manifest["chapters"].as_array().unwrap().len(), 4);
    for (index, input) in inputs.iter().enumerate() {
        let chapter = &manifest["chapters"][index];
        let revision = &chapter["revisions"][0];
        let original = fs::read(input).unwrap();
        assert_eq!(chapter["file_name"], chapters[index]["file_name"]);
        assert_eq!(proposed[index]["source_sha256"], revision["sha256"]);
        assert_eq!(
            fs::read(
                demo.project
                    .join("manuscript")
                    .join(input.file_name().unwrap())
            )
            .unwrap(),
            original
        );
        assert_eq!(
            fs::read(
                demo.project
                    .join(".narrative/snapshots")
                    .join(format!("{}.md", revision["sha256"].as_str().unwrap()))
            )
            .unwrap(),
            original
        );
        let block_counts: Vec<_> = revision["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scene| scene["blocks"].as_array().unwrap().len())
            .collect();
        assert_eq!(
            serde_json::json!(block_counts),
            chapters[index]["blocks_per_scene"]
        );
        for (planned, recorded) in proposed[index]["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .zip(revision["scenes"].as_array().unwrap())
        {
            assert_eq!(planned["byte_range"], recorded["byte_range"]);
        }
    }

    let ordinal = expected["selected_chapter"].as_u64().unwrap() as usize;
    let scene = expected["selected_scene"].as_u64().unwrap() as usize;
    let ordinal_arg = ordinal.to_string();
    let scene_arg = scene.to_string();
    let preview_args = [
        "context",
        "build",
        "--chapter",
        &ordinal_arg,
        "--scene",
        &scene_arg,
        "--budget",
    ];
    let mut sufficient = preview_args.to_vec();
    sufficient.push("6000");
    let packet = demo.json(&sufficient);
    let revision = &manifest["chapters"][ordinal - 1]["revisions"][0];
    let selected = &revision["scenes"][scene - 1];
    assert_eq!(packet["revision_id"], revision["id"]);
    assert_eq!(packet["scene_id"], selected["id"]);
    assert_eq!(packet["scene_byte_range"], selected["byte_range"]);
    let original = fs::read_to_string(&inputs[ordinal - 1]).unwrap();
    let range = &selected["byte_range"];
    let start = range["start"].as_u64().unwrap() as usize;
    let end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(packet["request"]["exact_scene"], &original[start..end]);
    assert!(
        packet["request"]["exact_scene"]
            .as_str()
            .unwrap()
            .contains("replia")
    );
    let cap = packet["estimate"]["input_tokens"].as_u64().unwrap();
    let exact = cap.to_string();
    let mut exact_args = preview_args.to_vec();
    exact_args.push(&exact);
    assert_eq!(demo.json(&exact_args)["estimate"]["input_tokens"], cap);
    let below = (cap - 1).to_string();
    let mut insufficient = preview_args.to_vec();
    insufficient.push(&below);
    let failure = demo.run(&insufficient);
    assert_eq!(failure.status.code(), Some(1));
    assert!(failure.stdout.is_empty());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("required exact scene"));

    let target = expected["target_locale"].as_str().unwrap();
    let intake_args = [
        "translation",
        "intake",
        "--target",
        target,
        "--chapter",
        &ordinal_arg,
    ];
    let intake = demo.json(&intake_args);
    let chapter_packet = &intake["chapter_packet"];
    assert_eq!(chapter_packet["pass"], "INTAKE");
    assert_eq!(chapter_packet["target_locale"], "en-GB");
    assert_eq!(
        chapter_packet["source"]["revision_sha256"],
        revision["sha256"]
    );
    assert_eq!(chapter_packet["source"]["status"], "unknown");
    assert_eq!(
        chapter_packet["sources_consulted"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(chapter_packet["blockers"].as_array().unwrap().len(), 5);
    assert_eq!(
        chapter_packet["scenes"][scene - 1]["blocks"][0]["source_ref"],
        packet["blocks"][0]
    );
    let packet_path = demo.project.join(intake["packet_path"].as_str().unwrap());
    assert_eq!(
        &serde_json::from_slice::<Value>(&fs::read(&packet_path).unwrap()).unwrap(),
        chapter_packet
    );
    assert_eq!(demo.json(&intake_args), intake);

    let policy = demo.project.join("translations/en-GB/POLICY.md");
    fs::write(&policy, "Synthetic policy for intake provenance.").unwrap();
    let with_policy = demo.json(&intake_args);
    assert_ne!(with_policy["packet_path"], intake["packet_path"]);
    assert_eq!(
        with_policy["chapter_packet"]["sources_consulted"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(with_policy["chapter_packet"]["policy_revision"].is_string());
    assert_eq!(demo.json(&["inspect", "--json"]), manifest);
    let working = demo
        .project
        .join("manuscript")
        .join(inputs[ordinal - 1].file_name().unwrap());
    assert_eq!(fs::read(&working).unwrap(), original.as_bytes());
    fs::write(&working, format!("{original}\nChangement externe.\n")).unwrap();
    let stale = demo.run(&intake_args);
    assert_eq!(stale.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&stale.stderr).contains("run plume index"));
    demo.success(&["index"]);
    assert_ne!(
        demo.json(&intake_args)["chapter_packet"]["source"]["revision_sha256"],
        revision["sha256"]
    );
    assert!(packet_path.exists());
}

#[test]
fn translation_source_approval_is_explicit_and_does_not_follow_identical_bytes() {
    let demo = Demo::new();
    let source = demo._directory.path().join("chapter.md");
    let original = "\u{feff}# Gare\r\n\r\nMaëlle ferme la porte.\r\n";
    fs::write(&source, original).unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let doc = chapter["document_id"].as_str().unwrap();
    let revision = &chapter["revisions"][0];
    let id = revision["id"].as_str().unwrap();
    let hash = revision["sha256"].as_str().unwrap();
    let approval_args = [
        "translation",
        "approve-source",
        "--document",
        doc,
        "--revision",
        id,
        "--sha256",
        hash,
        "--actor",
        "Author",
        "--accept",
    ];
    assert_eq!(
        demo.run(&approval_args[..approval_args.len() - 1])
            .status
            .code(),
        Some(2)
    );
    let mut wrong_hash = approval_args;
    wrong_hash[7] = "0000000000000000000000000000000000000000000000000000000000000000";
    assert!(
        String::from_utf8_lossy(&demo.run(&wrong_hash).stderr).contains("SHA-256 does not match")
    );
    let approvals = demo
        .project
        .join(format!(".narrative/source-approvals/{doc}"));
    assert!(!approvals.exists());

    let intake_args = [
        "translation",
        "intake",
        "--chapter",
        "1",
        "--target",
        "en-GB",
    ];
    let before = demo.json(&intake_args);
    assert_eq!(before["chapter_packet"]["source"]["status"], "unknown");
    let approved = demo.json(&approval_args);
    assert_eq!(approved["approved_by"], "Author");
    assert_eq!(approved["revision_id"], id);
    let approval_path = approvals.join(format!("{id}.json"));
    let approval_bytes = fs::read(&approval_path).unwrap();
    let mut retry = approval_args;
    retry[9] = "Another author";
    assert_eq!(demo.json(&retry), approved);
    assert_eq!(fs::read(&approval_path).unwrap(), approval_bytes);
    let intake = demo.json(&intake_args);
    let packet = &intake["chapter_packet"];
    assert_eq!(packet["source"]["status"], "approved");
    assert_eq!(
        packet["sources_consulted"][1]["sha256"],
        narrative_core::ContentHash::of(&approval_bytes).as_str()
    );
    assert!(
        packet["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["reason"] != "unknown_source_approval")
    );
    assert_eq!(demo.json(&["inspect", "--json"]), manifest);

    let working = demo.project.join("manuscript/chapter.md");
    assert_eq!(fs::read(&working).unwrap(), original.as_bytes());
    fs::write(&working, original.replace("ferme", "ouvre")).unwrap();
    assert!(String::from_utf8_lossy(&demo.run(&approval_args).stderr).contains("run plume index"));
    demo.success(&["index"]);
    fs::write(&working, original).unwrap();
    demo.success(&["index"]);
    assert!(
        String::from_utf8_lossy(&demo.run(&approval_args).stderr).contains("revision is stale")
    );
    let restored = demo.json(&intake_args);
    assert_eq!(restored["chapter_packet"]["source"]["status"], "unknown");
    assert_eq!(
        restored["chapter_packet"]["source"]["revision_sha256"],
        hash
    );
    assert_ne!(restored["chapter_packet"]["source"]["revision_id"], id);
    let new_id = restored["chapter_packet"]["source"]["revision_id"]
        .as_str()
        .unwrap();
    fs::write(approvals.join(format!("{new_id}.json")), &approval_bytes).unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&intake_args).stderr)
            .contains("does not match its project or exact source revision")
    );
    assert_eq!(fs::read(approval_path).unwrap(), approval_bytes);
    for result in [before, intake] {
        let historical = demo.project.join(result["packet_path"].as_str().unwrap());
        let contents: Value = serde_json::from_slice(&fs::read(historical).unwrap()).unwrap();
        assert_eq!(contents, result["chapter_packet"]);
    }
    assert_eq!(
        fs::read(demo.project.join(format!(".narrative/snapshots/{hash}.md"))).unwrap(),
        original.as_bytes()
    );
}

#[test]
fn translation_intake_validates_rules_and_isolates_named_editions() {
    let demo = Demo::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    demo.success(&[
        "import",
        fixtures.join("manuscript/01-le-quai.md").to_str().unwrap(),
    ]);
    let default_args = [
        "translation",
        "intake",
        "--chapter",
        "1",
        "--target",
        "en-GB",
    ];
    let mut edition_args = default_args.to_vec();
    edition_args.extend(["--track", "revised-edition"]);
    let default = demo.json(&default_args);
    let named = demo.json(&edition_args);
    assert_eq!(named["chapter_packet"]["target_locale"], "en-GB");
    assert_eq!(named["chapter_packet"]["track_name"], "revised-edition");
    let default_dir = demo.project.join("translations/en-GB");
    let edition_dir = default_dir.join("editions/revised-edition");
    assert!(
        demo.project
            .join(default["packet_path"].as_str().unwrap())
            .starts_with(&default_dir)
    );
    assert!(
        demo.project
            .join(named["packet_path"].as_str().unwrap())
            .starts_with(&edition_dir)
    );

    let original_rules = fs::read_to_string(fixtures.join("translation/track.json")).unwrap();
    let revised_rules = original_rules
        .replace("\"P0\"", "\"approval-required\"")
        .replace('\n', "\r\n");
    let revised_rules = format!("\u{feff}{revised_rules}");
    fs::write(default_dir.join("track.json"), &original_rules).unwrap();
    fs::write(edition_dir.join("track.json"), &revised_rules).unwrap();
    let current = demo.json(&default_args);
    let edition = demo.json(&edition_args);
    assert_eq!(
        current["chapter_packet"]["track_rules"]["blocking_decision_priorities"][0],
        "P0"
    );
    let packet = edition["chapter_packet"].as_object().unwrap();
    assert_eq!(
        packet["track_rules"]["blocking_decision_priorities"][0],
        "approval-required"
    );
    assert_eq!(packet["track_rules"]["require_native_review"], true);
    assert_eq!(
        packet["sources_consulted"][1]["sha256"],
        narrative_core::ContentHash::of(revised_rules.as_bytes()).as_str()
    );

    fs::write(
        edition_dir.join("track.json"),
        original_rules.replace("en-GB", "en-US"),
    )
    .unwrap();
    fs::write(edition_dir.join("POLICY.md"), "\u{feff}\r\n").unwrap();
    let invalid = demo.json(&edition_args);
    let packet = &invalid["chapter_packet"];
    assert!(packet.get("track_rules").is_none());
    assert!(packet["policy_revision"].is_null());
    let blockers = packet["blockers"].as_array().unwrap();
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker["reason"] == "invalid_track_rules"
                && blocker["detail"] == "track locale pair must be fr-FR to en-GB")
    );
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker["reason"] == "empty_track_reference"
                && blocker["kind"] == "policy")
    );
    fs::write(edition_dir.join("track.json"), "{\"schema_version\":").unwrap();
    let malformed = demo.json(&edition_args);
    assert!(malformed["chapter_packet"].get("track_rules").is_none());
    assert!(
        malformed["chapter_packet"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["reason"] == "invalid_track_rules")
    );
    assert_eq!(demo.json(&default_args), current);
    for name in ["../escape", "CON", "con"] {
        *edition_args.last_mut().unwrap() = name;
        assert_eq!(demo.run(&edition_args).status.code(), Some(2));
    }
}

const INTAKE_TERMS: &[&str] = &[
    "translation",
    "intake",
    "--chapter",
    "1",
    "--target",
    "en-GB",
];
const LIST_TERMS: &[&str] = &["translation", "terms", "--target", "en-GB"];

fn glossary_demo(source: &str) -> (Demo, PathBuf) {
    let demo = Demo::new();
    let chapter = demo._directory.path().join("chapter.md");
    fs::write(&chapter, source).unwrap();
    demo.success(&["import", chapter.to_str().unwrap()]);
    let track = demo.project.join("translations/en-GB");
    fs::create_dir(&track).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
    for file in ["track.json", "glossary.json"] {
        fs::copy(fixtures.join(file), track.join(file)).unwrap();
    }
    (demo, track.join("glossary.json"))
}

fn approve_term_args(term: &Value) -> Vec<&str> {
    vec![
        "translation",
        "approve-term",
        "--target",
        "en-GB",
        "--entry",
        term["definition"]["entry_id"].as_str().unwrap(),
        "--revision",
        term["revision"]["id"].as_str().unwrap(),
        "--sha256",
        term["revision"]["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]
}

#[test]
fn translation_glossary_approval_binds_entry_revision_and_preserves_exact_occurrences() {
    let source = "\u{feff}# Le quai\r\n\r\nElle reconnaît MaE\u{0308}LLE, dite l’Archiviste. Elle salue Mina.\r\n\r\n**Maëlle** ignore `Maëlle` et [le quai](https://Maëlle.example).\r\n\r\n***\r\n\r\nLa porte s'ouvre.\r\n";
    let (demo, glossary_path) = glossary_demo(source);
    let listed = demo.json(LIST_TERMS);
    let term = &listed[0];
    assert_eq!(term["status"], "candidate");
    let first = demo.json(INTAKE_TERMS);
    let packet = &first["chapter_packet"];
    let occurrences = packet["term_inventory"]["occurrences"].as_array().unwrap();
    let strings: Vec<_> = occurrences
        .iter()
        .map(|hit| hit["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        strings,
        ["MaE\u{0308}LLE", "l’Archiviste", "Mina", "Maëlle"]
    );
    assert_eq!(occurrences[2]["kind"], "possible_name");
    for hit in occurrences {
        let reference = &hit["source_ref"];
        let start = reference["byte_range"]["start"].as_u64().unwrap() as usize;
        let end = reference["byte_range"]["end"].as_u64().unwrap() as usize;
        assert_eq!(&source[start..end], hit["text"].as_str().unwrap());
        assert_eq!(reference["revision_id"], packet["source"]["revision_id"]);
        assert_eq!(
            reference["revision_sha256"],
            packet["source"]["revision_sha256"]
        );
    }
    let blocked = |packet: &Value| {
        packet["blockers"].as_array().unwrap().iter().any(|b| {
            b["reason"] == "blocking_term_unapproved"
                && b["entry_id"] == term["definition"]["entry_id"]
        })
    };
    assert!(blocked(packet));
    let approve = approve_term_args(term);
    assert_eq!(
        demo.run(&approve[..approve.len() - 1]).status.code(),
        Some(2)
    );
    let approval = demo.json(&approve);
    assert_eq!(approval["definition"], term["definition"]);
    assert_eq!(demo.json(&approve), approval);
    let source_ref = &packet["source"];
    demo.success(&[
        "translation",
        "approve-source",
        "--document",
        source_ref["document_id"].as_str().unwrap(),
        "--revision",
        source_ref["revision_id"].as_str().unwrap(),
        "--sha256",
        source_ref["revision_sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    for (name, contents) in [
        ("POLICY.md", "Keep approved names."),
        ("STYLE.md", "Use British English."),
    ] {
        fs::write(glossary_path.with_file_name(name), contents).unwrap();
    }
    let after = demo.json(INTAKE_TERMS);
    let packet = &after["chapter_packet"];
    let current = &packet["term_inventory"]["entries"][0];
    assert_eq!(current["status"], "approved");
    assert_eq!(current["approval"]["approved_by"], "Author");
    assert_eq!(packet["blockers"], serde_json::json!([]));
    let receipt_path = demo
        .project
        .join(current["approval"]["path"].as_str().unwrap());
    let receipt = fs::read(&receipt_path).unwrap();
    assert_eq!(
        current["approval"]["sha256"],
        narrative_core::ContentHash::of(&receipt).as_str()
    );

    let edition = glossary_path.parent().unwrap().join("editions/revised");
    fs::create_dir_all(&edition).unwrap();
    fs::copy(&glossary_path, edition.join("glossary.json")).unwrap();
    let mut edition_args = LIST_TERMS.to_vec();
    edition_args.extend(["--track", "revised"]);
    assert_eq!(demo.json(&edition_args)[0]["status"], "candidate");

    let mut changed: Value = serde_json::from_slice(&fs::read(&glossary_path).unwrap()).unwrap();
    changed["entries"][0]["target_forms"][0] = Value::from("Maelle");
    fs::write(&glossary_path, changed.to_string()).unwrap();
    assert!(String::from_utf8_lossy(&demo.run(&approve).stderr).contains("changed since review"));
    let stale = demo.json(LIST_TERMS);
    assert_eq!(stale[0]["status"], "stale");
    assert!(
        String::from_utf8_lossy(&demo.run(&approve_term_args(&stale[0])).stderr)
            .contains("assign a new revision UUID")
    );
    changed["entries"][0]["revision_id"] = Value::from("d2d32b63-2b47-4079-b135-bc4b8cb86222");
    fs::write(&glossary_path, changed.to_string()).unwrap();
    assert_eq!(demo.json(LIST_TERMS)[0]["status"], "candidate");
    assert!(blocked(&demo.json(INTAKE_TERMS)["chapter_packet"]));
    assert_eq!(fs::read(receipt_path).unwrap(), receipt);
    assert_eq!(
        fs::read(demo.project.join("manuscript/chapter.md")).unwrap(),
        source.as_bytes()
    );
    let older: Value = serde_json::from_slice(
        &fs::read(demo.project.join(after["packet_path"].as_str().unwrap())).unwrap(),
    )
    .unwrap();
    assert_eq!(older, *packet);

    fs::write(&glossary_path, "{\"schema_version\":").unwrap();
    let packet = &demo.json(INTAKE_TERMS)["chapter_packet"];
    assert_eq!(packet["term_inventory"]["entries"], serde_json::json!([]));
    assert!(
        packet["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["reason"] == "invalid_glossary")
    );
    fs::rename(&glossary_path, glossary_path.with_extension("unused")).unwrap();
    let tsv = "Maëlle\tMaelle\n";
    fs::write(glossary_path.with_extension("tsv"), tsv).unwrap();
    let packet = &demo.json(INTAKE_TERMS)["chapter_packet"];
    assert_eq!(packet["term_inventory"]["entries"], serde_json::json!([]));
    assert!(
        packet["sources_consulted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["path"] == "translations/en-GB/glossary.tsv"
                && s["sha256"] == narrative_core::ContentHash::of(tsv.as_bytes()).as_str())
    );
}

#[test]
fn transactional_decision_activation_stales_only_linked_term_approvals() {
    let (demo, glossary_path) = glossary_demo("Maëlle attend. Nora arrive.\r\n");
    let extra = demo._directory.path().join("change-target.md");
    fs::write(&extra, "Le port ferme tôt.\r\n").unwrap();
    demo.success(&["import", extra.to_str().unwrap()]);
    let independent = demo._directory.path().join("independent.md");
    fs::write(&independent, "Nora arrive.\r\n").unwrap();
    demo.success(&["import", independent.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let unaffected = project.chapter(1).unwrap();
    let edited = project.chapter(2).unwrap();
    let decision_file = demo._directory.path().join("rule.json");
    let mut definition = json!({"schema_version":1,"scope":{"kind":"book"},"decision":"Close early.","rationale":"Keep the gate timetable consistent."});
    fs::write(&decision_file, definition.to_string()).unwrap();
    let initial = project
        .propose_decision(&decision_file, None, "Author")
        .unwrap();
    let active = project
        .approve_decision(initial.summary.id, &initial.version.revision, "Author")
        .unwrap();
    let id = active.summary.id;
    let base = active.version.revision;
    let mut glossary: Value = serde_json::from_slice(&fs::read(&glossary_path).unwrap()).unwrap();
    let mut other = glossary["entries"][0].clone();
    other["entry_id"] = json!(uuid::Uuid::new_v4());
    other["revision_id"] = json!(uuid::Uuid::new_v4());
    other["source_forms"] = json!(["Nora"]);
    other["target_forms"] = json!(["Nora"]);
    glossary["entries"][0]["naming_decision"] = json!({"decision_id":id,"revision":base});
    glossary["entries"].as_array_mut().unwrap().push(other);
    fs::write(&glossary_path, glossary.to_string()).unwrap();
    for term in demo.json(LIST_TERMS).as_array().unwrap() {
        demo.success(&approve_term_args(term));
    }
    let old = demo.json(LIST_TERMS);
    assert!(
        old.as_array()
            .unwrap()
            .iter()
            .all(|term| term["status"] == "approved")
    );
    let linked_path = demo
        .project
        .join(old[0]["approval"]["path"].as_str().unwrap());
    let historical_approval = fs::read(&linked_path).unwrap();
    write_drafting_rules(glossary_path.parent().unwrap());
    let dependent_target = "Maëlle waits. Nora arrives.\r\n";
    let independent_target = "Nora arrives.\r\n";
    let dependent_approval = approve_blockwise_translation(&demo, &project, 1, dependent_target);
    let independent_approval =
        approve_blockwise_translation(&demo, &project, 3, independent_target);
    let publish = |approval: &Value, path: &Path| {
        let mut arguments = pilot_args("publish");
        arguments.extend([
            path.to_str().unwrap(),
            "--approval",
            approval["sha256"].as_str().unwrap(),
            "--accept",
        ]);
        demo.run(&arguments)
    };
    let historical_output = demo._directory.path().join("published-before-rule.md");
    assert!(
        publish(&dependent_approval, &historical_output)
            .status
            .success()
    );
    definition["decision"] = json!("Close at the second signal.");
    fs::write(&decision_file, definition.to_string()).unwrap();
    let candidate = project
        .propose_decision(&decision_file, Some((id, Some(base.clone()))), "Author")
        .unwrap();
    let change = project
        .preview_change_impact(
            serde_json::from_value(json!({"schema_version":1,"candidates":[{
                "kind":"decision","decision_id":id,"revision":candidate.version.revision
            }]}))
            .unwrap(),
        )
        .unwrap();
    let revision = edited.revision();
    let scene = &revision.scenes[0];
    let block = &scene.blocks[0];
    let stage = project.stage_repairs(serde_json::from_value(json!({"schema_version":1,"change_sha256":change.change_sha256,"groups":[{
        "id":uuid::Uuid::new_v4(),"title":"Revise the gate schedule","rationale":"Match the proposed decision.","disposition":"selected",
        "patches":[{"document_id":edited.chapter().document_id,"scene_id":scene.id,"proposal":{
            "schema_version":1,"base_revision_id":revision.id,"base_revision":revision.sha256,"operations":[{
                "op":"replace_block","block_id":block.id,"expected_before_hash":block.sha256,
                "text":block.byte_range.slice(edited.source()).unwrap().replace("tôt", "au second signal")
            }]
        }}]
    }]})).unwrap()).unwrap();
    let stage_hash = stage.stage_sha256.as_str();
    let receipt = demo.json(&[
        "change-impact",
        "repair-commit",
        stage_hash,
        "--author",
        "Author",
        "--activate-decisions",
        "--accept-open-issues",
        "--allow-private",
    ]);
    assert_eq!(
        receipt["transaction"]["decisions"][0]["after"],
        json!(candidate.version.revision)
    );
    let current = demo.json(LIST_TERMS);
    assert_eq!(current[0]["status"], "stale");
    assert_eq!(current[0]["approval"], old[0]["approval"]);
    assert_eq!(current[1], old[1]);
    assert_eq!(
        project.chapter(1).unwrap().revision().id,
        unaffected.revision().id
    );
    assert_eq!(fs::read(&linked_path).unwrap(), historical_approval);
    let rejected_output = demo._directory.path().join("rejected-after-rule.md");
    let failed = publish(&dependent_approval, &rejected_output);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("publication candidate is stale"));
    assert!(!rejected_output.exists());
    assert_eq!(
        fs::read(&historical_output).unwrap(),
        dependent_target.as_bytes()
    );
    let current_output = demo._directory.path().join("unaffected-output.md");
    let succeeded = publish(&independent_approval, &current_output);
    assert!(
        succeeded.status.success(),
        "{}",
        String::from_utf8_lossy(&succeeded.stderr)
    );
    assert_eq!(
        fs::read(current_output).unwrap(),
        independent_target.as_bytes()
    );
    demo.success(&[
        "change-impact",
        "repair-revert",
        stage_hash,
        "--commit",
        receipt["receipt_sha256"].as_str().unwrap(),
        "--author",
        "Author",
        "--accept",
        "--allow-private",
    ]);
    let restored = project.decision(id, None).unwrap();
    assert_eq!(restored.version.revision.sha256, base.sha256);
    assert_ne!(restored.version.revision.id, base.id);
    assert_eq!(demo.json(LIST_TERMS), current);
    assert_eq!(fs::read(&linked_path).unwrap(), historical_approval);
}

fn approve_blockwise_translation(
    demo: &Demo,
    project: &narrative_project::Project,
    ordinal: usize,
    target: &str,
) -> Value {
    approve_blockwise_translation_in(demo, project, ordinal, target, "en-GB")
}

fn approve_blockwise_translation_in(
    demo: &Demo,
    project: &narrative_project::Project,
    ordinal: usize,
    target: &str,
    locale: &str,
) -> Value {
    let chapter = project.chapter(ordinal).unwrap();
    let revision = chapter.revision();
    let document = chapter.chapter().document_id;
    project
        .approve_translation_source(document, revision.id, &revision.sha256, "Author")
        .unwrap();
    let source = json!(narrative_project::RevisionBinding::new(document, revision));
    let target_file = demo._directory.path().join(format!("target-{ordinal}.md"));
    fs::write(&target_file, target).unwrap();
    let draft = demo.json(&draft_args_for_locale(&target_file, &source, locale));
    let source_blocks: Vec<_> = revision
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .collect();
    let target_blocks: Vec<_> = draft["revision"]["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|scene| scene["blocks"].as_array().unwrap())
        .collect();
    assert_eq!(source_blocks.len(), target_blocks.len());
    let groups: Vec<_> = source_blocks
        .into_iter()
        .zip(target_blocks)
        .map(|(source, target)| {
            json!({"group_id":uuid::Uuid::new_v4(),"source_blocks":[source.id],
            "target_blocks":[target["id"]],"rationale":""})
        })
        .collect();
    let alignment_file = demo
        ._directory
        .path()
        .join(format!("approval-alignment-{ordinal}.json"));
    fs::write(
        &alignment_file,
        json!({"schema_version":1,"source":source,"target":draft["target"],"groups":groups})
            .to_string(),
    )
    .unwrap();
    let alignment = demo.json(&[
        "translation",
        "align",
        "record",
        alignment_file.to_str().unwrap(),
        "--target",
        locale,
    ]);
    let alignment_sha = alignment["sha256"].as_str().unwrap();
    let mut prepare = pilot_args_for_locale("prepare", locale);
    prepare.extend(["--alignment", alignment_sha]);
    let prepared = demo.json(&prepare);
    let audits: Vec<_> = ["bilingual", "private_continuity", "native_literary"]
        .into_iter()
        .map(|role| save_pilot_audit_in(demo, &prepared, role, json!([]), locale))
        .collect();
    let mut finalize = pilot_args_for_locale("finalize", locale);
    finalize.extend(["--alignment", alignment_sha]);
    for audit in &audits {
        finalize.extend(["--audit", audit["sha256"].as_str().unwrap()]);
    }
    let candidate = demo.json(&finalize);
    let mut approve = pilot_args_for_locale("approve", locale);
    approve.extend([
        "--candidate",
        candidate["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    demo.json(&approve)
}

#[test]
fn translation_glossary_reports_ambiguity_and_requires_an_exact_active_naming_decision() {
    let (demo, glossary_path) = glossary_demo("Maëlle attend.\n\n***\n\nMaëlle lit.\n");
    let decision_file = demo._directory.path().join("naming.json");
    fs::write(
        &decision_file,
        serde_json::json!({
            "schema_version": 1,
            "scope": {"kind": "locale", "locale": "en-GB"},
            "decision": "Keep the name Maëlle.",
            "rationale": "The synthetic book preserves her name."
        })
        .to_string(),
    )
    .unwrap();
    let proposed = demo.json(&["decision", "propose", decision_file.to_str().unwrap()]);
    let decision = proposed["id"].as_str().unwrap();
    let revision = &proposed["version"]["revision"];
    let revision_id = revision["id"].as_str().unwrap();
    let hash = revision["sha256"].as_str().unwrap();

    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let mut glossary: Value = serde_json::from_slice(&fs::read(&glossary_path).unwrap()).unwrap();
    glossary["entries"][0]["naming_decision"] =
        serde_json::json!({"decision_id": decision, "revision": revision});
    let mut second = glossary["entries"][0].clone();
    second["entry_id"] = Value::from("38f3176f-7986-4d4a-a0db-23da86d44848");
    second["revision_id"] = Value::from("f2ff14a1-b5a3-4f29-99a2-42d7d0cf9589");
    second["scope"] = serde_json::json!({"kind": "scene", "document_id": chapter["document_id"], "scene_id": chapter["revisions"][0]["scenes"][1]["id"]});
    second.as_object_mut().unwrap().remove("naming_decision");
    glossary["entries"].as_array_mut().unwrap().push(second);
    fs::write(&glossary_path, glossary.to_string()).unwrap();
    let terms = demo.json(LIST_TERMS);
    let approve = approve_term_args(&terms[0]);
    assert!(String::from_utf8_lossy(&demo.run(&approve).stderr).contains("naming decision"));
    demo.success(&[
        "decision",
        "approve",
        decision,
        "--revision",
        revision_id,
        "--sha256",
        hash,
        "--accept",
    ]);
    demo.success(&approve);
    let initial = demo.json(INTAKE_TERMS);
    let packet = &initial["chapter_packet"];
    let matches = packet["term_inventory"]["occurrences"].as_array().unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0]["entry_ids"].as_array().unwrap().len(), 1);
    assert_eq!(matches[1]["entry_ids"].as_array().unwrap().len(), 2);
    assert!(packet["blockers"].as_array().unwrap().iter().any(|b| b["reason"] == "ambiguous_term" && b["source_ref"] == matches[1]["source_ref"]));
    assert_eq!(
        packet["term_inventory"]["entries"][0]["decision"]["state"],
        "current"
    );
    assert!(
        packet["sources_consulted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|source| source["sha256"] == hash)
    );

    let reopened = demo.json(&[
        "decision",
        "reopen",
        decision,
        "--revision",
        revision_id,
        "--sha256",
        hash,
    ]);
    assert_eq!(demo.json(INTAKE_TERMS), initial);
    let successor = reopened["version"]["revision"]["id"].as_str().unwrap();
    demo.success(&[
        "decision",
        "approve",
        decision,
        "--revision",
        successor,
        "--sha256",
        hash,
        "--accept",
    ]);
    let revised = demo.json(INTAKE_TERMS);
    let packet = &revised["chapter_packet"];
    assert_eq!(packet["term_inventory"]["entries"][0]["status"], "stale");
    assert_eq!(
        packet["term_inventory"]["entries"][0]["decision"]["state"],
        "stale"
    );
    assert!(
        packet["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["reason"] == "blocking_term_unapproved"
                && b["entry_id"] == terms[0]["definition"]["entry_id"])
    );
}

const ALIGN_SOURCE: &str = "\u{feff}# Le quai\r\n\r\nMaëlle écoute et reconnaît le signal.\r\n\r\n---\r\n\r\nElle note l'heure.\r\n\r\nElle attend.\r\n";
const ALIGN_TARGET: &str = "\u{feff}# The platform\r\n\r\nMaëlle listens.\r\n\r\nShe recognises the signal.\r\n\r\nShe notes the time and waits.\r\n";
const SPLIT_GROUP: &str = "f3605ced-c987-40ba-9eaa-21fd62ad48f9";

fn stage_response_args<'a>(response: &'a Path, context: &'a Path, sha: &'a str) -> [&'a str; 10] {
    [
        "translation",
        "draft",
        "stage",
        response.to_str().unwrap(),
        "--target",
        "en-GB",
        "--context",
        context.to_str().unwrap(),
        "--request",
        sha,
    ]
}

fn accept_response_args(sha: &str) -> [&str; 9] {
    [
        "translation",
        "draft",
        "accept",
        sha,
        "--target",
        "en-GB",
        "--actor",
        "Author",
        "--accept",
    ]
}

fn write_drafting_rules(track: &Path) {
    fs::write(track.join("POLICY.md"), "Preserve approved names.\r\n").unwrap();
    fs::write(track.join("STYLE.md"), "Use British English.\r\n").unwrap();
}

#[test]
fn translation_draft_stages_exact_scene_context_and_accepts_a_fragment_after_chapter_reorder() {
    let source = "\u{feff}# Le quai\r\n\r\nMaëlle attend.\r\n\r\n***\r\n\r\nMina lit.\r\n";
    let (demo, glossary) = glossary_demo(source);
    let track = glossary.parent().unwrap();
    write_drafting_rules(track);
    let preview = demo.json(&[
        "translation",
        "context",
        "--target",
        "en-GB",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "6000",
        "--examples",
        "0",
    ]);
    let output = demo._directory.path().join("context.json");
    let response_path = demo._directory.path().join("response.md");
    let response = "\u{feff}# The platform\r\n\r\nMaëlle waits.\r\n";
    fs::write(&response_path, response).unwrap();
    let request = preview["request_sha256"].as_str().unwrap();
    let stage = stage_response_args(&response_path, &output, request);
    let mut tampered = preview.clone();
    tampered["request"]["source"][0]["text"] = Value::from("Altered source.");
    fs::write(&output, tampered.to_string()).unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&stage).stderr)
            .contains("does not match the reviewed drafting request")
    );
    fs::write(&output, preview.to_string()).unwrap();

    let other_chapter = demo._directory.path().join("second.md");
    fs::write(&other_chapter, "Mina quitte la gare.\n").unwrap();
    demo.success(&["import", other_chapter.to_str().unwrap()]);
    let document = preview["replay"]["source"]["document_id"].as_str().unwrap();
    demo.success(&["chapter", "move", document, "--to", "2"]);
    let staged = demo.json(&stage);
    assert_eq!(staged["proposal"]["response"], response);
    assert_eq!(staged["proposal"]["replay"], preview["replay"]);
    assert_eq!(staged["proposal"]["target_edit"], Value::Null);
    let path = demo.project.join(staged["path"].as_str().unwrap());
    assert_eq!(
        narrative_core::ContentHash::of(&fs::read(path).unwrap()).as_str(),
        staged["sha256"]
    );
    let original_sha = staged["sha256"].as_str().unwrap();
    let accept = accept_response_args(original_sha);
    assert_eq!(demo.run(&accept[..accept.len() - 1]).status.code(), Some(2));

    fs::write(&response_path, "Another draft of the scene.\n").unwrap();
    let pending = demo.json(&stage);
    let accepted = demo.json(&accept);
    assert_eq!(accepted["acceptance"]["proposal_sha256"], original_sha);
    assert_eq!(accepted["acceptance"]["accepted_by"], "Author");
    assert_eq!(accepted["draft"], Value::Null);
    assert_eq!(
        demo.json(&[
            "translation",
            "draft",
            "proposal",
            original_sha,
            "--target",
            "en-GB"
        ])["response"],
        response
    );
    assert!(!demo.project.join("translations/en-GB/drafts").exists());

    fs::write(track.join("STYLE.md"), "Revised track instructions.\n").unwrap();
    let stale = demo.run(&accept_response_args(pending["sha256"].as_str().unwrap()));
    assert!(String::from_utf8_lossy(&stale.stderr).contains("drafting request has changed"));
    assert_eq!(
        fs::read(demo.project.join("manuscript/chapter.md")).unwrap(),
        source.as_bytes()
    );
}

#[test]
fn translation_draft_applies_only_the_reviewed_aligned_group_and_keeps_history() {
    let (demo, plan, _) = bilingual_demo(false);
    let track = demo.project.join("translations/en-GB");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
    for file in ["track.json", "glossary.json"] {
        fs::copy(fixtures.join(file), track.join(file)).unwrap();
    }
    write_drafting_rules(&track);
    let alignment_path = demo._directory.path().join("alignment.json");
    fs::write(&alignment_path, plan.to_string()).unwrap();
    let alignment = demo.json(&[
        "translation",
        "align",
        "record",
        alignment_path.to_str().unwrap(),
        "--target",
        "en-GB",
    ]);
    let preview_args = [
        "translation",
        "context",
        "--target",
        "en-GB",
        "--alignment",
        alignment["sha256"].as_str().unwrap(),
        "--group",
        SPLIT_GROUP,
        "--budget",
        "7000",
    ];
    let preview = demo.json(&preview_args);
    let preview_path = demo._directory.path().join("context.json");
    let response_path = demo._directory.path().join("response.md");
    fs::write(&preview_path, preview.to_string()).unwrap();
    let stage = stage_response_args(
        &response_path,
        &preview_path,
        preview["request_sha256"].as_str().unwrap(),
    );
    fs::write(
        &response_path,
        "She listens.\r\n\r\n***\r\n\r\nShe recognises the signal.\r\n",
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&demo.run(&stage).stderr).contains("within a single scene"));
    fs::write(&response_path, "```\r\nAn unclosed fence.").unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&stage).stderr)
            .contains("structure outside its selected passage")
    );

    let mut audit_args = preview_args.to_vec();
    audit_args.extend(["--mode", "bilingual-audit"]);
    let audit = demo.json(&audit_args);
    fs::write(&preview_path, audit.to_string()).unwrap();
    fs::write(&response_path, "Maëlle pauses and recognises the signal.").unwrap();
    let audit_stage = stage_response_args(
        &response_path,
        &preview_path,
        audit["request_sha256"].as_str().unwrap(),
    );
    assert!(String::from_utf8_lossy(&demo.run(&audit_stage).stderr).contains("in draft mode"));

    fs::write(&preview_path, preview.to_string()).unwrap();
    let staged = demo.json(&stage);
    let edit = &staged["proposal"]["target_edit"];
    assert_eq!(edit["base"], plan["target"]);
    assert_eq!(
        edit["edit"]["before"],
        "Maëlle listens.\r\n\r\nShe recognises the signal.\r\n"
    );
    assert_eq!(
        edit["edit"]["replacement"],
        "Maëlle pauses and recognises the signal.\r\n"
    );
    fs::write(&response_path, "Maëlle stops to listen.").unwrap();
    let competing = demo.json(&stage);
    let document = plan["source"]["document_id"].as_str().unwrap();
    let show = [
        "translation",
        "draft",
        "show",
        "--target",
        "en-GB",
        "--document",
        document,
    ];
    assert_eq!(demo.json(&show)["text"], ALIGN_TARGET);

    let accept = accept_response_args(staged["sha256"].as_str().unwrap());
    let result = demo.json(&accept);
    assert_eq!(
        result["draft"]["revision"]["parent_revision_id"],
        plan["target"]["revision_id"]
    );
    assert_eq!(result["draft"]["draft_acceptance_sha256"], result["sha256"]);
    assert_eq!(result["draft"]["source"], plan["source"]);
    assert_eq!(
        demo.json(&show)["text"],
        "\u{feff}# The platform\r\n\r\nMaëlle pauses and recognises the signal.\r\n\r\nShe notes the time and waits.\r\n"
    );
    assert_eq!(demo.json(&accept), result);
    let stale = demo.run(&accept_response_args(competing["sha256"].as_str().unwrap()));
    assert!(String::from_utf8_lossy(&stale.stderr).contains("select a current alignment"));
    let mut historical = show.to_vec();
    historical.extend([
        "--revision",
        plan["target"]["revision_id"].as_str().unwrap(),
    ]);
    assert_eq!(demo.json(&historical)["text"], ALIGN_TARGET);
    assert_eq!(
        fs::read(demo.project.join("manuscript/station.md")).unwrap(),
        ALIGN_SOURCE.as_bytes()
    );
}

fn draft_args<'a>(file: &'a Path, source: &'a Value) -> Vec<&'a str> {
    draft_args_for_locale(file, source, "en-GB")
}

fn draft_args_for_locale<'a>(file: &'a Path, source: &'a Value, locale: &'a str) -> Vec<&'a str> {
    vec![
        "translation",
        "draft",
        "import",
        file.to_str().unwrap(),
        "--target",
        locale,
        "--document",
        source["document_id"].as_str().unwrap(),
        "--source-revision",
        source["revision_id"].as_str().unwrap(),
        "--source-sha256",
        source["sha256"].as_str().unwrap(),
    ]
}

fn bilingual_demo(addition: bool) -> (Demo, Value, PathBuf) {
    bilingual_text_demo(ALIGN_TARGET, addition)
}

fn bilingual_text_demo(target_text: &str, addition: bool) -> (Demo, Value, PathBuf) {
    bilingual_pair_demo(ALIGN_SOURCE, target_text, addition)
}

fn bilingual_pair_demo(
    source_text: &str,
    target_text: &str,
    addition: bool,
) -> (Demo, Value, PathBuf) {
    let demo = Demo::new();
    let manuscript = demo._directory.path().join("station.md");
    fs::write(&manuscript, source_text).unwrap();
    demo.success(&["import", manuscript.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let source = serde_json::json!({"document_id": chapter["document_id"], "revision_id": revision["id"], "sha256": revision["sha256"]});
    let target_file = demo._directory.path().join("target.md");
    let target = if addition {
        format!("{target_text}\r\n[Translator's note.]\r\n")
    } else {
        target_text.to_owned()
    };
    fs::write(&target_file, target).unwrap();
    let draft = demo.json(&draft_args(&target_file, &source));
    let s = &revision["scenes"][0]["blocks"];
    let t = &draft["revision"]["scenes"][0]["blocks"];
    assert_eq!(s.as_array().unwrap().len(), 5);
    assert_eq!(t.as_array().unwrap().len(), 4 + usize::from(addition));
    let group = |id, source_blocks: &[&Value], target_blocks: &[&Value], rationale| {
        serde_json::json!({
            "group_id": id,
            "source_blocks": source_blocks.iter().map(|block| &block["id"]).collect::<Vec<_>>(),
            "target_blocks": target_blocks.iter().map(|block| &block["id"]).collect::<Vec<_>>(),
            "rationale": rationale,
        })
    };
    let mut groups = vec![
        group(
            "0e46adcf-8538-4793-82ac-5243d32c7793",
            &[&s[0]],
            &[&t[0]],
            "",
        ),
        group(
            SPLIT_GROUP,
            &[&s[1]],
            &[&t[1], &t[2]],
            "Give the recognition a beat of its own.",
        ),
        group(
            "d493579f-0a88-4164-afc8-ec6f4770e26a",
            &[&s[2]],
            &[],
            "Drop the decorative rule.",
        ),
        group(
            "2cefce99-a5fa-4f13-b829-1caca68c6e70",
            &[&s[3], &s[4]],
            &[&t[3]],
            "Combine the final actions.",
        ),
    ];
    if addition {
        groups.push(group(
            "34918807-719f-459c-be17-464981c3de05",
            &[],
            &[&t[4]],
            "Add a translator note for review.",
        ));
    }
    let plan = serde_json::json!({"schema_version": 1, "source": source, "target": draft["target"], "groups": groups});
    (demo, plan, target_file)
}

#[test]
fn translation_context_preserves_scene_bytes_and_limits_spans_and_approved_terms() {
    let source = "\u{feff}# Le quai\r\n\r\nMaëlle retrouve Mina.\r\n\r\n***\r\n\r\nMina lit le signe caché.\r\n";
    let (demo, glossary_path) = glossary_demo(source);
    let term = demo.json(LIST_TERMS);
    demo.success(&approve_term_args(&term[0]));
    let mut glossary: Value = serde_json::from_slice(&fs::read(&glossary_path).unwrap()).unwrap();
    let mut candidate = glossary["entries"][0].clone();
    candidate["entry_id"] = Value::from("b1132a0d-0863-48ca-8bda-8a58d66d27d4");
    candidate["revision_id"] = Value::from("728258e8-0e61-453c-915c-5ed1af323f8e");
    candidate["source_forms"] = serde_json::json!(["Mina"]);
    candidate["target_forms"] = serde_json::json!(["Unapproved nickname"]);
    glossary["entries"].as_array_mut().unwrap().push(candidate);
    fs::write(&glossary_path, glossary.to_string()).unwrap();
    let policy = "\u{feff}Respecter les noms approuvés.\r\n";
    fs::write(glossary_path.with_file_name("POLICY.md"), policy).unwrap();
    fs::write(
        glossary_path.with_file_name("STYLE.md"),
        "Découpage et ponctuation.\r\n",
    )
    .unwrap();

    let flags = [
        "translation",
        "context",
        "--target",
        "en-GB",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "20000",
    ];
    let scene = demo.json(&flags);
    let request = &scene["request"];
    let selected = &request["source"][0];
    let range = &selected["byte_range"];
    let start = range["start"].as_u64().unwrap() as usize;
    let end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(selected["text"], &source[start..end]);
    assert!(selected["text"].as_str().unwrap().starts_with('\u{feff}'));
    assert!(!request.to_string().contains("signe caché"));
    assert!(!request.to_string().contains("Unapproved nickname"));
    assert_eq!(request["approved_terms"].as_array().unwrap().len(), 1);
    assert_eq!(
        request["approved_terms"][0]["source_forms"],
        serde_json::json!(["Maëlle"])
    );
    assert_eq!(
        request["approved_terms"][0]["revision"],
        term[0]["revision"]
    );
    assert_eq!(request["policy"]["text"], policy);
    assert_eq!(
        request["policy"]["sha256"],
        narrative_core::ContentHash::of(policy.as_bytes()).as_str()
    );
    assert_eq!(request["target"], serde_json::json!([]));
    assert!(
        scene["intake_blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "blocking_term_unapproved")
    );
    assert_eq!(
        scene["input_bytes"],
        serde_json::to_vec(request).unwrap().len()
    );

    let manifest = demo.json(&["inspect", "--json"]);
    let paragraph = &manifest["chapters"][0]["revisions"][0]["scenes"][0]["blocks"][1];
    let mut block_args = flags.to_vec();
    block_args.extend(["--block", paragraph["id"].as_str().unwrap()]);
    let block = demo.json(&block_args);
    assert_eq!(
        block["request"]["source"][0]["byte_range"],
        paragraph["byte_range"]
    );
    assert_eq!(block["request"]["optional"][0]["kind"], "preceding_source");
    let needed = block["required_bytes"].as_u64().unwrap();
    let cap = needed.to_string();
    block_args[9] = &cap;
    let tight = demo.json(&block_args);
    assert_eq!(tight["input_bytes"], needed);
    assert_eq!(tight["request"]["source"], block["request"]["source"]);
    assert_eq!(
        tight["omitted_for_budget"],
        serde_json::json!(["preceding_source"])
    );
    let too_small = (needed - 1).to_string();
    block_args[9] = &too_small;
    let rejected = demo.run(&block_args);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("required translation context needs")
    );
    block_args[7] = "2";
    assert!(
        String::from_utf8_lossy(&demo.run(&block_args).stderr)
            .contains("outside the selected scene")
    );

    fs::write(
        glossary_path.with_file_name("STYLE.md"),
        "Change the track style.\n",
    )
    .unwrap();
    assert_ne!(demo.json(&flags)["request_sha256"], scene["request_sha256"]);
    let mut audit = flags.to_vec();
    audit.extend(["--mode", "bilingual-audit"]);
    assert!(
        String::from_utf8_lossy(&demo.run(&audit).stderr).contains("requires a recorded alignment")
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/chapter.md")).unwrap(),
        source.as_bytes()
    );
}

#[test]
fn translation_context_audit_includes_exact_pair_and_only_relevant_earlier_examples() {
    let source = ALIGN_SOURCE.replace("Elle note l'heure.", "Maëlle reconnaît le signal.");
    let (demo, plan, target_file) = bilingual_pair_demo(&source, ALIGN_TARGET, false);
    let track = demo.project.join("translations/en-GB");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
    for file in ["track.json", "glossary.json"] {
        fs::copy(fixtures.join(file), track.join(file)).unwrap();
    }
    fs::write(track.join("POLICY.md"), "Use the defined proper names.\r\n").unwrap();
    fs::write(track.join("STYLE.md"), "Use British English.\r\n").unwrap();
    let file = demo._directory.path().join("context-alignment.json");
    let record = |plan: &Value| {
        fs::write(&file, plan.to_string()).unwrap();
        demo.json(&[
            "translation",
            "align",
            "record",
            file.to_str().unwrap(),
            "--target",
            "en-GB",
        ])
    };
    let alignment = record(&plan);
    let sha256 = alignment["sha256"].as_str().unwrap();
    let merged_group = plan["groups"][3]["group_id"].as_str().unwrap();
    let approve_example = |group| {
        demo.json(&[
            "translation",
            "calibration",
            "approve",
            "--target",
            "en-GB",
            "--alignment",
            sha256,
            "--group",
            group,
            "--provenance",
            "Synthetic example",
            "--rights",
            "Fixture rights",
            "--actor",
            "Author",
            "--accept",
        ])
    };
    let earlier = approve_example(SPLIT_GROUP);
    let later = approve_example(merged_group);
    let query = demo.json(&[
        "translation",
        "calibration",
        "list",
        "--target",
        "en-GB",
        "--query",
        "MAËLLE écoute et reconnaît le signal",
    ]);
    assert_eq!(query[0]["sha256"], earlier["sha256"]);
    assert_eq!(query[1]["sha256"], later["sha256"]);
    assert_eq!(
        demo.json(&[
            "translation",
            "calibration",
            "list",
            "--target",
            "en-GB",
            "--query",
            "gazelle unrelated"
        ]),
        serde_json::json!([])
    );

    let scope = |alignment, group, mode| {
        [
            "translation",
            "context",
            "--target",
            "en-GB",
            "--alignment",
            alignment,
            "--group",
            group,
            "--mode",
            mode,
            "--budget",
            "20000",
        ]
    };
    let draft = demo.json(&scope(sha256, SPLIT_GROUP, "draft"));
    assert_eq!(draft["request"]["target"], serde_json::json!([]));
    assert!(
        draft["request"]["optional"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["kind"] != "calibration")
    );
    assert!(
        !draft["request"]
            .to_string()
            .contains("She notes the time and waits.")
    );

    let mut audit_args = scope(sha256, merged_group, "bilingual-audit");
    let audit = demo.json(&audit_args);
    let request = &audit["request"];
    assert_eq!(request["source"].as_array().unwrap().len(), 2);
    assert_eq!(request["target"].as_array().unwrap().len(), 1);
    assert!(
        request["target"][0]["text"]
            .as_str()
            .unwrap()
            .contains("She notes the time and waits.")
    );
    assert!(
        request["target"][0]["text"]
            .as_str()
            .unwrap()
            .ends_with("\r\n")
    );
    assert_eq!(request["target"][0]["revision"], plan["target"]);
    let optional = request["optional"].as_array().unwrap();
    assert!(optional.iter().any(|item| {
        item["kind"] == "preceding_target"
            && item["excerpt"]["text"]
                .as_str()
                .unwrap()
                .contains("She recognises the signal.")
    }));
    assert!(
        optional
            .iter()
            .any(|item| item["kind"] == "calibration"
                && item["approval_sha256"] == earlier["sha256"])
    );
    assert!(
        optional
            .iter()
            .all(|item| item["approval_sha256"] != later["sha256"])
    );

    let required = audit["required_bytes"].as_u64().unwrap().to_string();
    audit_args[11] = &required;
    let exact = demo.json(&audit_args);
    assert_eq!(exact["request"]["target"], request["target"]);
    assert_eq!(exact["request"]["optional"], serde_json::json!([]));
    assert_eq!(
        exact["omitted_for_budget"],
        serde_json::json!(["preceding_source", "preceding_target", "calibration"])
    );

    let mut reordered = plan.clone();
    reordered["groups"][0]["target_blocks"] = plan["groups"][3]["target_blocks"].clone();
    reordered["groups"][1]["reordered"] = Value::Bool(true);
    reordered["groups"][3]["target_blocks"] = plan["groups"][0]["target_blocks"].clone();
    reordered["groups"][3]["reordered"] = Value::Bool(true);
    let reordered = record(&reordered);
    let reordered = demo.json(&scope(
        reordered["sha256"].as_str().unwrap(),
        SPLIT_GROUP,
        "draft",
    ));
    assert!(
        reordered["request"]["optional"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["kind"] != "preceding_target")
    );

    fs::write(&target_file, ALIGN_TARGET.replace("recognises", "hears")).unwrap();
    let mut new_draft = draft_args(&target_file, &plan["source"]);
    new_draft.extend([
        "--base",
        plan["target"]["revision_id"].as_str().unwrap(),
        "--base-sha256",
        plan["target"]["sha256"].as_str().unwrap(),
    ]);
    demo.success(&new_draft);
    assert!(
        String::from_utf8_lossy(&demo.run(&audit_args).stderr)
            .contains("select a current alignment")
    );
}

#[test]
fn translation_alignment_checks_coverage_order_exact_pairs_and_target_additions() {
    let (demo, mut plan, _) = bilingual_demo(true);
    let file = demo._directory.path().join("alignment.json");
    let upload = |plan: &Value| fs::write(&file, plan.to_string()).unwrap();
    let args = |action| {
        [
            "translation",
            "align",
            action,
            file.to_str().unwrap(),
            "--target",
            "en-GB",
        ]
    };
    upload(&plan);
    let review = demo.json(&args("check"));
    assert_eq!(review["issues"], serde_json::json!([]));
    let mappings = review["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["mapping"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        mappings,
        [
            "one_to_one",
            "one_to_many",
            "non_translatable",
            "many_to_one",
            "target_addition"
        ]
    );
    assert_eq!(
        review["additions_requiring_approval"],
        serde_json::json!([plan["groups"][4]["group_id"]])
    );
    let reject = demo.run(&args("record"));
    assert!(!reject.status.success());
    assert!(
        String::from_utf8_lossy(&reject.stderr)
            .contains("target additions require the exact alignment review")
    );

    let mut invalid = plan.clone();
    invalid["groups"][1]["target_blocks"] = serde_json::json!([]);
    invalid["groups"][3]["source_blocks"][0] = plan["groups"][1]["source_blocks"][0].clone();
    invalid["groups"][4]["target_blocks"][0] = Value::from("bc4026e2-dba9-4c74-8369-df8a6884bfa3");
    upload(&invalid);
    let checked = demo.json(&args("check"));
    let issues = checked["issues"].as_array().unwrap();
    for reason in [
        "omitted_source_prose",
        "duplicate_block",
        "unknown_block",
        "missing_block",
        "noncontiguous_blocks",
    ] {
        assert!(
            issues.iter().any(|issue| issue["reason"] == reason),
            "missing {reason}: {issues:?}"
        );
    }
    assert!(!demo.run(&args("record")).status.success());

    let mut wrong_pair = plan.clone();
    wrong_pair["target"]["sha256"] = wrong_pair["source"]["sha256"].clone();
    upload(&wrong_pair);
    assert!(
        String::from_utf8_lossy(&demo.run(&args("check")).stderr)
            .contains("does not belong to the supplied source and target revisions")
    );

    let mut swapped = plan.clone();
    let first = serde_json::json!([plan["groups"][1]["target_blocks"][0]]);
    let second = serde_json::json!([plan["groups"][0]["target_blocks"][0]]);
    swapped["groups"][0]["target_blocks"] = first;
    swapped["groups"][1]["target_blocks"] = second;
    swapped["groups"][2]["target_blocks"] =
        serde_json::json!([plan["groups"][1]["target_blocks"][1]]);
    upload(&swapped);
    assert!(
        demo.json(&args("check"))["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["reason"] == "unordered_group" && issue["side"] == "target")
    );
    swapped["groups"][1]["reordered"] = Value::Bool(true);
    upload(&swapped);
    assert_eq!(demo.json(&args("check"))["issues"], serde_json::json!([]));

    let mut record = args("record").to_vec();
    record.extend([
        "--accept-additions",
        review["review_sha256"].as_str().unwrap(),
        "--actor",
        "Author",
    ]);
    plan["groups"][4]["rationale"] = Value::from("Alter the note rationale after review.");
    upload(&plan);
    assert!(!demo.run(&record).status.success());
    plan["groups"][4]["rationale"] = Value::from("Add a translator note for review.");
    upload(&plan);
    let saved = demo.json(&record);
    assert_eq!(
        saved["alignment"]["additions_approval"]["approved_by"],
        "Author"
    );
    let stored = demo.project.join(saved["path"].as_str().unwrap());
    assert_eq!(
        narrative_core::ContentHash::of(&fs::read(stored).unwrap()).as_str(),
        saved["sha256"]
    );
    assert_eq!(demo.json(&record), saved);
    let view = demo.json(&[
        "translation",
        "align",
        "show",
        saved["sha256"].as_str().unwrap(),
        "--target",
        "en-GB",
    ]);
    assert_eq!(view["alignment"], saved["alignment"]);
    assert_eq!(
        view["review"]["additions_requiring_approval"],
        serde_json::json!([])
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/station.md")).unwrap(),
        ALIGN_SOURCE.as_bytes()
    );
}

#[test]
fn translation_calibration_uses_exact_approved_passages_and_filters_stale_examples() {
    let (demo, plan, target_file) = bilingual_demo(false);
    let alignment_file = demo._directory.path().join("alignment.json");
    fs::write(&alignment_file, plan.to_string()).unwrap();
    let saved = demo.json(&[
        "translation",
        "align",
        "record",
        alignment_file.to_str().unwrap(),
        "--target",
        "en-GB",
    ]);
    let list = ["translation", "calibration", "list", "--target", "en-GB"];
    assert_eq!(demo.json(&list), serde_json::json!([]));
    let approve = [
        "translation",
        "calibration",
        "approve",
        "--target",
        "en-GB",
        "--alignment",
        saved["sha256"].as_str().unwrap(),
        "--group",
        SPLIT_GROUP,
        "--provenance",
        "Synthetic station manuscript",
        "--rights",
        "Original fixture",
        "--tag",
        "Pacing",
        "--actor",
        "Author",
        "--accept",
    ];
    assert_eq!(
        demo.run(&approve[..approve.len() - 1]).status.code(),
        Some(2)
    );
    let approval = demo.json(&approve);
    assert_eq!(demo.json(&approve), approval);
    let mut filtered = list.to_vec();
    filtered.extend(["--tag", "PACING"]);
    let examples = demo.json(&filtered);
    assert_eq!(examples.as_array().unwrap().len(), 1);
    let example = &examples[0];
    assert_eq!(example["approval"]["source"], plan["source"]);
    assert_eq!(example["approval"]["target"], plan["target"]);
    for (field, original) in [
        ("source_passages", ALIGN_SOURCE),
        ("target_passages", ALIGN_TARGET),
    ] {
        for passage in example[field].as_array().unwrap() {
            let range = &passage["reference"]["byte_range"];
            let start = range["start"].as_u64().unwrap() as usize;
            let end = range["end"].as_u64().unwrap() as usize;
            assert_eq!(passage["text"], &original[start..end]);
        }
    }
    assert_eq!(example["source_passages"].as_array().unwrap().len(), 1);
    assert_eq!(example["target_passages"].as_array().unwrap().len(), 2);
    *filtered.last_mut().unwrap() = "unrelated";
    assert_eq!(demo.json(&filtered), serde_json::json!([]));

    let mut history = list.to_vec();
    history.push("--include-stale");
    fs::write(
        demo.project.join("translations/en-GB/STYLE.md"),
        "Change house style.",
    )
    .unwrap();
    assert_eq!(demo.json(&list), serde_json::json!([]));
    assert_eq!(
        demo.json(&history)[0]["stale_reasons"],
        serde_json::json!(["policy_changed"])
    );

    let target = &plan["target"];
    let args = draft_args(&target_file, &plan["source"]);
    assert!(
        String::from_utf8_lossy(&demo.run(&args).stderr).contains("supply its exact current base")
    );
    let mut with_base = args;
    with_base.extend([
        "--base",
        target["revision_id"].as_str().unwrap(),
        "--base-sha256",
        target["sha256"].as_str().unwrap(),
    ]);
    assert_eq!(demo.json(&with_base)["target"], *target);
    fs::write(&target_file, ALIGN_TARGET.replace("recognises", "hears")).unwrap();
    let next = demo.json(&with_base);
    assert_ne!(next["target"]["revision_id"], target["revision_id"]);
    assert_eq!(next["target"]["document_id"], target["document_id"]);
    assert!(!demo.run(&with_base).status.success());
    assert_eq!(demo.json(&list), serde_json::json!([]));
    assert!(
        String::from_utf8_lossy(&demo.run(&approve).stderr)
            .contains("requires a current source and target pair")
    );
    let historical = demo.json(&history);
    assert_eq!(historical[0]["target_passages"], example["target_passages"]);
    assert_eq!(
        historical[0]["stale_reasons"],
        serde_json::json!(["target_changed", "policy_changed"])
    );
    let draft = demo.json(&[
        "translation",
        "draft",
        "show",
        "--target",
        "en-GB",
        "--document",
        plan["source"]["document_id"].as_str().unwrap(),
        "--revision",
        target["revision_id"].as_str().unwrap(),
    ]);
    assert_eq!(draft["text"], ALIGN_TARGET);
    assert_eq!(draft["is_current"], false);

    let working = demo.project.join("manuscript/station.md");
    assert_eq!(fs::read(&working).unwrap(), ALIGN_SOURCE.as_bytes());
    fs::write(&working, ALIGN_SOURCE.replace("écoute", "s’arrête")).unwrap();
    demo.success(&["index"]);
    fs::write(&working, ALIGN_SOURCE).unwrap();
    demo.success(&["index"]);
    assert_eq!(
        demo.json(&history)[0]["stale_reasons"],
        serde_json::json!(["source_changed", "target_changed", "policy_changed"])
    );
    assert!(String::from_utf8_lossy(&demo.run(&with_base).stderr).contains("is no longer current"));
}

fn pilot_args(action: &str) -> Vec<&str> {
    pilot_args_for_locale(action, "en-GB")
}

fn pilot_args_for_locale<'a>(action: &'a str, locale: &'a str) -> Vec<&'a str> {
    vec!["translation", "pilot", action, "--target", locale]
}

fn save_pilot_audit(demo: &Demo, prepared: &Value, role: &str, findings: Value) -> Value {
    save_pilot_audit_in(demo, prepared, role, findings, "en-GB")
}

fn save_pilot_audit_in(
    demo: &Demo,
    prepared: &Value,
    role: &str,
    findings: Value,
    locale: &str,
) -> Value {
    let report = serde_json::json!({
        "schema_version": 1,
        "review_sha256": prepared["review_sha256"],
        "role": role,
        "reviewed_groups": prepared["groups"].as_array().unwrap().iter().map(|g| &g["group_id"]).collect::<Vec<_>>(),
        "findings": findings,
    });
    let file = demo._directory.path().join(format!("audit-{role}.json"));
    fs::write(&file, report.to_string()).unwrap();
    let mut args = pilot_args_for_locale("audit", locale);
    args.extend([
        file.to_str().unwrap(),
        "--alignment",
        prepared["binding"]["alignment_sha256"].as_str().unwrap(),
        "--actor",
        role,
        "--accept",
    ]);
    demo.json(&args)
}

#[test]
fn translation_memory_searches_exact_published_groups_and_preserves_history() {
    let source = ALIGN_SOURCE.replace("Elle note l'heure.", "Maëlle reconnaît le signal.");
    let (demo, plan, target_file) = bilingual_pair_demo(&source, ALIGN_TARGET, false);
    let track = demo.project.join("translations/en-GB");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
    fs::copy(fixtures.join("track.json"), track.join("track.json")).unwrap();
    fs::write(track.join("glossary.json"), serde_json::json!({"schema_version": 1, "source_locale": "fr-FR", "target_locale": "en-GB", "entries": []}).to_string()).unwrap();
    write_drafting_rules(&track);
    let binding = &plan["source"];
    demo.success(&[
        "translation",
        "approve-source",
        "--document",
        binding["document_id"].as_str().unwrap(),
        "--revision",
        binding["revision_id"].as_str().unwrap(),
        "--sha256",
        binding["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    let alignment_path = demo._directory.path().join("memory-alignment.json");
    fs::write(&alignment_path, plan.to_string()).unwrap();
    let alignment = demo.json(&[
        "translation",
        "align",
        "record",
        alignment_path.to_str().unwrap(),
        "--target",
        "en-GB",
    ]);
    let alignment_sha = alignment["sha256"].as_str().unwrap();
    let mut prepare = pilot_args("prepare");
    prepare.extend(["--alignment", alignment_sha]);
    let prepared = demo.json(&prepare);
    let bilingual = save_pilot_audit(&demo, &prepared, "bilingual", serde_json::json!([]));
    let continuity = save_pilot_audit(
        &demo,
        &prepared,
        "private_continuity",
        serde_json::json!([]),
    );
    let native = save_pilot_audit(&demo, &prepared, "native_literary", serde_json::json!([]));
    let mut finalize = pilot_args("finalize");
    finalize.extend(["--alignment", alignment_sha]);
    for audit in [&bilingual, &continuity, &native] {
        finalize.extend(["--audit", audit["sha256"].as_str().unwrap()]);
    }
    let candidate = demo.json(&finalize);
    let mut approve = pilot_args("approve");
    approve.extend([
        "--candidate",
        candidate["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    let approval = demo.json(&approve);
    let approval_sha = approval["sha256"].as_str().unwrap();
    let mut query = [
        "translation",
        "memory",
        "search",
        "MAE\u{0308}LLE écoute et reconnaît le signal",
        "--target",
        "en-GB",
    ]
    .to_vec();
    assert_eq!(demo.json(&query), serde_json::json!([]));

    let publish = |output: &Path| {
        let mut args = pilot_args("publish");
        args.extend([
            output.to_str().unwrap(),
            "--approval",
            approval_sha,
            "--accept",
        ]);
        demo.json(&args)
    };
    let first_output = demo._directory.path().join("memory-published.md");
    let first = publish(&first_output);
    let second = publish(&demo._directory.path().join("another-copy.md"));
    assert_ne!(first["sha256"], second["sha256"]);
    fs::write(&first_output, "The exported copy was edited separately.\n").unwrap();

    let exact = demo.json(&query);
    assert_eq!(exact.as_array().unwrap().len(), 2);
    let hit = &exact[0];
    assert_eq!(hit["match_kind"], "exact");
    assert_eq!(hit["similarity_per_mille"], 1000);
    assert_eq!(hit["alignment_sha256"], alignment_sha);
    assert_eq!(hit["group_id"], SPLIT_GROUP);
    assert_eq!(hit["source"], plan["source"]);
    assert_eq!(hit["target"], plan["target"]);
    assert_eq!(hit["target_passages"].as_array().unwrap().len(), 2);
    assert_eq!(exact[1]["match_kind"], "lexical");
    assert_eq!(hit["publications"].as_array().unwrap().len(), 2);
    for receipt in hit["publications"].as_array().unwrap() {
        assert_eq!(receipt["approval_sha256"], approval_sha);
        assert_eq!(receipt["stale_reasons"], serde_json::json!([]));
        assert!(receipt["sha256"] == first["sha256"] || receipt["sha256"] == second["sha256"]);
    }
    for (field, original) in [
        ("source_passages", source.as_str()),
        ("target_passages", ALIGN_TARGET),
    ] {
        for passage in hit[field].as_array().unwrap() {
            let range = &passage["reference"]["byte_range"];
            let start = range["start"].as_u64().unwrap() as usize;
            let end = range["end"].as_u64().unwrap() as usize;
            assert_eq!(passage["text"], &original[start..end]);
        }
    }
    query.extend(["--limit", "1"]);
    assert_eq!(demo.json(&query), serde_json::json!([hit]));
    query[3] = "le signal";
    assert_eq!(demo.json(&query)[0]["match_kind"], "phrase");
    query[3] = "Gazelle inattendue";
    assert_eq!(demo.json(&query), serde_json::json!([]));
    query[3] = "le signal";
    let mut edition = query.clone();
    edition.extend(["--track", "revised-edition"]);
    assert_eq!(demo.json(&edition), serde_json::json!([]));

    let mut history = query.clone();
    history.push("--include-stale");
    fs::write(track.join("STYLE.md"), "New style rules.\n").unwrap();
    assert_eq!(demo.json(&query), serde_json::json!([]));
    assert_eq!(
        demo.json(&history)[0]["publications"][0]["stale_reasons"],
        serde_json::json!(["review_changed"])
    );
    write_drafting_rules(&track);
    assert_eq!(
        demo.json(&query)[0]["publications"][0]["stale_reasons"],
        serde_json::json!([])
    );

    let audit_file = demo._directory.path().join("confirmed-audit.json");
    let mut report = bilingual["artifact"]["report"].clone();
    report["supersedes"] = serde_json::json!([bilingual["sha256"]]);
    report["revision_reason"] = Value::from("Second author reviewed the same wording.");
    fs::write(&audit_file, report.to_string()).unwrap();
    let mut revised_audit = pilot_args("audit");
    revised_audit.extend([
        audit_file.to_str().unwrap(),
        "--alignment",
        alignment_sha,
        "--actor",
        "Reviewer",
        "--accept",
    ]);
    demo.success(&revised_audit);
    assert_eq!(demo.json(&query), serde_json::json!([]));
    assert_eq!(
        demo.json(&history)[0]["publications"][0]["stale_reasons"],
        serde_json::json!(["review_changed"])
    );

    fs::write(&target_file, ALIGN_TARGET.replace("recognises", "hears")).unwrap();
    let mut new_draft = draft_args(&target_file, binding);
    new_draft.extend([
        "--base",
        plan["target"]["revision_id"].as_str().unwrap(),
        "--base-sha256",
        plan["target"]["sha256"].as_str().unwrap(),
    ]);
    demo.success(&new_draft);
    let archived = demo.json(&history);
    assert_eq!(
        archived[0]["publications"][0]["stale_reasons"],
        serde_json::json!(["target_changed"])
    );
    assert_eq!(archived[0]["target"], plan["target"]);
    assert_eq!(archived[0]["target_passages"], hit["target_passages"]);
    let working = demo.project.join("manuscript/station.md");
    fs::write(&working, source.replace("attend", "repart")).unwrap();
    demo.success(&["index"]);
    fs::write(&working, &source).unwrap();
    demo.success(&["index"]);
    assert_eq!(
        demo.json(&history)[0]["publications"][0]["stale_reasons"],
        serde_json::json!(["source_changed", "target_changed"])
    );
    let stored = demo.project.join(first["path"].as_str().unwrap());
    fs::write(stored, "{}").unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&history).stderr)
            .contains("snapshot checksum does not match")
    );
}

#[test]
fn translation_pilot_repairs_an_omission_rejects_stale_audits_and_publishes_only_approved_bytes() {
    let omitted = ALIGN_TARGET.replace("She notes the time and waits.", "She waits.");
    let (demo, mut plan, _) = bilingual_text_demo(&omitted, false);
    let track = demo.project.join("translations/en-GB");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
    for file in ["track.json", "glossary.json"] {
        fs::copy(fixtures.join(file), track.join(file)).unwrap();
    }
    fs::write(track.join("POLICY.md"), "Keep the character name.").unwrap();
    fs::write(track.join("STYLE.md"), "Use British English.").unwrap();
    let glossary_path = track.join("glossary.json");
    let original_glossary = fs::read(&glossary_path).unwrap();
    let mut mistaken_glossary: Value = serde_json::from_slice(&original_glossary).unwrap();
    mistaken_glossary["entries"][0]["target_forms"] = serde_json::json!(["Mira"]);
    fs::write(&glossary_path, mistaken_glossary.to_string()).unwrap();
    let source = plan["source"].clone();
    demo.success(&[
        "translation",
        "approve-source",
        "--document",
        source["document_id"].as_str().unwrap(),
        "--revision",
        source["revision_id"].as_str().unwrap(),
        "--sha256",
        source["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    let original_blocks = demo.json(&[
        "translation",
        "draft",
        "show",
        "--target",
        "en-GB",
        "--document",
        source["document_id"].as_str().unwrap(),
    ]);
    let alignment_file = demo._directory.path().join("pilot-alignment.json");
    let record = |plan: &Value| {
        fs::write(&alignment_file, plan.to_string()).unwrap();
        demo.json(&[
            "translation",
            "align",
            "record",
            alignment_file.to_str().unwrap(),
            "--target",
            "en-GB",
        ])
    };
    let alignment = record(&plan);
    let prepare = |alignment: &Value| {
        let mut args = pilot_args("prepare");
        args.extend(["--alignment", alignment["sha256"].as_str().unwrap()]);
        demo.json(&args)
    };
    let before_term = prepare(&alignment);
    assert!(
        before_term["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "blocking_term_unapproved")
    );
    let term = demo.json(LIST_TERMS);
    demo.success(&approve_term_args(&term[0]));
    let wrong_term = prepare(&alignment);
    assert_eq!(
        wrong_term["missing_target_terms"][0]["allowed_forms"],
        serde_json::json!(["Mira"])
    );
    let mut corrected_glossary: Value = serde_json::from_slice(&original_glossary).unwrap();
    corrected_glossary["entries"][0]["revision_id"] =
        Value::from("57919db1-4878-4381-9e88-9a7f9044774b");
    fs::write(&glossary_path, corrected_glossary.to_string()).unwrap();
    let term = demo.json(LIST_TERMS);
    demo.success(&approve_term_args(&term[0]));
    let prepared = prepare(&alignment);
    assert_ne!(before_term["review_sha256"], prepared["review_sha256"]);
    assert_eq!(prepared["blockers"], serde_json::json!([]));
    assert_eq!(prepared["missing_target_terms"], serde_json::json!([]));
    assert_eq!(
        prepared["required_roles"],
        serde_json::json!(["bilingual", "private_continuity", "native_literary"])
    );
    let group = &prepared["groups"][3];
    let target_ref = &group["target"][0]["reference"];
    let finding_id = "48faa13b-cc6c-4caa-a424-17bb6e8cd158";
    let finding = serde_json::json!({
        "id": finding_id, "group_id": group["group_id"], "category": "omission", "severity": "blocker",
        "source": group["source"][0]["reference"], "target": target_ref,
        "rationale": "The target passage leaves out the action of noting the time.",
        "suggested_repair": "Restore the missing action before she waits."
    });
    let bilingual = save_pilot_audit(&demo, &prepared, "bilingual", serde_json::json!([finding]));
    let finalize = |alignment: &Value, audits: &[&Value]| {
        let mut args = pilot_args("finalize");
        args.extend(["--alignment", alignment["sha256"].as_str().unwrap()]);
        for audit in audits {
            args.extend(["--audit", audit["sha256"].as_str().unwrap()]);
        }
        demo.run(&args)
    };
    let blocked = finalize(&alignment, &[&bilingual]);
    assert!(
        String::from_utf8_lossy(&blocked.stderr).contains("unresolved blocking or major finding")
    );

    let competing = save_pilot_audit(&demo, &prepared, "bilingual", serde_json::json!([]));
    let continuity = save_pilot_audit(
        &demo,
        &prepared,
        "private_continuity",
        serde_json::json!([]),
    );
    let native = save_pilot_audit(&demo, &prepared, "native_literary", serde_json::json!([]));
    let bypass = finalize(&alignment, &[&competing, &continuity, &native]);
    assert!(
        String::from_utf8_lossy(&bypass.stderr).contains("explicitly supersede competing reports")
    );

    let repair_file = demo._directory.path().join("repair.json");
    let replacement = group["target"][0]["text"]
        .as_str()
        .unwrap()
        .replace("She waits.", "She notes the time and waits.");
    let mut repair_plan = serde_json::json!({
        "schema_version": 1, "audit_sha256": bilingual["sha256"], "finding_id": finding_id,
        "target": target_ref, "replacement": replacement,
    });
    let mut repair = pilot_args("repair");
    repair.push(repair_file.to_str().unwrap());
    repair_plan["target"] = prepared["groups"][0]["target"][0]["reference"].clone();
    fs::write(&repair_file, repair_plan.to_string()).unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&repair).stderr).contains("within its alignment group")
    );
    repair_plan["target"] = target_ref.clone();
    fs::write(&repair_file, repair_plan.to_string()).unwrap();
    let review = demo.json(&repair);
    assert!(review["before"].as_str().unwrap().contains("She waits."));
    repair.extend([
        "--accept",
        review["review_sha256"].as_str().unwrap(),
        "--actor",
        "Author",
    ]);
    repair_plan["replacement"] = Value::from("Change the reviewed proposal.");
    fs::write(&repair_file, repair_plan.to_string()).unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&repair).stderr)
            .contains("does not match the reviewed SHA-256")
    );
    repair_plan["replacement"] = Value::from(replacement);
    fs::write(&repair_file, repair_plan.to_string()).unwrap();
    let applied = demo.json(&repair);
    assert_eq!(applied["draft"]["repair_sha256"], applied["repair_sha256"]);
    assert_eq!(
        applied["draft"]["revision"]["parent_revision_id"],
        plan["target"]["revision_id"]
    );

    let old = &original_blocks["revision"]["scenes"][0]["blocks"];
    let new = &applied["draft"]["revision"]["scenes"][0]["blocks"];
    for group in plan["groups"].as_array_mut().unwrap() {
        for block in group["target_blocks"].as_array_mut().unwrap() {
            let index = old
                .as_array()
                .unwrap()
                .iter()
                .position(|old| old["id"] == *block)
                .unwrap();
            *block = new[index]["id"].clone();
        }
    }
    plan["target"] = applied["draft"]["target"].clone();
    let revised_alignment = record(&plan);
    let revised = prepare(&revised_alignment);
    let stale = finalize(&revised_alignment, &[&bilingual]);
    assert!(String::from_utf8_lossy(&stale.stderr).contains("audit is stale"));
    let bilingual = save_pilot_audit(&demo, &revised, "bilingual", serde_json::json!([]));
    let continuity = save_pilot_audit(&demo, &revised, "private_continuity", serde_json::json!([]));
    assert!(
        String::from_utf8_lossy(&finalize(&revised_alignment, &[&bilingual, &continuity]).stderr)
            .contains("each required role")
    );

    let advisory_id = "69d5397f-641c-433e-84d0-77d30b4c797f";
    let native = save_pilot_audit(
        &demo,
        &revised,
        "native_literary",
        serde_json::json!([{
            "id": advisory_id, "group_id": revised["groups"][0]["group_id"], "category": "literary_quality", "severity": "advisory",
            "target": revised["groups"][0]["target"][0]["reference"], "rationale": "Consider a more specific platform title."
        }]),
    );
    let ready = finalize(&revised_alignment, &[&bilingual, &continuity, &native]);
    assert!(
        ready.status.success(),
        "{}",
        String::from_utf8_lossy(&ready.stderr)
    );
    let candidate: Value = serde_json::from_slice(&ready.stdout).unwrap();
    let destination = demo._directory.path().join("published.md");
    let mut publish = pilot_args("publish");
    publish.extend([
        destination.to_str().unwrap(),
        "--accept",
        "--approval",
        candidate["sha256"].as_str().unwrap(),
    ]);
    assert!(!demo.run(&publish).status.success());
    assert!(!destination.exists());
    let mut approve = pilot_args("approve");
    approve.extend([
        "--candidate",
        candidate["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
    ]);
    assert_eq!(demo.run(&approve).status.code(), Some(2));
    approve.push("--accept");
    assert!(String::from_utf8_lossy(&demo.run(&approve).stderr).contains("explicitly waive"));
    approve.extend([
        "--waive",
        advisory_id,
        "--waiver-rationale",
        "Keep the intentionally simple chapter title.",
    ]);
    let approval = demo.json(&approve);
    *publish.last_mut().unwrap() = approval["sha256"].as_str().unwrap();
    let published = demo.json(&publish);
    assert_eq!(published["artifact"]["binding"]["target"], plan["target"]);
    assert_eq!(fs::read(&destination).unwrap(), ALIGN_TARGET.as_bytes());
    assert_eq!(demo.json(&publish), published);
    let conflict = demo._directory.path().join("conflict.md");
    fs::write(&conflict, "Preserve me.").unwrap();
    publish[5] = conflict.to_str().unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&publish).stderr).contains("contains different bytes")
    );
    assert_eq!(fs::read_to_string(&conflict).unwrap(), "Preserve me.");

    let corrected_native_file = demo._directory.path().join("audit-native-revision.json");
    let mut corrected_native = native["artifact"]["report"].clone();
    corrected_native["supersedes"] = serde_json::json!([native["sha256"]]);
    let mut audit = pilot_args("audit");
    audit.extend([
        corrected_native_file.to_str().unwrap(),
        "--alignment",
        revised_alignment["sha256"].as_str().unwrap(),
        "--accept",
        "--actor",
        "native_literary",
    ]);
    fs::write(&corrected_native_file, corrected_native.to_string()).unwrap();
    assert!(String::from_utf8_lossy(&demo.run(&audit).stderr).contains("with a rationale"));
    corrected_native["revision_reason"] = Value::from("The title is intentionally spare.");
    let changed_audit = demo.json({
        fs::write(&corrected_native_file, corrected_native.to_string()).unwrap();
        &audit
    });
    let active = prepare(&revised_alignment)["active_audits"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        active
            .iter()
            .any(|entry| entry["sha256"] == changed_audit["sha256"])
    );
    assert!(
        active
            .iter()
            .all(|entry| entry["sha256"] != native["sha256"])
    );
    assert!(
        String::from_utf8_lossy(&demo.run(&approve).stderr)
            .contains("publication candidate is stale")
    );

    let other = demo._directory.path().join("stale.md");
    fs::write(track.join("STYLE.md"), "Change the typography rules.").unwrap();
    publish[5] = other.to_str().unwrap();
    assert!(
        String::from_utf8_lossy(&demo.run(&publish).stderr)
            .contains("publication candidate is stale")
    );
    assert!(!other.exists());
    assert_eq!(
        fs::read(demo.project.join("manuscript/station.md")).unwrap(),
        ALIGN_SOURCE.as_bytes()
    );
    let snapshot = demo.project.join(format!(
        ".narrative/snapshots/{}.md",
        source["sha256"].as_str().unwrap()
    ));
    assert_eq!(fs::read(snapshot).unwrap(), ALIGN_SOURCE.as_bytes());
}

#[test]
fn mcp_check_consistency_reports_name_variants_of_granted_entities_only() {
    let demo = Demo::new();
    let source = demo._directory.path().join("names.md");
    fs::write(
        &source,
        "Maëlle Tanguy arrive. Plus tard, Maelle sourit et MAËLLE crie.\n\nOdille attend la garde.\n",
    )
    .unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let approve = |file: &str, markdown: &str| {
        let path = demo._directory.path().join(file);
        fs::write(&path, markdown).unwrap();
        let candidate = project.propose_entity(&path, None).unwrap();
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    };
    let maelle = approve(
        "maelle.md",
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\naliases = ['Maëlle Tanguy']\n+++\n",
    );
    // Not granted: its variant stays out of the result.
    approve(
        "odile.md",
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Odïlle'\n+++\n",
    );
    let grant = format!(
        "{}@{}@{}",
        maelle.id, maelle.revision.id, maelle.revision.sha256
    );

    // Without the grant the tool is not offered.
    let mut mcp = McpClient::start(&demo, &fixture_scene_grant(&manifest, 0));
    let tools = mcp.initialize();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["name"] != "check_consistency")
    );
    assert_eq!(
        mcp.call("tools/call", json!({"name": "check_consistency"}))["error"]["code"],
        -32602
    );
    mcp.finish();

    let mut args = fixture_scene_grant(&manifest, 0);
    args.extend(["--allow-entity", &grant, "--allow-consistency"]);
    let mut mcp = McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "check_consistency")
    );
    let result = &mcp.tool("check_consistency", json!({"limit": 1}))["structuredContent"];
    let names = &result["names"];
    assert_eq!(names["granted_entities"], 1);
    assert_eq!(names["exact_occurrences"], 1);
    assert_eq!(names["variant_count"], 2);
    assert_eq!(names["variants"][0]["found"], "Maelle");
    assert_eq!(names["variants"][0]["expected"], "Maëlle");
    assert_eq!(names["variants"][0]["entity_id"], maelle.id.to_string());
    assert_eq!(names["next_cursor"], 1);
    let range = &names["variants"][0]["source_ref"]["byte_range"];
    let text = fs::read_to_string(&source).unwrap();
    let start = range["start"].as_u64().unwrap() as usize;
    let end = range["end"].as_u64().unwrap() as usize;
    assert_eq!(&text[start..end], "Maelle");
    assert_eq!(result["continuity"]["review_required"], false);
    let next = &mcp.tool("check_consistency", json!({"cursor": 1}))["structuredContent"];
    assert_eq!(next["names"]["variants"][0]["found"], "MAËLLE");
    assert_eq!(next["names"]["next_cursor"], Value::Null);
    let serialized = next.to_string();
    assert!(!serialized.contains("Odïlle") && !serialized.contains("Odille"));
    let audit = String::from_utf8(mcp.finish().stderr).unwrap();
    assert!(audit.contains("\"tool\":\"check_consistency\""));
    assert!(audit.contains("\"billing_mode\":\"external_unknown\""));
}

#[test]
fn mcp_analyze_change_impact_pages_a_granted_report_and_reports_staleness() {
    let demo = Demo::new();
    let manuscript = demo._directory.path().join("change.md");
    fs::write(&manuscript, "Maëlle attend.\n\nMaëlle part.\n").unwrap();
    demo.success(&["import", manuscript.to_str().unwrap()]);
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let entity_file = demo._directory.path().join("entity.md");
    let markdown = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n";
    fs::write(&entity_file, markdown).unwrap();
    let initial = project.propose_entity(&entity_file, None).unwrap();
    let entity = project
        .approve_entity_candidate(initial.id, &initial.revision)
        .unwrap();
    fs::write(&entity_file, markdown.replace("Maëlle", "Nora")).unwrap();
    let candidate = project
        .propose_entity(&entity_file, Some((entity.id, entity.revision)))
        .unwrap();
    let request = demo._directory.path().join("change.json");
    fs::write(
        &request,
        json!({"schema_version": 1, "candidates": [{
            "kind":"entity", "candidate_id":candidate.id, "revision":candidate.revision,
        }]})
        .to_string(),
    )
    .unwrap();
    let receipt = demo.json(&[
        "change-impact",
        "preview",
        request.to_str().unwrap(),
        "--allow-private",
    ]);
    let sha256 = receipt["change_sha256"].as_str().unwrap().to_owned();

    // The restricted report needs the explicit private grant, and an
    // unknown report is refused before serving.
    let serve = ["mcp", "serve-change-impact", "--report", &sha256];
    assert!(!demo.run(&serve).status.success());
    let unknown = narrative_core::ContentHash::of(b"unknown").to_string();
    assert!(
        !demo
            .run(&[
                "mcp",
                "serve-change-impact",
                "--report",
                &unknown,
                "--allow-private"
            ])
            .status
            .success()
    );

    let args = [
        "mcp",
        "serve-change-impact",
        "--report",
        &sha256,
        "--allow-private",
    ];
    let mut mcp = McpClient::start(&demo, &args);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 1);
    assert_eq!(tools[0]["name"], "analyze_change_impact");
    let summary = &mcp.tool("analyze_change_impact", json!({}))["structuredContent"];
    assert_eq!(summary["status"], "needs_review");
    assert_eq!(summary["counts"]["mentions"], 2);
    assert_eq!(summary["scope"]["change_sha256"], sha256);
    let first = &mcp.tool(
        "analyze_change_impact",
        json!({"section": "mentions", "limit": 1}),
    )["structuredContent"];
    assert_eq!(first["total"], 2);
    assert_eq!(first["items"][0]["matched_text"], "Maëlle");
    assert_eq!(first["next_cursor"], 1);
    let second = &mcp.tool(
        "analyze_change_impact",
        json!({"section": "mentions", "cursor": 1}),
    )["structuredContent"];
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["next_cursor"], Value::Null);
    let rejected = mcp.tool("analyze_change_impact", json!({"section": "files"}));
    assert_eq!(rejected["isError"], true);

    // Approving the candidate changes the active base the report froze.
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    let stale = &mcp.tool("analyze_change_impact", json!({}))["structuredContent"];
    assert_eq!(stale["status"], "stale");
    let output = mcp.finish();
    let audit = String::from_utf8(output.stderr).unwrap();
    assert!(audit.contains("\"tool\":\"analyze_change_impact\""));
    assert!(audit.contains("\"outcome\":\"rejected\""));
}

#[test]
fn council_cli_plans_runs_and_reports_an_approved_simulated_council() {
    let demo = Demo::new();
    let source = demo._directory.path().join("council.md");
    fs::write(
        &source,
        "La porte reste fermée.\n\n***\n\nMaëlle dit vite vite, sans lever les yeux.\n",
    )
    .unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let request = demo._directory.path().join("council.json");
    fs::write(
        &request,
        json!({
            "source": {"document_id": chapter["document_id"], "revision_id": revision["id"],
                "sha256": revision["sha256"]},
            "scene_id": revision["scenes"][1]["id"],
            "preset": "scene-review",
            "max_parallel": 2,
        })
        .to_string(),
    )
    .unwrap();
    let presets = demo.json(&["council", "presets"]);
    assert_eq!(presets[0]["name"], "scene-review");

    let preview = demo.json(&["council", "plan", request.to_str().unwrap(), "--simulation"]);
    let plan = preview["plan_sha256"].as_str().unwrap();
    assert_eq!(preview["stages"].as_array().unwrap().len(), 3);
    let pending = demo.json(&["council", "status", plan]);
    assert_eq!(pending["stages"][0]["status"], "pending");
    assert_eq!(pending["budget"]["calls"], 0);
    let other = narrative_core::ContentHash::of(b"other").to_string();
    assert!(
        !demo
            .run(&["council", "run", plan, "--approve", &other, "--simulation"])
            .status
            .success()
    );
    let report = demo.json(&["council", "run", plan, "--approve", plan, "--simulation"]);
    assert_eq!(report["complete"], true);
    assert_eq!(report["budget"]["calls"], 3);
    let status = demo.json(&["council", "status", plan]);
    assert_eq!(status["complete"], true);
    assert_eq!(
        status["stages"][0]["findings"][0]["visibility"],
        "author_only"
    );
    assert_eq!(status["coverage"]["answered"], 3);
    assert!(!status["groups"].as_array().unwrap().is_empty());
    let finding = &status["groups"][0]["findings"][0];
    let (stage, finding) = (
        finding["stage_id"].as_str().unwrap(),
        finding["finding_id"].as_str().unwrap(),
    );
    let decide = |disposition: &str| {
        demo.run(&[
            "council",
            "decide",
            plan,
            "--stage",
            stage,
            "--finding",
            finding,
            "--disposition",
            disposition,
        ])
    };
    assert!(!decide("approve").status.success());
    let decided: serde_json::Value = serde_json::from_slice(&decide("dismiss").stdout).unwrap();
    assert_eq!(decided["decisions"][0]["disposition"], "dismiss");
    assert_eq!(decided["decisions"][0]["finding_id"], finding);
    // Nothing to recheck while the council matches the saved text.
    assert!(
        !demo
            .run(&["council", "recheck", plan, "--simulation"])
            .status
            .success()
    );
    // A finding proposes a decision with its passage as evidence; the
    // decision awaits review in the registry.
    let proposed = demo.json(&[
        "council",
        "propose-decision",
        plan,
        "--stage",
        stage,
        "--finding",
        finding,
        "--decision",
        "La porte reste fermée jusqu'à l'aube.",
    ]);
    let link = &proposed["decisions"][0];
    assert_eq!(link["disposition"], "accept");
    assert_eq!(link["proposal"]["kind"], "decision");
    assert!(link["proposal"].get("base").is_none());
    let decision = demo.json(&[
        "decision",
        "show",
        link["proposal"]["decision_id"].as_str().unwrap(),
    ]);
    assert_eq!(decision["status"], "proposed");
    assert_eq!(
        decision["definition"]["evidence"][0],
        status["groups"][0]["findings"][0]["source"]
    );
}

/// Runs a simulated three-role council on the second scene of a synthetic
/// chapter and returns its plan checksum.
fn simulated_council(demo: &Demo) -> String {
    let source = demo._directory.path().join("council.md");
    fs::write(
        &source,
        "La porte reste fermée.\n\n***\n\nMaëlle dit vite vite, sans lever les yeux.\n",
    )
    .unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let manifest = demo.json(&["inspect", "--json"]);
    let chapter = &manifest["chapters"][0];
    let revision = &chapter["revisions"][0];
    let request = demo._directory.path().join("council.json");
    fs::write(
        &request,
        json!({
            "source": {"document_id": chapter["document_id"], "revision_id": revision["id"],
                "sha256": revision["sha256"]},
            "scene_id": revision["scenes"][1]["id"],
            "preset": "scene-review",
            "max_parallel": 2,
        })
        .to_string(),
    )
    .unwrap();
    let preview = demo.json(&["council", "plan", request.to_str().unwrap(), "--simulation"]);
    let plan = preview["plan_sha256"].as_str().unwrap().to_owned();
    demo.json(&["council", "run", &plan, "--approve", &plan, "--simulation"]);
    plan
}

/// Saves a copy of a council whose first stage, and that stage's findings,
/// are visible to readers at the council's scope. With `quote`, the copy's
/// first finding cites those words instead, as a tampered run would.
fn reader_council(demo: &Demo, plan: &str, quote: Option<&str>) -> String {
    use narrative_project::council::{Run, SavedPlan};
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let saved = project.council_plan(&plan.parse().unwrap()).unwrap();
    let mut shared = serde_json::to_value(&saved).unwrap();
    shared["plan"]["stages"][0]["visibility"] = json!("reader_at_scope");
    let shared: SavedPlan = serde_json::from_value(shared).unwrap();
    let sha256 = project.save_council_plan(&shared).unwrap();
    let mut run = serde_json::to_value(project.council_run(&saved.plan).unwrap().unwrap()).unwrap();
    run["plan_sha256"] = json!(sha256);
    for finding in run["stages"][0]["outcome"]["findings"]
        .as_array_mut()
        .unwrap()
    {
        finding["visibility"] = json!("reader_at_scope");
        for anchor in finding["evidence"].as_array_mut().unwrap() {
            anchor["visibility"] = json!("reader_at_scope");
        }
    }
    if let Some(quote) = quote {
        run["stages"][0]["outcome"]["findings"][0]["evidence"][0]["anchor"]["quote"] = json!(quote);
    }
    let run: Run = serde_json::from_value(run).unwrap();
    project.save_council_run(&shared.plan, &run).unwrap();
    sha256.to_string()
}

#[test]
fn mcp_council_report_serves_readers_only_reader_findings_and_pages_the_authors_report() {
    let demo = Demo::new();
    let plan = simulated_council(&demo);
    let unknown = narrative_core::ContentHash::of(b"unknown").to_string();
    assert!(
        !demo
            .run(&["mcp", "serve-council-report", "--plan", &unknown])
            .status
            .success()
    );

    // A reader-facing server sees no author-only finding and no role,
    // budget, coverage or decision metadata.
    let mut reader = McpClient::start(&demo, &["mcp", "serve-council-report", "--plan", &plan]);
    let tools = reader.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 1);
    assert_eq!(tools[0]["name"], "get_council_report");
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["section"]["enum"],
        json!(["findings"])
    );
    let summary = &reader.tool("get_council_report", json!({}))["structuredContent"];
    assert_eq!(summary["current"], true);
    assert_eq!(summary["complete"], true);
    assert_eq!(summary["target"], "scene");
    assert_eq!(summary["counts"]["findings"], 0);
    assert_eq!(summary["scope"]["audience"], "reader");
    for private in ["budget", "coverage", "stages", "decisions"] {
        assert!(summary.get(private).is_none(), "{private}");
    }
    let findings =
        &reader.tool("get_council_report", json!({"section": "findings"}))["structuredContent"];
    assert_eq!(findings["total"], 0);
    for section in ["stages", "groups", "decisions"] {
        let refused = reader.tool("get_council_report", json!({"section": section}));
        assert_eq!(refused["isError"], true, "{section}");
    }
    let output = reader.finish();
    let audit = String::from_utf8(output.stderr).unwrap();
    assert!(audit.contains("\"audience\":\"reader\""));
    assert!(!audit.contains("sans lever"));

    // Only the stage shared with readers reaches them, quotes included.
    let shared = reader_council(&demo, &plan, None);
    let mut reader = McpClient::start(&demo, &["mcp", "serve-council-report", "--plan", &shared]);
    reader.initialize();
    let page =
        &reader.tool("get_council_report", json!({"section": "findings"}))["structuredContent"];
    let items = page["items"].as_array().unwrap();
    assert!(!items.is_empty());
    assert!(items.iter().all(|item| {
        item["visibility"] == "reader_at_scope"
            && item["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .all(|anchor| anchor["visibility"] == "reader_at_scope")
    }));
    let status = demo.json(&["council", "status", &plan]);
    assert_eq!(
        page["total"],
        status["stages"][0]["findings"].as_array().unwrap().len()
    );
    reader.finish();

    // A beta reader's findings reach readers as the council saved them,
    // without the ones made for the author beside it.
    let path = demo._directory.path().join("council.json");
    let mut request: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    request.as_object_mut().unwrap().remove("preset");
    request["roles"] = json!(["editorial.stylist", "editorial.beta_reader"]);
    fs::write(&path, request.to_string()).unwrap();
    let preview = demo.json(&["council", "plan", path.to_str().unwrap(), "--simulation"]);
    let beta = preview["plan_sha256"].as_str().unwrap();
    let report = demo.json(&["council", "run", beta, "--approve", beta, "--simulation"]);
    let read = report["stages"][1]["findings"].as_array().unwrap();
    assert!(
        !read.is_empty()
            && !report["stages"][0]["findings"]
                .as_array()
                .unwrap()
                .is_empty()
    );
    let mut reader = McpClient::start(&demo, &["mcp", "serve-council-report", "--plan", beta]);
    reader.initialize();
    let page =
        &reader.tool("get_council_report", json!({"section": "findings"}))["structuredContent"];
    let served = page["items"].as_array().unwrap();
    assert_eq!(served.len(), read.len());
    assert!(
        served
            .iter()
            .all(|item| item["category"] == "editorial.beta_reader")
    );
    reader.finish();

    // A run whose evidence no longer matches the reviewed text is refused.
    let tampered = reader_council(&demo, &plan, Some("une citation inventée"));
    assert!(
        !demo
            .run(&["mcp", "serve-council-report", "--plan", &tampered])
            .status
            .success()
    );

    // The author's grant serves every section in bounded pages.
    let group = &status["groups"][0]["findings"][0];
    demo.success(&[
        "council",
        "decide",
        &plan,
        "--stage",
        group["stage_id"].as_str().unwrap(),
        "--finding",
        group["finding_id"].as_str().unwrap(),
        "--disposition",
        "intentional",
    ]);
    let args = [
        "mcp",
        "serve-council-report",
        "--plan",
        &plan,
        "--allow-private",
    ];
    let mut author = McpClient::start(&demo, &args);
    author.initialize();
    let summary = &author.tool("get_council_report", json!({}))["structuredContent"];
    assert_eq!(summary["scope"]["audience"], "author");
    assert_eq!(summary["coverage"]["answered"], 3);
    assert_eq!(summary["counts"]["stages"], 3);
    assert_eq!(summary["counts"]["decisions"], 1);
    let total = summary["counts"]["findings"].as_u64().unwrap();
    assert!(total >= 2);
    let first = &author.tool(
        "get_council_report",
        json!({"section": "findings", "limit": 1}),
    )["structuredContent"];
    assert_eq!(first["total"], total);
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(first["next_cursor"], 1);
    assert!(first["items"][0]["role"].is_string());
    let rest = &author.tool(
        "get_council_report",
        json!({"section": "findings", "cursor": 1, "limit": 50}),
    )["structuredContent"];
    assert_eq!(rest["items"].as_array().unwrap().len() as u64, total - 1);
    assert_eq!(rest["next_cursor"], Value::Null);
    let decisions =
        &author.tool("get_council_report", json!({"section": "decisions"}))["structuredContent"];
    assert_eq!(decisions["items"][0]["disposition"], "intentional");
    let stages =
        &author.tool("get_council_report", json!({"section": "stages"}))["structuredContent"];
    assert_eq!(stages["items"][0]["status"], "completed");
    assert!(stages["items"][0]["findings"].is_u64());
    let tight = author.tool(
        "get_council_report",
        json!({"section": "groups", "max_bytes": 64}),
    );
    assert_eq!(tight["isError"], true);
    let beyond = author.tool(
        "get_council_report",
        json!({"section": "findings", "cursor": 999}),
    );
    assert_eq!(beyond["isError"], true);

    // Each call rechecks the project: an edit makes the report historical.
    let project = narrative_project::Project::open(&demo.project).unwrap();
    let chapter = project.chapter(1).unwrap();
    let text = "La porte reste fermée.\n\n***\n\nMaëlle dit vite vite, en levant les yeux.\n";
    project
        .save_chapter(1, chapter.revision().id, text)
        .unwrap();
    let stale = &author.tool("get_council_report", json!({}))["structuredContent"];
    assert_eq!(stale["current"], false);
    author.finish();
}
