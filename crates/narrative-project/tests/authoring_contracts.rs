use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    PatchEdit, PatchProposal,
    authoring::{
        Action, ArtifactRef, AuthoringRequest, AuthoringSession, DraftContent, DraftProposal,
        EditTarget, GenerationCheckpoint, GenerationPlan, GenerationStrategy, GenerationTarget,
        RangeOperation, RangePatch, RangePatchOperation, StageProgress,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const REFINEMENT: &str = include_str!("../../../fixtures/authoring/range-refinement.json");
const GENERATION: &str = include_str!("../../../fixtures/authoring/direct-generation.json");

#[derive(Deserialize)]
struct RefinementFixture {
    saved_text: String,
    working_text: String,
    selection_utf16: ByteRange,
    caret_utf16: usize,
    caret_byte: usize,
    split_surrogate_utf16: usize,
    session: AuthoringSession,
    first: CandidateFixture,
    refined: CandidateFixture,
    expected_text: String,
}

#[derive(Deserialize)]
struct CandidateFixture {
    patch: RangePatch,
    proposal: DraftProposal,
}

#[derive(Deserialize)]
struct GenerationFixture {
    manifest: String,
    execution_plan: String,
    partial_text: String,
    draft_text: String,
    request: AuthoringRequest,
    plan: GenerationPlan,
    incomplete: GenerationCheckpoint,
    completed: GenerationCheckpoint,
    proposal: DraftProposal,
}

fn serialized_hash(record: &impl Serialize) -> ContentHash {
    ContentHash::of(&serde_json::to_vec(record).unwrap())
}

fn assert_reference(reference: &ArtifactRef, proposal: &DraftProposal) {
    assert_eq!(reference.id, proposal.id);
    assert_eq!(reference.sha256, serialized_hash(proposal));
}

#[test]
fn refinement_pins_unicode_selection_and_caret_to_the_unsaved_snapshot() {
    let fixture: RefinementFixture = serde_json::from_str(REFINEMENT).unwrap();
    let session = &fixture.session;
    let scope = session.request.edit_scope.as_ref().unwrap();
    let EditTarget::Ranges { base, ranges } = &scope.target else {
        panic!("expected a range scope");
    };
    let working = &fixture.working_text;
    assert_eq!(session.request.action, Action::Rewrite);
    assert!(session.request.read_scope.scenes.is_empty());
    assert_eq!(
        base.saved.sha256,
        ContentHash::of(fixture.saved_text.as_bytes())
    );
    assert_eq!(
        base.working.as_ref().unwrap().sha256,
        ContentHash::of(working.as_bytes())
    );
    assert_ne!(base.saved.sha256, base.working.as_ref().unwrap().sha256);

    let range = ranges[0].byte_range;
    assert_eq!(range.slice(working), Some("attend"));
    let visible_prefix_units = |end: usize| {
        working[..end]
            .strip_prefix('\u{feff}')
            .unwrap()
            .replace("\r\n", "\n")
            .encode_utf16()
            .count()
    };
    assert_eq!(
        visible_prefix_units(range.start),
        fixture.selection_utf16.start
    );
    assert_eq!(visible_prefix_units(range.end), fixture.selection_utf16.end);
    assert_eq!(
        visible_prefix_units(fixture.caret_byte),
        fixture.caret_utf16
    );
    assert!(working[fixture.caret_byte..].starts_with('«'));
    let moon = working.find('🌕').unwrap();
    assert_eq!(
        visible_prefix_units(moon) + 1,
        fixture.split_surrogate_utf16
    );
    assert_eq!(
        visible_prefix_units(moon + '🌕'.len_utf8()),
        fixture.split_surrogate_utf16 + 1
    );

    for candidate in [&fixture.first, &fixture.refined] {
        assert_eq!(&candidate.patch.base, base);
        assert_eq!(candidate.patch.scope_id, scope.id);
        assert_eq!(candidate.proposal.scope_id, scope.id);
        assert_eq!(candidate.proposal.session_id, session.id);
        let DraftContent::RangePatch { sha256 } = &candidate.proposal.content else {
            panic!("expected a range proposal");
        };
        assert_eq!(*sha256, serialized_hash(&candidate.patch));
        let [
            RangePatchOperation::Range(RangeOperation::ReplaceRange {
                range_id,
                byte_range,
                expected_before_hash,
                left_anchor,
                right_anchor,
                text,
            }),
        ] = candidate.patch.operations.as_slice()
        else {
            panic!("expected one replacement");
        };
        assert_eq!(*range_id, ranges[0].id);
        assert_eq!(*byte_range, range);
        assert_eq!(*expected_before_hash, ContentHash::of(b"attend"));
        assert_eq!(left_anchor.byte_range.end, range.start);
        assert_eq!(right_anchor.byte_range.start, range.end);
        for anchor in [left_anchor, right_anchor] {
            assert_eq!(
                anchor.sha256,
                ContentHash::of(anchor.byte_range.slice(working).unwrap().as_bytes())
            );
        }
        if candidate.proposal.id == fixture.refined.proposal.id {
            let expected = format!(
                "{}{}{}",
                &working[..range.start],
                text,
                &working[range.end..]
            );
            assert_eq!(expected, fixture.expected_text);
        }
    }

    assert!(fixture.first.proposal.parents.is_empty());
    assert_reference(
        &fixture.refined.proposal.parents[0],
        &fixture.first.proposal,
    );
    assert_reference(
        session.turns[1].base.as_ref().unwrap(),
        &fixture.first.proposal,
    );
    assert_reference(
        session.active_candidate.as_ref().unwrap(),
        &fixture.refined.proposal,
    );
    assert!(session.working_revision.is_none());
    assert!(session.reviews.is_empty());
    let reopened: AuthoringSession =
        serde_json::from_slice(&serde_json::to_vec(session).unwrap()).unwrap();
    assert_eq!(
        reopened.effective_constraints,
        session.effective_constraints
    );
    assert_eq!(reopened.active_candidate, session.active_candidate);
}

#[test]
fn direct_generation_records_partial_and_complete_candidates_separately() {
    let fixture: GenerationFixture = serde_json::from_str(GENERATION).unwrap();
    let scope = fixture.request.edit_scope.as_ref().unwrap();
    let EditTarget::NewChapter {
        document_id,
        after_document_id,
        expected_manifest_sha256,
        file_name,
    } = &scope.target
    else {
        panic!("expected explicit chapter creation");
    };
    assert_eq!(fixture.request.action, Action::Generate);
    assert!(after_document_id.is_none());
    assert_eq!(file_name, "Le feu du quai.md");
    assert_eq!(
        *expected_manifest_sha256,
        ContentHash::of(fixture.manifest.as_bytes())
    );
    assert_eq!(fixture.plan.strategy, GenerationStrategy::Direct);
    assert_eq!(fixture.plan.scope_id, scope.id);
    assert_eq!(fixture.proposal.scope_id, scope.id);
    assert_eq!(fixture.plan.session_id, fixture.proposal.session_id);
    assert_eq!(
        fixture.plan.brief.sha256,
        ContentHash::of(fixture.request.instruction.as_bytes())
    );
    assert_eq!(
        fixture.plan.execution_plan_sha256,
        ContentHash::of(fixture.execution_plan.as_bytes())
    );
    let DraftContent::CreateChapter { markdown_sha256 } = &fixture.proposal.content else {
        panic!("expected a staged chapter");
    };
    assert_eq!(
        *markdown_sha256,
        ContentHash::of(fixture.draft_text.as_bytes())
    );

    for checkpoint in [&fixture.incomplete, &fixture.completed] {
        assert_eq!(checkpoint.plan.id, fixture.plan.id);
        assert_eq!(checkpoint.plan.sha256, serialized_hash(&fixture.plan));
        assert!(
            matches!(checkpoint.stages[0].target, GenerationTarget::Chapter { document_id: id } if id == *document_id)
        );
    }
    let StageProgress::Incomplete {
        partial_sha256: Some(partial),
    } = &fixture.incomplete.stages[0].progress
    else {
        panic!("expected an incomplete preview");
    };
    assert_eq!(*partial, ContentHash::of(fixture.partial_text.as_bytes()));
    assert_ne!(partial, markdown_sha256);
    let prior = fixture.completed.previous.as_ref().unwrap();
    assert_eq!(prior.id, fixture.incomplete.id);
    assert_eq!(prior.sha256, serialized_hash(&fixture.incomplete));
    let StageProgress::Completed {
        candidate,
        actual_words,
        accepted_revision: None,
        ..
    } = &fixture.completed.stages[0].progress
    else {
        panic!("expected a complete, unaccepted candidate");
    };
    assert_reference(candidate, &fixture.proposal);
    assert_eq!(
        *actual_words as usize,
        fixture.draft_text.split_whitespace().count()
    );
    assert!(
        fixture
            .completed
            .usage_run_ids
            .contains(&fixture.proposal.run_id)
    );

    let mut untrusted = serde_json::to_value(fixture.proposal).unwrap();
    untrusted["content"]["file_name"] = json!("model-chosen.md");
    assert!(serde_json::from_value::<DraftProposal>(untrusted).is_err());
}

#[test]
fn wire_contract_requires_known_versions_and_keeps_v1_block_operations() {
    let fixture: Value = serde_json::from_str(REFINEMENT).unwrap();
    let mut patch = fixture["first"]["patch"].clone();
    let mut session = fixture["session"].clone();
    session["schema_version"] = json!(2);
    assert!(serde_json::from_value::<AuthoringSession>(session).is_err());
    patch["schema_version"] = json!(1);
    assert!(serde_json::from_value::<RangePatch>(patch.clone()).is_err());
    patch["schema_version"] = json!(2);
    let mut hash_only = patch.clone();
    hash_only["base"]["saved"]
        .as_object_mut()
        .unwrap()
        .remove("revision_id");
    assert!(serde_json::from_value::<RangePatch>(hash_only).is_err());

    let block = json!({
        "op": "replace_block",
        "block_id": fixture["session"]["request"]["edit_scope"]["target"]["ranges"][0]["start_block_id"],
        "expected_before_hash": ContentHash::of(b"old block"),
        "text": "new block"
    });
    let legacy: PatchProposal = serde_json::from_value(json!({
        "schema_version": 1,
        "base_revision_id": patch["base"]["saved"]["revision_id"],
        "base_revision": patch["base"]["saved"]["sha256"],
        "operations": [block]
    }))
    .unwrap();
    assert!(matches!(
        &legacy.operations[0],
        PatchEdit::ReplaceBlock { .. }
    ));
    patch["operations"] = json!([block]);
    let v2: RangePatch = serde_json::from_value(patch).unwrap();
    assert!(matches!(
        &v2.operations[0],
        RangePatchOperation::Legacy(PatchEdit::ReplaceBlock { .. })
    ));
}
