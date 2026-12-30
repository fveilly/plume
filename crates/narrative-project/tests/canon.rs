use narrative_core::ContentHash;
use narrative_project::{
    Error, Project,
    canon::{Audience, CanonError, CanonQuery, CanonStatus},
};
use serde_json::json;
use std::fs;

#[test]
fn precedence_requires_an_exact_approved_event_and_preserves_superseded_versions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
    let manuscript = temp.path().join("chapter.md");
    let original = "The bell rings.\r\n\r\nEarlier, the ferry leaves.\r\n";
    fs::write(&manuscript, original).unwrap();
    project.import(&manuscript).unwrap();
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let scene = project.canon_scene(1, 1).unwrap();
    let source = revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    let event = |name, tick| {
        json!({"schema_version": 1,
            "entry": {"kind": "event", "state": "occurred", "title": name},
            "authority": "manuscript", "story_time": {"kind": "exact", "tick": tick},
            "visibility": {"kind": "disclosed", "reader_from": scene}, "evidence": [source],
        })
    };
    let file = temp.path().join("event.json");
    let original_event = format!("\u{feff}{}\r\n", event("The bell rings", 10));
    fs::write(&file, &original_event).unwrap();
    let bell = project.propose_canon(&file, None, "Author").unwrap();
    assert_eq!(bell.json, original_event);
    let bell = project
        .review_canon(bell.id, &bell.revision, "Author", true)
        .unwrap();
    let mut departure = event("The ferry leaves", 12);
    departure["dependencies"] = json!([{"relation": "precedes", "target": {
        "kind": "record", "record_id": bell.id, "revision": bell.revision,
    }, "evidence": source}]);
    let mut invalid_reference = departure.clone();
    invalid_reference["dependencies"][0]["target"]["revision"]["sha256"] =
        json!(ContentHash::of(b"wrong revision"));
    fs::write(&file, invalid_reference.to_string()).unwrap();
    assert!(matches!(
        project.propose_canon(&file, None, "Author"),
        Err(Error::Canon(CanonError::StaleReference))
    ));

    fs::write(&file, departure.to_string()).unwrap();
    let impossible = project.propose_canon(&file, None, "Author").unwrap();
    assert!(matches!(
        project.review_canon(impossible.id, &impossible.revision, "Author", true),
        Err(Error::Canon(CanonError::Conflict))
    ));
    let receipt = project
        .audit_canon(impossible.id, &impossible.revision)
        .unwrap();
    let audit = project
        .restricted_canon_audit(&receipt.audit_sha256)
        .unwrap();
    assert_eq!(
        serde_json::to_value(audit).unwrap()["findings"][0]["kind"],
        "invalid_precedence"
    );
    project
        .review_canon(impossible.id, &impossible.revision, "Author", false)
        .unwrap();

    departure["story_time"]["tick"] = json!(8);
    fs::write(&file, departure.to_string()).unwrap();
    let valid = project.propose_canon(&file, None, "Author").unwrap();
    project
        .review_canon(valid.id, &valid.revision, "Author", true)
        .unwrap();
    let query = |project: &Project| {
        project
            .query_canon(CanonQuery {
                audience: Audience::Reader,
                at: scene.clone(),
                during: None,
                limit: 10,
            })
            .unwrap()
    };
    assert_eq!(query(&project).records.len(), 2);

    fs::write(&file, &original_event).unwrap();
    let replacement = project
        .propose_canon(&file, Some((bell.id, bell.revision.clone())), "Author")
        .unwrap();
    assert_ne!(replacement.revision.id, bell.revision.id);
    assert_eq!(replacement.revision.sha256, bell.revision.sha256);
    assert_eq!(query(&project).records.len(), 2);
    project
        .review_canon(bell.id, &replacement.revision, "Author", true)
        .unwrap();
    let reopened = Project::open(&root).unwrap();
    let current = query(&reopened);
    assert_eq!(current.records.len(), 1);
    assert!(current.unresolved_visible_references);
    assert_eq!(current.records[0].revision, replacement.revision);
    let old = reopened
        .canon_record(bell.id, Some(bell.revision.id))
        .unwrap();
    assert_eq!(old.status, CanonStatus::Superseded);
    assert_eq!(old.json, original_event);
    assert_eq!(reopened.chapter(1).unwrap().source(), original);
}
