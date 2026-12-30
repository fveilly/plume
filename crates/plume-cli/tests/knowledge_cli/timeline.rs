use super::{Demo, SOURCE, draft_records, fs, json, write_json};
use crate::McpClient;
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Project,
    canon::{CanonRecord, SceneRef, Visibility},
    knowledge::{Disposition, EpistemicStatus, Provenance, SourceAnchor, StoryScope},
};
use serde_json::Value;
use uuid::Uuid;

const LATER: &str = "The bell rings by the quay.\r\n\r\nThe register stays blue.\r\n\r\n***\r\n\r\nYears earlier the boat left.\r\n\r\nSomeone wrote a second log.\r\n";

#[test]
fn timeline_and_state_keep_exact_observations_and_enforce_local_mcp_cutoffs() {
    let demo = Demo::new();
    for (name, text) in [("01-register.md", SOURCE), ("02-quay.md", LATER)] {
        let path = demo._directory.path().join(name);
        fs::write(&path, text).unwrap();
        demo.success(&["import", path.to_str().unwrap()]);
    }
    let mut records = draft_records(&demo);
    records.usages.clear();
    let project = Project::open(&demo.project).unwrap();
    let earlier = project.canon_scene(1, 2).unwrap();
    let quay = project.canon_scene(2, 1).unwrap();
    let flashback = project.canon_scene(2, 2).unwrap();
    let quay_source = source(&project, 2, 0, 0);
    let flash_source = source(&project, 2, 1, 0);
    let character = records.properties[0].subject_id;
    let entity = project.catalog_entity(character, None).unwrap();
    let participant = json!({"entity_id": character, "revision": entity.revision});
    let event = |name,
                 title,
                 time,
                 at: &SceneRef,
                 evidence: &SourceRef,
                 before: Option<&CanonRecord>| {
        let dependencies = before
            .map(|target| {
                json!({"relation": "precedes", "target": {
            "kind": "record", "record_id": target.id, "revision": target.revision,
        }, "evidence": evidence})
            })
            .into_iter()
            .collect::<Vec<_>>();
        let path = write_json(
            &demo,
            name,
            &json!({
                "schema_version": 1, "entry": {"kind":"event", "title":title, "state":"occurred", "participants":[participant]},
                "authority":"manuscript", "story_time":time,
                "visibility":{"kind":"disclosed", "reader_from":at}, "evidence":[evidence], "dependencies":dependencies,
            }),
        );
        let proposed = project
            .propose_canon(&path, None, "Fixture author")
            .unwrap();
        project
            .review_canon(proposed.id, &proposed.revision, "Fixture author", true)
            .unwrap()
    };
    let bell = event(
        "bell.json",
        "Bell at the quay",
        json!({"kind":"exact","tick":10}),
        &quay,
        &quay_source,
        None,
    );
    let boat = event(
        "boat.json",
        "PRIVATE_UNTIL_FLASHBACK",
        json!({"kind":"exact","tick":-3}),
        &flashback,
        &flash_source,
        Some(&bell),
    );
    let unknown = event(
        "unknown.json",
        "The second log",
        json!({"kind":"unknown"}),
        &flashback,
        &source(&project, 2, 1, 1),
        Some(&bell),
    );
    let scene_file = write_json(&demo, "quay-scene.json", &quay);
    let character_arg = character.to_string();
    let timeline = demo.json(&["knowledge", "events", "--character", &character_arg]);
    let events = timeline["events"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event["id"].clone())
            .collect::<Vec<_>>(),
        vec![json!(boat.id), json!(bell.id), json!(unknown.id)]
    );
    assert_eq!(events[0]["before"][0]["event_id"], json!(bell.id));
    assert_eq!(events[2]["time"]["kind"], "unknown");
    let (boat_id, bell_id) = (boat.id.to_string(), bell.id.to_string());
    let checked = demo.json(&["knowledge", "chronology", "--between", &boat_id, &bell_id]);
    assert_eq!(checked["checked_events"], 3);
    assert_eq!(checked["conflicts"], json!([]));
    assert_eq!(checked["complete"], true);
    assert_eq!(checked["placement"]["order"], "before");
    assert_eq!(checked["placement"]["at_most"], 13);
    assert_eq!(
        checked["windows"],
        json!([{"event_id": unknown.id, "earliest": null, "latest": 9, "estimated": false}])
    );

    let assertion = &mut records.assertions[0];
    assertion.story_scope = StoryScope::Timeless;
    assertion.epistemic_status = EpistemicStatus::Observation;
    assertion.visibility = Visibility::Disclosed {
        reader_from: Some(earlier.clone()),
        narrator_from: None,
        characters: Vec::new(),
    };
    let mut extra: narrative_project::knowledge::Support =
        serde_json::from_value(json!(assertion.supports[0])).unwrap();
    extra.id = Uuid::new_v4();
    let other_source = source(&project, 2, 0, 1);
    let chapter = project.chapter(2).unwrap();
    let quote = other_source.byte_range.slice(chapter.source()).unwrap();
    extra.provenance = Provenance::Text {
        anchor: SourceAnchor {
            source: other_source,
            quote: quote.into(),
            span_sha256: ContentHash::of(quote.as_bytes()),
        },
    };
    assertion.supports.push(extra);
    let revision_id = assertion.revision_id;
    let mut belief: narrative_project::knowledge::AssertionRevision =
        serde_json::from_value(json!(assertion)).unwrap();
    belief.id = Uuid::new_v4();
    belief.revision_id = Uuid::new_v4();
    belief.supports.truncate(1);
    belief.supports[0].id = Uuid::new_v4();
    belief.epistemic_status = EpistemicStatus::Belief { holder: None };
    belief.story_scope = StoryScope::ObservedAt {
        event_id: unknown.id,
    };
    belief.value = narrative_project::knowledge::Value::Text {
        text: "PRIVATE_BELIEF".into(),
    };
    belief.visibility = Visibility::AuthorOnly;
    let private_revision = belief.revision_id;
    records.assertions.push(belief);
    project.save_knowledge_draft(None, &records).unwrap();
    let approve = |records: &narrative_project::knowledge::Records, id| {
        project
            .review_knowledge(
                &records.assertion_review_binding(id).unwrap(),
                Disposition::Approved,
                "PRIVATE_ACTOR",
            )
            .unwrap()
    };
    let receipt = approve(&records, revision_id);
    let private_receipt = approve(&records, private_revision);
    let receipt_id = receipt.id.to_string();
    let private_receipt_id = private_receipt.id.to_string();
    let mut latest: narrative_project::knowledge::AssertionRevision =
        serde_json::from_value(json!(records.assertions[0])).unwrap();
    latest.previous = Some(latest.reference().unwrap());
    latest.revision_id = Uuid::new_v4();
    latest.revision_number = 2.try_into().unwrap();
    latest.story_scope = StoryScope::ObservedAt { event_id: bell.id };
    let current_id = latest.revision_id;
    records.assertions.push(latest);
    let head = project.load_knowledge().unwrap().unwrap().sha256;
    project.save_knowledge_draft(Some(&head), &records).unwrap();
    let current = approve(&records, current_id);
    let current_receipt = current.id.to_string();

    let state_args = [
        "knowledge",
        "state",
        "--character",
        &character_arg,
        "--at-scene",
        scene_file.to_str().unwrap(),
    ];
    let state = |extra: &[&str]| demo.json(&[&state_args[..], extra].concat());
    assert_eq!(
        state(&["--boundary", "start"])["properties"][0]["resolution"],
        "unknown"
    );
    let at_event = state(&["--event", &bell.id.to_string(), "--history"]);
    assert_eq!(at_event["time"]["tick"], 10);
    assert_eq!(at_event["properties"][0]["resolution"], "resolved");
    assert_eq!(at_event["properties"][0]["value"]["text"], "registre bleu");
    assert!(
        at_event["observations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["historical"] == true)
    );
    assert!(at_event.to_string().contains("PRIVATE_BELIEF"));
    let belief = at_event["observations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["value"]["text"] == "PRIVATE_BELIEF")
        .unwrap();
    assert_eq!(belief["temporal_fit"], "earlier");
    assert_eq!(belief["epistemic_status"], "belief");
    assert_eq!(at_event["order"], "checked");
    // The other log says that the register changed before the bell rang. Only a preview counts it.
    let mut change: narrative_project::knowledge::AssertionRevision =
        serde_json::from_value(json!(records.assertions[0])).unwrap();
    change.id = Uuid::new_v4();
    change.revision_id = Uuid::new_v4();
    change.supports.truncate(1);
    change.supports[0].id = Uuid::new_v4();
    change.story_scope = StoryScope::Since { event_id: boat.id };
    change.value = narrative_project::knowledge::Value::Text {
        text: "PRIVATE_DRAFT".into(),
    };
    let change_id = change.revision_id.to_string();
    records.assertions.push(change);
    let head = project.load_knowledge().unwrap().unwrap().sha256;
    project.save_knowledge_draft(Some(&head), &records).unwrap();
    let bell_event = ["--event", &bell_id];
    let now = state(&bell_event);
    assert_eq!(now["properties"][0]["value"]["text"], "registre bleu");
    assert_eq!(now["drafts"]["pending"], json!([change_id]));
    for preview in [&["--proposed"][..], &["--proposal", &change_id]] {
        let preview = state(&[&bell_event[..], preview].concat());
        let property = &preview["properties"][0];
        assert_eq!(property["resolution"], "conflicting");
        assert_eq!(property["before"]["value"]["text"], "registre bleu");
    }

    let bell_grant = format!("{}@{}@{}", bell.id, bell.revision.id, bell.revision.sha256);
    let boat_grant = format!("{}@{}@{}", boat.id, boat.revision.id, boat.revision.sha256);
    let document = quay.source.document_id.to_string();
    let revision = quay.source.revision_id.to_string();
    let scene = quay.scene_id.to_string();
    let mut client = McpClient::start(
        &demo,
        &[
            "mcp",
            "serve-knowledge",
            "--document",
            &document,
            "--revision",
            &revision,
            "--sha256",
            quay.source.sha256.as_str(),
            "--scene",
            &scene,
            "--allow-review",
            &receipt_id,
            "--allow-review",
            &current_receipt,
            "--allow-review",
            &private_receipt_id,
            "--allow-event",
            &bell_grant,
            "--allow-event",
            &boat_grant,
        ],
    );
    assert_eq!(client.initialize().as_array().unwrap().len(), 5);
    let events = client.tool("list_story_events", json!({}));
    assert_eq!(
        events["structuredContent"]["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!events.to_string().contains("PRIVATE_UNTIL_FLASHBACK"));
    // The check sees only what this scene and grant disclose.
    let checked = client.tool("check_temporal_constraints", json!({}));
    assert_eq!(checked["structuredContent"]["checked_events"], 1);
    assert_eq!(checked["structuredContent"]["conflicts"], json!([]));
    assert_eq!(checked["structuredContent"]["events"], json!([]));
    assert!(
        checked["structuredContent"]["not_checked"]
            .as_array()
            .unwrap()
            .contains(&json!("events_not_granted"))
    );
    for id in [boat.id, unknown.id] {
        let pair = json!({"between": {"first": id, "second": bell.id}});
        let refused = client.tool("check_temporal_constraints", pair);
        assert_eq!(refused["isError"], true);
        assert!(!refused.to_string().contains("PRIVATE_UNTIL_FLASHBACK"));
    }
    assert_eq!(
        client.tool("check_temporal_constraints", json!({"max_bytes": 50}))["isError"],
        true
    );
    let ask = |boundary: Value| json!({"character_id": character, "boundary": boundary});
    let read = client.tool(
        "get_character_state",
        ask(json!({"kind":"event", "event_id":bell.id})),
    );
    assert_eq!(
        read["structuredContent"]["properties"][0]["value"]["text"],
        "registre bleu"
    );
    assert_eq!(
        read["structuredContent"]["observations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!read.to_string().contains("PRIVATE_BELIEF"));
    assert!(!read.to_string().contains("PRIVATE_DRAFT"));
    assert!(read["structuredContent"].get("drafts").is_none());
    assert_eq!(read["structuredContent"]["beliefs"], json!([]));
    for private in [
        json!({"later_passages": true}),
        json!({"view": {"kind": "proposed"}}),
    ] {
        let mut arguments = ask(json!({"kind": "end"}));
        arguments
            .as_object_mut()
            .unwrap()
            .extend(private.as_object().unwrap().clone());
        assert_eq!(
            client.tool("get_character_state", arguments)["isError"],
            true
        );
    }
    assert!(!read.to_string().contains("PRIVATE_ACTOR"));
    assert_eq!(
        client.tool(
            "get_character_state",
            ask(json!({"kind":"event", "event_id":boat.id}))
        )["isError"],
        true
    );
    assert_eq!(
        client.tool("list_story_events", json!({"max_bytes":50}))["isError"],
        true
    );
    assert_eq!(
        client.tool(
            "get_character_state",
            json!({"character_id":character,"boundary":{"kind":"end"},"history":true})
        )["isError"],
        true
    );
    let manuscript = demo.project.join("manuscript/01-register.md");
    fs::write(
        manuscript,
        SOURCE.replace("Camille reçut", "Camille refusa"),
    )
    .unwrap();
    demo.success(&["index"]);
    let remaining = state(&["--event", &bell.id.to_string(), "--history"]);
    assert_eq!(remaining["properties"][0]["value"]["text"], "registre bleu");
    assert!(
        remaining["observations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row["evidence"].as_array().unwrap())
            .any(|proof| proof["freshness"] == "stale")
    );
    assert_eq!(
        client.tool("get_character_state", ask(json!({"kind":"end"})))["structuredContent"]["properties"],
        json!([])
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/02-quay.md")).unwrap(),
        LATER.as_bytes()
    );
    fs::write(
        demo.project.join("manuscript/02-quay.md"),
        LATER.replace("bell", "lantern"),
    )
    .unwrap();
    demo.success(&["index"]);
    assert_eq!(client.tool("list_story_events", json!({}))["isError"], true);
    assert_eq!(
        client.tool("check_temporal_constraints", json!({}))["isError"],
        true
    );
    assert!(client.finish().status.success());
}

fn source(project: &Project, chapter: usize, scene: usize, block: usize) -> SourceRef {
    let chapter = project.chapter(chapter).unwrap();
    chapter.revision().source_ref(
        chapter.chapter().document_id,
        &chapter.revision().scenes[scene].blocks[block],
    )
}
