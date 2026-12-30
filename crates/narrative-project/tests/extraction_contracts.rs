use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    canon::{EntityRef, EventState, SceneRef, StoryTime, Visibility},
    extraction::{
        ArtifactRef, Attribution, Candidate, Category, ClaimValue, Coverage, CoverageIssueKind,
        Disposition, EntityLink, EpistemicStatus, Finding, Identity, Review, SourceOrigin,
        SourceStatus, UnitProgress, UnitResult,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const FIXTURE: &str = include_str!("../../../fixtures/extraction/watchkeepers.json");

#[derive(Deserialize)]
struct Fixture {
    snapshots: Vec<Snapshot>,
    catalog: Vec<CatalogFixture>,
    mention: Candidate,
    observation: Candidate,
    local_observations: Vec<Candidate>,
    event: Candidate,
    hypothesis: Candidate,
    reviews: Vec<Review>,
    results: Vec<UnitResult>,
    initial_coverage: Coverage,
    rechecked_coverage: Coverage,
}

#[derive(Deserialize)]
struct Snapshot {
    scene: SceneRef,
    text: String,
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
struct Block {
    id: Uuid,
    byte_range: ByteRange,
}

#[derive(Deserialize)]
struct CatalogFixture {
    entity: EntityRef,
    text: String,
}

fn assert_reference(reference: &ArtifactRef, id: Uuid, record: &impl Serialize) {
    assert_eq!(reference.id, id);
    assert_eq!(
        reference.sha256,
        ContentHash::of(&serde_json::to_vec(record).unwrap())
    );
}

#[test]
fn homonyms_attribution_and_uncertain_story_time_remain_explicit() {
    let fixture: Fixture = serde_json::from_str(FIXTURE).unwrap();
    let Finding::Mention {
        surface: Some(surface),
        identity: Identity::Ambiguous { possibilities },
    } = &fixture.mention.finding
    else {
        panic!("expected a mention with unresolved homonyms");
    };
    assert_eq!(surface, "Camille");
    assert_eq!(possibilities.len(), 2);
    for (possibility, expected) in possibilities.iter().zip(&fixture.catalog) {
        assert!(
            matches!(possibility, EntityLink::Catalog { entity } if entity == &expected.entity)
        );
        assert!(expected.text.contains("aliases = [\"Camille\"]"));
        assert_eq!(
            expected.entity.revision.sha256,
            ContentHash::of(expected.text.as_bytes())
        );
    }
    assert_ne!(
        fixture.catalog[0].entity.entity_id,
        fixture.catalog[1].entity.entity_id
    );
    assert_eq!(
        fixture.hypothesis.epistemic_status,
        EpistemicStatus::Hypothesis
    );
    assert!(matches!(&fixture.hypothesis.finding, Finding::Claim {
        subject: Identity::Ambiguous { possibilities: subjects },
        object: ClaimValue::Boolean { value: true },
        qualification: Some(qualification),
        ..
    } if subjects == possibilities && qualification == "peut-être"));
    assert!(matches!(
        fixture.hypothesis.supports[0].attribution,
        Attribution::Character {
            speaker: Identity::Unknown
        }
    ));
    assert_eq!(fixture.hypothesis.story_time, StoryTime::Unknown);
    assert_eq!(
        fixture.event.story_time,
        StoryTime::Approximate {
            earliest: 300,
            latest: 360
        }
    );
    assert_eq!(
        fixture.event.time_qualification.as_deref(),
        Some("vers cinq ou six heures")
    );
    assert_eq!(fixture.event.visibility, Visibility::Unknown);
    assert!(matches!(
        fixture.event.finding,
        Finding::Event {
            state: EventState::Uncertain,
            ..
        }
    ));

    let [deferred, rejected] = fixture.reviews.as_slice() else {
        panic!("expected a history of two author reviews");
    };
    for review in [deferred, rejected] {
        assert_reference(
            &review.candidate,
            fixture.hypothesis.id,
            &fixture.hypothesis,
        );
    }
    assert!(matches!(deferred.disposition, Disposition::Deferred));
    assert_reference(rejected.previous.as_ref().unwrap(), deferred.id, deferred);
    assert!(matches!(rejected.disposition, Disposition::Rejected));
}

#[test]
fn exact_supports_and_unit_coverage_survive_a_changed_scene_independently() {
    let fixture: Fixture = serde_json::from_str(FIXTURE).unwrap();
    let candidates = [
        &fixture.mention,
        &fixture.observation,
        &fixture.event,
        &fixture.hypothesis,
        &fixture.local_observations[0],
        &fixture.local_observations[1],
    ];
    let current = &fixture.rechecked_coverage.units;
    let mut observation_supports_current = 0;
    for candidate in candidates {
        assert!(!candidate.supports.is_empty());
        for support in &candidate.supports {
            let source = &support.source;
            let snapshot = fixture
                .snapshots
                .iter()
                .find(|snapshot| {
                    let revision = &snapshot.scene.source;
                    revision.document_id == source.document_id
                        && revision.revision_id == source.revision_id
                })
                .unwrap();
            assert_eq!(
                snapshot.scene.source.sha256,
                ContentHash::of(snapshot.text.as_bytes())
            );
            assert_eq!(source.revision_sha256, snapshot.scene.source.sha256);
            let block = snapshot
                .blocks
                .iter()
                .find(|block| block.id == source.block_id)
                .unwrap();
            let range = source.byte_range;
            assert!(range.start >= block.byte_range.start && range.end <= block.byte_range.end);
            let text = range.slice(&snapshot.text).unwrap();
            assert!(!text.is_empty());
            assert_eq!(support.span_sha256, ContentHash::of(text.as_bytes()));
            if candidate.id == fixture.observation.id
                && current.iter().any(|unit| unit.scene == snapshot.scene)
            {
                observation_supports_current += 1;
            }
        }
    }
    let supports = &fixture.observation.supports;
    assert_eq!(supports.len(), 2);
    assert_ne!(
        supports[0].source.document_id,
        supports[1].source.document_id
    );
    assert_eq!(observation_supports_current, 1);
    assert_eq!(fixture.observation.derived_from.len(), 2);
    for (index, local) in fixture.local_observations.iter().enumerate() {
        assert_reference(&fixture.observation.derived_from[index], local.id, local);
        assert_eq!(local.supports.len(), 1);
        assert_eq!(local.supports[0].source, supports[index].source);
        assert_eq!(local.supports[0].span_sha256, supports[index].span_sha256);
    }

    for (unit, result) in fixture.initial_coverage.units.iter().zip(&fixture.results) {
        let UnitProgress::Completed { artifact } = &unit.progress else {
            panic!("expected complete initial processing");
        };
        assert_reference(artifact, result.id, result);
        assert_eq!(result.unit_id, unit.id);
        assert_eq!(result.dependency_fingerprint, unit.dependency_fingerprint);
        assert!(matches!(unit.source_origin, SourceOrigin::Manuscript));
        assert!(matches!(unit.source_status, SourceStatus::Unknown));
        for reference in &result.candidates {
            let candidate = candidates
                .iter()
                .find(|candidate| candidate.id == reference.id)
                .unwrap();
            assert_reference(reference, candidate.id, *candidate);
            assert!(candidate.supports.iter().all(|support| {
                support.source.document_id == unit.scene.source.document_id
                    && support.source.revision_id == unit.scene.source.revision_id
                    && unit.blocks.contains(&support.source.block_id)
            }));
        }
    }
    assert_eq!(current.len(), 2);
    let UnitProgress::Stale {
        previous_artifact: Some(previous),
    } = &current[0].progress
    else {
        panic!("expected stale processing coverage for the changed scene");
    };
    assert_reference(previous, fixture.results[0].id, &fixture.results[0]);
    assert_ne!(
        current[0].dependency_fingerprint,
        fixture.results[0].dependency_fingerprint
    );
    assert_eq!(
        current[0].scene.scene_id,
        fixture.initial_coverage.units[0].scene.scene_id
    );
    assert!(
        matches!(&current[1].progress, UnitProgress::Completed { artifact } if artifact.id == fixture.results[1].id)
    );
    assert_eq!(
        fixture.initial_coverage.issues[0].kind,
        CoverageIssueKind::UnresolvedIdentity
    );
    assert_eq!(fixture.initial_coverage.pending_reviews.len(), 3);
    assert!(
        fixture
            .initial_coverage
            .requested_categories
            .contains(&Category::CharactersAndMentions)
    );
}

#[test]
fn candidate_records_cannot_encode_canon_authority_or_drop_revision_identity() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let original = &fixture["hypothesis"];
    for (field, value) in [
        ("authority", json!("decision")),
        ("review_status", json!("accepted")),
        ("schema_version", json!(2)),
    ] {
        let mut candidate = original.clone();
        candidate[field] = value;
        assert!(serde_json::from_value::<Candidate>(candidate).is_err());
    }

    let mut hash_only = original.clone();
    hash_only["supports"][0]["source"]
        .as_object_mut()
        .unwrap()
        .remove("revision_id");
    assert!(serde_json::from_value::<Candidate>(hash_only).is_err());

    let mut falsified_review = fixture["reviews"][0].clone();
    falsified_review["disposition"] = json!({"status": "accepted"});
    assert!(serde_json::from_value::<Review>(falsified_review).is_err());
}
