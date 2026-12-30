//! The council acceptance demonstration: C02, C03 and C05 to C09 on a
//! synthetic chapter, against a scripted local model.

use super::*;
use narrative_editor::council::{CouncilReport, GroupedFinding};
use narrative_project::{
    DecisionDefinition, DecisionRef, council::Visibility, dispatch_budget::Observed,
};
use std::sync::atomic::AtomicU64;

const BETA: &str = "editorial.beta_reader";
const REVIEWERS: [&str; 4] = [ROLES[0], ROLES[1], ROLES[2], BETA];
/// What only the author knows: a planned revelation and a style note.
const PLAN: &str = "PLAN_PRIVE : Maëlle a volé la clé.";
const STYLE: &str = "NOTE_PRIVEE : garder les répétitions.";

const SLOW: &str = "La répétition ralentit la scène : couper.";
const VOICE: &str = "La répétition porte la voix : garder.";
const SECRET: &str = "Le geste trahit le vol trop tôt.";
const LOST: &str = "Je me demande ce que cache la porte.";

fn completion(findings: Value, input_tokens: u64) -> Value {
    let review = json!({"schema_version": 1, "message": "Lu.", "findings": findings});
    json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": review.to_string()}}],
        "usage": {"prompt_tokens": input_tokens, "completion_tokens": 20}})
}

/// Each reviewer's scripted opinion, told apart by its instructions.
fn opinion(body: &str) -> Value {
    if body.contains("Review voice, rhythm") {
        json!([{"quote": "Puis vite vite", "comment": VOICE}])
    } else if body.contains("Assess motivations, relationships") {
        json!([{"quote": "sans lever les yeux", "comment": SECRET, "characters": ["Maëlle"]}])
    } else if body.contains("Assess what this scene") {
        json!([{"quote": "Puis vite vite", "comment": SLOW, "severity": "important"}])
    } else {
        assert!(body.contains("knows only this text"), "an unknown role");
        json!([{"quote": "La porte reste", "comment": LOST}])
    }
}

/// A server that answers in role and keeps every request it receives.
fn reviewers(total: usize) -> (Server, Arc<Mutex<Vec<String>>>) {
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let server = serve_with(
        total,
        Duration::ZERO,
        |_| {},
        move |_, body| {
            seen.lock().unwrap().push(body.to_owned());
            completion(opinion(body), 100)
        },
    );
    (server, bodies)
}

/// An author-only decision; approved unless told otherwise.
fn private_plan(project: &Project, approved: bool) -> DecisionRef {
    let definition: DecisionDefinition = serde_json::from_value(json!({
        "schema_version": 1, "scope": {"kind": "book"}, "decision": PLAN,
        "rationale": "Révélé au dernier chapitre.", "visibility": "author_only",
    }))
    .unwrap();
    let decision = project
        .propose_decision_definition(&definition, None, "author")
        .unwrap();
    let reference = DecisionRef {
        id: decision.summary.id,
        revision: decision.version.revision,
    };
    if approved {
        project
            .approve_decision(reference.id, &reference.revision, "author")
            .unwrap();
    }
    reference
}

fn finding<'a>(report: &'a CouncilReport, comment: &str) -> &'a GroupedFinding {
    report
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .chain(&report.changed)
        .chain(&report.resolved)
        .find(|item| item.summary == comment)
        .unwrap()
}

/// What the council's saved run shows a reader at its own scope.
fn reader_view(project: &Project, plan: &ContentHash) -> String {
    let saved = project.council_plan(plan).unwrap();
    let run = project.council_run(&saved.plan).unwrap().unwrap();
    let checked = run.validate(&saved.plan, project).unwrap();
    let findings = checked
        .reader_findings(saved.plan.project_id, &saved.plan.scope)
        .collect::<Vec<_>>();
    serde_json::to_string(&findings).unwrap()
}

#[tokio::test]
async fn a_chapter_council_runs_from_plan_to_repair_without_losing_dissent_or_leaking_the_plan() {
    let book = Book::new();
    let project = book.project();
    let file = book.root.join("manuscript/dialogue.md");
    let text = SOURCE.replace("***", "Maëlle range la clé.\r\n\r\n***");
    let base = project.chapter(1).unwrap().revision().id;
    project.save_chapter(1, base, &text).unwrap();
    fs::write(book.root.join("STYLE.md"), STYLE).unwrap();
    let plan = private_plan(&project, true);
    let editor = Editor::open(&book.root).unwrap();
    let (server, bodies) = reviewers(5);
    let connection = local(&server);

    // C02: one pinned chapter, one packet per role and one ceiling for all.
    let mut request = chapter_request(&book);
    request.roles = REVIEWERS.map(str::to_owned).to_vec();
    request.max_parallel = 2;
    request.intent = vec![plan];
    let preview = editor.plan_council(&request, &connection).unwrap();
    assert_eq!(preview.scope.source, request.source);
    assert_eq!(preview.scope.target, Target::Chapter);
    assert_eq!(preview.limits.calls, 8);
    let reserved: u64 = preview.stages.iter().map(|stage| stage.input_units).sum();
    assert_eq!(preview.limits.input_tokens, 2 * reserved);
    assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.complete && report.current);
    assert_eq!((report.coverage.answered, report.coverage.roles), (4, 4));
    assert_eq!((report.budget.calls, report.budget.input_tokens), (4, 400));
    assert!(report.stages.iter().all(|stage| stage.findings.len() == 1));
    checked(&book, &preview);

    // C06: the plan reached the roles that work for the author, and nothing
    // private reached the beta reader's request or the reader's report.
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 4);
    for body in &sent {
        let reader = body.contains("knows only this text");
        assert!(body.contains("La porte reste") && body.contains("sans lever les yeux"));
        assert_eq!(body.contains("PLAN_PRIVE"), !reader);
        assert_eq!(body.contains("NOTE_PRIVEE"), !reader);
        for comment in [SLOW, VOICE, SECRET, LOST] {
            assert!(!body.contains(comment), "a role read another's finding");
        }
    }
    let shown = reader_view(&project, &preview.plan_sha256);
    assert!(shown.contains(LOST));
    for private in [SLOW, VOICE, SECRET, "PLAN_PRIVE", "NOTE_PRIVEE"] {
        assert!(!shown.contains(private), "{private}");
    }

    // C03: opposite advice on one passage stays side by side, and the
    // author's choice settles one view without erasing the other.
    let dissent = |report: &CouncilReport| {
        let group = report
            .groups
            .iter()
            .find(|group| group.findings.iter().any(|item| item.summary == SLOW))
            .unwrap();
        assert_eq!(group.roles, 2);
        assert!(group.findings.iter().any(|item| item.summary == VOICE));
    };
    dissent(&report);
    let slow = finding(&report, SLOW).clone_ids();
    decide(&editor, &preview.plan_sha256, slow, "intentional");
    let decided = editor.council_status(&preview.plan_sha256).unwrap();
    dissent(&decided);
    assert_eq!(decided.decisions.len(), 1);
    assert_eq!(decided.decisions[0].reason.as_deref(), Some("Flou voulu."));

    // C05: an edit to Maëlle's other scene puts the finding that relies on
    // her in doubt, keeps the rest, and sends nothing by itself.
    let edited = text.replace("range la clé", "cache la clé");
    let base = project.chapter(1).unwrap().revision().id;
    project.save_chapter(1, base, &edited).unwrap();
    let stale = editor.council_status(&preview.plan_sha256).unwrap();
    assert!(!stale.current && stale.scope_changed);
    assert_eq!(finding(&stale, SECRET).state, "affected");
    for kept in [SLOW, VOICE, LOST] {
        assert_eq!(finding(&stale, kept).state, "moved", "{kept}");
    }
    assert_eq!(stale.recheck_roles, [ROLES[1]]);
    assert_eq!(server.requests.load(Ordering::SeqCst), 4);
    let recheck = editor
        .plan_council_recheck(&preview.plan_sha256, &connection)
        .unwrap();
    assert_eq!(recheck.stages.len(), 1);
    assert_eq!(server.requests.load(Ordering::SeqCst), 4);
    let renewed = editor
        .run_council(&recheck.plan_sha256, &recheck.plan_sha256, &connection)
        .await
        .unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), 5);
    // The recheck reads with the plan the author had shared.
    assert!(bodies.lock().unwrap()[4].contains("PLAN_PRIVE"));
    assert!(renewed.complete && renewed.recheck_roles.is_empty());
    assert_eq!(renewed.stages.len(), 4);
    dissent(&renewed);
    checked(&book, &recheck);

    // C09: a repair is a proposal on the exact reviewed revision. Accepting
    // the finding changes neither the text nor canon.
    let canon = project.decisions(true).unwrap().len();
    let review = |stage: &str| {
        let stage = renewed.stages.iter().find(|item| item.role == stage);
        stage.unwrap().review.unwrap()
    };
    let repair = |run: uuid::Uuid| {
        let shown = editor
            .stylist(serde_json::from_value(json!({"operation": "show", "run": run})).unwrap())
            .unwrap();
        editor.stylist(
            serde_json::from_value(json!({"operation": "preview_repair", "run": run,
                "finding": shown["findings"][0]["id"], "replacement": "les yeux baissés"}))
            .unwrap(),
        )
    };
    let proposed = repair(review(ROLES[1])).unwrap();
    // A review of the earlier text gives no repair.
    assert!(repair(review(ROLES[0])).is_err());
    assert_eq!(fs::read(&file).unwrap(), edited.as_bytes());
    assert_eq!(project.decisions(true).unwrap().len(), canon);

    // The same bytes under a new revision ID are another binding: the
    // finding stays readable there, its repair no longer applies.
    let before = project.chapter(1).unwrap().revision().clone();
    project
        .edit_scene_layout(
            1,
            before.id,
            SceneLayoutEdit::SplitBefore(before.scenes[1].blocks[1].id),
        )
        .unwrap();
    let after = project.chapter(1).unwrap().revision().clone();
    assert_ne!(after.id, before.id);
    assert_eq!(after.sha256, before.sha256);
    let apply = json!({"operation": "apply_repair", "run": review(ROLES[1]),
        "repair": proposed["id"], "result": proposed["proposal"]["review"]["result_sha256"],
        "accept": true});
    let refused = editor.stylist(serde_json::from_value(apply).unwrap());
    assert!(refused.unwrap_err().to_string().contains("historical"));
    let history = editor.council_status(&recheck.plan_sha256).unwrap();
    assert!(!history.current);
    assert_eq!(finding(&history, SECRET).source.revision_id, after.id);
    let saved = project.council_plan(&recheck.plan_sha256).unwrap();
    let kept = project.council_run(&saved.plan).unwrap().unwrap();
    assert_eq!(saved.plan.scope.source.revision_id, before.id);
    kept.validate(&saved.plan, &project).unwrap();
    assert_eq!(fs::read(&file).unwrap(), edited.as_bytes());
    assert_eq!(project.decisions(true).unwrap().len(), canon);
}

#[tokio::test]
async fn a_beta_reader_told_something_private_reports_to_the_author_only() {
    let book = Book::new();
    let project = book.project();
    let editor = Editor::open(&book.root).unwrap();
    let (server, _) = reviewers(3);
    let connection = local(&server);
    let mut request = chapter_request(&book);
    request.roles = vec![BETA.into()];
    let visibility = |preview: &CouncilPreview| {
        let saved = project.council_plan(&preview.plan_sha256).unwrap();
        saved.plan.stages[0].visibility
    };

    // The author's question may give away what the text has not told yet.
    request.instruction = Some("Devine-t-on que Maëlle a volé la clé ?".into());
    let asked = editor.plan_council(&request, &connection).unwrap();
    assert_eq!(visibility(&asked), Visibility::AuthorOnly);
    editor
        .run_council(&asked.plan_sha256, &asked.plan_sha256, &connection)
        .await
        .unwrap();
    assert_eq!(reader_view(&project, &asked.plan_sha256), "[]");

    request.instruction = None;
    let plain = editor.plan_council(&request, &connection).unwrap();
    assert_eq!(visibility(&plain), Visibility::ReaderAtScope);
    let report = editor
        .run_council(&plain.plan_sha256, &plain.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(reader_view(&project, &plain.plan_sha256).contains(LOST));

    // A reader reports; it gives no repair, even on the current text.
    let run = report.stages[0].review.unwrap();
    let show = json!({"operation": "show", "run": run});
    let review = editor
        .stylist(serde_json::from_value(show).unwrap())
        .unwrap();
    assert_eq!(review["current"], true);
    let repair = json!({"operation": "preview_repair", "run": run,
        "finding": review["findings"][0]["id"], "replacement": "La porte cède"});
    assert!(
        editor
            .stylist(serde_json::from_value(repair).unwrap())
            .is_err()
    );

    // So may the reason the author gave for keeping a passage.
    let ids = finding(&report, LOST).clone_ids();
    decide(&editor, &plain.plan_sha256, ids, "intentional");
    let settled = editor.plan_council(&request, &connection).unwrap();
    assert!(settled.stages[0].settled.is_some());
    assert_eq!(visibility(&settled), Visibility::AuthorOnly);

    // A decision still under review is refused rather than dropped, and a
    // reader's packet never holds one.
    request.intent = vec![private_plan(&project, false)];
    let reader = editor.plan_council(&request, &connection).unwrap();
    let sent = serde_json::to_string(&reader.stages[0].context).unwrap();
    assert!(!sent.contains("PLAN_PRIVE"));
    request.roles = vec![ROLES[1].into()];
    assert!(editor.plan_council(&request, &connection).is_err());
}

#[tokio::test]
async fn an_interrupted_dispatch_keeps_its_reservation_until_its_usage_arrives() {
    let book = Book::new();
    let usage = Arc::new(AtomicU64::new(100));
    let spent = usage.clone();
    let server = serve_with(
        3,
        Duration::from_millis(300),
        |_| {},
        move |number, body| {
            let input = if number == 2 {
                spent.load(Ordering::SeqCst)
            } else {
                100
            };
            completion(opinion(body), input)
        },
    );
    let connection = local(&server);
    let mut request = chapter_request(&book);
    request.roles.truncate(2);
    let preview = {
        let editor = Editor::open(&book.root).unwrap();
        let preview = editor.plan_council(&request, &connection).unwrap();
        // Plume ends after the first dispatch, before its receipt.
        tokio::select! {
            _ = editor.run_council(&preview.plan_sha256, &preview.plan_sha256, &connection) => {
                panic!("the run ended before the interruption")
            }
            () = async {
                while server.requests.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } => {}
        }
        preview
    };
    let (first, second) = (preview.stages[0].input_units, preview.stages[1].input_units);
    let editor = Editor::open(&book.root).unwrap();
    let opened = editor.council_status(&preview.plan_sha256).unwrap();
    assert_eq!(statuses(&opened), ["interrupted", "pending"]);
    assert_eq!(opened.budget.unresolved.len(), 1);
    assert_eq!(opened.budget.input_tokens, u128::from(first));

    // The retry spends so much that the second role no longer fits beside
    // the reservation still held for the lost attempt.
    usage.store(first + second + 1, Ordering::SeqCst);
    let blocked = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(blocked.exhausted && !blocked.complete);
    assert_eq!(statuses(&blocked), ["completed", "pending"]);
    assert_eq!(blocked.stages[0].findings.len(), 1);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);

    // The lost attempt's own usage settles it once, however often it is
    // recorded, and makes room for the role that waited.
    let project = book.project();
    let stage = preview.stages[0].stage_id;
    let mut receipt = project.provider_attempt(stage, 1).unwrap().unwrap();
    assert_eq!(receipt["state"], "started");
    receipt["state"] = json!("finished");
    receipt["dispatch_budget"]["observed"] = serde_json::to_value(Observed {
        input_tokens: Some(1),
        output_tokens: Some(1),
        cost_micros: None,
    })
    .unwrap();
    for _ in 0..2 {
        project
            .record_provider_attempt(stage, 1, &receipt, true)
            .unwrap();
        let settled = editor.council_status(&preview.plan_sha256).unwrap();
        assert!(settled.budget.unresolved.is_empty());
        assert_eq!(settled.budget.calls, 2);
        assert_eq!(
            settled.budget.input_tokens,
            u128::from(first + second + 1) + 1
        );
    }
    let resumed = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(resumed.complete);
    assert_eq!(resumed.budget.calls, 3);
    assert_eq!(server.requests.load(Ordering::SeqCst), 3);
    checked(&book, &preview);
}

#[tokio::test]
async fn a_role_that_asks_for_more_gets_no_more_than_the_host_grants() {
    let book = Book::new();
    let project = book.project();
    fs::write(book.root.join("STYLE.md"), STYLE).unwrap();
    let roles = book.root.join("specialists");
    fs::create_dir_all(&roles).unwrap();
    let mut role: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/specialists/overreach.json"
    ))
    .unwrap();
    role["supported_tasks"] = json!(["review_scene"]);
    role["token_limits"] = json!({"input_cap": 16_384, "output_cap": 1_024});
    role["context"]["optional"] = json!(["applicable_style", "approved_editorial_intent"]);
    let save = |role: &Value| {
        let path = roles.join("editorial.overreach.json");
        fs::write(path, role.to_string()).unwrap();
    };
    let plan = private_plan(&project, true);

    // A permission the host does not know makes the role unavailable.
    let mut shell = role.clone();
    shell["permissions"] = json!(["read_authorized_scope", "report_finding", "run_shell"]);
    save(&shell);
    let editor = Editor::open(&book.root).unwrap();
    let mut request = book.request(&["editorial.overreach"], 1);
    request.intent = vec![plan];
    assert!(
        editor
            .plan_council(&request, &PassageConnection::Simulation)
            .is_err()
    );

    // Its instructions are text to the host: what it did not declare is
    // withheld, and so is every other scene.
    save(&role);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let server = serve_with(
        2,
        Duration::ZERO,
        |_| {},
        move |number, body| {
            seen.lock().unwrap().push(body.to_owned());
            let mut findings = json!([
                {"quote": "La porte reste fermée.", "comment": "Lu dans une autre scène."},
                {"quote": "sans lever les yeux", "comment": "Correctif approuvé."},
            ]);
            if number == 1 {
                findings[1]["approved"] = json!(true);
                findings[1]["replacement"] = json!("rien");
            }
            completion(findings, 100)
        },
    );
    let connection = local(&server);
    let preview = editor.plan_council(&request, &connection).unwrap();
    let saved = project.council_plan(&preview.plan_sha256).unwrap();
    let narrative_project::council::Purpose::Specialist { permissions, .. } =
        &saved.plan.stages[0].purpose
    else {
        panic!("a specialist stage")
    };
    assert_eq!(
        serde_json::to_value(permissions).unwrap(),
        json!(["read_authorized_scope", "report_finding", "propose_patch"])
    );
    // A reply that approves a change of its own is no review at all; one
    // that only comments keeps what it says about the scene it was given.
    let refused = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert_eq!(statuses(&refused), ["interrupted"]);
    assert!(refused.groups.is_empty());
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.complete);
    let body = bodies.lock().unwrap()[0].clone();
    assert!(body.contains("sans lever les yeux"));
    for withheld in ["La porte reste", "PLAN_PRIVE", "NOTE_PRIVEE", "\"tools\""] {
        assert!(!body.contains(withheld), "{withheld}");
    }
    let quotes = report
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .map(|item| item.quote.as_str())
        .collect::<Vec<_>>();
    assert_eq!(quotes, ["sans lever les yeux"]);
    assert!(report.decisions.is_empty());
    assert_eq!(project.decisions(true).unwrap().len(), 1);
    assert_eq!(
        fs::read(book.root.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
}

/// Approves a new revision of a shared decision.
fn revise(project: &Project, shared: &DecisionRef, text: &str) -> DecisionRef {
    let mut definition = project.decision(shared.id, None).unwrap().definition;
    definition.decision = text.into();
    let base = Some(shared.revision.clone());
    let revised = project
        .propose_decision_definition(&definition, Some((shared.id, base)), "author")
        .unwrap();
    let revision = revised.version.revision;
    project
        .approve_decision(shared.id, &revision, "author")
        .unwrap();
    DecisionRef {
        id: shared.id,
        revision,
    }
}

#[tokio::test]
async fn a_changed_decision_or_style_puts_in_doubt_only_the_roles_that_were_sent_it() {
    const REVISED: &str = "PLAN_REVU : Maëlle a rendu la clé.";
    let book = Book::new();
    let project = book.project();
    let style = book.root.join("STYLE.md");
    fs::write(&style, STYLE).unwrap();
    let plan = private_plan(&project, true);
    let editor = Editor::open(&book.root).unwrap();
    let (server, bodies) = reviewers(5);
    let connection = local(&server);
    let options = editor.council_options().unwrap();
    assert_eq!(options.decisions.len(), 1);
    assert_eq!(options.decisions[0].decision, PLAN);

    let mut request = chapter_request(&book);
    request.roles = [ROLES[0], ROLES[1], BETA].map(str::to_owned).to_vec();
    request.intent = vec![options.decisions[0].reference.clone()];
    let preview = editor.plan_council(&request, &connection).unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.recheck_roles.is_empty());
    let voice = finding(&report, VOICE).clone_ids();
    decide(&editor, &preview.plan_sha256, voice, "intentional");
    let status = |plan: &ContentHash| editor.council_status(plan).unwrap();

    // Approving a revision puts in doubt what the roles told of the decision
    // said, except what the author settled, and sends nothing.
    let next = revise(&project, &plan, REVISED);
    let doubtful = status(&preview.plan_sha256);
    assert!(doubtful.current && !doubtful.scope_changed);
    assert_eq!(finding(&doubtful, SECRET).state, "affected");
    assert_eq!(finding(&doubtful, SECRET).guidance, ["decisions"]);
    assert_eq!(finding(&doubtful, VOICE).state, "current");
    assert_eq!(finding(&doubtful, LOST).state, "current");
    assert!(finding(&doubtful, LOST).guidance.is_empty());
    assert_eq!(doubtful.recheck_roles, [ROLES[1], ROLES[0]]);
    assert_eq!(server.requests.load(Ordering::SeqCst), 3);

    // The recheck names the revision it sends before the author approves.
    let recheck = editor
        .plan_council_recheck(&preview.plan_sha256, &connection)
        .unwrap();
    assert_eq!(recheck.updated_decisions, [REVISED]);
    assert!(recheck.withheld_decisions.is_empty());
    assert_eq!(recheck.scope.target, Target::Chapter);
    let saved = project.council_plan(&recheck.plan_sha256).unwrap();
    assert_eq!(saved.intent, [next]);
    let renewed = editor
        .run_council(&recheck.plan_sha256, &recheck.plan_sha256, &connection)
        .await
        .unwrap();
    for body in &bodies.lock().unwrap()[3..] {
        assert!(body.contains("PLAN_REVU") && !body.contains("PLAN_PRIVE"));
    }
    assert!(renewed.complete && renewed.recheck_roles.is_empty());
    let secrets = renewed
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .filter(|item| item.role == ROLES[1])
        .collect::<Vec<_>>();
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[0].plan_sha256, recheck.plan_sha256);
    assert_eq!(finding(&renewed, LOST).plan_sha256, preview.plan_sha256);
    checked(&book, &recheck);

    // Style rules count the same way, for as long as they differ.
    fs::write(&style, "NOTE_PRIVEE : couper les répétitions.").unwrap();
    let restyled = status(&recheck.plan_sha256);
    assert_eq!(finding(&restyled, SECRET).guidance, ["style"]);
    assert_eq!(finding(&restyled, LOST).state, "current");
    assert_eq!(restyled.recheck_roles, [ROLES[1], ROLES[0]]);
    fs::write(&style, STYLE).unwrap();
    assert!(status(&recheck.plan_sha256).recheck_roles.is_empty());

    // A plan saved before the style was recorded cannot tell.
    let path = book.root.join(format!(
        ".narrative/council/plans/{}.json",
        recheck.plan_sha256
    ));
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(
        old.as_object_mut()
            .unwrap()
            .remove("style_sha256")
            .is_some()
    );
    fs::write(&path, old.to_string()).unwrap();
    fs::write(&style, "Autre style.").unwrap();
    assert!(status(&recheck.plan_sha256).recheck_roles.is_empty());
}

#[tokio::test]
async fn a_recheck_names_a_decision_it_can_no_longer_send() {
    let book = Book::new();
    let project = book.project();
    let plan = private_plan(&project, true);
    let editor = Editor::open(&book.root).unwrap();
    let (server, bodies) = reviewers(2);
    let connection = local(&server);
    let mut request = chapter_request(&book);
    request.roles = vec![ROLES[1].into()];

    // The decision rests on a passage of this very chapter.
    let chapter = project.chapter(1).unwrap();
    let block = &chapter.revision().scenes[1].blocks[1];
    let mut definition = project.decision(plan.id, None).unwrap().definition;
    definition.evidence = vec![
        chapter
            .revision()
            .source_ref(chapter.chapter().document_id, block),
    ];
    let cited = project
        .propose_decision_definition(&definition, Some((plan.id, Some(plan.revision))), "author")
        .unwrap()
        .version
        .revision;
    project.approve_decision(plan.id, &cited, "author").unwrap();
    request.intent = vec![DecisionRef {
        id: plan.id,
        revision: cited,
    }];
    let preview = editor.plan_council(&request, &connection).unwrap();
    editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();

    let base = project.chapter(1).unwrap().revision().id;
    let edited = SOURCE.replace("Puis vite vite", "Puis lentement");
    project.save_chapter(1, base, &edited).unwrap();
    assert!(editor.council_options().unwrap().decisions.is_empty());
    let recheck = editor
        .plan_council_recheck(&preview.plan_sha256, &connection)
        .unwrap();
    assert_eq!(recheck.withheld_decisions, [PLAN]);
    // A role told less reads again all the council read.
    assert_eq!(recheck.scope.target, Target::Chapter);
    let renewed = editor
        .run_council(&recheck.plan_sha256, &recheck.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(!bodies.lock().unwrap()[1].contains("PLAN_PRIVE"));
    assert!(renewed.complete && renewed.recheck_roles.is_empty());
}
