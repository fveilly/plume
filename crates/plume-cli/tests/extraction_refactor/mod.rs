use super::{Demo, Value, fs, json};
use narrative_core::ContentHash;
use narrative_project::{Project, canon::EntityRef};
use uuid::Uuid;

const FIRST: &str = "Au tour 9, la Veilleuse voit le signal changer de rouge à bleu.";
const REVEAL: &str = "Au tour 9, la Veilleuse apprend que le signal est bleu.";
const CORROBORATION: &str = "Au tour 9, la Veilleuse voit le signal bleu.";
const NEGATION: &str = "Au tour 9, Léna constate que le signal n’est pas bleu.";
const PAST: &str = "Au tour 3, Léna constate que le signal n’est pas bleu.";
const BELIEF: &str = "Au tour 9, Léna croit que le signal n’est pas bleu.";

#[test]
fn reviewed_temporal_extraction_feeds_staged_canon_refactoring() {
    let demo = Demo::new();
    let original = format!("\u{feff}{FIRST}\r\n\r\n{REVEAL}\r\n\r\nLe port ferme.\r\n");
    let other = format!("{CORROBORATION}\n\n{NEGATION}\n\n{PAST}\n\n{BELIEF}\n");
    for (name, text) in [("opening.md", &original), ("hill.md", &other)] {
        let path = demo._directory.path().join(name);
        fs::write(&path, text).unwrap();
        demo.success(&["import", path.to_str().unwrap()]);
    }
    let project = Project::open(&demo.project).unwrap();
    let lena = catalog(&demo, &project, "Léna");
    let other_identity = catalog(&demo, &project, "Oda");
    let first = project.chapter(1).unwrap();
    let second = project.chapter(2).unwrap();
    let first_scene = project.canon_scene(1, 1).unwrap();
    let second_scene = project.canon_scene(2, 1).unwrap();
    let base_source = second.revision().source_ref(
        second.chapter().document_id,
        &second.revision().scenes[0].blocks[0],
    );
    let base = json!({
        "schema_version":1, "entry":{"kind":"claim", "subject":lena, "predicate":"couleur du signal", "value":"rouge",
            "assertion":{"kind":"fact"}, "single_value":true},
        "authority":"manuscript", "story_time":{"kind":"interval", "start":9,"end":10},
        "evidence":[base_source], "visibility":{"kind":"author_only"}
    });
    let base_file = save(&demo, "canon.json", &base);
    let submitted = project
        .propose_canon(base_file.as_ref(), None, "Author")
        .unwrap();
    let base_record = project
        .review_canon(submitted.id, &submitted.revision, "Author", true)
        .unwrap();
    let rule = json!({"schema_version":1,"scope":{"kind":"book"},"decision":"Les signaux régissent l’accès au port.", "rationale":"Règle locale", "visibility":"author_only"});
    let rule_path = save(&demo, "rule.json", &rule);
    let pending = project
        .propose_decision(rule_path.as_ref(), None, "Author")
        .unwrap();
    let decision = project
        .approve_decision(pending.summary.id, &pending.version.revision, "Author")
        .unwrap();

    let plan = demo.json(&["extract", "bootstrap", "prepare", "--output-cap", "10000"]);
    let run = plan["plan"]["id"].as_str().unwrap();
    let approve = plan["plan_sha256"].as_str().unwrap();
    let transition = envelope(
        json!({"kind":"state_transition","subject":anchor(1,"Veilleuse"),
        "predicate":"couleur du signal","before":"rouge","after":"bleu"}),
        1,
        FIRST,
        9,
    );
    let knowledge = envelope(
        json!({"kind":"knowledge","character":anchor(2,"Veilleuse"),
         "proposition":"le signal est bleu","state":"learns"}),
        2,
        REVEAL,
        9,
    );
    let mut belief = claim(4, BELIEF, "Léna", 9, true);
    belief["epistemic_status"] = json!("belief");
    belief["evidence"][0]["attribution"] = json!({"kind":"character","speaker":anchor(4,"Léna")});
    let replies = json!({
        (first_scene.scene_id.to_string()): {"schema_version":1,"candidates":[transition, knowledge, claim(1, FIRST,"Veilleuse",9,false)]},
        (second_scene.scene_id.to_string()): {"schema_version":1,"candidates":[claim(1,CORROBORATION,"Veilleuse",9,false),
            claim(2,NEGATION,"Léna",9,true), claim(3,PAST,"Léna",3,true), belief]}
    });
    let reply_path = save(&demo, "replies.json", &replies);
    let mut invalid = replies.clone();
    invalid[first_scene.scene_id.to_string()]["candidates"][0]["finding"]["after"] =
        json!("argent");
    let invalid_path = save(&demo, "invalid.json", &invalid);
    let invalid_report = demo.json(&[
        "extract",
        "bootstrap",
        "run-mock",
        run,
        "--approve",
        approve,
        "--replies",
        &invalid_path,
        "--max-scenes",
        "1",
    ]);
    assert_eq!(invalid_report["coverage"][0]["status"], "failed");
    let mut report = demo.json(&[
        "extract",
        "bootstrap",
        "run-mock",
        run,
        "--approve",
        approve,
        "--replies",
        &reply_path,
    ]);
    assert!(
        report["reconciliation"]["source_conflicts"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let mentions = group_members(&report)
        .filter(|member| member["finding"]["surface"] == "Veilleuse")
        .map(|member| hash(member).to_owned())
        .collect::<Vec<_>>();
    assert_eq!(mentions.len(), 3);
    for mention in &mentions {
        report = demo.json(&[
            "extract",
            "bootstrap",
            "review-identity",
            run,
            "--candidate",
            mention,
            "--link-to",
            &lena.entity_id.to_string(),
        ]);
    }
    let merged = groups(&report)
        .find(|group| {
            group["kind"] == "equivalent_claim" && group["members"].as_array().unwrap().len() == 2
        })
        .unwrap();
    assert_eq!(
        merged["members"][0]["finding"]["subject"]["target"]["entity"],
        json!(lena)
    );
    assert_ne!(merged["members"][0]["scene"], merged["members"][1]["scene"]);
    let conflicts = report["reconciliation"]["source_conflicts"]
        .as_array()
        .unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["kind"], "opposite_polarity");
    assert_eq!(conflicts[0]["time_uncertain"], false);
    assert_eq!(conflicts[0]["asserted"], merged["key_sha256"]);
    let canon_conflicts = report["reconciliation"]["possible_canon_conflicts"]
        .as_array()
        .unwrap();
    assert_eq!(canon_conflicts.len(), 2);
    assert!(
        canon_conflicts
            .iter()
            .all(|conflict| conflict["kind"] == "competing_single_value"
                && conflict["approved"]["revision"] == json!(base_record.revision))
    );

    let transition = group_members(&report)
        .find(|member| member["finding"]["kind"] == "state_transition")
        .unwrap();
    let knowledge = group_members(&report)
        .find(|member| member["finding"]["kind"] == "knowledge")
        .unwrap();
    assert_eq!(transition["story_time"], json!({"kind":"exact","tick":9}));
    assert_eq!(knowledge["finding"]["state"], "learns");
    let selected = [transition, knowledge];
    let review_spec = save(
        &demo,
        "review.json",
        &json!({"schema_version":1,"author":"Author","actions":selected.map(|member|
        json!({"candidate_sha256":hash(member),"disposition":{"kind":"approve"}}))}),
    );
    let preview = demo.json(&["extract", "review", "preview", run, "--spec", &review_spec]);
    let review_sha = preview["approval_sha256"].as_str().unwrap();
    demo.json(&[
        "extract",
        "review",
        "apply",
        run,
        "--spec",
        &review_spec,
        "--approve",
        review_sha,
    ]);
    let sources = selected.map(|member| member["supports"][0]["source"].clone());
    let mut definition = base.clone();
    definition["entry"]["value"] = json!("bleu");
    definition["evidence"] = json!(sources);
    definition["visibility"] = json!({"kind":"disclosed", "reader_from":null,"narrator_from":null,
        "characters":[{"character":lena,"from":first_scene,"learned_at":9}]});
    definition["dependencies"] = json!([{"relation":"depends_on","target":{"kind":"decision", "decision_id":decision.summary.id,
        "revision":decision.version.revision}, "evidence":sources[0]}]);
    let spec = json!({"schema_version":1,"author":"Author","record_id":base_record.id,"base":base_record.revision,
        "evidence":selected.map(|member| json!({"candidate_sha256":hash(member),"review_sha256":review_sha})),"definition":definition});
    let spec_path = save(&demo, "refactor.json", &spec);
    assert!(
        !demo
            .run(&["extract", "refactor-propose", run, "--spec", &spec_path])
            .status
            .success()
    );
    let mut wrong = spec.clone();
    wrong["definition"]["visibility"]["characters"][0]["character"] = json!(other_identity);
    let wrong_path = save(&demo, "wrong-refactor.json", &wrong);
    assert!(
        !demo
            .run(&[
                "extract",
                "refactor-propose",
                run,
                "--spec",
                &wrong_path,
                "--allow-private"
            ])
            .status
            .success()
    );
    let successor = demo.json(&[
        "extract",
        "refactor-propose",
        run,
        "--spec",
        &spec_path,
        "--allow-private",
    ]);
    assert_eq!(successor["extraction_reviews"], spec["evidence"]);
    let candidate_revision = serde_json::from_value(successor["revision"].clone()).unwrap();
    assert!(
        project
            .review_canon(base_record.id, &candidate_revision, "Author", true)
            .is_err()
    );

    let change = preview_change(
        &demo,
        json!({"kind":"canon","record_id":base_record.id,"revision":candidate_revision}),
    );
    let review = demo.json(&["change-impact", "show", &change, "--allow-private"]);
    assert_eq!(
        review["report"]["overlay"][0]["changes"][1]["kind"],
        "claim"
    );
    let block = &first.revision().scenes[0].blocks[2];
    let stage_path = save(
        &demo,
        "repairs.json",
        &json!({"schema_version":1,"change_sha256":change,"groups":[{
        "id":Uuid::new_v4(),"title":"Réviser l’accès au port","rationale":"Le signal permet l’accès.","disposition":"selected",
        "patches":[{"document_id":first.chapter().document_id,"scene_id":first_scene.scene_id,"proposal":{
            "schema_version":1,"base_revision_id":first.revision().id,"base_revision":first.revision().sha256,
            "operations":[{"op":"replace_block","block_id":block.id,"expected_before_hash":block.sha256,
                "text":"Le port reste ouvert.\r\n"}]}}]}]}),
    );
    let stage = demo.json(&[
        "change-impact",
        "repair-stage",
        &stage_path,
        "--allow-private",
    ]);
    let stage_sha = stage["stage_sha256"].as_str().unwrap();
    demo.json(&[
        "change-impact",
        "repair-commit",
        stage_sha,
        "--author",
        "Author",
        "--accept-open-issues",
        "--activate-worldbuilding",
        "--allow-private",
    ]);
    let current = project.canon_record(base_record.id, None).unwrap();
    assert_eq!(
        serde_json::to_value(&current.definition).unwrap()["entry"]["value"],
        "bleu"
    );
    assert_eq!(json!(current.extraction_reviews), spec["evidence"]);
    let reader = demo.json(&["canon", "query", "--chapter", "1", "--scene", "1"]);
    assert_eq!(reader["records"], json!([]));
    let character = [
        "canon",
        "query",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--audience",
        "character",
        "--character",
    ];
    let id = lena.entity_id.to_string();
    let early = demo.json(
        &[
            character.as_slice(),
            &[&id, "--from", "8", "--through", "8"],
        ]
        .concat(),
    );
    assert_eq!(early["records"], json!([]));
    let informed = demo.json(
        &[
            character.as_slice(),
            &[&id, "--from", "9", "--through", "9"],
        ]
        .concat(),
    );
    assert_eq!(informed["records"][0]["revision"], json!(current.revision));
    assert_eq!(project.load_snapshot(first.revision()).unwrap(), original);
    assert_eq!(
        fs::read(demo.project.join("manuscript/hill.md")).unwrap(),
        other.as_bytes()
    );
    let next_rule = save(
        &demo,
        "next-rule.json",
        &json!({"schema_version":1,"scope":{"kind":"book"},
        "decision":"Le port ouvre au deuxième signal.","rationale":"Nouvelle règle locale", "visibility":"author_only"}),
    );
    let changed = project
        .propose_decision(
            next_rule.as_ref(),
            Some((decision.summary.id, Some(decision.version.revision))),
            "Author",
        )
        .unwrap();
    let impact = preview_change(
        &demo,
        json!({"kind":"decision","decision_id":changed.summary.id,"revision":changed.version.revision}),
    );
    let report = demo.json(&["change-impact", "show", &impact, "--allow-private"]);
    let edge = &report["report"]["dependencies"]["edges"][0];
    assert_eq!(edge["dependent"]["node"]["id"], json!(base_record.id));
    assert_eq!(edge["evidence_state"], "current");
    assert_eq!(edge["evidence"], json!(current.definition.evidence[0]));
    let chapter = Project::open(&demo.project).unwrap().chapter(1).unwrap();
    let span = current.definition.evidence[0]
        .byte_range
        .slice(chapter.source())
        .unwrap();
    assert_eq!(
        ContentHash::of(span.as_bytes()),
        ContentHash::of(FIRST.as_bytes())
    );
    let mut stale = spec;
    stale["base"] = json!(current.revision);
    let stale_path = save(&demo, "stale-refactor.json", &stale);
    assert!(
        !demo
            .run(&[
                "extract",
                "refactor-propose",
                run,
                "--spec",
                &stale_path,
                "--allow-private"
            ])
            .status
            .success()
    );
}

fn catalog(demo: &Demo, project: &Project, name: &str) -> EntityRef {
    let path = demo._directory.path().join(format!("{name}.md"));
    fs::write(&path, format!("+++\nschema_version = 1\nkind = 'character'\nname = '{name}'\naliases = ['Veilleuse']\n+++\n")).unwrap();
    let pending = project.propose_entity(&path, None).unwrap();
    let approved = project
        .approve_entity_candidate(pending.id, &pending.revision)
        .unwrap();
    EntityRef {
        entity_id: approved.id,
        revision: approved.revision,
    }
}

fn anchor(block: usize, quote: &str) -> Value {
    json!({"block":block,"quote":quote})
}

fn envelope(finding: Value, block: usize, text: &str, tick: i64) -> Value {
    json!({"epistemic_status":"observation","story_time":{"kind":"exact","tick":tick},"time_qualification":format!("tour {tick}"),
        "finding":finding,"evidence":[{"anchor":anchor(block,text),"attribution":{"kind":"narrator"}}]})
}

fn claim(block: usize, text: &str, subject: &str, tick: i64, negated: bool) -> Value {
    envelope(
        json!({"kind":"claim","category":"world_rules_and_phenomena","subject":anchor(block,subject),
        "predicate":"couleur du signal","object":{"kind":"text","text":"bleu"},"negated":negated}),
        block,
        text,
        tick,
    )
}

fn groups(report: &Value) -> impl Iterator<Item = &Value> {
    report["reconciliation"]["groups"]
        .as_array()
        .unwrap()
        .iter()
}

fn group_members(report: &Value) -> impl Iterator<Item = &Value> {
    groups(report).flat_map(|group| group["members"].as_array().unwrap())
}

fn hash(member: &Value) -> &str {
    member["candidate"]["sha256"].as_str().unwrap()
}

fn save(demo: &Demo, name: &str, value: &Value) -> String {
    let path = demo._directory.path().join(name);
    fs::write(&path, value.to_string()).unwrap();
    path.to_str().unwrap().into()
}

fn preview_change(demo: &Demo, candidate: Value) -> String {
    let path = save(
        demo,
        "change.json",
        &json!({"schema_version":1,"candidates":[candidate]}),
    );
    demo.json(&["change-impact", "preview", &path, "--allow-private"])["change_sha256"]
        .as_str()
        .unwrap()
        .into()
}
