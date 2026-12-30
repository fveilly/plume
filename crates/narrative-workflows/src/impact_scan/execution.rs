use super::{Artifact, Error, Plan, Result, VERSION, Work, compile, current_preview};
use crate::{
    MAX_RESULT_BYTES,
    review::{ground_quote, json_body},
};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    Project,
    canon::Visibility,
    change_impact::{Classification, Node, ReviewStatus},
    knowledge::{
        Branch, Discovery, LiteraryRelation, LiteraryUsage, SourceAnchor, StoreError, StoryScope,
    },
};
use narrative_providers::{Attempt, ModelProvider, Outcome, Usage, run_attempts};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, future::Future, pin::pin};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub finished: usize,
    pub planned: usize,
    pub current_scene: Option<usize>,
    pub phase: Phase,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Reviewing,
    Saving,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Finished,
    Cancelled,
    Stale,
    ProviderFailed,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneState {
    Reviewed,
    InvalidResponse,
    ProviderFailed,
    Cancelled,
    Stale,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Finding {
    pub classification: Classification,
    pub change: Node,
    pub source: SourceRef,
    pub quote: String,
    pub concern: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SceneResult {
    pub scene_id: Uuid,
    pub scene_number: usize,
    pub status: SceneState,
    pub attempt_started: bool,
    pub rejected_findings: usize,
    pub findings: Vec<Finding>,
    pub usage: Option<Usage>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ScanResult {
    schema_version: u32,
    project_id: Uuid,
    pub run_id: Uuid,
    pub plan_sha256: ContentHash,
    pub change_sha256: ContentHash,
    pub status: Status,
    pub planned: usize,
    pub scenes: Vec<SceneResult>,
}

#[derive(Debug, Serialize)]
pub struct RunView {
    pub result_sha256: ContentHash,
    pub stale: bool,
    pub result: ScanResult,
    pub plan: Plan,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelReview {
    findings: Vec<ModelFinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelFinding {
    change: usize,
    block_id: Uuid,
    quote: String,
    concern: String,
}

pub async fn run(
    project: &Project,
    approval: &ContentHash,
    cancelled: impl Future<Output = ()>,
    progress: impl FnMut(Progress),
) -> Result<RunView> {
    let plan = load_plan(project, approval)?;
    let provider = plan.options.connection.config()?.connect()?;
    let provider = &provider;
    run_approved(
        project,
        approval,
        plan,
        cancelled,
        progress,
        |body| async move { provider.send(&body).await },
    )
    .await
}

fn load_plan(project: &Project, approval: &ContentHash) -> Result<Plan> {
    let plan = read_plan(project, approval)?;
    if plan.prompt_version != VERSION {
        return Err(Error::Artifact);
    }
    if plan.requests.is_empty() {
        return Err(Error::Empty);
    }
    Ok(plan)
}

fn read_plan(project: &Project, hash: &ContentHash) -> Result<Plan> {
    let Artifact::Plan(plan) = serde_json::from_slice(&project.load_impact_scan(hash)?)? else {
        return Err(Error::Artifact);
    };
    if plan.schema_version != SCHEMA_VERSION || plan.project_id != project.config().project_id {
        return Err(Error::Artifact);
    }
    Ok(plan)
}

async fn run_approved<F: Future<Output = Attempt>>(
    project: &Project,
    approval: &ContentHash,
    plan: Plan,
    cancelled: impl Future<Output = ()>,
    mut progress: impl FnMut(Progress),
    mut send: impl FnMut(Vec<u8>) -> F,
) -> Result<RunView> {
    progress(Progress {
        finished: 0,
        planned: plan.requests.len(),
        current_scene: None,
        phase: Phase::Preparing,
    });
    let config = plan.options.connection.config()?;
    let compiled = compile(project, plan.options.clone(), &config)?;
    if plan != compiled.plan {
        return Err(Error::PlanChanged);
    }
    let mut cancelled = pin!(cancelled);
    let mut result = ScanResult {
        schema_version: SCHEMA_VERSION,
        project_id: plan.project_id,
        run_id: Uuid::new_v4(),
        plan_sha256: approval.clone(),
        change_sha256: plan.options.change_sha256.clone(),
        status: Status::Finished,
        planned: plan.requests.len(),
        scenes: Vec::new(),
    };
    let mut update_progress = |finished, current_scene, phase| {
        progress(Progress {
            finished,
            planned: plan.requests.len(),
            current_scene,
            phase,
        })
    };
    for (index, (request, work)) in plan.requests.iter().zip(&compiled.work).enumerate() {
        match current_preview(project, &result.change_sha256) {
            Ok(_) => {}
            Err(Error::Stale) => {
                result.status = Status::Stale;
                break;
            }
            Err(error) => return Err(error),
        }
        update_progress(
            result.scenes.len(),
            Some(request.scene_number),
            Phase::Reviewing,
        );
        let mut attempt_started = false;
        let attempt = run_attempts(|| send(work.body.clone()), cancelled.as_mut(), |number, metadata| {
            attempt_started = true;
            let slot = (index * 3 + usize::from(number)) as u8;
            let receipt = serde_json::json!({"schema_version":SCHEMA_VERSION,"run_id":result.run_id,"task":"private_change_impact",
                "route":config.route(),"requested_model":config.model_id(),"approval_sha256":approval,"request_sha256":request.request_sha256,
                "scene_id":request.scene_id,"estimated_input_tokens":request.estimated_input_tokens,
                "state":if metadata.is_some() { "finished" } else { "started" },"result":metadata});
            project.record_provider_attempt(result.run_id, slot, &receipt, metadata.is_some())
        }).await?;
        let outcome = attempt.metadata.outcome;
        let mut scene = SceneResult {
            scene_id: request.scene_id,
            scene_number: request.scene_number,
            status: SceneState::Reviewed,
            attempt_started,
            rejected_findings: 0,
            findings: Vec::new(),
            usage: attempt.metadata.usage,
        };
        if outcome == Outcome::Cancelled {
            result.status = Status::Cancelled;
            scene.status = SceneState::Cancelled;
        } else if outcome != Outcome::Completed {
            result.status = Status::ProviderFailed;
            scene.status = SceneState::ProviderFailed;
        } else {
            match current_preview(project, &result.change_sha256) {
                Ok(_) => validate(
                    &mut scene,
                    work,
                    &compiled.changes,
                    attempt.output.as_deref().unwrap_or_default(),
                ),
                Err(Error::Stale) => {
                    result.status = Status::Stale;
                    scene.status = SceneState::Stale;
                }
                Err(error) => return Err(error),
            }
        }
        result.scenes.push(scene);
        if result.status != Status::Finished {
            break;
        }
    }
    update_progress(result.scenes.len(), None, Phase::Saving);
    // Keep an immutable partial receipt even when the run stops. Findings are never promoted to canon.
    let bytes = serde_json::to_vec(&Artifact::Result(result))?;
    let hash = project.store_impact_scan(&bytes)?;
    show(project, &hash)
}

pub fn show(project: &Project, hash: &ContentHash) -> Result<RunView> {
    let Artifact::Result(result) = serde_json::from_slice(&project.load_impact_scan(hash)?)? else {
        return Err(Error::Artifact);
    };
    if result.schema_version != SCHEMA_VERSION || result.project_id != project.config().project_id {
        return Err(Error::Artifact);
    }
    let plan = read_plan(project, &result.plan_sha256)?;
    if result.change_sha256 != plan.options.change_sha256 || result.planned != plan.requests.len() {
        return Err(Error::Artifact);
    }
    let stale = project.review_change_impact(&result.change_sha256)?.status == ReviewStatus::Stale;
    Ok(RunView {
        result_sha256: hash.clone(),
        stale,
        result,
        plan,
    })
}

/// What the author kept from a scan.
#[derive(Debug, Serialize)]
pub struct Kept {
    pub added: usize,
    /// Findings already recorded, or on a change other than a fact.
    pub skipped: usize,
}

/// Records a scan's findings on facts as possible uses, at the author's request. Each stays an
/// unreviewed semantic candidate until the author decides on it.
pub fn keep(project: &Project, hash: &ContentHash) -> Result<Kept> {
    let view = show(project, hash)?;
    if view.stale {
        return Err(Error::Stale);
    }
    let facts = project.approved_facts()?;
    let snapshot = project.load_knowledge()?.ok_or(Error::Stale)?;
    let mut records = snapshot.records;
    let mut kept = Kept {
        added: 0,
        skipped: 0,
    };
    for finding in view
        .result
        .scenes
        .into_iter()
        .flat_map(|scene| scene.findings)
    {
        let fact = match finding.change {
            Node::Fact(id) => facts.active(id),
            _ => None,
        };
        let Some(fact) = fact.filter(|fact| {
            !records.usages.iter().any(|usage| {
                usage.property_id == fact.property_id && usage.target.source == finding.source
            })
        }) else {
            kept.skipped += 1;
            continue;
        };
        records.usages.push(LiteraryUsage {
            id: Uuid::new_v4(),
            property_id: fact.property_id,
            assertion: Some(
                fact.reference()
                    .map_err(StoreError::from)
                    .map_err(narrative_project::Error::from)?,
            ),
            target: SourceAnchor {
                source: finding.source,
                span_sha256: ContentHash::of(finding.quote.as_bytes()),
                quote: finding.quote,
            },
            relation: LiteraryRelation::DependsOn,
            discovery: Discovery::SemanticCandidate,
            rationale: finding.concern,
            story_scope: StoryScope::Unknown,
            review_status: Default::default(),
            visibility: Visibility::AuthorOnly,
            branch: Branch::Main,
        });
        kept.added += 1;
    }
    if kept.added > 0 {
        project.save_knowledge_draft(Some(&snapshot.sha256), &records)?;
    }
    Ok(kept)
}

fn validate(scene: &mut SceneResult, work: &Work, changes: &[Node], text: &str) {
    let response: Option<ModelReview> = (text.len() <= MAX_RESULT_BYTES)
        .then(|| serde_json::from_str(json_body(text)).ok())
        .flatten();
    let Some(response) = response.filter(|response| response.findings.len() <= 8) else {
        scene.status = SceneState::InvalidResponse;
        return;
    };
    let mut seen = HashSet::new();
    for candidate in response.findings {
        let finding = (|| {
            let change = *changes.get(candidate.change.checked_sub(1)?)?;
            if candidate.concern.trim().is_empty()
                || candidate.concern.len() > 1024
                || candidate.quote.len() > 2048
            {
                return None;
            }
            let (block, text) = work
                .blocks
                .iter()
                .find(|(block, _)| block.block_id == candidate.block_id)?;
            let range = ground_quote(text, &candidate.quote).ok()?;
            if !seen.insert((change, candidate.block_id, range.start, range.end)) {
                return None;
            }
            let mut source = block.clone();
            source.byte_range =
                (block.byte_range.start + range.start..block.byte_range.start + range.end).into();
            Some(Finding {
                classification: Classification::PossibleImpact,
                change,
                source,
                quote: text[range].to_owned(),
                concern: candidate.concern,
            })
        })();
        if let Some(finding) = finding {
            scene.findings.push(finding);
        } else {
            scene.rejected_findings += 1;
        }
    }
    if scene.findings.is_empty() && scene.rejected_findings > 0 {
        scene.status = SceneState::InvalidResponse;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::impact_scan::{Connection, Options, SkipReason, prepare};
    use narrative_project::change_impact::{Limits, Mutation, Request};
    use serde_json::{Value, json};
    use std::{
        cell::Cell,
        fs,
        future::{pending, poll_fn},
        task::{Context, Poll, Waker},
    };

    const SOURCE: &str = "\u{feff}Maëlle attend.\r\nLa lampe reste éteinte.\r\n\r\n***\r\n\r\nUn bateau arrive.\r\n\r\n***\r\n\r\nLe jour se lève.\r\n";

    struct Fixture {
        scratch: tempfile::TempDir,
        project: Project,
        options: Options,
    }

    impl Fixture {
        fn new() -> Self {
            let scratch = tempfile::tempdir().unwrap();
            let project = Project::init(
                &scratch.path().join("Project"),
                "fr-FR".parse().unwrap(),
                "***".into(),
            )
            .unwrap();
            let source = scratch.path().join("book.md");
            fs::write(&source, SOURCE).unwrap();
            project.import(&source).unwrap();
            let unrelated = scratch.path().join("other.md");
            fs::write(&unrelated, "NEVER_INCLUDE_UNSCOPED_PROSE\n").unwrap();
            project.import(&unrelated).unwrap();
            let chapter = project.chapter(1).unwrap();
            let entity = scratch.path().join("entity.md");
            let original = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n";
            fs::write(&entity, original).unwrap();
            let draft = project.propose_entity(&entity, None).unwrap();
            let active = project
                .approve_entity_candidate(draft.id, &draft.revision)
                .unwrap();
            fs::write(&entity, original.replace("Maëlle", "Nora")).unwrap();
            let candidate = project
                .propose_entity(&entity, Some((active.id, active.revision)))
                .unwrap();
            let request = Request {
                schema_version: 1,
                candidates: vec![Mutation::Entity {
                    candidate_id: candidate.id,
                    revision: candidate.revision,
                }],
                scan_documents: None,
                limits: Limits::default(),
            };
            let change = project.preview_change_impact(request).unwrap();
            let options = Options {
                change_sha256: change.change_sha256,
                document_id: chapter.chapter().document_id,
                start_scene: 1,
                max_scenes: 3,
                input_budget: 16_000,
                connection: Connection {
                    endpoint: "http://127.0.0.1:11434".into(),
                    model: "synthetic-model".into(),
                    context_window: 8192,
                    max_output_tokens: 512,
                },
            };
            Self {
                scratch,
                project,
                options,
            }
        }
    }

    fn completed<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..16 {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
        }
        panic!("synthetic scan did not finish");
    }

    fn synthetic_reply(body: &[u8], quote: &str) -> Attempt {
        let wire: Value = serde_json::from_slice(body).unwrap();
        let payload: Value =
            serde_json::from_str(wire["messages"][1]["content"].as_str().unwrap()).unwrap();
        let selection: Value =
            serde_json::from_str(payload["evidence"][1]["text"].as_str().unwrap()).unwrap();
        let block = &selection["blocks"][0]["block_id"];
        let mut attempt = Attempt::new(Outcome::Completed);
        attempt.output = Some(json!({"findings":[
            {"change":1,"block_id":block,"quote":quote,"concern":"Possible indirect consequence."},
            {"change":9,"block_id":block,"quote":quote,"concern":"Unscoped change."},
            {"change":1,"block_id":block,"quote":"fabricated","concern":"Invented evidence."},
        ]}).to_string());
        attempt.metadata.usage = Some(Usage {
            total_tokens: Some(25),
            ..Usage::default()
        });
        attempt
    }

    #[test]
    fn freezes_exact_wire_scope_and_reports_context_and_total_budget_exclusions() {
        let fixture = Fixture::new();
        let project = &fixture.project;
        let options = fixture.options.clone();
        let compiled = compile(
            project,
            options.clone(),
            &options.connection.config().unwrap(),
        )
        .unwrap();
        assert_eq!(compiled.plan.requests.len(), 3);
        assert_eq!(compiled.plan.max_total_output_tokens, 1536);
        for (request, work) in compiled.plan.requests.iter().zip(&compiled.work) {
            assert_eq!(request.request_sha256, ContentHash::of(&work.body));
            assert_eq!(request.estimated_input_tokens, work.body.len());
            let text = std::str::from_utf8(&work.body).unwrap();
            assert!(!text.contains("NEVER_INCLUDE_UNSCOPED_PROSE"));
            assert_eq!(
                text.contains("Un bateau arrive."),
                request.scene_number == 2
            );
        }
        let mut limited = options;
        limited.input_budget = compiled.work[0].body.len();
        let view = prepare(project, limited.clone()).unwrap();
        assert_eq!(view.plan.requests.len(), 1);
        assert!(
            view.plan
                .skipped
                .iter()
                .all(|skip| skip.reason == SkipReason::TotalBudget)
        );
        assert_eq!(
            view.plan_sha256,
            prepare(project, limited.clone()).unwrap().plan_sha256
        );
        limited.connection.context_window = 641;
        let empty = prepare(project, limited).unwrap();
        assert!(empty.plan.requests.is_empty());
        assert!(
            empty
                .plan
                .skipped
                .iter()
                .all(|skip| skip.reason == SkipReason::ContextBudget)
        );
        assert!(matches!(
            load_plan(project, &empty.plan_sha256),
            Err(Error::Empty)
        ));
    }

    #[test]
    fn preserves_grounded_partial_results_and_stops_dispatching_when_cancelled() {
        let fixture = Fixture::new();
        let project = &fixture.project;
        let view = prepare(project, fixture.options).unwrap();
        let sent = Cell::new(0);
        let sent_ref = &sent;
        let result = completed(run_approved(
            project,
            &view.plan_sha256,
            view.plan,
            poll_fn(|_| {
                if sent.get() == 2 {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }),
            |_| (),
            |body| async move {
                sent_ref.set(sent_ref.get() + 1);
                if sent_ref.get() == 2 {
                    return pending().await;
                }
                synthetic_reply(&body, "Maëlle attend.\nLa lampe reste éteinte.")
            },
        ))
        .unwrap();
        assert_eq!(result.result.status, Status::Cancelled);
        assert_eq!(result.result.planned, 3);
        assert_eq!(sent.get(), 2);
        assert_eq!(result.result.scenes[1].status, SceneState::Cancelled);
        assert!(result.result.scenes[1].attempt_started);
        let first = &result.result.scenes[0];
        assert_eq!(first.rejected_findings, 2);
        assert_eq!(first.findings.len(), 1);
        assert_eq!(first.usage.as_ref().unwrap().total_tokens, Some(25));
        let finding = &first.findings[0];
        assert_eq!(finding.quote, "Maëlle attend.\r\nLa lampe reste éteinte.");
        assert_eq!(
            finding.source.byte_range.slice(SOURCE),
            Some(finding.quote.as_str())
        );
        assert_eq!(project.chapter(1).unwrap().source(), SOURCE);
        let saved = show(project, &result.result_sha256).unwrap();
        assert_eq!(saved.result.status, Status::Cancelled);
        let receipt = project
            .provider_attempt(result.result.run_id, 4)
            .unwrap()
            .unwrap();
        assert_eq!(receipt["result"]["outcome"], "cancelled");
        assert!(!receipt.to_string().contains("Maëlle"));
        assert!(
            project
                .provider_attempt(result.result.run_id, 7)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn rejects_changed_approval_before_dispatch_and_discards_a_late_result_after_edits() {
        let fixture = Fixture::new();
        let project = &fixture.project;
        let mut view = prepare(project, fixture.options.clone()).unwrap();
        view.plan.requests[0].request_sha256 = ContentHash::of(b"wrong wire");
        assert!(matches!(
            completed(run_approved(
                project,
                &view.plan_sha256,
                view.plan,
                pending(),
                |_| (),
                |_| async { panic!("must never dispatch") }
            )),
            Err(Error::PlanChanged)
        ));
        let view = prepare(project, fixture.options).unwrap();
        let changed = fixture.scratch.path().join("Project/manuscript/book.md");
        let result = completed(run_approved(
            project,
            &view.plan_sha256,
            view.plan,
            pending(),
            |_| (),
            |body| {
                fs::write(&changed, "External edit.\n").unwrap();
                std::future::ready(synthetic_reply(&body, "Maëlle attend."))
            },
        ))
        .unwrap();
        assert_eq!(result.result.status, Status::Stale);
        assert!(result.stale);
        assert_eq!(result.result.scenes.len(), 1);
        assert!(result.result.scenes[0].findings.is_empty());
    }

    #[test]
    fn findings_on_a_fact_are_kept_only_as_candidates_to_review() {
        let Fixture {
            project,
            mut options,
            scratch: _scratch,
        } = Fixture::new();
        let subject = project.catalog_entities(None).unwrap()[0].id;
        let (property, assertion, revision) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let records = serde_json::from_value(json!({
            "schema_version": 1, "project_id": project.config().project_id,
            "properties": [{"id": property, "subject_id": subject, "predicate": "holds_lamp",
                "argument_key": null, "value_type": "boolean", "cardinality": "single"}],
            "assertions": [{"id": assertion, "revision_id": revision, "revision_number": 1,
                "previous": null, "property_id": property, "value": {"kind": "boolean", "value": true},
                "modality": "as_stated", "polarity": "positive", "attribution": {"kind": "author"},
                "epistemic_status": {"kind": "assertion"}, "authority": "draft",
                "branch": {"kind": "main"}, "supports": [{"id": Uuid::new_v4(),
                    "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                    "attribution": {"kind": "author"},
                    "provenance": {"kind": "manual", "note": "Synthetic."}}]}],
            "usages": [],
        }))
        .unwrap();
        let saved = project.save_knowledge_draft(None, &records).unwrap();
        let binding = records.assertion_review_binding(revision).unwrap();
        project
            .review_knowledge(
                &binding,
                narrative_project::knowledge::Disposition::Approved,
                "Author",
            )
            .unwrap();
        let active = records.assertions[0].reference().unwrap();
        let candidate = project
            .propose_fact_correction(
                &saved,
                &active,
                serde_json::from_value(json!({"kind": "boolean", "value": false})).unwrap(),
                "Never hers.",
            )
            .unwrap();
        options.change_sha256 = project
            .preview_change_impact(
                serde_json::from_value(json!({"schema_version": 1, "candidates": [{"kind": "fact",
                    "assertion_id": assertion, "revision": candidate.revision}]}))
                .unwrap(),
            )
            .unwrap()
            .change_sha256;
        options.max_scenes = 1;
        let view = prepare(&project, options).unwrap();
        let result = completed(run_approved(
            &project,
            &view.plan_sha256,
            view.plan,
            pending(),
            |_| (),
            |body| {
                assert!(String::from_utf8_lossy(&body).contains("holds_lamp"));
                std::future::ready(synthetic_reply(&body, "La lampe reste éteinte."))
            },
        ))
        .unwrap();
        let kept = keep(&project, &result.result_sha256).unwrap();
        assert_eq!((kept.added, kept.skipped), (1, 0));
        let records = project.load_knowledge().unwrap().unwrap().records;
        let [usage] = &records.usages[..] else {
            panic!("one possible use");
        };
        assert_eq!(usage.discovery, Discovery::SemanticCandidate);
        assert_eq!(usage.assertion.as_ref(), Some(&active));
        assert_eq!(usage.target.quote, "La lampe reste éteinte.");
        assert!(project.knowledge_reviews().unwrap().len() == 1);
        // The preview was made without this link, so it no longer holds.
        assert!(matches!(
            keep(&project, &result.result_sha256),
            Err(Error::Stale)
        ));
    }
}
