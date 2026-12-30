use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    Error as ProjectError, FrozenChapter, Project, RevisionBinding, SceneLayoutEdit,
    authoring::FormatVersion,
    council::{
        Anchor, AuthorDecision, Billing, Carried, Error, Finding, FindingKind, Model, Outcome,
        Plan, Purpose, Run, Scope, Severity, Stage, StageRun, Target, Visibility,
    },
    dispatch_budget::{AttemptId, BudgetError, Estimate, Limits, Observed, ReceiptLink},
    knowledge::SourceAnchor,
    specialist::{Binding, ContextSource, Disposition, Permission, Task},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{fs, num::NonZeroU8};
use uuid::Uuid;

const SOURCE: &str = include_str!("../../../fixtures/council/the-committee.md");
const SCENARIO: &str = include_str!("../../../fixtures/council/editorial-review.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    #[serde(rename = "schema_version")]
    _version: FormatVersion<1>,
    roles: Vec<RoleFinding>,
    disposition: Disposition,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFinding {
    role: String,
    visibility: Visibility,
    finding_id: Uuid,
    kind: FindingKind,
    summary: String,
    rationale: String,
    quote: String,
}

const ESTIMATE: Estimate = Estimate {
    input_tokens: 60,
    output_tokens: 30,
    cost_micros: Some(0),
};

fn project() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::init(
        &dir.path().join("Book"),
        "fr-FR".parse().unwrap(),
        "***".into(),
    )
    .unwrap();
    let input = dir.path().join("01-the-committee.md");
    fs::write(
        &input,
        format!(
            "\u{feff}{}",
            SOURCE.replace("\r\n", "\n").replace('\n', "\r\n")
        ),
    )
    .unwrap();
    project.import(&input).unwrap();
    (dir, project)
}

fn anchor(chapter: &FrozenChapter, quote: &str, visibility: Visibility) -> Anchor {
    let start = chapter.source().find(quote).unwrap();
    let range = ByteRange::from(start..start + quote.len());
    let block = chapter
        .revision()
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.start <= range.start && block.byte_range.end >= range.end)
        .unwrap();
    let mut source = chapter
        .revision()
        .source_ref(chapter.chapter().document_id, block);
    source.byte_range = range;
    Anchor {
        anchor: SourceAnchor {
            source,
            quote: quote.into(),
            span_sha256: ContentHash::of(quote.as_bytes()),
        },
        visibility,
    }
}

fn records(project: &Project) -> (Plan, Run, AuthorDecision) {
    let fixture: Scenario = serde_json::from_str(SCENARIO).unwrap();
    let chapter = project.chapter(1).unwrap();
    let plan = Plan {
        schema_version: FormatVersion,
        id: Uuid::new_v4(),
        project_id: project.config().project_id,
        scope: Scope {
            source: RevisionBinding::new(chapter.chapter().document_id, chapter.revision()),
            target: Target::Scene {
                scene_id: chapter.revision().scenes[0].id,
            },
        },
        preset_sha256: None,
        stages: fixture
            .roles
            .iter()
            .map(|role| Stage {
                id: Uuid::new_v4(),
                purpose: Purpose::Specialist {
                    role: Binding {
                        id: role.role.clone(),
                        version: 1.try_into().unwrap(),
                        sha256: ContentHash::of(role.role.as_bytes()),
                    },
                    task: Task::ReviewScene,
                    permissions: [Permission::ReadAuthorizedScope, Permission::ReportFinding]
                        .into(),
                    required_context: [ContextSource::ExactScope].into(),
                },
                visibility: role.visibility,
                context_manifest_sha256: ContentHash::of(b"synthetic context manifest"),
                dependency_sha256: chapter.revision().sha256.clone(),
                request_sha256: ContentHash::of(
                    format!("synthetic request {}", role.role).as_bytes(),
                ),
                model: Model {
                    connection: "mock".into(),
                    model_id: "fixture".into(),
                    billing: Billing::Local,
                },
                estimate: ESTIMATE,
                reasoning_reserve: 0,
                max_attempts: NonZeroU8::new(2).unwrap(),
            })
            .collect(),
        limits: Limits {
            calls: 3,
            input_tokens: 180,
            output_tokens: 90,
            cost_micros: Some(0),
        },
        max_parallel: NonZeroU8::new(2).unwrap(),
        follows: None,
    };
    let run = Run {
        schema_version: FormatVersion,
        plan_sha256: plan.fingerprint().unwrap(),
        stages: fixture
            .roles
            .into_iter()
            .zip(&plan.stages)
            .map(|(role, stage)| StageRun {
                stage_id: stage.id,
                attempts: 1,
                outcome: Outcome::Completed {
                    result_sha256: ContentHash::of(role.summary.as_bytes()),
                    findings: vec![Finding {
                        id: role.finding_id,
                        kind: role.kind,
                        category: "dialogue_rhythm".into(),
                        severity: Severity::Advisory,
                        summary: role.summary,
                        rationale: role.rationale,
                        visibility: role.visibility,
                        evidence: vec![anchor(&chapter, &role.quote, role.visibility)],
                        relies_on: None,
                    }],
                },
            })
            .collect(),
    };
    let Outcome::Completed { findings, .. } = &run.stages[0].outcome else {
        unreachable!()
    };
    let decision = AuthorDecision {
        schema_version: FormatVersion,
        plan_sha256: run.plan_sha256.clone(),
        stage_id: plan.stages[0].id,
        finding_id: findings[0].id,
        finding_sha256: findings[0].fingerprint().unwrap(),
        disposition: fixture.disposition,
        actor: "synthetic author".into(),
        reason: Some(fixture.reason),
        source: None,
        proposal: None,
    };
    (plan, run, decision)
}

fn round_trip<T: DeserializeOwned + Serialize>(record: &T) -> T {
    let bytes = serde_json::to_vec(record).unwrap();
    let decoded = serde_json::from_slice::<T>(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), bytes);
    let mut unsupported = serde_json::from_slice::<Value>(&bytes).unwrap();
    unsupported["schema_version"] = json!(2);
    assert!(serde_json::from_value::<T>(unsupported).is_err());
    decoded
}

#[test]
fn portable_records_preserve_dissent_and_project_only_findings_at_the_exact_reader_scope() {
    let (dir, project) = project();
    let path = dir.path().join("Book/manuscript/01-the-committee.md");
    let original = fs::read(&path).unwrap();
    let (plan, run, decision) = records(&project);
    let plan = round_trip(&plan);
    let run = round_trip(&run);
    let decision = round_trip(&decision);
    let checked = run.validate(&plan, &project).unwrap();
    let reader = checked
        .reader_findings(plan.project_id, &plan.scope)
        .collect::<Vec<_>>();
    assert_eq!(reader.len(), 2);
    assert!(reader[0].summary.starts_with("Consider shortening"));
    assert!(reader[1].summary.starts_with("Keep the pause"));
    assert_eq!(reader[0].evidence[0].anchor, reader[1].evidence[0].anchor);
    assert!(
        !serde_json::to_string(&reader)
            .unwrap()
            .contains("missing page")
    );
    let other = Scope {
        source: plan.scope.source.clone(),
        target: Target::Chapter,
    };
    assert_eq!(checked.reader_findings(plan.project_id, &other).count(), 0);
    assert_eq!(
        checked.reader_findings(Uuid::new_v4(), &plan.scope).count(),
        0
    );
    assert_eq!(decision.disposition, Disposition::Intentional);
    checked.check_decision(&project, &decision).unwrap();
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn invalid_provenance_cannot_be_projected_or_used_as_a_decision() {
    let (_dir, project) = project();
    let (plan, run, decision) = records(&project);
    let chapter = project.chapter(1).unwrap();
    let late = anchor(&chapter, "missing page", Visibility::ReaderAtScope);
    let wire = serde_json::to_value(&run).unwrap();
    for (field, value) in [
        ("/anchor/quote", json!("said Anais")),
        ("/anchor/span_sha256", json!(ContentHash::of(b"wrong span"))),
        ("/visibility", json!("author_only")),
        ("/anchor", serde_json::to_value(late.anchor).unwrap()),
    ] {
        let mut modified = wire.clone();
        *modified["stages"][0]["outcome"]["findings"][0]["evidence"][0]
            .pointer_mut(field)
            .unwrap() = value;
        let modified: Run = serde_json::from_value(modified).unwrap();
        assert!(
            matches!(modified.validate(&plan, &project), Err(Error::Finding(_))),
            "{field}"
        );
    }
    let mut shifted = wire.clone();
    let range = &mut shifted["stages"][0]["outcome"]["findings"][0]["evidence"][0]["anchor"]["source"]
        ["byte_range"];
    range["end"] = json!(range["end"].as_u64().unwrap() - 2);
    let shifted: Run = serde_json::from_value(shifted).unwrap();
    assert!(matches!(
        shifted.validate(&plan, &project),
        Err(Error::Finding(_))
    ));

    let mut public = wire.clone();
    public["stages"][2]["outcome"]["findings"][0]["visibility"] = json!("reader_at_scope");
    let public: Run = serde_json::from_value(public).unwrap();
    assert!(matches!(
        public.validate(&plan, &project),
        Err(Error::Finding(_))
    ));

    let mut changed = wire;
    changed["stages"][0]["outcome"]["findings"][0]["rationale"] = json!("Different advice");
    let changed: Run = serde_json::from_value(changed).unwrap();
    let checked = changed.validate(&plan, &project).unwrap();
    assert!(matches!(
        checked.check_decision(&project, &decision),
        Err(Error::Disposition)
    ));
}

#[test]
fn byte_identical_successor_keeps_history_and_carries_findings_for_decisions() {
    let (_dir, project) = project();
    let (plan, run, decision) = records(&project);
    let chapter = project.chapter(1).unwrap();
    let changed = project
        .edit_scene_layout(
            1,
            chapter.revision().id,
            SceneLayoutEdit::SplitBefore(chapter.revision().scenes[0].blocks[2].id),
        )
        .unwrap();
    assert_eq!(changed.revision_sha256, chapter.revision().sha256);
    assert_ne!(changed.revision_id, chapter.revision().id);
    let checked = run.validate(&plan, &project).unwrap();
    assert_eq!(
        checked
            .reader_findings(plan.project_id, &plan.scope)
            .count(),
        2
    );
    assert!(matches!(
        plan.require_current(&project),
        Err(Error::Historical)
    ));
    // New execution needs the current revision, but the cited blocks carry
    // over unchanged, so the author can still decide on the finding.
    let reconciled = checked.reconcile(&project).unwrap();
    assert!(matches!(
        reconciled.findings.get(&decision.finding_id),
        Some(Carried::Moved { .. })
    ));
    checked.check_decision(&project, &decision).unwrap();
}

#[test]
fn invalid_plans_fail_before_opening_a_shared_budget() {
    let (_dir, project) = project();
    let (plan, run, _) = records(&project);
    let plan_wire = serde_json::to_value(&plan).unwrap();
    for (pointer, value) in [
        ("/limits/input_tokens", json!(179)),
        ("/limits/calls", json!(2)),
        ("/max_parallel", json!(4)),
        ("/stages/0/max_attempts", json!(9)),
        ("/stages/0/reasoning_reserve", json!(30)),
        ("/stages/0/purpose/task", json!("review_chapter")),
        ("/stages/0/purpose/permissions", json!(["report_finding"])),
        ("/stages/0/id", json!(plan.stages[1].id)),
        (
            "/stages/0/purpose/role/id",
            plan_wire["stages"][1]["purpose"]["role"]["id"].clone(),
        ),
    ] {
        let mut modified = plan_wire.clone();
        *modified.pointer_mut(pointer).unwrap() = value;
        let modified: Plan = serde_json::from_value(modified).unwrap();
        assert!(
            matches!(modified.fingerprint(), Err(Error::Plan(_))),
            "{pointer}"
        );
    }
    let mut changed: Plan = serde_json::from_value(plan_wire).unwrap();
    changed.stages[0].model.model_id = "other-model".into();
    assert!(matches!(
        changed.open_budget(&project, &run.plan_sha256),
        Err(Error::Approval)
    ));
    assert!(matches!(run.validate(&changed, &project), Err(Error::Run)));
}

#[test]
fn plan_validates_selection_bounds_and_reserves_private_synthesis_explicitly() {
    let (_dir, project) = project();
    let (mut plan, mut run, _) = records(&project);
    let chapter = project.chapter(1).unwrap();
    let scene = &chapter.revision().scenes[0];
    let quote = anchor(&chapter, "said Anaïs", Visibility::ReaderAtScope);
    plan.scope.target = Target::Selection {
        scene_id: scene.id,
        range: quote.anchor.source.byte_range,
    };
    for stage in &mut plan.stages {
        let Purpose::Specialist { task, .. } = &mut stage.purpose else {
            unreachable!()
        };
        *task = Task::ReviewSelection;
    }
    let last = plan.stages.last_mut().unwrap();
    last.purpose = Purpose::Synthesis;
    last.visibility = Visibility::ReaderAtScope;
    assert!(matches!(plan.fingerprint(), Err(Error::Plan(_))));
    plan.stages.last_mut().unwrap().visibility = Visibility::AuthorOnly;
    plan.limits.output_tokens -= 1;
    assert!(matches!(plan.fingerprint(), Err(Error::Plan(_))));
    plan.limits.output_tokens += 1;
    run.plan_sha256 = plan.fingerprint().unwrap();
    let result = run.stages.last_mut().unwrap();
    result.outcome = Outcome::Pending;
    result.attempts = 0;
    plan.require_current(&project).unwrap();
    assert_eq!(
        run.validate(&plan, &project)
            .unwrap()
            .reader_findings(plan.project_id, &plan.scope)
            .count(),
        2
    );

    plan.scope.target = Target::Selection {
        scene_id: scene.id,
        range: ByteRange {
            start: scene.byte_range.start,
            end: scene.byte_range.end + 1,
        },
    };
    run.plan_sha256 = plan.fingerprint().unwrap();
    assert!(matches!(plan.require_current(&project), Err(Error::Scope)));
    assert!(matches!(run.validate(&plan, &project), Err(Error::Scope)));
}

fn attempt(stage: &Stage, number: u8) -> AttemptId {
    AttemptId {
        run_id: stage.id,
        number,
    }
}

#[test]
fn completed_stage_requires_the_matching_receipt_and_retries_share_the_ceiling() {
    let (dir, project) = project();
    let (mut plan, mut run, _) = records(&project);
    plan.stages.truncate(2);
    run.stages.truncate(2);
    plan.limits = Limits {
        calls: 3,
        input_tokens: 120,
        output_tokens: 60,
        cost_micros: Some(0),
    };
    run.plan_sha256 = plan.fingerprint().unwrap();
    let first = &plan.stages[0];
    let second = &plan.stages[1];
    let first_id = attempt(first, 1);
    let second_id = attempt(second, 1);
    run.stages[1].outcome = Outcome::Interrupted;
    {
        let budget = plan.open_budget(&project, &run.plan_sha256).unwrap();
        for (stage, id) in [(first, first_id), (second, second_id)] {
            budget
                .hold(id, &stage.request_sha256, stage.estimate)
                .unwrap();
            budget.start(id, &stage.request_sha256).unwrap();
        }
        assert!(run.check_budget(&plan, &budget).is_err());
    }
    let reopened = Project::open(&dir.path().join("Book")).unwrap();
    let budget = plan.open_budget(&reopened, &run.plan_sha256).unwrap();
    assert_eq!(
        budget.status().unwrap().unresolved,
        vec![first_id, second_id]
    );
    let retry = attempt(second, 2);
    assert!(matches!(
        budget.hold(retry, &second.request_sha256, second.estimate),
        Err(ProjectError::DispatchBudget(BudgetError::Exhausted))
    ));
    let observed = Observed {
        input_tokens: Some(20),
        output_tokens: Some(8),
        cost_micros: Some(0),
    };
    reopened
        .record_provider_attempt(
            first.id,
            1,
            &json!({
                "id": first.id, "attempt": 1,
                "request_sha256": first.request_sha256,
                "state": "finished",
                "dispatch_budget": ReceiptLink { budget_id: plan.id, observed },
            }),
            true,
        )
        .unwrap();
    run.check_budget(&plan, &budget).unwrap();
    assert_eq!(budget.status().unwrap().unresolved, vec![second_id]);
    assert_eq!(budget.status().unwrap().input_tokens, 80);

    let other = reopened
        .open_dispatch_budget(Uuid::new_v4(), run.plan_sha256.clone(), plan.limits)
        .unwrap();
    assert!(matches!(run.check_budget(&plan, &other), Err(Error::Run)));
}
