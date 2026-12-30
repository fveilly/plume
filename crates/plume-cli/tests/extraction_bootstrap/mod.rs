use super::{Demo, Value, fs, json};
use narrative_project::Project;
use std::path::Path;

const PREPARE: &[&str] = &["extract", "bootstrap", "prepare"];
const OPENING: &str = "Maëlle tient le prisme.\r\n\r\nCamille surveille le quai.\r\n\r\nUn arc de lumière traverse la salle.\r\n";
const DEPARTURE: &str = "Veilleuse tient le prisme.\r\n\r\nCamille parle à Mina.\r\n\r\nLe Pacte du Quai impose un péage de dix écus.\r\n\r\nLe billet promet un départ à l’aube.\r\n\r\nLe mot « clartin » figure en marge.\r\n";

#[test]
fn story_bible_bootstrap_keeps_deleted_supports_stale_in_an_empty_bible() {
    let demo = Demo::new();
    let project = Project::open(&demo.project).unwrap();
    let temp = demo._directory.path();
    let opening = "La cloche sonne.\n\n***\n\nArno court.\n";
    for (name, source) in [
        ("opening.md", opening),
        ("quay.md", "Arno regarde les bateaux.\n"),
    ] {
        let path = temp.join(name);
        fs::write(&path, source).unwrap();
        demo.success(&["import", path.to_str().unwrap()]);
    }
    let plan = demo.json(PREPARE);
    let removed = plan["plan"]["units"][1]["scene"]["scene_id"]
        .as_str()
        .unwrap();
    let independent = plan["plan"]["units"][2]["scene"]["scene_id"]
        .as_str()
        .unwrap();
    let reply = json!({"schema_version":1,"candidates":[{
        "finding":{"kind":"mention","entity_kind":"character","anchor":{"block":1,"quote":"Arno"}},
        "epistemic_status":"observation","story_time":{"kind":"unknown"},
        "evidence":[{"anchor":{"block":1,"quote":"Arno"},"attribution":{"kind":"narrator"}}]
    }]});
    let replies = temp.join("replies.json");
    fs::write(
        &replies,
        json!({removed: reply, independent: reply}).to_string(),
    )
    .unwrap();
    let complete = run(&demo, &plan, &replies, "3");
    let members = group(&complete, "arno")["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert!(
        members
            .iter()
            .all(|member| member["finding"]["identity"]["kind"] == "unknown")
    );
    let kept = members
        .iter()
        .find(|member| member["scene"]["scene_id"] == independent)
        .unwrap();
    let reviewed = demo.json(&[
        "extract",
        "bootstrap",
        "review-identity",
        run_id(&plan),
        "--candidate",
        kept["candidate"]["sha256"].as_str().unwrap(),
        "--keep-separate",
    ]);
    let chapter = project.chapter(1).unwrap();
    demo.success(&[
        "chapter",
        "move",
        &chapter.chapter().document_id.to_string(),
        "--to",
        "2",
    ]);
    assert_eq!(
        demo.json(&["extract", "bootstrap", "inspect", run_id(&plan)]),
        reviewed
    );
    fs::write(
        demo.project.join("manuscript/opening.md"),
        "La cloche sonne.\n",
    )
    .unwrap();
    demo.success(&["index"]);
    let new_file = temp.join("bridge.md");
    fs::write(&new_file, "Le pont est désert.\n").unwrap();
    demo.success(&["import", new_file.to_str().unwrap()]);
    let stale = demo.json(&["extract", "bootstrap", "inspect", run_id(&plan)]);
    assert_eq!(stale["coverage"][1]["status"], "stale");
    assert!(stale["coverage"][1]["current_scene"].is_null());
    assert_eq!(stale["unplanned_scenes"].as_array().unwrap().len(), 1);
    let refreshed = demo.json(&["extract", "bootstrap", "refresh", run_id(&plan)]);
    let coverage = refreshed["coverage"].as_array().unwrap();
    let deleted = coverage
        .iter()
        .find(|scene| scene["scene"]["scene_id"] == removed)
        .unwrap();
    let unaffected = coverage
        .iter()
        .find(|scene| scene["scene"]["scene_id"] == independent)
        .unwrap();
    assert_eq!(deleted["status"], "stale");
    assert_eq!(
        deleted["dependency_fingerprint"],
        complete["coverage"][1]["dependency_fingerprint"]
    );
    assert_eq!(*unaffected, complete["coverage"][2]);
    let members = group(&refreshed, "arno")["members"].as_array().unwrap();
    assert_eq!(
        members
            .iter()
            .filter(|member| member["current"] == true)
            .count(),
        1
    );
    assert!(members.iter().any(|member| member["current"] == true
        && member["identity_reviews"][0]["resolution"]["kind"] == "keep_separate"));
    assert!(project.extraction_catalog().unwrap().is_empty());
    assert!(project.canon_records().unwrap().is_empty());
    assert_eq!(project.load_snapshot(chapter.revision()).unwrap(), opening);
}

#[test]
fn story_bible_bootstrap_reconciles_exact_supports_and_resumes_changed_scenes() {
    let demo = Demo::new();
    let project = Project::open(&demo.project).unwrap();
    let temp = demo._directory.path();
    for (name, source) in [("opening.md", OPENING), ("departure.md", DEPARTURE)] {
        let path = temp.join(name);
        fs::write(&path, source).unwrap();
        demo.success(&["import", path.to_str().unwrap()]);
    }

    let maelle = approve_character(&project, temp, "Maëlle", "Veilleuse");
    let camille = approve_character(&project, temp, "Camille Rive", "Camille");
    approve_character(&project, temp, "Camille Vau", "Camille");
    let mina = approve_character(&project, temp, "Mina", "");
    let chapter = project.chapter(1).unwrap();
    let active = json!({
        "schema_version":1,
        "entry":{"kind":"claim","subject":maelle,"predicate":"possession","value":"PRIVATE_LANTERN_RULE",
            "assertion":{"kind":"fact"},"single_value":true},
        "authority":"world_bible","visibility":{"kind":"author_only"},
        "evidence":[chapter.revision().source_ref(chapter.chapter().document_id, &chapter.revision().scenes[0].blocks[0])]
    });
    let canon_file = temp.join("canon.json");
    fs::write(&canon_file, active.to_string()).unwrap();
    let pending = project.propose_canon(&canon_file, None, "Author").unwrap();
    project
        .review_canon(pending.id, &pending.revision, "Author", true)
        .unwrap();
    let canon = json!(project.canon_records().unwrap());

    let small = demo.json(&["extract", "bootstrap", "prepare", "--budget", "1"]);
    assert_eq!(small["estimate"]["runnable_scenes"], 0);
    assert_eq!(small["coverage"][0]["status"], "skipped");
    assert_eq!(small["coverage"][0]["reason"], "budget_limit");
    let plan = demo.json(PREPARE);
    let id = run_id(&plan);
    assert_eq!(plan["plan"]["categories"].as_array().unwrap().len(), 9);
    assert_eq!(plan["coverage"][1]["status"], "unscanned");
    assert_eq!(plan["estimate"]["runnable_scenes"], 2);
    assert_eq!(plan["estimate"]["output_units_cap"], 8000);
    assert_eq!(plan["estimate"]["cost"], 0);
    assert!(plan["estimate"]["input_units"].as_u64().unwrap() > 0);
    let first = plan["plan"]["units"][0]["scene"]["scene_id"]
        .as_str()
        .unwrap();
    let second = plan["plan"]["units"][1]["scene"]["scene_id"]
        .as_str()
        .unwrap();
    let output = demo.run(&[
        "extract",
        "bootstrap",
        "run-mock",
        id,
        "--approve",
        &"0".repeat(64),
    ]);
    assert!(!output.status.success());
    assert_eq!(demo.json(&["extract", "bootstrap", "inspect", id]), plan);

    let replies_path = temp.join("replies.json");
    fs::write(
        &replies_path,
        json!({first: {"schema_version":1,"candidates":[
            claim("objects_and_resources", 1, "NOT_IN_SOURCE", "possession", "prisme")
        ]}})
        .to_string(),
    )
    .unwrap();
    let failed = run(&demo, &plan, &replies_path, "1");
    assert_eq!(failed["coverage"][0]["status"], "failed");
    assert_eq!(failed["coverage"][0]["reason"], "invalid_evidence");
    assert_eq!(failed["coverage"][1]["status"], "unscanned");
    let replies = json!({
        first: {"schema_version":1,"candidates":[
            possession("Maëlle", "prisme"),
            claim("locations_and_geography", 2, "Camille surveille le quai.", "location", "quai"),
            claim("world_rules_and_phenomena", 3, "Un arc de lumière traverse la salle.", "observed_effect", "arc de lumière")
        ]},
        second: {"schema_version":1,"candidates":[
            possession("Veilleuse", "prisme"),
            {"finding":{"kind":"claim","category":"relationships_and_knowledge","subject":{"block":2,"quote":"Camille"},
                "predicate":"speaks_to","object":{"kind":"entity","identity":{"kind":"unknown"}},"object_anchor":{"block":2,"quote":"Mina"},
                "negated":false},"epistemic_status":"observation","story_time":{"kind":"unknown"},
                "evidence":[{"anchor":{"block":2,"quote":"Camille parle à Mina."},"attribution":{"kind":"narrator"}}]},
            claim("institutions_culture_and_economy", 3, "Le Pacte du Quai impose un péage de dix écus.", "toll", "dix écus"),
            claim("plot_threads_and_revelations", 4, "Le billet promet un départ à l’aube.", "promise", "départ à l’aube"),
            claim("terminology_and_style", 5, "Le mot « clartin » figure en marge.", "invented_term", "clartin"),
            {"finding":{"kind":"event","title":"A conversation","state":"occurred","participants":[{"block":2,"quote":"Mina"}]},
                "epistemic_status":"observation","story_time":{"kind":"unknown"},
                "evidence":[{"anchor":{"block":2,"quote":"Camille parle à Mina."},"attribution":{"kind":"narrator"}}]}
        ]}
    });
    fs::write(&replies_path, replies.to_string()).unwrap();
    let partial = run(&demo, &plan, &replies_path, "1");
    assert_eq!(partial["coverage"][0]["status"], "completed");
    assert_eq!(partial["coverage"][1]["status"], "unscanned");
    assert_eq!(demo.json(&["extract", "bootstrap", "inspect", id]), partial);
    let complete = run(&demo, &plan, &replies_path, "2");
    assert_eq!(complete["coverage"][0], partial["coverage"][0]);
    assert_eq!(complete["coverage"][1]["status"], "completed");
    assert_eq!(complete["estimate"]["runnable_scenes"], 0);
    assert!(!complete.to_string().contains("PRIVATE_LANTERN_RULE"));
    let groups = complete["reconciliation"]["groups"].as_array().unwrap();
    let categories: std::collections::BTreeSet<_> = groups
        .iter()
        .map(|g| g["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories.len(), 9);
    assert_eq!(
        group(&complete, "speaks_to")["members"][0]["finding"]["object"]["identity"]["target"]["entity"],
        json!(mina)
    );
    let shared = group(&complete, "possession");
    assert_eq!(shared["kind"], "equivalent_claim");
    let supports = shared["members"].as_array().unwrap();
    assert_eq!(supports.len(), 2);
    assert_ne!(
        supports[0]["scene"]["source"]["document_id"],
        supports[1]["scene"]["source"]["document_id"]
    );
    assert_eq!(
        complete["reconciliation"]["possible_canon_conflicts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let homonyms = group(&complete, "camille");
    assert_eq!(homonyms["kind"], "identity_review");
    let mention = homonyms["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["scene"]["scene_id"] == first)
        .unwrap();
    assert_eq!(
        mention["finding"]["identity"]["possibilities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let candidate = mention["candidate"]["sha256"].as_str().unwrap();
    let review = [
        "extract",
        "bootstrap",
        "review-identity",
        id,
        "--candidate",
        candidate,
    ];
    let invalid = demo.run(
        &[
            review.as_slice(),
            &["--link-to", &maelle.entity_id.to_string()],
        ]
        .concat(),
    );
    assert!(!invalid.status.success());
    let reviewed = demo.json(
        &[
            review.as_slice(),
            &["--link-to", &camille.entity_id.to_string()],
        ]
        .concat(),
    );
    let approved_mention = group(&reviewed, "camille")["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["candidate"]["sha256"] == candidate)
        .unwrap();
    assert_eq!(
        approved_mention["identity_reviews"][0]["resolution"]["entity"],
        json!(camille)
    );
    assert_eq!(
        demo.json(&["extract", "bootstrap", "inspect", id]),
        reviewed
    );
    assert_eq!(json!(project.canon_records().unwrap()), canon);

    let path = demo.project.join("manuscript/opening.md");
    let changed = OPENING.replace("le prisme", "la lanterne");
    fs::write(&path, &changed).unwrap();
    demo.success(&["index"]);
    let stale = demo.json(&["extract", "bootstrap", "inspect", id]);
    assert_eq!(stale["coverage"][0]["status"], "stale");
    assert_eq!(stale["coverage"][1], complete["coverage"][1]);
    assert_eq!(
        group(&stale, "possession")["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|member| member["current"] == true)
            .count(),
        1
    );
    assert!(
        !demo
            .run(&[review.as_slice(), &["--keep-separate"]].concat())
            .status
            .success()
    );
    assert!(
        !demo
            .run(&[
                "extract",
                "bootstrap",
                "run-mock",
                id,
                "--approve",
                plan["plan_sha256"].as_str().unwrap()
            ])
            .status
            .success()
    );
    let refreshed = demo.json(&["extract", "bootstrap", "refresh", id]);
    assert_eq!(
        refreshed["plan"]["previous_plan_sha256"],
        plan["plan_sha256"]
    );
    assert_eq!(refreshed["estimate"]["runnable_scenes"], 1);
    fs::write(
        &replies_path,
        json!({first: {"schema_version":1,"candidates":[possession("Maëlle", "lanterne")]}})
            .to_string(),
    )
    .unwrap();
    let updated = run(&demo, &refreshed, &replies_path, "1");
    assert_eq!(updated["coverage"][0]["status"], "completed");
    assert_ne!(
        updated["coverage"][0]["dependency_fingerprint"],
        complete["coverage"][0]["dependency_fingerprint"]
    );
    assert_eq!(updated["coverage"][1], complete["coverage"][1]);
    let groups = updated["reconciliation"]["groups"].as_array().unwrap();
    let previous = groups
        .iter()
        .find(|group| group["key_sha256"] == shared["key_sha256"])
        .unwrap();
    assert_eq!(previous["members"].as_array().unwrap().len(), 2);
    assert!(
        previous["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|member| member["scene"]["scene_id"] == first && member["current"] == false)
    );
    assert_eq!(json!(project.canon_records().unwrap()), canon);
    assert_eq!(project.load_snapshot(chapter.revision()).unwrap(), OPENING);
    assert_eq!(fs::read(path).unwrap(), changed.as_bytes());
    assert_eq!(
        fs::read(demo.project.join("manuscript/departure.md")).unwrap(),
        DEPARTURE.as_bytes()
    );
    assert!(!demo.project.join(".narrative/usage").exists());
}

fn approve_character(
    project: &Project,
    temp: &Path,
    name: &str,
    alias: &str,
) -> narrative_project::canon::EntityRef {
    let path = temp.join("character.md");
    let aliases = if alias.is_empty() {
        json!([])
    } else {
        json!([alias])
    };
    fs::write(&path, format!("+++\nschema_version=1\nkind='character'\nname='{name}'\naliases={aliases}\n+++\n\nPRIVATE_ENTITY_BODY")).unwrap();
    let candidate = project.propose_entity(&path, None).unwrap();
    let entity = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    narrative_project::canon::EntityRef {
        entity_id: entity.id,
        revision: entity.revision,
    }
}

fn claim(category: &str, block: usize, quote: &str, predicate: &str, value: &str) -> Value {
    json!({
        "finding":{"kind":"claim","category":category,"predicate":predicate,
            "object":{"kind":"text","text":value},"negated":false},
        "epistemic_status":"observation","story_time":{"kind":"unknown"},
        "evidence":[{"anchor":{"block":block,"quote":quote},"attribution":{"kind":"narrator"}}]
    })
}

fn possession(name: &str, object: &str) -> Value {
    let quote = if object == "prisme" {
        format!("{name} tient le prisme.")
    } else {
        format!("{name} tient la lanterne.")
    };
    let mut reply = claim("objects_and_resources", 1, &quote, "possession", object);
    reply["finding"]["subject"] = json!({"block":1,"quote":name});
    reply
}

fn run_id(view: &Value) -> &str {
    view["plan"]["id"].as_str().unwrap()
}

fn run(demo: &Demo, plan: &Value, replies: &Path, max_scenes: &str) -> Value {
    demo.json(&[
        "extract",
        "bootstrap",
        "run-mock",
        run_id(plan),
        "--approve",
        plan["plan_sha256"].as_str().unwrap(),
        "--replies",
        replies.to_str().unwrap(),
        "--max-scenes",
        max_scenes,
    ])
}

fn group<'a>(view: &'a Value, label: &str) -> &'a Value {
    view["reconciliation"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["label"] == label)
        .unwrap()
}
