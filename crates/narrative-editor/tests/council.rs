mod council_acceptance;

use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{
    Editor, LocalPlan, OpenAiPlan, PassageConnection,
    council::{CouncilDecision, CouncilDecisionProposal, CouncilPreview, CouncilRequest},
};
use narrative_project::{
    Project, RevisionBinding, SceneLayoutEdit,
    council::{CouncilProposal, Target},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const SOURCE: &str = "\u{feff}La porte reste fermée.\r\n\r\n***\r\n\r\n🦊 Maëlle dit vite vite.\r\n\r\nPuis vite vite, sans lever les yeux.\r\n";
const ROLES: [&str; 3] = [
    "editorial.stylist",
    "editorial.character_specialist",
    "editorial.literary_editor",
];

struct Book {
    _scratch: tempfile::TempDir,
    root: std::path::PathBuf,
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("manuscript");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let file = scratch.path().join("dialogue.md");
        fs::write(&file, SOURCE).unwrap();
        project.import(&file).unwrap();
        Self {
            _scratch: scratch,
            root,
        }
    }

    fn project(&self) -> Project {
        Project::open(&self.root).unwrap()
    }

    /// A council on the second scene with the given roles.
    fn request(&self, roles: &[&str], max_parallel: u8) -> CouncilRequest {
        let project = self.project();
        let chapter = project.chapter(1).unwrap();
        let revision = chapter.revision();
        serde_json::from_value(json!({
            "source": RevisionBinding::new(chapter.chapter().document_id, revision),
            "scene_id": revision.scenes[1].id,
            "roles": roles,
            "max_parallel": max_parallel,
        }))
        .unwrap()
    }
}

fn reply(usage: u64) -> Value {
    let review = json!({"schema_version": 1, "message": "Lu.",
        "findings": [{"quote": "sans lever les yeux", "comment": "Le geste reste vague."}]});
    json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": review.to_string()}}],
        "usage": {"prompt_tokens": usage, "completion_tokens": 20}})
}

struct Server {
    origin: String,
    requests: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

/// Answers each request on its own thread after `delay`, so stages that
/// run together overlap; `hook` runs when request `n` arrives.
fn serve(
    replies: Vec<Value>,
    delay: Duration,
    hook: impl Fn(usize) + Send + Sync + 'static,
) -> Server {
    let count = replies.len();
    let replies = Arc::new(replies);
    serve_with(count, delay, hook, move |number, _| {
        replies[number - 1].clone()
    })
}

/// Like `serve`, with each reply chosen from the request number and body.
fn serve_with(
    total: usize,
    delay: Duration,
    hook: impl Fn(usize) + Send + Sync + 'static,
    reply: impl Fn(usize, &str) -> Value + Send + Sync + 'static,
) -> Server {
    let reply = Arc::new(reply);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let hook = Arc::new(hook);
    let (count, active_count, peak_count) = (requests.clone(), active.clone(), peak.clone());
    std::thread::spawn(move || {
        for _ in 0..total {
            let (mut stream, _) = listener.accept().unwrap();
            let (count, active, peak, hook, reply) = (
                count.clone(),
                active_count.clone(),
                peak_count.clone(),
                hook.clone(),
                reply.clone(),
            );
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |value| value.trim().parse::<usize>().unwrap());
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                let number = count.fetch_add(1, Ordering::SeqCst) + 1;
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                hook(number);
                let reply = reply(number, &String::from_utf8_lossy(&body));
                std::thread::sleep(delay);
                active.fetch_sub(1, Ordering::SeqCst);
                // A string is sent as a raw event stream.
                let (kind, reply) = match reply {
                    Value::String(events) => ("text/event-stream", events),
                    reply => ("application/json", reply.to_string()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            });
        }
    });
    Server {
        origin,
        requests,
        peak,
    }
}

fn local(server: &Server) -> PassageConnection {
    PassageConnection::Local(LocalPlan {
        endpoint: server.origin.clone(),
        model: "fixture".into(),
        context_window: 32_768,
        max_output_tokens: 1_024,
        effort: None,
        api_key: None,
    })
}

fn statuses(report: &narrative_editor::council::CouncilReport) -> Vec<&str> {
    report.stages.iter().map(|stage| stage.status).collect()
}

fn checked(book: &Book, preview: &CouncilPreview) {
    let project = book.project();
    let saved = project.council_plan(&preview.plan_sha256).unwrap();
    let run = project.council_run(&saved.plan).unwrap().unwrap();
    let budget = saved
        .plan
        .open_budget(&project, &preview.plan_sha256)
        .unwrap();
    run.check_budget(&saved.plan, &budget).unwrap();
    run.validate(&saved.plan, &project).unwrap();
}

#[tokio::test]
async fn a_council_runs_each_approved_role_once_and_keeps_its_findings() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let simulation = PassageConnection::Simulation;
    let metered = PassageConnection::OpenAi(OpenAiPlan {
        model: "gpt-fixture".into(),
        context_window: 32_768,
        max_output_tokens: 1_024,
        effort: None,
    });
    assert!(
        editor
            .plan_council(&book.request(&ROLES, 2), &metered)
            .is_err()
    );
    let mut preset = book.request(&[], 2);
    preset.preset = Some("scene-review".into());
    let preview = editor.plan_council(&preset, &simulation).unwrap();
    assert_eq!(preview.stages.len(), 3);
    assert_eq!(preview.limits.calls, 6);
    assert!(preview.stages.iter().all(|stage| !stage.context.is_empty()));
    let wrong = ContentHash::of(b"another plan");
    assert!(
        editor
            .run_council(&preview.plan_sha256, &wrong, &simulation)
            .await
            .is_err()
    );
    let before = editor.council_status(&preview.plan_sha256).unwrap();
    assert_eq!(statuses(&before), ["pending"; 3]);

    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &simulation)
        .await
        .unwrap();
    assert!(report.complete && report.current);
    assert!(report.stages.iter().all(|stage| !stage.findings.is_empty()));
    assert_eq!(report.budget.calls, 3);
    checked(&book, &preview);

    // Running the plan again sends nothing new.
    let again = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &simulation)
        .await
        .unwrap();
    assert!(again.complete);
    assert_eq!(again.budget.calls, 3);
    assert!(again.stages.iter().all(|stage| stage.attempts == 1));
    assert_eq!(
        fs::read(book.root.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
}

#[tokio::test]
async fn stages_run_together_up_to_the_planned_limit() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 3], Duration::from_millis(300), |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES, 2), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.complete);
    assert_eq!(server.requests.load(Ordering::SeqCst), 3);
    assert_eq!(server.peak.load(Ordering::SeqCst), 2);
    checked(&book, &preview);
}

#[tokio::test]
async fn a_stopped_council_keeps_its_progress_and_resumes_the_rest() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 3], Duration::from_millis(1_500), |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let (stopped, ()) = tokio::join!(
        editor.run_council(&preview.plan_sha256, &preview.plan_sha256, &connection),
        async {
            while server.requests.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(editor.stop_composer_run(preview.plan_id));
        }
    );
    let stopped = stopped.unwrap();
    assert!(stopped.stopped && !stopped.complete);
    assert_eq!(statuses(&stopped), ["interrupted", "pending"]);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    let resumed = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(resumed.complete);
    assert_eq!(resumed.stages[0].attempts, 2);
    assert_eq!(resumed.stages[1].attempts, 1);
    assert_eq!(resumed.budget.calls, 3);
    checked(&book, &preview);
}

#[tokio::test]
async fn an_exhausted_budget_admits_no_further_stage() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    // The first reply reports far more input than the plan reserved.
    let server = serve(vec![reply(10_000_000)], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.exhausted && !report.complete);
    assert_eq!(statuses(&report), ["completed", "pending"]);
    let again = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(again.exhausted);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    checked(&book, &preview);
}

#[tokio::test]
async fn a_source_edit_during_the_council_makes_the_rest_stale() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let root = book.root.clone();
    let edited = Arc::new(Mutex::new(false));
    let flag = edited.clone();
    let server = serve(vec![reply(100); 2], Duration::from_millis(100), move |_| {
        let project = Project::open(&root).unwrap();
        let chapter = project.chapter(1).unwrap();
        let base = chapter.revision().id;
        project
            .save_chapter(1, base, &SOURCE.replace("sans lever", "en levant"))
            .unwrap();
        *flag.lock().unwrap() = true;
    });
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(*edited.lock().unwrap());
    assert!(!report.current && !report.complete);
    assert_eq!(statuses(&report), ["stale", "stale"]);
    let again = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert_eq!(statuses(&again), ["stale", "stale"]);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn the_desktop_plans_a_council_on_a_utf16_selection_within_the_open_scene() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let options = editor.council_options().unwrap();
    assert_eq!(options.presets[0].name, "scene-review");
    assert!(
        ROLES
            .iter()
            .all(|role| options.roles.iter().any(|option| option.id == *role))
    );
    // A translation role reads a frozen pair, so a manuscript council
    // neither offers nor accepts it.
    let reviewer = "translation.bilingual_reviewer";
    assert!(options.roles.iter().all(|option| option.id != reviewer));
    assert!(
        editor
            .plan_council(
                &book.request(&[reviewer], 1),
                &PassageConnection::Simulation
            )
            .is_err()
    );
    let chapter = editor
        .chapter(book.project().chapter(1).unwrap().chapter().document_id)
        .unwrap();
    let scene = &chapter.scenes[1];
    let source = fs::read_to_string(book.root.join("manuscript/dialogue.md")).unwrap();
    let text = scene.byte_range.slice(&source).unwrap();
    let quote = "sans lever les yeux";
    // The editor counts a CRLF line break as one UTF-16 unit.
    let start = text[..text.find(quote).unwrap()]
        .replace("\r\n", "\n")
        .encode_utf16()
        .count();
    let turn = serde_json::from_value(json!({
        "binding": chapter.binding,
        "scene_id": scene.id,
        "selection_utf16": {"start": start, "end": start + quote.encode_utf16().count()},
        "roles": ["editorial.stylist"],
        "instruction": "  ",
    }))
    .unwrap();
    let preview = editor
        .draft_council_turn(turn, &PassageConnection::Simulation)
        .unwrap();
    assert!(preview.instruction.is_none());
    let narrative_project::council::Target::Selection { range, .. } = preview.scope.target else {
        panic!("a selection target");
    };
    assert_eq!(range.slice(&source), Some(quote));
}

#[tokio::test]
async fn a_chapter_council_reads_every_scene_and_repairs_in_the_scene_of_each_finding() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let simulation = PassageConnection::Simulation;
    let mut request = book.request(&ROLES[..1], 1);
    request.scene_id = None;
    request.instruction = Some("Le rythme tient-il ?".into());
    let preview = editor.plan_council(&request, &simulation).unwrap();
    assert_eq!(
        preview.scope.target,
        narrative_project::council::Target::Chapter
    );
    assert_eq!(
        preview.stages[0].task,
        narrative_project::specialist::Task::ReviewChapter
    );
    let context = serde_json::to_value(&preview.stages[0].context).unwrap();
    let exact = context[0]["text"].as_str().unwrap();
    assert!(exact.contains("La porte reste fermée.") && exact.contains("sans lever les yeux"));

    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &simulation)
        .await
        .unwrap();
    assert!(report.complete);
    checked(&book, &preview);

    // The review is anchored on the last scene, yet its finding lies in the
    // first, and a repair pins the first.
    let revision = book.project().chapter(1).unwrap().revision().clone();
    let stage = report.stages[0].review.unwrap();
    assert_ne!(stage, report.stages[0].stage_id);
    let shown = editor
        .stylist(serde_json::from_value(json!({"operation": "show", "run": stage})).unwrap())
        .unwrap();
    let finding = &shown["findings"][0];
    let start = finding["source"]["byte_range"]["start"].as_u64().unwrap() as usize;
    assert!(start < revision.scenes[1].byte_range.start);
    let repair = editor
        .stylist(
            serde_json::from_value(json!({"operation": "preview_repair", "run": stage,
                "finding": finding["id"], "replacement": "Elle reste close."}))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        repair["proposal"]["review"]["scene_id"],
        json!(revision.scenes[0].id)
    );

    // From the desktop, no open scene and no selection means the chapter.
    let chapter = editor.chapter(revision_document(&book)).unwrap();
    let turn = serde_json::from_value(json!({
        "binding": chapter.binding, "roles": ["editorial.stylist"],
    }))
    .unwrap();
    let desktop = editor.draft_council_turn(turn, &simulation).unwrap();
    assert_eq!(
        desktop.scope.target,
        narrative_project::council::Target::Chapter
    );
    assert_eq!(
        fs::read(book.root.join("manuscript/dialogue.md")).unwrap(),
        SOURCE.as_bytes()
    );
}

fn revision_document(book: &Book) -> uuid::Uuid {
    book.project().chapter(1).unwrap().chapter().document_id
}

#[tokio::test]
async fn a_reply_cut_at_the_output_limit_leaves_the_role_interrupted_and_says_why() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    // Strata ends a JSON-mode reply cut at the output limit this way.
    let cut = json!(
        "data: {\"error\":{\"type\":\"structured_output_failed\",\"code\":\"structured_output_failed\",\"message\":\"structured output was incomplete (finish_reason=length); increase the output budget\"}}\n\ndata: [DONE]\n\n"
    );
    let server = serve(vec![cut], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..1], 1), &connection)
        .unwrap();
    assert_eq!(preview.stages[0].output_limit, 1_024);
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(!report.complete);
    assert_eq!(statuses(&report), ["interrupted"]);
    assert_eq!(report.stages[0].last_attempt.as_deref(), Some("incomplete"));
    let status = editor.council_status(&preview.plan_sha256).unwrap();
    assert_eq!(status.stages[0].last_attempt.as_deref(), Some("incomplete"));
}

#[tokio::test]
async fn a_finding_proposes_a_decision_with_its_evidence_and_a_later_one_revises_it_for_impact_review()
 {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 2], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    let [first, second] = &report.groups[0].findings[..] else {
        panic!("two views of one passage")
    };
    let propose = |finding: &narrative_editor::council::GroupedFinding, decision: &str, revises| {
        editor.propose_council_decision(
            &preview.plan_sha256,
            CouncilDecisionProposal {
                stage_id: finding.stage_id,
                finding_id: finding.finding_id,
                decision: decision.into(),
                rationale: None,
                revises,
            },
        )
    };
    assert!(propose(first, "   ", None).is_err());
    assert!(propose(first, "La porte reste fermée.", Some(uuid::Uuid::new_v4())).is_err());

    // A new decision carries the finding's passage and reasoning, and
    // accepting the finding records the link; the decision stays proposed.
    let proposed = propose(first, "La porte reste fermée jusqu'au chapitre deux.", None).unwrap();
    let link = &proposed.decisions[0];
    assert_eq!(serde_json::to_value(link.disposition).unwrap(), "accept");
    let Some(CouncilProposal::Decision {
        decision_id,
        revision,
        base: None,
    }) = link.proposal.clone()
    else {
        panic!("a new decision")
    };
    let project = Project::open(&book.root).unwrap();
    let decision = project.decision(decision_id, None).unwrap();
    assert_eq!(serde_json::to_value(decision.status).unwrap(), "proposed");
    assert_eq!(decision.definition.evidence, vec![first.source.clone()]);
    let run = project
        .council_run(&project.council_plan(&preview.plan_sha256).unwrap().plan)
        .unwrap()
        .unwrap();
    let rationale = run
        .stages
        .iter()
        .find(|stage| stage.stage_id == first.stage_id)
        .and_then(|stage| match &stage.outcome {
            narrative_project::council::Outcome::Completed { findings, .. } => findings
                .iter()
                .find(|finding| finding.id == first.finding_id)
                .map(|finding| finding.rationale.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(decision.definition.rationale, rationale);

    // Once the author approves it, another role's finding can revise it;
    // the revision keeps its base, so its impact can be previewed.
    assert!(
        propose(second, "Une autre décision.", Some(decision_id)).is_err(),
        "only an approved decision can be revised"
    );
    project
        .approve_decision(decision_id, &revision, "author")
        .unwrap();
    let revised = propose(
        second,
        "La porte s'ouvre au chapitre deux.",
        Some(decision_id),
    )
    .unwrap();
    let Some(CouncilProposal::Decision {
        revision: next,
        base: Some(base),
        ..
    }) = revised
        .decisions
        .iter()
        .find(|item| item.finding_id == second.finding_id)
        .and_then(|item| item.proposal.clone())
    else {
        panic!("a revision of the approved decision")
    };
    assert_eq!(base, revision);
    let candidate = project.decision(decision_id, Some(next.id)).unwrap();
    assert_eq!(
        candidate.definition.decision,
        "La porte s'ouvre au chapitre deux."
    );
    assert_eq!(candidate.definition.evidence, vec![first.source.clone()]);
    project.preview_decision_impact(decision_id, &next).unwrap();
    // A decision under review takes no second proposal.
    assert!(propose(first, "Encore une autre.", Some(decision_id)).is_err());
}

#[tokio::test]
async fn findings_on_one_passage_group_with_each_role_kept_and_decisions_bind_to_the_reviewed_text()
{
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 2], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.complete);
    assert_eq!((report.coverage.answered, report.coverage.roles), (2, 2));
    assert_eq!(report.coverage.target, "scene");
    assert!(
        report
            .coverage
            .context
            .iter()
            .all(|role| !role.sources.is_empty())
    );
    // Both roles cite the same words: one passage, two separate views.
    assert_eq!(report.groups.len(), 1);
    let group = &report.groups[0];
    assert_eq!(group.roles, 2);
    assert_eq!(group.findings.len(), 2);
    assert!(
        group
            .findings
            .iter()
            .all(|item| item.quote == "sans lever les yeux")
    );
    assert_ne!(group.findings[0].role, group.findings[1].role);
    assert!(report.decisions.is_empty());

    let target = &group.findings[0];
    let decide = |finding_id, disposition: &str| CouncilDecision {
        stage_id: target.stage_id,
        finding_id,
        disposition: serde_json::from_value(json!(disposition)).unwrap(),
        reason: Some("  ".into()),
    };
    assert!(
        editor
            .decide_council(&preview.plan_sha256, decide(uuid::Uuid::new_v4(), "accept"))
            .is_err()
    );
    editor
        .decide_council(&preview.plan_sha256, decide(target.finding_id, "defer"))
        .unwrap();
    let decided = editor
        .decide_council(
            &preview.plan_sha256,
            decide(target.finding_id, "intentional"),
        )
        .unwrap();
    // The latest decision on a finding is the one in force.
    assert_eq!(decided.decisions.len(), 1);
    assert_eq!(
        serde_json::to_value(decided.decisions[0].disposition).unwrap(),
        "intentional"
    );
    assert_eq!(decided.decisions[0].reason, None);
    let status = editor.council_status(&preview.plan_sha256).unwrap();
    assert_eq!(status.decisions.len(), 1);

    // Once the text changes, the review no longer admits decisions.
    let project = Project::open(&book.root).unwrap();
    let base = project.chapter(1).unwrap().revision().id;
    project
        .save_chapter(1, base, &SOURCE.replace("sans lever", "en levant"))
        .unwrap();
    assert!(
        editor
            .decide_council(&preview.plan_sha256, decide(target.finding_id, "accept"))
            .is_err()
    );
    let after = editor.council_status(&preview.plan_sha256).unwrap();
    assert!(!after.current);
    assert_eq!(after.decisions.len(), 1);
}

#[tokio::test]
async fn a_review_weighs_the_council_findings_and_the_authors_decisions_on_the_same_text() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 2], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    let target = &report.groups[0].findings[0];
    editor
        .decide_council(
            &preview.plan_sha256,
            CouncilDecision {
                stage_id: target.stage_id,
                finding_id: target.finding_id,
                disposition: serde_json::from_value(json!("intentional")).unwrap(),
                reason: None,
            },
        )
        .unwrap();
    let document = revision_document(&book);
    let scene = report.coverage.scene_id.unwrap();
    let turn = |council: Option<&ContentHash>| {
        serde_json::from_value::<narrative_editor::EditorialTurn>(json!({
            "kind": "evaluate", "binding": editor.chapter(document).unwrap().binding,
            "scope": {"kind": "scene", "scene_id": scene}, "focus": null, "refresh": false,
            "council": council,
        }))
        .unwrap()
    };
    let simulation = PassageConnection::Simulation;
    let plain = serde_json::to_value(
        editor
            .preview_editorial_review(&turn(None), &simulation)
            .unwrap(),
    )
    .unwrap();
    let weighed = serde_json::to_value(
        editor
            .preview_editorial_review(&turn(Some(&preview.plan_sha256)), &simulation)
            .unwrap(),
    )
    .unwrap();
    let findings = weighed["context"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["role"] == "specialist_findings")
        .expect("the review receives the council's findings")["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !plain["context"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["role"] == "specialist_findings")
    );
    assert_ne!(plain["approval"], weighed["approval"]);
    for role in &ROLES[..2] {
        assert!(
            findings.contains(&format!("- {role} (advisory) on \"sans lever les yeux\"")),
            "{role}"
        );
    }
    assert_eq!(findings.matches("Le geste reste vague.").count(), 2);
    assert_eq!(findings.matches("do not recommend changing it").count(), 1);

    // A council that does not match the reviewed text is refused.
    let unknown = ContentHash::of(b"unknown council");
    assert!(
        editor
            .preview_editorial_review(&turn(Some(&unknown)), &simulation)
            .is_err()
    );
    let project = Project::open(&book.root).unwrap();
    let base = project.chapter(1).unwrap().revision().id;
    project
        .save_chapter(1, base, &SOURCE.replace("sans lever", "en levant"))
        .unwrap();
    assert!(
        editor
            .preview_editorial_review(&turn(Some(&preview.plan_sha256)), &simulation)
            .is_err()
    );
}

/// A review citing `quote`, for the role whose instructions the request
/// carries: the stylist, the character specialist or the literary editor.
fn by_role(quotes: [(&'static str, &'static str); 3]) -> impl Fn(usize, &str) -> Value {
    move |_, body| {
        let (quote, comment) = if body.contains("Review voice, rhythm") {
            quotes[0]
        } else if body.contains("Assess motivations, relationships") {
            quotes[1]
        } else {
            quotes[2]
        };
        // A role may cite several passages, separated by "|".
        let findings = quote
            .split('|')
            .zip(comment.split('|'))
            .map(|(quote, comment)| json!({"quote": quote, "comment": comment}))
            .collect::<Vec<_>>();
        let review = json!({"schema_version": 1, "message": "Lu.", "findings": findings});
        json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
            "content": review.to_string()}}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 20}})
    }
}

fn chapter_request(book: &Book) -> CouncilRequest {
    let project = book.project();
    let chapter = project.chapter(1).unwrap();
    serde_json::from_value(json!({
        "source": RevisionBinding::new(chapter.chapter().document_id, chapter.revision()),
        "roles": ROLES,
        "max_parallel": 1,
    }))
    .unwrap()
}

fn role_finding<'a>(
    report: &'a narrative_editor::council::CouncilReport,
    role: &str,
) -> Option<&'a narrative_editor::council::GroupedFinding> {
    report
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .chain(&report.changed)
        .find(|item| item.role == role)
}

#[tokio::test]
async fn a_dialogue_edit_stales_the_findings_on_it_keeps_an_independent_one_and_rechecks_only_the_affected_roles()
 {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let first = serve_with(
        3,
        Duration::ZERO,
        |_| {},
        by_role([
            ("La porte reste fermée", "L'ouverture est sèche."),
            (
                "Maëlle dit vite vite",
                "Maëlle parle trop vite pour son caractère.",
            ),
            (
                "dit vite vite|sans lever les yeux",
                "Le dialogue précipite le rythme de la scène.|La fin de scène traîne.",
            ),
        ]),
    );
    let connection = local(&first);
    let preview = editor
        .plan_council(&chapter_request(&book), &connection)
        .unwrap();
    let plan = preview.plan_sha256.clone();
    let report = editor.run_council(&plan, &plan, &connection).await.unwrap();
    assert!(report.complete && report.current && report.recheck_roles.is_empty());
    assert!(
        report
            .groups
            .iter()
            .flat_map(|group| &group.findings)
            .all(|item| item.state == "current")
    );
    let stylist = role_finding(&report, ROLES[0]).unwrap().clone_ids();
    let character = role_finding(&report, ROLES[1]).unwrap().clone_ids();
    // Correcting from the card accepts the finding first.
    editor
        .decide_council(
            &plan,
            CouncilDecision {
                stage_id: character.0,
                finding_id: character.1,
                disposition: serde_json::from_value(json!("accept")).unwrap(),
                reason: None,
            },
        )
        .unwrap();

    // The author rewrites the dialogue line only.
    let project = book.project();
    let base = project.chapter(1).unwrap().revision().id;
    project
        .save_chapter(
            1,
            base,
            &SOURCE.replace("🦊 Maëlle dit vite vite.", "🦊 Maëlle murmure."),
        )
        .unwrap();
    let after = editor.council_status(&plan).unwrap();
    assert!(!after.current && after.scope_changed);
    let state = |role| role_finding(&after, role).unwrap().state;
    let settled = |role| {
        after
            .resolved
            .iter()
            .find(|item| item.role == role)
            .map(|item| item.state)
    };
    assert_eq!(state(ROLES[0]), "moved");
    // The accepted finding was corrected: it is resolved, not an alert.
    assert_eq!(settled(ROLES[1]), Some("resolved"));
    let open = after
        .changed
        .iter()
        .find(|item| item.role == ROLES[2])
        .unwrap();
    assert_eq!(open.summary, "Le dialogue précipite le rythme de la scène.");
    assert_eq!(after.changed.len(), 1);
    assert_eq!(after.resolved.len(), 1);
    // Both roles that commented on the line may read the new one.
    assert_eq!(
        after.recheck_roles,
        [ROLES[1], ROLES[2]].map(str::to_owned).to_vec().tap_sort()
    );
    // The independent finding points at the same words in the new text.
    let kept = role_finding(&after, ROLES[0]).unwrap();
    let text = fs::read_to_string(book.root.join("manuscript/dialogue.md")).unwrap();
    assert_eq!(
        kept.source.byte_range.slice(&text),
        Some("La porte reste fermée")
    );
    let decide = |plan: &ContentHash, (stage_id, finding_id): (uuid::Uuid, uuid::Uuid)| {
        editor.decide_council(
            plan,
            CouncilDecision {
                stage_id,
                finding_id,
                disposition: serde_json::from_value(json!("intentional")).unwrap(),
                reason: None,
            },
        )
    };
    decide(&plan, stylist).unwrap();
    let edited = open.clone_ids();
    assert!(decide(&plan, edited).is_err());

    // The recheck runs only the affected roles, on the latest text.
    let second = serve_with(
        2,
        Duration::ZERO,
        |_| {},
        by_role([
            ("unused", "unused"),
            ("Maëlle murmure", "Le murmure lui va mieux."),
            ("murmure", "Le rythme respire davantage."),
        ]),
    );
    let connection = local(&second);
    let recheck = editor.plan_council_recheck(&plan, &connection).unwrap();
    assert_eq!(recheck.stages.len(), 2);
    // Only the edited line is read again.
    let Target::Selection { range, .. } = recheck.scope.target else {
        panic!("a selection of the edited passage")
    };
    let text = fs::read_to_string(book.root.join("manuscript/dialogue.md")).unwrap();
    assert_eq!(
        range.slice(&text).map(str::trim_end),
        Some("🦊 Maëlle murmure.")
    );
    let rechecked = editor
        .run_council(&recheck.plan_sha256, &recheck.plan_sha256, &connection)
        .await
        .unwrap();
    assert_eq!(second.requests.load(Ordering::SeqCst), 2);
    assert!(rechecked.complete && rechecked.current);
    assert_eq!(rechecked.follows.as_ref(), Some(&plan));
    assert!(rechecked.changed.is_empty() && rechecked.recheck_roles.is_empty());
    assert_eq!(rechecked.stages.len(), 3);
    let inherited = rechecked
        .stages
        .iter()
        .find(|stage| stage.inherited)
        .unwrap();
    assert_eq!(inherited.role, ROLES[0]);
    assert_eq!(inherited.plan_sha256, plan);
    let summaries = rechecked
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .map(|item| item.summary.as_str())
        .collect::<Vec<_>>();
    assert!(summaries.contains(&"L'ouverture est sèche."));
    assert!(summaries.contains(&"Le murmure lui va mieux."));
    // A role read again on the edited line keeps its finding elsewhere.
    assert!(summaries.contains(&"La fin de scène traîne."));
    assert!(!summaries.contains(&"Maëlle parle trop vite pour son caractère."));
    // The author's decision on the kept finding carries into the recheck.
    assert!(
        rechecked
            .decisions
            .iter()
            .any(|decision| decision.finding_id == stylist.1 && decision.plan_sha256 == plan)
    );
    assert!(
        editor
            .plan_council_recheck(&recheck.plan_sha256, &connection)
            .is_err()
    );
}

#[tokio::test]
async fn an_edit_outside_a_scene_council_keeps_every_finding_and_needs_no_recheck() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let server = serve(vec![reply(100); 2], Duration::ZERO, |_| {});
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(&ROLES[..2], 1), &connection)
        .unwrap();
    let plan = preview.plan_sha256.clone();
    editor.run_council(&plan, &plan, &connection).await.unwrap();
    let project = book.project();
    let base = project.chapter(1).unwrap().revision().id;
    project
        .save_chapter(
            1,
            base,
            &SOURCE.replace(
                "La porte reste fermée.",
                "La porte est close depuis longtemps.",
            ),
        )
        .unwrap();
    let after = editor.council_status(&plan).unwrap();
    assert!(!after.current && !after.scope_changed);
    assert!(after.changed.is_empty() && after.recheck_roles.is_empty());
    let text = fs::read_to_string(book.root.join("manuscript/dialogue.md")).unwrap();
    for item in after.groups.iter().flat_map(|group| &group.findings) {
        assert_eq!(item.state, "moved");
        assert_eq!(
            item.source.byte_range.slice(&text),
            Some("sans lever les yeux")
        );
    }
    assert!(editor.plan_council_recheck(&plan, &connection).is_err());
}

/// Runs a council on the second scene with one worker and returns its plan
/// and report, with the body of each request it sent.
async fn convene(
    book: &Book,
    editor: &Editor,
    roles: &[&str],
) -> (
    CouncilPreview,
    narrative_editor::council::CouncilReport,
    Vec<String>,
) {
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let server = serve_with(
        roles.len(),
        Duration::ZERO,
        |_| {},
        move |_, body| {
            seen.lock().unwrap().push(body.to_owned());
            reply(100)
        },
    );
    let connection = local(&server);
    let preview = editor
        .plan_council(&book.request(roles, 1), &connection)
        .unwrap();
    let report = editor
        .run_council(&preview.plan_sha256, &preview.plan_sha256, &connection)
        .await
        .unwrap();
    assert!(report.complete);
    let bodies = bodies.lock().unwrap().clone();
    (preview, report, bodies)
}

fn decide(editor: &Editor, plan: &ContentHash, ids: (uuid::Uuid, uuid::Uuid), choice: &str) {
    editor
        .decide_council(
            plan,
            CouncilDecision {
                stage_id: ids.0,
                finding_id: ids.1,
                disposition: serde_json::from_value(json!(choice)).unwrap(),
                reason: (choice == "intentional").then(|| "Flou voulu.".into()),
            },
        )
        .unwrap();
}

#[tokio::test]
async fn a_new_council_tells_each_role_what_the_author_settled_until_the_passage_changes() {
    const TOLD: &str = "the author settled them";
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let (first, report, bodies) = convene(&book, &editor, &ROLES[..2]).await;
    assert!(first.stages.iter().all(|stage| stage.settled.is_none()));
    assert!(bodies.iter().all(|body| !body.contains(TOLD)));
    let ids = |role| role_finding(&report, role).unwrap().clone_ids();
    let (stylist, character) = (ids(ROLES[0]), ids(ROLES[1]));
    decide(&editor, &first.plan_sha256, stylist, "intentional");
    // Left for later is not settled.
    decide(&editor, &first.plan_sha256, character, "defer");

    // Only the role that made the finding hears of it, with the reason.
    let (second, report, bodies) = convene(&book, &editor, &ROLES[..2]).await;
    let told = second.stages[0].settled.as_deref().unwrap();
    assert!(told.contains("On \"sans lever les yeux\": Le geste reste vague."));
    assert!(told.contains("keeps this as intentional. Reason: Flou voulu."));
    assert_eq!(second.stages[1].settled, None);
    assert!(bodies[0].contains(TOLD) && !bodies[1].contains(TOLD));
    // The fixture repeats itself all the same: the finding stays visible,
    // marked with what the author decided there before.
    let before = |role| role_finding(&report, role).unwrap().settled_before;
    assert_eq!(
        serde_json::to_value(before(ROLES[0])).unwrap(),
        "intentional"
    );
    assert_eq!(before(ROLES[1]), None);

    // The same words under a new revision ID keep the decision, bound to
    // that revision; the first council stays as it was.
    let project = book.project();
    let revision = project.chapter(1).unwrap().revision().clone();
    project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(revision.scenes[1].blocks[1].id),
        )
        .unwrap();
    let split = project.chapter(1).unwrap().revision().clone();
    assert_ne!(split.id, revision.id);
    assert_eq!(split.sha256, revision.sha256);
    let simulation = PassageConnection::Simulation;
    let mut request = book.request(&ROLES[..2], 1);
    request.scene_id = Some(split.scenes[2].id);
    let preview = editor.plan_council(&request, &simulation).unwrap();
    assert!(preview.stages[0].settled.is_some());
    let saved = project.council_plan(&preview.plan_sha256).unwrap();
    assert!(
        saved
            .settled
            .iter()
            .all(|item| item.source.revision_id == split.id && item.role == ROLES[0])
    );
    let history = editor.council_status(&first.plan_sha256).unwrap();
    assert!(!history.current && history.decisions.len() == 2);
    // A scene the passage is not in says nothing about it.
    request.scene_id = Some(split.scenes[1].id);
    let elsewhere = editor.plan_council(&request, &simulation).unwrap();
    assert!(elsewhere.stages.iter().all(|stage| stage.settled.is_none()));

    // Once the passage is edited, the role judges it afresh. The manual
    // split starts at that passage, so it is undone first.
    let base = project
        .edit_scene_layout(1, split.id, SceneLayoutEdit::Reset)
        .unwrap()
        .revision_id;
    project
        .save_chapter(1, base, &SOURCE.replace("sans lever", "en levant"))
        .unwrap();
    let mut request = chapter_request(&book);
    request.roles = ROLES[..2].iter().map(|role| (*role).to_owned()).collect();
    let after = editor.plan_council(&request, &simulation).unwrap();
    assert!(after.stages.iter().all(|stage| stage.settled.is_none()));
}

#[tokio::test]
async fn reopening_a_settled_finding_lets_the_role_raise_it_again() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let (first, report, _) = convene(&book, &editor, &ROLES[..1]).await;
    let ids = role_finding(&report, ROLES[0]).unwrap().clone_ids();
    let told = || {
        editor
            .plan_council(
                &book.request(&ROLES[..1], 1),
                &PassageConnection::Simulation,
            )
            .unwrap()
            .stages[0]
            .settled
            .clone()
    };
    decide(&editor, &first.plan_sha256, ids, "dismiss");
    assert!(told().unwrap().contains("dismissed this finding."));
    // The same words accepted in a later council open the passage again.
    let (second, report, _) = convene(&book, &editor, &ROLES[..1]).await;
    let later = role_finding(&report, ROLES[0]).unwrap().clone_ids();
    decide(&editor, &second.plan_sha256, later, "accept");
    assert_eq!(told(), None);
    decide(&editor, &second.plan_sha256, later, "dismiss");
    assert!(told().is_some());
    decide(&editor, &first.plan_sha256, ids, "defer");
    assert_eq!(told(), None);
}

/// The names of the plans saved in the project.
fn saved_plans(book: &Book) -> Vec<String> {
    match fs::read_dir(book.root.join(".narrative/council/plans")) {
        Ok(entries) => entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>()
            .tap_sort(),
        Err(_) => Vec::new(),
    }
}

#[tokio::test]
async fn a_role_states_how_serious_each_finding_is_and_the_report_leads_with_the_worst() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let server = serve_with(
        1,
        Duration::ZERO,
        |_| {},
        move |_, body| {
            seen.lock().unwrap().push(body.to_owned());
            let review = json!({"schema_version": 1, "findings": [
                {"quote": "La porte", "comment": "Sans niveau."},
                {"quote": "reste fermée", "comment": "Niveau inconnu.", "severity": 9},
                {"quote": "Maëlle dit", "comment": "Affaiblit le passage.", "severity": "important"},
                {"quote": "sans lever les yeux", "comment": "Se contredit.", "severity": "Blocking"},
            ]});
            json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
                "content": review.to_string()}}],
                "usage": {"prompt_tokens": 100, "completion_tokens": 20}})
        },
    );
    let connection = local(&server);
    let mut request = chapter_request(&book);
    request.roles.truncate(1);
    let preview = editor.plan_council(&request, &connection).unwrap();
    let plan = preview.plan_sha256.clone();
    let report = editor.run_council(&plan, &plan, &connection).await.unwrap();
    assert!(report.complete);
    assert!(bodies.lock().unwrap()[0].contains("Set severity to blocking"));
    let shown = serde_json::to_value(&report.groups).unwrap();
    let shown = shown
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            (
                group["severity"].as_str().unwrap(),
                group["findings"][0]["summary"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    // A missing or unknown level costs no finding: it reads as advisory.
    assert_eq!(
        shown,
        [
            ("blocking", "Se contredit."),
            ("warning", "Affaiblit le passage."),
            ("advisory", "Sans niveau."),
            ("advisory", "Niveau inconnu."),
        ]
    );
    checked(&book, &preview);
}

#[tokio::test]
async fn a_drafted_council_is_written_only_once_the_author_runs_it() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let simulation = PassageConnection::Simulation;
    let draft = |roles: &[&str]| {
        let binding = editor.chapter(revision_document(&book)).unwrap().binding;
        let turn = json!({"binding": binding, "roles": roles});
        editor
            .draft_council_turn(serde_json::from_value(turn).unwrap(), &simulation)
            .unwrap()
            .plan_sha256
    };
    // Every choice in the dialog drafts another plan.
    let first = draft(&ROLES[..1]);
    let chosen = draft(&ROLES[..2]);
    assert!(saved_plans(&book).is_empty());
    assert!(editor.council_status(&chosen).is_err());
    // A plan the author did not approve, or approved for another
    // connection, stays unwritten.
    assert!(
        editor
            .run_council(&chosen, &first, &simulation)
            .await
            .is_err()
    );
    let server = serve(Vec::new(), Duration::ZERO, |_| {});
    assert!(
        editor
            .run_council(&chosen, &chosen, &local(&server))
            .await
            .is_err()
    );
    assert!(saved_plans(&book).is_empty());

    let report = editor
        .run_council(&chosen, &chosen, &simulation)
        .await
        .unwrap();
    assert!(report.complete);
    assert_eq!(saved_plans(&book), [format!("{chosen}.json")]);
    // Another session reads it back, and running it again sends nothing.
    let reopened = Editor::open(&book.root).unwrap();
    assert!(reopened.council_status(&chosen).unwrap().complete);
    assert!(
        reopened
            .run_council(&chosen, &chosen, &simulation)
            .await
            .unwrap()
            .complete
    );

    // A recheck the author declines leaves nothing either.
    let project = book.project();
    let base = project.chapter(1).unwrap().revision().id;
    project
        .save_chapter(
            1,
            base,
            &SOURCE.replace("La porte reste", "La grille reste"),
        )
        .unwrap();
    let recheck = editor.draft_council_recheck(&chosen, &simulation).unwrap();
    assert_eq!(saved_plans(&book).len(), 1);
    let recheck = recheck.plan_sha256;
    editor
        .run_council(&recheck, &recheck, &simulation)
        .await
        .unwrap();
    assert_eq!(saved_plans(&book).len(), 2);

    // Only the latest drafts are kept: a plan far behind is planned again.
    let old = draft(&ROLES[..1]);
    for _ in 0..8 {
        draft(&ROLES[..1]);
    }
    assert!(editor.run_council(&old, &old, &simulation).await.is_err());
    assert_eq!(saved_plans(&book).len(), 2);
}

/// Each role's findings, as the reply of the role a request addresses.
fn by_role_findings(findings: [Value; 3]) -> impl Fn(usize, &str) -> Value {
    move |_, body| {
        let index = if body.contains("Review voice, rhythm") {
            0
        } else if body.contains("Assess motivations, relationships") {
            1
        } else {
            2
        };
        let review = json!({"schema_version": 1, "message": "Lu.", "findings": findings[index]});
        json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
            "content": review.to_string()}}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 20}})
    }
}

/// What each role says of the chapter of `Relied`.
fn relied_findings() -> impl Fn(usize, &str) -> Value {
    by_role_findings([
        json!([{"quote": "sans lever les yeux", "comment": "Le geste reste vague."}]),
        json!([{"quote": "Maëlle dit vite vite", "comment": "Trop pressée ici.",
            "characters": ["Maëlle", " Maëlle ", "Bob", 4]}]),
        json!([{"quote": "La porte reste", "comment": "L'ensemble traîne.", "whole_text": true},
            {"quote": "Puis vite", "comment": "Reprise lourde.", "whole_text": "oui"}]),
    ])
}

/// A chapter where Maëlle appears in two scenes, reviewed by a stylist who
/// judges one line, a character specialist who compares Maëlle's
/// appearances, and a literary editor who judges the whole.
struct Relied {
    book: Book,
    editor: Editor,
    text: String,
    plan: ContentHash,
    connection: PassageConnection,
}

impl Relied {
    async fn new() -> Self {
        let book = Book::new();
        let text = SOURCE.replace(
            "***",
            "Maëlle range la clé.\r\n\r\nLe vent tombe.\r\n\r\n***",
        );
        let editor = Editor::open(&book.root).unwrap();
        let connection = local(&serve_with(3, Duration::ZERO, |_| {}, relied_findings()));
        let mut relied = Self {
            book,
            editor,
            text: String::new(),
            plan: ContentHash::of(b""),
            connection,
        };
        relied.save(&text);
        let request = chapter_request(&relied.book);
        let preview = relied
            .editor
            .plan_council(&request, &relied.connection)
            .unwrap();
        relied.plan = preview.plan_sha256;
        let report = relied.run(&relied.plan, &relied.connection).await;
        assert!(report.complete && report.recheck_roles.is_empty());
        relied
    }

    async fn run(
        &self,
        plan: &ContentHash,
        connection: &PassageConnection,
    ) -> narrative_editor::council::CouncilReport {
        self.editor
            .run_council(plan, plan, connection)
            .await
            .unwrap()
    }

    fn save(&mut self, text: &str) {
        let project = self.book.project();
        let base = project.chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
        self.text = text.to_owned();
    }

    fn edit(&mut self, from: &str, to: &str) {
        assert_eq!(self.text.matches(from).count(), 1);
        let text = self.text.replace(from, to);
        self.save(&text);
    }

    /// The state of the finding with this comment, if the report has it.
    fn state(&self, plan: &ContentHash, comment: &str) -> Option<&'static str> {
        let report = self.editor.council_status(plan).unwrap();
        report
            .groups
            .iter()
            .flat_map(|group| &group.findings)
            .chain(&report.changed)
            .chain(&report.resolved)
            .find(|item| item.summary == comment)
            .map(|item| item.state)
    }

    fn recheck_roles(&self, plan: &ContentHash) -> Vec<String> {
        self.editor.council_status(plan).unwrap().recheck_roles
    }

    fn decide(&self, comment: &str, choice: &str) {
        let report = self.editor.council_status(&self.plan).unwrap();
        let ids = report
            .groups
            .iter()
            .flat_map(|group| &group.findings)
            .find(|item| item.summary == comment)
            .unwrap()
            .clone_ids();
        decide(&self.editor, &self.plan, ids, choice);
    }
}

#[tokio::test]
async fn an_edit_elsewhere_puts_in_doubt_the_findings_that_rely_on_it_and_no_others() {
    let mut relied = Relied::new().await;
    let plan = relied.plan.clone();
    let report = relied.editor.council_status(&plan).unwrap();
    // Only a name the text has, and a plain true, are kept.
    let relies = |comment: &str| {
        let item = report
            .groups
            .iter()
            .flat_map(|group| &group.findings)
            .find(|item| item.summary == comment)
            .unwrap();
        serde_json::to_value(&item.relies_on).unwrap()
    };
    assert_eq!(
        relies("Trop pressée ici."),
        json!({"characters": ["Maëlle"]})
    );
    assert_eq!(relies("L'ensemble traîne."), json!({"whole_text": true}));
    assert_eq!(relies("Reprise lourde."), Value::Null);
    assert_eq!(relies("Le geste reste vague."), Value::Null);

    // A line without Maëlle leaves the finding about her alone.
    relied.edit("Le vent tombe.", "Le vent forcit.");
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("moved"));
    assert_eq!(relied.state(&plan, "L'ensemble traîne."), Some("affected"));
    assert_eq!(relied.recheck_roles(&plan), [ROLES[2]]);

    // Her other appearance does not, though the cited line is unchanged.
    relied.edit("Maëlle range la clé.", "Maëlle jette la clé.");
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("affected"));
    assert_eq!(relied.state(&plan, "Le geste reste vague."), Some("moved"));
    assert_eq!(relied.state(&plan, "Reprise lourde."), Some("moved"));
    assert_eq!(relied.recheck_roles(&plan), [ROLES[1], ROLES[2]]);

    // What the author dismissed stays closed; what they accepted does not.
    relied.decide("L'ensemble traîne.", "dismiss");
    relied.decide("Trop pressée ici.", "accept");
    assert_eq!(relied.state(&plan, "L'ensemble traîne."), Some("moved"));
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("affected"));
    assert_eq!(relied.recheck_roles(&plan), [ROLES[1]]);

    // A review of the text weighs only the findings not in doubt.
    let document = revision_document(&relied.book);
    let turn = serde_json::from_value::<narrative_editor::EditorialTurn>(json!({
        "kind": "evaluate", "binding": relied.editor.chapter(document).unwrap().binding,
        "scope": {"kind": "chapter"}, "focus": null, "refresh": false, "council": plan,
    }))
    .unwrap();
    let weighed = serde_json::to_string(
        &relied
            .editor
            .preview_editorial_review(&turn, &PassageConnection::Simulation)
            .unwrap(),
    )
    .unwrap();
    assert!(weighed.contains("Le geste reste vague."));
    assert!(!weighed.contains("Trop pressée ici."));

    // The recheck reads the whole chapter, with the affected role alone.
    let connection = local(&serve_with(
        1,
        Duration::ZERO,
        |_| {},
        by_role_findings([json!([]), json!([]), json!([])]),
    ));
    let recheck = relied
        .editor
        .plan_council_recheck(&plan, &connection)
        .unwrap();
    assert_eq!(recheck.stages.len(), 1);
    assert!(matches!(recheck.scope.target, Target::Chapter));
    let after = relied.run(&recheck.plan_sha256, &connection).await;
    assert!(after.complete && after.recheck_roles.is_empty());
    assert_eq!(
        relied.state(&recheck.plan_sha256, "Trop pressée ici."),
        None
    );
    assert_eq!(
        relied.state(&recheck.plan_sha256, "Le geste reste vague."),
        Some("moved")
    );
}

#[tokio::test]
async fn a_finding_kept_by_a_recheck_is_not_lost_when_a_later_edit_reaches_it() {
    let mut relied = Relied::new().await;
    let plan = relied.plan.clone();
    relied.edit("Le vent tombe.", "Le vent forcit.");
    let connection = local(&serve_with(
        1,
        Duration::ZERO,
        |_| {},
        by_role_findings([
            json!([]),
            json!([]),
            json!([{"quote": "La porte reste", "comment": "L'ensemble respire.", "whole_text": true}]),
        ]),
    ));
    let recheck = relied
        .editor
        .plan_council_recheck(&plan, &connection)
        .unwrap()
        .plan_sha256;
    relied.run(&recheck, &connection).await;
    // The role read everything again: its judgement of the whole is the new
    // one, and its other finding, on a line that did not change, stays.
    assert_eq!(relied.state(&recheck, "L'ensemble traîne."), None);
    assert_eq!(
        relied.state(&recheck, "L'ensemble respire."),
        Some("current")
    );
    assert_eq!(relied.state(&recheck, "Reprise lourde."), Some("moved"));

    relied.edit("Puis vite vite,", "Puis lentement,");
    assert_eq!(relied.state(&recheck, "Reprise lourde."), Some("changed"));
    assert_eq!(
        relied.state(&recheck, "L'ensemble respire."),
        Some("affected")
    );
    assert_eq!(relied.state(&recheck, "L'ensemble traîne."), None);
    // Both roles that had a finding on the line, or on the whole.
    assert_eq!(relied.recheck_roles(&recheck), [ROLES[2], ROLES[0]]);
}

#[tokio::test]
async fn a_character_is_followed_under_the_names_the_catalog_gives_them() {
    let mut relied = Relied::new().await;
    let plan = relied.plan.clone();
    let project = relied.book.project();
    let file = relied.book.root.join("../maelle.md");
    fs::write(
        &file,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\naliases = ['la Renarde']\n+++\n",
    )
    .unwrap();
    let pending = project.propose_entity(&file, None).unwrap();
    relied.edit("Le vent tombe.", "Le vent suit la Renarde.");
    // Only an approved identity counts.
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("moved"));
    project
        .approve_entity_candidate(pending.id, &pending.revision)
        .unwrap();
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("affected"));
}

trait Ids {
    fn clone_ids(&self) -> (uuid::Uuid, uuid::Uuid);
}

impl Ids for narrative_editor::council::GroupedFinding {
    fn clone_ids(&self) -> (uuid::Uuid, uuid::Uuid) {
        (self.stage_id, self.finding_id)
    }
}

trait Sorted {
    fn tap_sort(self) -> Self;
}

impl Sorted for Vec<String> {
    fn tap_sort(mut self) -> Self {
        self.sort();
        self
    }
}

/// Another chapter establishes that Maëlle keeps the key; one line of the
/// reviewed chapter depends on it. Both links are the author's.
fn key_fact(relied: &Relied) -> narrative_project::knowledge::AssertionRef {
    let project = relied.book.project();
    let file = relied.book._scratch.path().join("cave.md");
    fs::write(&file, "Maëlle garde la clé.\n\nLa cave est froide.\n").unwrap();
    project.import(&file).unwrap();
    let entity = relied.book._scratch.path().join("maelle.md");
    fs::write(
        &entity,
        "+++\nschema_version = 1\nkind = \"character\"\nname = \"Maëlle\"\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&entity, None).unwrap();
    let subject = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id;
    let anchor = |ordinal: usize, quote: &str| {
        let chapter = project.chapter(ordinal).unwrap();
        let start = chapter.source().find(quote).unwrap();
        let end = start + quote.len();
        let revision = chapter.revision();
        let block = revision
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .find(|block| block.byte_range.start <= start && end <= block.byte_range.end)
            .unwrap();
        let mut source = revision.source_ref(chapter.chapter().document_id, block);
        source.byte_range = ByteRange { start, end };
        json!({"source": source, "span_sha256": ContentHash::of(quote.as_bytes()), "quote": quote})
    };
    let (property, revision, usage) = (
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
    );
    let mut document = json!({
        "schema_version": 1, "project_id": project.config().project_id,
        "properties": [{"id": property, "subject_id": subject, "predicate": "keeps_key",
            "argument_key": null, "value_type": "boolean", "cardinality": "single"}],
        "assertions": [{"id": uuid::Uuid::new_v4(), "revision_id": revision, "revision_number": 1,
            "previous": null, "property_id": property, "value": {"kind": "boolean", "value": true},
            "modality": "as_stated", "polarity": "positive", "attribution": {"kind": "narrator"},
            "epistemic_status": {"kind": "observation"}, "authority": "draft",
            "branch": {"kind": "main"}, "supports": [{"id": uuid::Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"},
                "provenance": {"kind": "text", "anchor": anchor(2, "Maëlle garde la clé.")}}]}],
        "usages": [],
    });
    let records: narrative_project::knowledge::Records =
        serde_json::from_value(document.clone()).unwrap();
    let pin = records.assertions[0].reference().unwrap();
    document["usages"] = json!([{"id": usage, "property_id": property, "assertion": pin,
        "target": anchor(1, "sans lever les yeux"), "relation": "depends_on",
        "discovery": {"kind": "manual"}, "rationale": "She guards it.",
        "branch": {"kind": "main"}}]);
    let records: narrative_project::knowledge::Records = serde_json::from_value(document).unwrap();
    project.save_knowledge_draft(None, &records).unwrap();
    for binding in [
        records.assertion_review_binding(revision).unwrap(),
        records.usage_review_binding(usage).unwrap(),
    ] {
        project
            .review_knowledge(
                &binding,
                narrative_project::knowledge::Disposition::Approved,
                "author",
            )
            .unwrap();
    }
    pin
}

#[tokio::test]
async fn a_finding_depends_on_the_facts_its_passage_rests_on_even_from_another_chapter() {
    let mut relied = Relied::new().await;
    let before = relied.plan.clone();
    let pin = key_fact(&relied);
    // A council planned before the author linked the fact does not follow it.
    let preview = relied
        .editor
        .plan_council(
            &chapter_request(&relied.book),
            &local(&serve_with(3, Duration::ZERO, |_| {}, relied_findings())),
        )
        .unwrap();
    let connection = local(&serve_with(3, Duration::ZERO, |_| {}, relied_findings()));
    let preview_again = relied
        .editor
        .plan_council(&chapter_request(&relied.book), &connection)
        .unwrap();
    assert_ne!(preview.plan_sha256, preview_again.plan_sha256);
    relied.plan = preview_again.plan_sha256;
    let plan = relied.plan.clone();
    let report = relied.run(&plan, &connection).await;
    assert!(report.recheck_roles.is_empty() && report.outdated_facts.is_empty());

    let save_other = |text: &str| {
        let project = relied.book.project();
        let base = project.chapter(2).unwrap().revision().id;
        project.save_chapter(2, base, text).unwrap();
    };
    save_other("Maëlle garde la clé.\n\nLa cave est sèche.\n");
    assert!(relied.recheck_roles(&plan).is_empty());
    save_other("Bob garde la clé.\n\nLa cave est sèche.\n");
    // The line that depends on the key and the judgement of the whole text
    // are in doubt; the other roles' lines are not.
    assert_eq!(
        relied.state(&plan, "Le geste reste vague."),
        Some("affected")
    );
    assert_eq!(relied.state(&plan, "L'ensemble traîne."), Some("affected"));
    assert_eq!(relied.state(&plan, "Trop pressée ici."), Some("current"));
    assert_eq!(relied.state(&plan, "Reprise lourde."), Some("affected"));
    assert_eq!(
        relied.recheck_roles(&plan),
        ["editorial.literary_editor", "editorial.stylist"]
    );
    assert!(relied.recheck_roles(&before).is_empty());
    let report = relied.editor.council_status(&plan).unwrap();
    let finding = report
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .find(|item| item.summary == "Le geste reste vague.")
        .unwrap();
    assert_eq!(finding.guidance, ["facts"]);
    save_other("Maëlle garde la clé.\n\nLa cave est sèche.\n");
    assert!(relied.recheck_roles(&plan).is_empty());

    // A correction counts once the author approves it, and the report then
    // names the lines of this chapter that still rest on the earlier value.
    let project = relied.book.project();
    let expected = project.load_knowledge().unwrap().unwrap().sha256;
    let corrected = project
        .propose_fact_correction(
            &expected,
            &pin,
            serde_json::from_value(json!({"kind": "boolean", "value": false})).unwrap(),
            "Bob always had it.",
        )
        .unwrap();
    assert!(relied.recheck_roles(&plan).is_empty());
    let records = project.load_knowledge().unwrap().unwrap().records;
    project
        .review_knowledge(
            &records
                .assertion_review_binding(corrected.revision.id)
                .unwrap(),
            narrative_project::knowledge::Disposition::Approved,
            "author",
        )
        .unwrap();
    let report = relied.editor.council_status(&plan).unwrap();
    assert_eq!(report.recheck_roles.len(), 2);
    let [outdated] = &report.outdated_facts[..] else {
        panic!("one line of this chapter rests on the earlier value");
    };
    assert_eq!(outdated.quote, "sans lever les yeux");

    // The recheck reads the whole chapter again. The findings in doubt give
    // way to its own, and it starts from the corrected fact.
    let answer = local(&serve_with(
        2,
        Duration::ZERO,
        |_| {},
        by_role_findings([json!([]), json!([]), json!([])]),
    ));
    let recheck = relied.editor.plan_council_recheck(&plan, &answer).unwrap();
    assert_eq!(recheck.stages.len(), 2);
    let report = relied.run(&recheck.plan_sha256, &answer).await;
    assert!(
        report.recheck_roles.is_empty(),
        "{:?}",
        report.recheck_roles
    );
    let kept = report
        .groups
        .iter()
        .flat_map(|group| &group.findings)
        .map(|item| item.summary.as_str())
        .collect::<Vec<_>>();
    assert_eq!(kept, ["Trop pressée ici."]);
}
