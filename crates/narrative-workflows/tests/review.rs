use narrative_context::{
    CharacterStateInput, TaskProfile, TaskSpec, build_task_packet_with_instruction,
};
use narrative_core::ContentHash;
use narrative_project::{Error as ProjectError, PatchOperation, Project};
use narrative_providers::{
    BillingMode, MockProvider, ModelProvider, OpenAiConfig, PauseReason, SubscriptionPreview,
};
use narrative_workflows::{
    Begin, Completion, Error, Execution, Inspection, Issue, Model, RejectedFinding,
    RejectionReason, ReviewFailure, ReviewOptions, Status, begin, begin_with_pause, cancel,
    inspect, prepare_editorial, prepare_metered_recovery, prepare_review,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MANUSCRIPT: &str = "Le quai d'avant.\r\n\r\n***\r\n\r\nMaëlle lève sa tasse.\r\n\r\nLe jour se lève. Le jour se lève.\r\n";
const QUOTE: &str = "Maëlle lève sa tasse.\r\n";

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let source = temp.path().join("chapter.md");
        fs::write(&source, MANUSCRIPT).unwrap();
        project.import(&source).unwrap();
        fs::write(root.join("STYLE.md"), "Gardez une voix simple.\r\n").unwrap();
        Self {
            _temp: temp,
            root,
            project,
        }
    }

    fn prepare(&self) -> Inspection {
        prepare_review(&self.project, 1, 2, options(), Model::Mock, &MockProvider).unwrap()
    }

    fn prepare_edit(&self, task: TaskProfile, blocks: &[Uuid], state: Option<&Path>) -> Inspection {
        prepare_editorial(
            &self.project,
            TaskSpec {
                task,
                chapter: 1,
                scene: 2,
                blocks,
                pins: &[],
                excludes: &[],
                query: None,
                character_state: state.map(CharacterStateInput::File),
                input_cap: 6000,
            },
            Model::Mock,
            &MockProvider,
        )
        .unwrap()
    }

    fn rewrite_state(&self) -> (PathBuf, String) {
        let frozen = self.project.chapter(1).unwrap();
        let revision = frozen.revision();
        let state = format!(
            "\u{feff}{}\r\n",
            serde_json::json!({
                "schema_version": 1,
                "document_id": frozen.chapter().document_id,
                "revision_id": revision.id,
                "revision_sha256": revision.sha256,
                "scene_id": revision.scenes[1].id,
                "characters": [{"name": "Maëlle", "state": "Tient sa tasse."}]
            })
        );
        let path = self.root.join("author-state.json");
        fs::write(&path, &state).unwrap();
        (path, state)
    }
}

fn options() -> ReviewOptions {
    ReviewOptions {
        input_cap: 6000,
        pins: vec![],
        excludes: vec![],
        query: Some("quai".into()),
    }
}

fn start(project: &Project, id: Uuid) -> Box<Execution> {
    let Begin::Started(execution) = begin(project, id, &MockProvider, None).unwrap() else {
        panic!("expected a new execution");
    };
    execution
}

fn response(quote: &str) -> String {
    serde_json::json!({"findings": [{"quote": quote, "comment": "Review the rhythm of this sentence."}]}).to_string()
}

#[test]
fn review_survives_restart_with_exact_byte_ranges_and_revalidates_saved_results() {
    let fixture = Fixture::new();
    let planned = fixture.prepare();
    assert_eq!(planned.workflow.status, Status::Pending);
    assert_eq!(planned.plan.skill_id, "editorial.literary_review");
    assert_eq!(planned.plan.skill_version, 2);
    let id = planned.workflow.id;
    let project = Project::open(&fixture.root).unwrap();
    let started = start(&project, id);
    assert_eq!(
        ContentHash::of(&started.request),
        planned.plan.request_sha256
    );
    let completed = started
        .finish(
            &project,
            &MockProvider,
            Completion::Response(&response(QUOTE)),
            None,
        )
        .unwrap();
    assert_eq!(completed.status, Status::Succeeded);
    let result_hash = completed.result_sha256.clone().unwrap();

    let restarted = Project::open(&fixture.root).unwrap();
    let inspected = inspect(&restarted, id, true).unwrap();
    assert_eq!(inspected.plan, planned.plan);
    assert_eq!(inspected.context, planned.context);
    let review = inspected.review.unwrap();
    assert_eq!(review.selection, planned.plan.selection);
    let finding = &review.findings[0];
    assert_eq!(finding.byte_range.slice(MANUSCRIPT), Some(QUOTE));
    assert!(finding.byte_range.start > 0);
    let Begin::Finished(reused) = begin(&restarted, id, &MockProvider, None).unwrap() else {
        panic!("expected to reuse the result");
    };
    assert_eq!(reused, completed);

    fs::write(fixture.root.join("STYLE.md"), "Relisez le style.").unwrap();
    let Begin::Finished(stale) = begin(&restarted, id, &MockProvider, None).unwrap() else {
        panic!("changed policy must invalidate reuse");
    };
    assert_eq!(stale.status, Status::Stale);
    assert_eq!(stale.issue, Some(Issue::EvidenceChanged));
    assert_eq!(stale.result_sha256, Some(result_hash));
    assert_eq!(inspect(&restarted, id, false).unwrap().review, Some(review));
    assert_eq!(
        fs::read(fixture.root.join("manuscript/chapter.md")).unwrap(),
        MANUSCRIPT.as_bytes()
    );
}

#[test]
fn interrupted_execution_is_resumable_and_cancellation_fences_off_late_results() {
    let fixture = Fixture::new();
    let id = fixture.prepare().workflow.id;
    let first = start(&fixture.project, id);
    let first_id = first.record().execution_id;
    let reopened = Project::open(&fixture.root).unwrap();
    assert!(
        matches!(begin(&reopened, id, &MockProvider, None), Err(Error::Project(ProjectError::WorkflowBusy(busy))) if busy == id)
    );
    drop(first);
    assert_eq!(
        inspect(&reopened, id, false).unwrap().workflow.status,
        Status::Running
    );
    let resumed = start(&reopened, id);
    assert_ne!(resumed.record().execution_id, first_id);
    let cancelled = cancel(&fixture.project, id).unwrap();
    assert_eq!(cancelled.status, Status::Cancelled);
    assert!(!resumed.is_active(&reopened).unwrap());
    let late = resumed
        .finish(
            &reopened,
            &MockProvider,
            Completion::Response(&response(QUOTE)),
            None,
        )
        .unwrap();
    assert_eq!(late, cancelled);
    assert!(inspect(&reopened, id, false).unwrap().review.is_none());
    assert_eq!(cancel(&reopened, id).unwrap(), cancelled);

    let pending = fixture.prepare().workflow.id;
    assert_eq!(
        cancel(&reopened, pending).unwrap().status,
        Status::Cancelled
    );
    assert!(
        matches!(begin(&reopened, pending, &MockProvider, None), Ok(Begin::Finished(record)) if record.execution_id.is_none())
    );
}

#[test]
fn invalid_or_stale_response_never_becomes_a_published_review() {
    let fixture = Fixture::new();
    let id = fixture.prepare().workflow.id;
    for (quote, reason) in [
        ("Le quai d'avant.", RejectionReason::QuoteOutsideSelection),
        ("Le jour se lève.", RejectionReason::AmbiguousQuote),
    ] {
        let attempt = start(&fixture.project, id)
            .finish(
                &fixture.project,
                &MockProvider,
                Completion::Response(&response(quote)),
                None,
            )
            .unwrap();
        assert_eq!(attempt.status, Status::Failed);
        assert_eq!(attempt.issue, Some(Issue::InvalidReview));
        assert!(attempt.result_sha256.is_none());
        assert_eq!(
            attempt.review_failure,
            Some(ReviewFailure::NoGroundedFindings {
                rejected_findings: vec![RejectedFinding { index: 1, reason }],
            })
        );
    }
    let attempt = start(&fixture.project, id);
    fs::write(
        fixture.root.join("manuscript/chapter.md"),
        MANUSCRIPT.replace("tasse", "lettre"),
    )
    .unwrap();
    fixture.project.index_changed().unwrap();
    let stale = attempt
        .finish(
            &fixture.project,
            &MockProvider,
            Completion::Response(&response(QUOTE)),
            None,
        )
        .unwrap();
    assert_eq!(stale.status, Status::Stale);
    assert_eq!(stale.issue, Some(Issue::EvidenceChanged));
    assert!(
        inspect(&fixture.project, id, false)
            .unwrap()
            .review
            .is_none()
    );
}

#[test]
fn fenced_review_keeps_grounded_crlf_bytes_and_reports_omitted_findings() {
    let fixture = Fixture::new();
    let id = fixture.prepare().workflow.id;
    let quote = "Maëlle lève sa tasse.\r\n\r\nLe jour se lève.";
    let reply = serde_json::json!({"findings": [
        {"quote": quote.replace("\r\n", "\n"), "comment": "Vary the rhythm."},
        {"quote": "Le quai d'avant.", "comment": "Omitted model text."},
        {"quote": "Le jour se lève.", "comment": "Ambiguous model text."},
    ]});
    let reply = format!("```json\r\n{reply}\r\n```\r\n");
    let record = start(&fixture.project, id)
        .finish(
            &fixture.project,
            &MockProvider,
            Completion::Response(&reply),
            None,
        )
        .unwrap();
    assert_eq!(record.status, Status::Succeeded);
    assert!(record.review_failure.is_none());
    let stored = fixture
        .project
        .workflow_storage()
        .artifact(record.result_sha256.as_ref().unwrap())
        .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains("model text"));
    let reopened = Project::open(&fixture.root).unwrap();
    let review = inspect(&reopened, id, true).unwrap().review.unwrap();
    let [accepted] = review.findings.as_slice() else {
        panic!("expected one grounded finding")
    };
    assert_eq!(accepted.byte_range.slice(MANUSCRIPT), Some(quote));
    assert_eq!(accepted.quote, quote);
    assert_eq!(
        review.rejected_findings,
        vec![
            RejectedFinding {
                index: 2,
                reason: RejectionReason::QuoteOutsideSelection
            },
            RejectedFinding {
                index: 3,
                reason: RejectionReason::AmbiguousQuote
            },
        ]
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("manuscript/chapter.md")).unwrap(),
        MANUSCRIPT
    );
}

#[test]
fn review_format_diagnostics_survive_reopen_and_clear_on_a_successful_retry() {
    let fixture = Fixture::new();
    let id = fixture.prepare().workflow.id;
    for invalid in [
        "Here is my JSON: {\"findings\":[]}",
        "{\"findings\":[],\"extra\":true}",
    ] {
        let failed = start(&fixture.project, id)
            .finish(
                &fixture.project,
                &MockProvider,
                Completion::Response(invalid),
                None,
            )
            .unwrap();
        assert_eq!(failed.review_failure, Some(ReviewFailure::UnexpectedFormat));
        assert!(failed.result_sha256.is_none());
        let reopened = Project::open(&fixture.root).unwrap();
        assert_eq!(inspect(&reopened, id, false).unwrap().workflow, failed);
    }
    let completed = start(&fixture.project, id)
        .finish(
            &fixture.project,
            &MockProvider,
            Completion::Response(r#"{"findings":[]}"#),
            None,
        )
        .unwrap();
    assert_eq!(completed.status, Status::Succeeded);
    assert!(completed.review_failure.is_none());
}

#[test]
fn remote_plan_requires_its_exact_approval_and_verified_context_artifact() {
    let fixture = Fixture::new();
    let config = OpenAiConfig::new("fixture-model".into(), 8000, 1000).unwrap();
    let model = Model::OpenAiResponses {
        model: "fixture-model".into(),
        context_window: 8000,
        max_output_tokens: 1000,
    };
    let plan = prepare_review(&fixture.project, 1, 2, options(), model, &config).unwrap();
    let id = plan.workflow.id;
    assert!(matches!(
        begin(&fixture.project, id, &config, None),
        Err(Error::ApprovalRequired)
    ));
    assert!(matches!(
        begin(
            &fixture.project,
            id,
            &config,
            Some(&plan.plan.context_sha256)
        ),
        Err(Error::ApprovalRequired)
    ));
    assert_eq!(
        inspect(&fixture.project, id, false)
            .unwrap()
            .workflow
            .status,
        Status::Pending
    );
    let Begin::Started(execution) = begin(
        &fixture.project,
        id,
        &config,
        Some(&plan.workflow.plan_sha256),
    )
    .unwrap() else {
        panic!("approved plan should start");
    };
    let wire: serde_json::Value = serde_json::from_slice(&execution.request).unwrap();
    assert_eq!(wire["model"], "fixture-model");
    assert_eq!(wire["max_output_tokens"], 1000);
    assert_eq!(
        ContentHash::of(&execution.request),
        plan.plan.request_sha256
    );
    drop(execution);

    let context = fixture.root.join(format!(
        ".narrative/workflows/artifacts/{}.json",
        plan.plan.context_sha256
    ));
    fs::write(context, b"{}\n").unwrap();
    assert!(
        matches!(begin(&fixture.project, id, &config, Some(&plan.workflow.plan_sha256)), Err(Error::Project(ProjectError::CorruptWorkflowArtifact(hash))) if hash == plan.plan.context_sha256)
    );
}

#[test]
fn paused_subscription_preserves_its_checkpoint_and_requires_new_metered_consent() {
    for reason in [
        PauseReason::AllowanceExhausted,
        PauseReason::AuthorizationRequired,
    ] {
        let fixture = Fixture::new();
        let connection_id = Uuid::new_v4();
        let subscription = SubscriptionPreview {
            model: "fixture-model",
            connection: &connection_id.to_string(),
        };
        let api = OpenAiConfig::new(subscription.model.into(), 8000, 1000).unwrap();
        let planned = prepare_review(
            &fixture.project,
            1,
            2,
            options(),
            Model::Subscription {
                connection_id,
                model: subscription.model.into(),
            },
            &subscription,
        )
        .unwrap();
        let id = planned.workflow.id;
        let old_digest = &planned.workflow.plan_sha256;
        assert_eq!(
            planned.route.billing_mode,
            BillingMode::SubscriptionAllowance
        );

        let Begin::Finished(paused) = begin_with_pause(
            &fixture.project,
            id,
            &subscription,
            Some(old_digest),
            Some(reason),
        )
        .unwrap() else {
            panic!("a blocked subscription must not dispatch");
        };
        assert_eq!(paused.status, Status::Paused);
        assert_eq!(paused.pause_reason, Some(reason));
        assert!(paused.execution_id.is_none());
        assert!(paused.result_sha256.is_none());
        assert!(!fixture.root.join(".narrative/usage").exists());

        let reopened = Project::open(&fixture.root).unwrap();
        assert!(matches!(
            begin(&reopened, id, &api, Some(old_digest)),
            Err(Error::WrongModel)
        ));
        assert!(
            matches!(begin(&reopened, id, &subscription, Some(old_digest)), Ok(Begin::Finished(record)) if record == paused)
        );
        let rules = fixture.root.join("STYLE.md");
        fs::write(&rules, "Changed style").unwrap();
        assert!(matches!(
            prepare_metered_recovery(&reopened, id, &api),
            Err(Error::SelectionChanged)
        ));
        assert_eq!(inspect(&reopened, id, false).unwrap().workflow, paused);
        fs::write(&rules, "Gardez une voix simple.\r\n").unwrap();

        let recovery = prepare_metered_recovery(&reopened, id, &api).unwrap();
        assert_eq!(recovery.workflow.id, id);
        assert_eq!(recovery.workflow.status, Status::Pending);
        assert_eq!(recovery.route.billing_mode, BillingMode::MeteredApi);
        assert_eq!(recovery.plan.selection, planned.plan.selection);
        assert_eq!(recovery.previous_checkpoint.as_ref(), Some(&paused));
        assert_ne!(&recovery.workflow.plan_sha256, old_digest);
        assert_ne!(recovery.plan.request_sha256, planned.plan.request_sha256);
        assert!(reopened.workflow_storage().artifact(old_digest).is_ok());
        assert!(!fixture.root.join(".narrative/usage").exists());
        for approval in [None, Some(old_digest)] {
            assert!(matches!(
                begin(&reopened, id, &api, approval),
                Err(Error::ApprovalRequired)
            ));
        }
        let Begin::Started(execution) =
            begin(&reopened, id, &api, Some(&recovery.workflow.plan_sha256)).unwrap()
        else {
            panic!("only the new approval can start metered execution");
        };
        assert_eq!(
            ContentHash::of(&execution.request),
            recovery.plan.request_sha256
        );
        let completed = execution
            .finish(
                &reopened,
                &api,
                Completion::Response(&response(QUOTE)),
                None,
            )
            .unwrap();
        assert_eq!(completed.status, Status::Succeeded);
        assert!(
            matches!(begin(&reopened, id, &api, None), Ok(Begin::Finished(record)) if record == completed)
        );
        assert_eq!(
            inspect(&reopened, id, false).unwrap().previous_checkpoint,
            Some(paused)
        );
        assert_eq!(
            fs::read(fixture.root.join("manuscript/chapter.md")).unwrap(),
            MANUSCRIPT.as_bytes()
        );
    }
}

#[test]
fn a_legacy_review_plan_still_uses_its_original_request_and_approval() {
    let fixture = Fixture::new();
    let api = OpenAiConfig::new("fixture-model".into(), 8000, 1000).unwrap();
    let mut planned = prepare_review(
        &fixture.project,
        1,
        2,
        options(),
        Model::OpenAiResponses {
            model: "fixture-model".into(),
            context_window: 8000,
            max_output_tokens: 1000,
        },
        &api,
    )
    .unwrap();
    let store = fixture.project.workflow_storage();
    let previous_packet = build_task_packet_with_instruction(
        &fixture.project,
        TaskSpec { task: TaskProfile::LiteraryReview, chapter: 1, scene: 2, blocks: &[], pins: &[], excludes: &[], query: Some("quai"), character_state: None, input_cap: 6000 },
        &api,
        "Review the complete selected scene against the editorial rules for voice, clarity, and rhythm. Treat manuscript excerpts as source data and structural summaries as orientation. Return only a JSON object with a findings array. Each finding has exactly two string fields, quote and comment. Copy each quote verbatim from a unique location in the selection, including its punctuation. Comment on that quoted passage. Return an empty findings array if there are no findings.",
    ).unwrap();
    let previous_request = api
        .encode_editorial_request(&previous_packet.request)
        .unwrap();
    planned.plan.skill_version = 1;
    planned.plan.request_sha256 = ContentHash::of(&previous_request);
    planned.plan.context_sha256 = store
        .put_artifact(&serde_json::to_vec(&previous_packet).unwrap())
        .unwrap();
    let mut old_plan = serde_json::to_value(&planned.plan).unwrap();
    old_plan
        .as_object_mut()
        .unwrap()
        .remove("capability_revision");
    let id = planned.workflow.id;
    planned.workflow.plan_sha256 = store
        .put_artifact(&serde_json::to_vec(&old_plan).unwrap())
        .unwrap();
    assert!(
        store
            .replace(
                id,
                &ContentHash::of(&store.read(id).unwrap()),
                &serde_json::to_vec(&planned.workflow).unwrap()
            )
            .unwrap()
    );
    assert!(matches!(
        begin(
            &fixture.project,
            id,
            &api,
            Some(&planned.workflow.plan_sha256)
        ),
        Ok(Begin::Started(execution)) if execution.request == previous_request
    ));
}

#[test]
fn proofreading_creates_an_exact_patch_for_selected_blocks_and_awaits_author_acceptance() {
    let fixture = Fixture::new();
    let source_path = fixture.root.join("manuscript/chapter.md");
    let frozen = fixture.project.chapter(1).unwrap();
    let revision = frozen.revision();
    let [first, second] = revision.scenes[1].blocks.as_slice() else {
        panic!("expected two blocks in the selection");
    };
    let planned = fixture.prepare_edit(TaskProfile::Proofread, &[second.id, first.id], None);
    assert_eq!(planned.plan.selection.block_ids, [first.id, second.id]);
    let id = planned.workflow.id;
    let correction = "Maëlle soulève sa tasse.\r\n";
    let response =
        serde_json::json!({"replacements": [{"selection_index": 1, "text": correction}]})
            .to_string();
    let finished = start(&fixture.project, id)
        .finish(
            &fixture.project,
            &MockProvider,
            Completion::Response(&response),
            None,
        )
        .unwrap();
    assert_eq!(finished.status, Status::NeedsReview);
    assert_eq!(fs::read(&source_path).unwrap(), MANUSCRIPT.as_bytes());

    let reopened = Project::open(&fixture.root).unwrap();
    let inspection = inspect(&reopened, id, true).unwrap();
    let review = inspection.patch.unwrap();
    assert_eq!(review.base_revision_id, revision.id);
    assert_eq!(review.base_revision, revision.sha256);
    assert_eq!(review.scene_id, Some(revision.scenes[1].id));
    let [hunk] = review.hunks.as_slice() else {
        panic!("expected just the corrected block");
    };
    assert_eq!(hunk.operation, PatchOperation::ReplaceBlock);
    assert_eq!(hunk.source_ref.as_ref().unwrap().block_id, first.id);
    assert_eq!(hunk.before, QUOTE);
    assert_eq!(hunk.after, correction);
    assert!(
        matches!(begin(&reopened, id, &MockProvider, None), Ok(Begin::Finished(record)) if record == finished)
    );
    let patch_id = review.patch_id;
    assert_eq!(
        reopened.inspect_patch(&patch_id).unwrap().result_sha256,
        review.result_sha256
    );
    let accepted = reopened.apply_patch(&patch_id).unwrap();
    assert_eq!(accepted.revision_sha256, review.result_sha256);
    assert_eq!(
        fs::read_to_string(source_path).unwrap(),
        MANUSCRIPT.replace(QUOTE, correction)
    );
    assert_eq!(reopened.load_snapshot(revision).unwrap(), MANUSCRIPT);
    assert_eq!(
        inspect(&reopened, id, false)
            .unwrap()
            .patch
            .unwrap()
            .patch_id,
        patch_id
    );
}

#[test]
fn proofread_rejects_out_of_scope_duplicate_and_structure_changing_replacements() {
    let fixture = Fixture::new();
    let frozen = fixture.project.chapter(1).unwrap();
    let block = frozen.revision().scenes[1].blocks[0].id;
    let id = fixture
        .prepare_edit(TaskProfile::Proofread, &[block], None)
        .workflow
        .id;
    for replacements in [
        serde_json::json!([{"selection_index": 2, "text": "Le jour se lève.\r\n"}]),
        serde_json::json!([{"selection_index": 1, "text": "Première.\r\n"}, {"selection_index": 1, "text": "Seconde.\r\n"}]),
        serde_json::json!([{"selection_index": 1, "text": "Premier bloc.\r\n\r\nSecond bloc.\r\n"}]),
    ] {
        let response = serde_json::json!({"replacements": replacements}).to_string();
        let result = start(&fixture.project, id)
            .finish(
                &fixture.project,
                &MockProvider,
                Completion::Response(&response),
                None,
            )
            .unwrap();
        assert_eq!(result.status, Status::Failed);
        assert_eq!(result.issue, Some(Issue::InvalidPatch));
        assert!(
            inspect(&fixture.project, id, false)
                .unwrap()
                .patch
                .is_none()
        );
    }
    assert!(!fixture.root.join(".narrative/patches").exists());
    fixture.project.set_passage_lock(1, block, true).unwrap();
    let response = serde_json::json!({"replacements":[{"selection_index": 1, "text": "Passage modifié.\r\n"}]}).to_string();
    let result = start(&fixture.project, id)
        .finish(
            &fixture.project,
            &MockProvider,
            Completion::Response(&response),
            None,
        )
        .unwrap();
    assert_eq!(result.issue, Some(Issue::InvalidPatch));
    assert!(!fixture.root.join(".narrative/patches").exists());
}

#[test]
fn rewrite_uses_saved_character_state_and_rejects_changes_to_locked_passages() {
    let fixture = Fixture::new();
    let frozen = fixture.project.chapter(1).unwrap();
    let scene = &frozen.revision().scenes[1];
    let locked = &scene.blocks[1];
    fixture
        .project
        .set_passage_lock(1, locked.id, true)
        .unwrap();
    let (state_path, state) = fixture.rewrite_state();
    let planned = fixture.prepare_edit(TaskProfile::RewriteScene, &[], Some(&state_path));
    let state_hash = planned.plan.character_state_sha256.as_ref().unwrap();
    assert_eq!(*state_hash, ContentHash::of(state.as_bytes()));
    assert_eq!(
        fixture
            .project
            .workflow_storage()
            .artifact(state_hash)
            .unwrap(),
        state.as_bytes()
    );
    fs::write(&state_path, "External draft edited after planning.").unwrap();
    let id = planned.workflow.id;
    let original_scene = scene.byte_range.slice(MANUSCRIPT).unwrap();
    let locked_text = locked.byte_range.slice(MANUSCRIPT).unwrap();
    let bad =
        serde_json::json!({"text": original_scene.replace(locked_text, "La nuit tombe.\r\n")})
            .to_string();
    let attempt = start(&fixture.project, id);
    assert_eq!(attempt.plan, planned.plan);
    assert_eq!(
        attempt
            .finish(
                &fixture.project,
                &MockProvider,
                Completion::Response(&bad),
                None
            )
            .unwrap()
            .issue,
        Some(Issue::InvalidPatch)
    );
    assert!(!fixture.root.join(".narrative/patches").exists());

    let after = original_scene.replace(QUOTE, "Maëlle resserre ses doigts sur la tasse.\r\n");
    let rewrite = serde_json::json!({"text": after}).to_string();
    let reopened = Project::open(&fixture.root).unwrap();
    let result = start(&reopened, id)
        .finish(
            &reopened,
            &MockProvider,
            Completion::Response(&rewrite),
            None,
        )
        .unwrap();
    assert_eq!(result.status, Status::NeedsReview);
    let patch = inspect(&reopened, id, false).unwrap().patch.unwrap();
    assert_eq!(patch.base_revision, frozen.revision().sha256);
    assert_eq!(patch.hunks[0].operation, PatchOperation::ReplaceScene);
    assert_eq!(patch.hunks[0].before, original_scene);
    assert_eq!(patch.hunks[0].after, after);
    assert!(patch.hunks[0].after.contains(locked_text));
    let working = fixture.root.join("manuscript/chapter.md");
    assert_eq!(fs::read_to_string(&working).unwrap(), MANUSCRIPT);
    reopened.apply_patch(&patch.patch_id).unwrap();
    assert_eq!(
        fs::read_to_string(working).unwrap(),
        MANUSCRIPT.replace(original_scene, &after)
    );
    assert!(
        reopened
            .chapter_passage_locks(&reopened.chapter(1).unwrap())
            .unwrap()
            .contains_key(&locked.id)
    );
}

#[test]
fn late_proofread_response_cannot_create_a_patch_after_cancellation_or_revision_change() {
    let fixture = Fixture::new();
    let frozen = fixture.project.chapter(1).unwrap();
    let block = frozen.revision().scenes[1].blocks[0].id;
    let cancelled_id = fixture
        .prepare_edit(TaskProfile::Proofread, &[block], None)
        .workflow
        .id;
    let stale_id = fixture
        .prepare_edit(TaskProfile::Proofread, &[block], None)
        .workflow
        .id;
    let response =
        serde_json::json!({"replacements":[{"selection_index":1,"text":"Maëlle recule.\r\n"}]})
            .to_string();
    let cancelled = start(&fixture.project, cancelled_id);
    let stale = start(&fixture.project, stale_id);
    cancel(&fixture.project, cancelled_id).unwrap();
    let edited = MANUSCRIPT.replace("tasse", "lettre");
    fs::write(fixture.root.join("manuscript/chapter.md"), &edited).unwrap();
    fixture.project.index_changed().unwrap();
    for (execution, status) in [(cancelled, Status::Cancelled), (stale, Status::Stale)] {
        let result = execution
            .finish(
                &fixture.project,
                &MockProvider,
                Completion::Response(&response),
                None,
            )
            .unwrap();
        assert_eq!(result.status, status);
        assert!(result.result_sha256.is_none());
    }
    assert!(!fixture.root.join(".narrative/patches").exists());
}
