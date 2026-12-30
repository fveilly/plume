use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{
    FrozenChapter, Project, ReferenceState, SceneLayoutEdit,
    canon::{Authority, StoryTime, Visibility},
    knowledge::{
        Attribution, Branch, ContractError, Discovery, EpistemicStatus, LiteraryRelation, Modality,
        Precision, Provenance, Records, ReviewStatus, SourceAnchor, StoryScope, SupportRelation,
        SupportState, Value,
    },
};
use serde_json::{Value as Json, json};
use std::fs;

const SOURCE: &str = include_str!("../../../fixtures/knowledge/the-tide-register.md");
const RECORDS: &str = include_str!("../../../fixtures/knowledge/portable-records.json");

fn records() -> Records {
    serde_json::from_str(RECORDS).unwrap()
}

fn json_records() -> Json {
    serde_json::from_str(RECORDS).unwrap()
}

fn validate(json: Json) -> Result<(), ContractError> {
    serde_json::from_value::<Records>(json).unwrap().validate()
}

#[test]
fn portable_records_round_trip_and_keep_literary_usage_separate_from_evidence() {
    let records = records();
    records.validate().unwrap();
    assert_eq!(serde_json::to_value(&records).unwrap(), json_records());
    let anchors = records
        .assertions
        .iter()
        .flat_map(|assertion| &assertion.supports)
        .filter_map(|support| match &support.provenance {
            Provenance::Text { anchor } => Some(anchor),
            Provenance::Manual { .. } => None,
        })
        .chain(records.usages.iter().map(|usage| &usage.target));
    for anchor in anchors {
        assert_eq!(
            anchor.source.revision_sha256,
            ContentHash::of(SOURCE.as_bytes())
        );
        assert_eq!(
            anchor.source.byte_range.slice(SOURCE),
            Some(anchor.quote.as_str())
        );
    }

    let first = &records.assertions[0];
    assert_eq!(first.modality, Modality::Estimate);
    assert!(
        matches!(first.value, Value::Quantity { ref amount, precision: Precision::Approximate, .. } if amount == "14")
    );
    assert!(matches!(first.story_scope, StoryScope::ObservedAt { .. }));
    let belief = &records.assertions[2];
    assert_eq!(belief.property_id, first.property_id);
    assert_ne!(belief.id, first.id);
    assert!(matches!(
        belief.epistemic_status,
        EpistemicStatus::Belief { holder: Some(_) }
    ));
    assert!(matches!(
        belief.attribution,
        Attribution::Character { speaker: Some(_) }
    ));
    assert_eq!(belief.authority, Authority::Manuscript);
    assert_eq!(belief.review_status, ReviewStatus::Pending);
    assert_eq!(
        records.assertions[3].story_scope,
        StoryScope::During {
            time: StoryTime::Exact { tick: 30 }
        }
    );
    let secret = &records.assertions[4];
    assert_eq!(
        secret.story_scope,
        StoryScope::During {
            time: StoryTime::Approximate {
                earliest: 8,
                latest: 12
            }
        }
    );
    assert!(matches!(secret.visibility, Visibility::AuthorOnly));
    assert!(matches!(
        secret.supports[0].provenance,
        Provenance::Manual { .. }
    ));
    let known = &records.usages[0];
    assert_eq!(
        known.assertion,
        Some(records.assertions[3].reference().unwrap())
    );
    assert_eq!(known.relation, LiteraryRelation::DependsOn);
    assert!(matches!(known.discovery, Discovery::Manual));
    assert_eq!(known.review_status, ReviewStatus::Accepted);
    let candidate = &records.usages[1];
    assert!(matches!(candidate.discovery, Discovery::SemanticCandidate));
    assert!(matches!(candidate.branch, Branch::Alternative { .. }));
    assert!(matches!(candidate.visibility, Visibility::AuthorOnly));
    assert_eq!(candidate.review_status, ReviewStatus::Pending);
}

#[test]
fn withdrawing_support_preserves_assertion_history_and_review_status() {
    let mut records = records();
    let original = &records.assertions[0];
    let original_pin = original.reference().unwrap();
    let revised = &records.assertions[1];
    assert_eq!(revised.previous, Some(original_pin.clone()));
    assert_eq!(original.id, revised.id);
    assert_ne!(original.revision_id, revised.revision_id);
    assert_eq!(revised.supports[0].state, SupportState::Withdrawn);
    assert_eq!(revised.supports[1].id, original.supports[1].id);
    assert!(revised.has_active_support());
    assert_eq!(original.supports[0].state, SupportState::Active);

    records.assertions[1].supports[1].state = SupportState::Withdrawn;
    records.usages[0].property_id = records.assertions[0].property_id;
    records.usages[0].assertion = Some(original_pin.clone());
    records.validate().unwrap();
    assert!(!records.assertions[1].has_active_support());
    assert_eq!(records.assertions[1].review_status, ReviewStatus::Accepted);
    assert_eq!(records.assertions[0].reference().unwrap(), original_pin);
    assert_eq!(records.usages[0].assertion, Some(original_pin));

    let remaining_link = &mut records.assertions[1].supports[1];
    remaining_link.state = SupportState::Active;
    remaining_link.relation = SupportRelation::Contradicts;
    records.validate().unwrap();
    assert!(!records.assertions[1].has_active_support());
}

#[test]
fn unknown_values_and_precise_decimals_preserve_their_wire_meanings() {
    for kind in ["unknown", "not_applicable", "unbounded", "not_yet_observed"] {
        let value: Value = serde_json::from_value(json!({"kind":kind})).unwrap();
        assert_eq!(serde_json::to_value(value).unwrap(), json!({"kind":kind}));
    }
    let mut records = records();
    let amount = "0.10000000000000000000000000001";
    records.assertions[1].value = Value::Quantity {
        amount: amount.to_owned(),
        unit: "year".to_owned(),
        precision: Precision::Exact,
    };
    records.assertions[1].qualification = Some("En cas de marée haute".to_owned());
    records.validate().unwrap();
    let encoded = serde_json::to_value(&records).unwrap();
    assert_eq!(encoded["assertions"][1]["value"]["amount"], amount);
    assert_eq!(
        encoded["assertions"][1]["qualification"],
        "En cas de marée haute"
    );

    let mut data = json_records();
    data["assertions"][0]["value"] = json!({"kind":"boolean","value":false});
    assert!(matches!(
        validate(data),
        Err(ContractError::Invalid("assertion value for its property"))
    ));
    let mut data = json_records();
    data["assertions"][0]["value"]["amount"] = json!("14.3.2");
    assert!(matches!(
        validate(data),
        Err(ContractError::Invalid("assertion value for its property"))
    ));
}

#[test]
fn identities_scopes_and_pins_fail_closed() {
    let mut data = json_records();
    data["schema_version"] = json!(2);
    assert!(serde_json::from_value::<Records>(data).is_err());
    for relation in ["mentions", "used_in_prompt"] {
        let mut data = json_records();
        data["usages"][0]["relation"] = json!(relation);
        assert!(serde_json::from_value::<Records>(data).is_err());
    }

    let mut data = json_records();
    data["properties"][1]["argument_key"] = Json::Null;
    assert!(matches!(
        validate(data),
        Err(ContractError::Invalid("property argument key"))
    ));
    let mut data = json_records();
    data["properties"][1] = data["properties"][0].clone();
    assert!(matches!(
        validate(data),
        Err(ContractError::Duplicate("property"))
    ));
    let mut data = json_records();
    data["assertions"][2]["supports"][0]["id"] = data["assertions"][0]["supports"][0]["id"].clone();
    assert!(matches!(
        validate(data),
        Err(ContractError::Duplicate("support identity"))
    ));
    let mut data = json_records();
    data["assertions"][1]["revision_number"] = json!(3);
    assert!(matches!(
        validate(data),
        Err(ContractError::InvalidHistory(_))
    ));
    let mut data = json_records();
    data["assertions"][4]["story_scope"]["time"]["latest"] = json!(7);
    assert!(matches!(
        validate(data),
        Err(ContractError::Invalid("story scope or branch"))
    ));
    let mut data = json_records();
    data["usages"][0]["target"]["span_sha256"] = json!(ContentHash::of(b"other span"));
    assert!(matches!(
        validate(data),
        Err(ContractError::Invalid("literary usage"))
    ));
    let mut data = json_records();
    data["usages"][0]["property_id"] = data["properties"][0]["id"].clone();
    assert!(matches!(
        validate(data),
        Err(ContractError::InvalidAssertionPin(_))
    ));
    let mut data = json_records();
    data["usages"][0]["assertion"]["revision"]["sha256"] =
        json!(ContentHash::of(b"other revision"));
    assert!(matches!(
        validate(data),
        Err(ContractError::InvalidAssertionPin(_))
    ));
}

#[test]
fn omitted_visibility_is_author_only_and_omitted_review_stays_pending() {
    let mut data = json_records();
    let assertion = data["assertions"][4].as_object_mut().unwrap();
    assertion.remove("visibility");
    assertion.remove("review_status");
    let usage = data["usages"][1].as_object_mut().unwrap();
    usage.remove("visibility");
    usage.remove("review_status");
    let records: Records = serde_json::from_value(data).unwrap();
    records.validate().unwrap();
    assert!(matches!(
        records.assertions[4].visibility,
        Visibility::AuthorOnly
    ));
    assert_eq!(records.assertions[4].review_status, ReviewStatus::Pending);
    assert!(matches!(
        records.usages[1].visibility,
        Visibility::AuthorOnly
    ));
    assert_eq!(records.usages[1].review_status, ReviewStatus::Pending);
}

#[test]
fn main_usage_cannot_point_to_alternative_assertions() {
    let mut records = records();
    let branch = records.usages[1].branch;
    records.assertions[3].branch = branch;
    records.usages[0].assertion = Some(records.assertions[3].reference().unwrap());
    assert!(matches!(
        records.validate(),
        Err(ContractError::Invalid("literary usage branch"))
    ));
    records.usages[0].branch = branch;
    records.validate().unwrap();

    records.assertions[3].branch = Branch::Main;
    records.usages[0].assertion = Some(records.assertions[3].reference().unwrap());
    records.validate().unwrap();
}

fn anchor(chapter: &FrozenChapter, quote: &str) -> SourceAnchor {
    let start = chapter.source().find(quote).unwrap();
    let range = ByteRange::from(start..start + quote.len());
    let revision = chapter.revision();
    let block = revision
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.start <= range.start && block.byte_range.end >= range.end)
        .unwrap();
    SourceAnchor {
        source: SourceRef {
            document_id: chapter.chapter().document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
            block_id: block.id,
            byte_range: range,
        },
        span_sha256: ContentHash::of(quote.as_bytes()),
        quote: quote.to_owned(),
    }
}

#[test]
fn exact_evidence_validates_utf8_crlf_and_historical_revision_identity() {
    let root = tempfile::tempdir().unwrap();
    let book_dir = root.path().join("Book");
    let project = Project::init(&book_dir, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
    let input = root.path().join("the-tide-register.md");
    let source = format!("\u{feff}{}", SOURCE.replace('\n', "\r\n"));
    fs::write(&input, &source).unwrap();
    project.import(&input).unwrap();
    let original = project.chapter(1).unwrap();
    assert_eq!(original.source().as_bytes(), source.as_bytes());
    assert_eq!(original.revision().scenes.len(), 3);

    let quote = "Camille paraissait avoir quatorze ans. 🌊";
    let evidence = anchor(&original, quote);
    let other = anchor(&original, "À vue d’œil, elle a quatorze ans");
    assert_eq!(
        evidence.manuscript_state(&project).unwrap(),
        ReferenceState::Current
    );
    assert_eq!(
        other.manuscript_state(&project).unwrap(),
        ReferenceState::Current
    );

    let mut forged = evidence.clone();
    forged.quote = quote.replace("Camille", "Louison");
    forged.span_sha256 = ContentHash::of(forged.quote.as_bytes());
    assert_eq!(
        forged.manuscript_state(&project).unwrap(),
        ReferenceState::Unresolved
    );
    let mut wrong_block = evidence.clone();
    wrong_block.source.block_id = other.source.block_id;
    assert_eq!(
        wrong_block.manuscript_state(&project).unwrap(),
        ReferenceState::Unresolved
    );
    let mut invalid_utf8 = other.clone();
    invalid_utf8.source.byte_range.start += 1;
    invalid_utf8.source.byte_range.end += 1;
    assert_eq!(
        invalid_utf8.manuscript_state(&project).unwrap(),
        ReferenceState::Unresolved
    );

    let split = project
        .edit_scene_layout(
            1,
            original.revision().id,
            SceneLayoutEdit::SplitBefore(other.source.block_id),
        )
        .unwrap();
    assert_eq!(split.revision_sha256, evidence.source.revision_sha256);
    assert_ne!(split.revision_id, evidence.source.revision_id);
    assert_eq!(
        evidence.manuscript_state(&project).unwrap(),
        ReferenceState::Stale
    );
    let current = project.chapter(1).unwrap();
    assert_eq!(
        anchor(&current, quote).manuscript_state(&project).unwrap(),
        ReferenceState::Current
    );
    assert_eq!(project.load_snapshot(original.revision()).unwrap(), source);
    assert_eq!(
        fs::read(book_dir.join("manuscript/the-tide-register.md")).unwrap(),
        source.as_bytes()
    );
}
