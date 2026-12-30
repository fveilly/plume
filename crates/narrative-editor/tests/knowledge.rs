use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{Editor, Error};
use narrative_project::{
    Project, RevisionBinding, SceneLayoutEdit,
    canon::Authority,
    knowledge::{Disposition, Provenance, Records, ReviewStatus, SupportBasis, ValueType},
};
use serde_json::{Value, json};
use std::fs;

const SUPPORT: &str = "Camille reçut le registre bleu.";
const USAGE: &str = "🌊 Sans le registre";

fn request(editor: &Editor, command: Value) -> Result<Value, Error> {
    editor.knowledge(serde_json::from_value(command).unwrap())
}

#[test]
fn desktop_fact_inspector_links_exact_saved_text_and_separates_candidate_review() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let manuscript = temp.path().join("register.md");
    let text = include_str!("../../../fixtures/knowledge/the-tide-register.md")
        .replace("\r\n", "\n")
        .replace("Sans le registre", USAGE)
        .replace('\n', "\r\n");
    let text = format!("\u{feff}{text}");
    fs::write(&manuscript, &text).unwrap();
    let project = Project::open(&root).unwrap();
    project.import(&manuscript).unwrap();
    let entity = temp.path().join("camille.md");
    fs::write(
        &entity,
        "+++\nschema_version = 1\nkind = \"character\"\nname = \"Camille\"\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&entity, None).unwrap();
    let subject = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id;
    let mut records: Records = serde_json::from_str(include_str!(
        "../../../fixtures/knowledge/portable-records.json"
    ))
    .unwrap();
    let mut property = records.properties.into_iter().nth(1).unwrap();
    property.subject_id = subject;
    property.value_type = ValueType::Text;
    let id = property.id;
    let mut assertion = records
        .assertions
        .into_iter()
        .find(|record| record.property_id == id)
        .unwrap();
    assertion.authority = Authority::Draft;
    assertion.review_status = ReviewStatus::Pending;
    assertion.value = narrative_project::knowledge::Value::Text {
        text: "registre bleu".into(),
    };
    assertion.supports[0].basis = SupportBasis::Candidate;
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let saved = RevisionBinding::new(chapter.chapter().document_id, revision);
    let start = text.find(SUPPORT).unwrap();
    let end = start + SUPPORT.len();
    let scene = &revision.scenes[1];
    let block = scene
        .blocks
        .iter()
        .find(|block| block.byte_range.start <= start && end <= block.byte_range.end)
        .unwrap();
    let mut source = revision.source_ref(saved.document_id, block);
    source.byte_range = ByteRange { start, end };
    let Provenance::Text { anchor } = &mut assertion.supports[0].provenance else {
        panic!("fixture support has text");
    };
    anchor.source = source;
    anchor.quote = SUPPORT.into();
    anchor.span_sha256 = ContentHash::of(SUPPORT.as_bytes());
    let assertion_ref = assertion.reference().unwrap();
    records.project_id = project.config().project_id;
    records.properties = vec![property];
    records.assertions = vec![assertion];
    records.usages.clear();
    let expected = project.save_knowledge_draft(None, &records).unwrap();
    let binding = records
        .assertion_review_binding(assertion_ref.revision.id)
        .unwrap();
    project
        .review_knowledge(&binding, Disposition::Approved, "Fixture author")
        .unwrap();

    let listing = request(&editor, json!({"operation":"list", "query":"CAMILLE"})).unwrap();
    assert_eq!(listing["facts"][0]["id"], json!(id));
    let detail = || request(&editor, json!({"operation":"fact", "property_id": id})).unwrap();
    let fact = detail();
    assert_eq!(fact["references"]["hits"][0]["quote"], SUPPORT);
    assert_eq!(fact["assertions"][0]["approved"], true);
    assert_eq!(
        fact["references"]["hits"][0]["source"]["byte_range"],
        json!({"start": start, "end":end})
    );

    let usage_start = text.find(USAGE).unwrap();
    let scene_offset = text[scene.byte_range.start..usage_start]
        .replace("\r\n", "\n")
        .encode_utf16()
        .count();
    let passage = json!({"operation": "passage", "saved": saved, "scene_id": scene.id,
        "selection_utf16": {"start": scene_offset, "end": scene_offset + USAGE.encode_utf16().count()}});
    let selected = request(&editor, passage.clone()).unwrap();
    assert_eq!(selected["anchor"]["quote"], USAGE);
    assert_eq!(
        selected["anchor"]["source"]["byte_range"],
        json!({"start": usage_start, "end":usage_start + USAGE.len()})
    );
    assert_eq!(selected["references"]["hits"], json!([]));
    let stage = json!({"operation":"add_usage", "expected": expected, "property_id": id, "assertion": assertion_ref,
        "target": selected["anchor"], "relation": "depends_on", "rationale": "The register unlocks the room.", "reader_visible": false});
    let manual = request(&editor, stage.clone()).unwrap();
    assert!(request(&editor, stage).is_err());
    let reverse = request(&editor, passage.clone()).unwrap();
    assert_eq!(reverse["references"]["hits"][0]["id"], manual["id"]);
    assert_eq!(reverse["references"]["hits"][0]["property_id"], json!(id));
    assert_eq!(reverse["references"]["hits"][0]["review_status"], "pending");
    request(&editor, json!({"operation":"review_usage", "binding": detail()["review_bindings"][0], "disposition":"approved"})).unwrap();
    assert_eq!(
        request(&editor, passage.clone()).unwrap()["references"]["hits"][0]["review_status"],
        "accepted"
    );
    assert_eq!(
        fs::read(root.join("manuscript/register.md")).unwrap(),
        text.as_bytes()
    );

    let correct = |value: &str| {
        let fact = detail();
        request(
            &editor,
            json!({"operation": "correct_fact", "expected": fact["expected"],
                "assertion": fact["assertions"][0]["assertion"],
                "value": {"kind": "text", "text": value}, "note": "It was never blue."}),
        )
    };
    assert!(correct("registre bleu").is_err());
    correct("registre rouge").unwrap();
    let fact = detail();
    let [shown] = fact["assertions"].as_array().unwrap().as_slice() else {
        panic!("a correction shows beside the approved value");
    };
    assert_eq!(shown["value"]["text"], "registre bleu");
    assert_eq!(shown["approved"], true);
    assert_eq!(shown["proposal"]["value"]["text"], "registre rouge");
    assert_eq!(shown["proposal"]["note"], "It was never blue.");
    // Its evidence and use stay listed while the correction waits.
    let hits = fact["references"]["hits"].as_array().unwrap();
    assert!(hits.iter().any(|hit| hit["quote"] == SUPPORT));
    assert!(hits.iter().any(|hit| hit["quote"] == USAGE));
    let options = editor
        .change_impact(serde_json::from_value(json!({"operation": "options"})).unwrap())
        .unwrap();
    let options = serde_json::to_value(options).unwrap();
    assert_eq!(
        options["candidates"][0]["title"],
        "Camille · custody · registre-bleu"
    );
    assert_eq!(options["candidates"][0]["changes"], json!(["fact"]));
    let decide = |disposition: &str| {
        let binding = &detail()["assertions"][0]["proposal"]["binding"];
        request(
            &editor,
            json!({"operation": "review_correction", "binding": binding, "disposition": disposition}),
        )
    };
    assert!(decide("withdrawn").is_err());
    decide("approved").unwrap();
    let fact = detail();
    assert_eq!(fact["assertions"][0]["value"]["text"], "registre rouge");
    assert!(fact["assertions"][0].get("proposal").is_none());
    // The evidence and the known use still name the earlier register.
    let quotes: Vec<_> = fact["outdated"]
        .as_array()
        .unwrap()
        .iter()
        .map(|passage| passage["quote"].as_str().unwrap())
        .collect();
    assert_eq!(quotes.len(), 2);
    assert!(quotes.contains(&SUPPORT) && quotes.contains(&USAGE));
    let listing = request(&editor, json!({"operation":"list", "query":"camille"})).unwrap();
    assert_eq!(listing["facts"][0]["outdated"], 2);
    let records = project.load_knowledge().unwrap().unwrap().records;
    let corrected = records.assertions.last().unwrap().revision_id;
    project
        .review_knowledge(
            &records.assertion_review_binding(corrected).unwrap(),
            Disposition::Withdrawn,
            "author",
        )
        .unwrap();
    let fact = detail();
    assert_eq!(fact["assertions"][0]["value"]["text"], "registre bleu");
    assert_eq!(fact["outdated"], json!([]));

    project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(scene.blocks[1].id),
        )
        .unwrap();
    assert!(matches!(
        request(&editor, passage),
        Err(Error::KnowledgeSelection)
    ));
    assert!(
        detail()["references"]["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
