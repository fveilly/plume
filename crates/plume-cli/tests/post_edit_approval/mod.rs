use super::{
    Demo, Value, approve_blockwise_translation, fs, json, pilot_args, write_drafting_rules,
};
use narrative_core::ContentHash;
use narrative_project::{Project, TranslationTrack, canon::EntityRef, knowledge::Disposition};
use narrative_translation::pilot;

const PRIVATE_VALUE: &str = "PRIVATE_GATE_SIGNAL_A";
const OTHER_VALUE: &str = "PRIVATE_GATE_SIGNAL_B";
const PRIVATE_AUDIT: &str = "PRIVATE_AUDIT_LATER_REVELATION";

#[test]
fn translation_approval_keeps_local_continuity_details_restricted() {
    let demo = Demo::new();
    for (name, text) in [
        ("quay.md", "Le veilleur observe la porte.\n"),
        ("farm.md", "Les pommes sont mûres.\n"),
        ("harbor.md", "L’archiviste ferme son registre.\n"),
    ] {
        let file = demo._directory.path().join(name);
        fs::write(&file, text).unwrap();
        demo.success(&["import", file.to_str().unwrap()]);
    }
    let track_directory = demo.project.join("translations/en-GB");
    fs::create_dir(&track_directory).unwrap();
    fs::write(
        track_directory.join("track.json"),
        include_str!("../../../../fixtures/translation/track.json"),
    )
    .unwrap();
    fs::write(
        track_directory.join("glossary.json"),
        json!({"schema_version":1,"source_locale":"fr-FR","target_locale":"en-GB","entries":[]})
            .to_string(),
    )
    .unwrap();
    write_drafting_rules(&track_directory);
    let project = Project::open(&demo.project).unwrap();
    let approved =
        approve_blockwise_translation(&demo, &project, 1, "The watchman watches the gate.\n");
    let independent = approve_blockwise_translation(&demo, &project, 2, "The apples are ripe.\n");
    let alignment = approved["artifact"]["binding"]["alignment_sha256"]
        .as_str()
        .unwrap();
    let candidate = approved["artifact"]["candidate_sha256"].as_str().unwrap();
    let mut prepare = pilot_args("prepare");
    prepare.extend(["--alignment", alignment]);
    let clean = demo.json(&prepare);
    assert_eq!(clean["continuity_review_required"], false);
    corrected_fact_holds_back_translation(&demo, &project, &prepare);

    let entity_path = demo._directory.path().join("watchman.md");
    fs::write(
        &entity_path,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Watchman'\n+++\n",
    )
    .unwrap();
    let proposal = project.propose_entity(&entity_path, None).unwrap();
    let entity = project
        .approve_entity_candidate(proposal.id, &proposal.revision)
        .unwrap();
    let subject = EntityRef {
        entity_id: entity.id,
        revision: entity.revision,
    };
    let approve_fact = |ordinal, value| {
        let chapter = project.chapter(ordinal).unwrap();
        let evidence = chapter.revision().source_ref(
            chapter.chapter().document_id,
            &chapter.revision().scenes[0].blocks[0],
        );
        let file = demo._directory.path().join("fact.json");
        fs::write(&file, json!({"schema_version":1,"authority":"world_bible","evidence":[evidence],
            "entry":{"kind":"claim","subject":subject,"predicate":"secret_gate_signal","value":value,"assertion":{"kind":"fact"},"single_value":true},
            "story_time":{"kind":"exact","tick":7},"visibility":{"kind":"author_only"}}).to_string()).unwrap();
        let pending = project.propose_canon(&file, None, "Author").unwrap();
        project
            .review_canon(pending.id, &pending.revision, "Author", true)
            .unwrap()
    };
    let first = approve_fact(1, PRIVATE_VALUE);
    let records = demo.project.join("bible/canon/records");
    let first_history = records.join(format!("{}.json", first.id));
    let isolated = demo._directory.path().join("isolated-history.json");
    // Both histories come from successful approvals on isolated sets of active records.
    fs::rename(&first_history, &isolated).unwrap();
    let second = approve_fact(3, OTHER_VALUE);
    fs::rename(&isolated, &first_history).unwrap();

    let blocked = demo.json(&prepare);
    assert_eq!(blocked["continuity_review_required"], true);
    assert_eq!(blocked["review_sha256"], clean["review_sha256"]);
    let mut finalize = pilot_args("finalize");
    finalize.extend(["--alignment", alignment]);
    for audit in blocked["active_audits"].as_array().unwrap() {
        finalize.extend(["--audit", audit["sha256"].as_str().unwrap()]);
    }
    let denied = demo.run(&finalize);
    assert!(!denied.status.success());
    let message = String::from_utf8_lossy(&denied.stderr);
    assert!(message.contains("confirmed canon continuity conflict"));
    assert!(!message.contains("PRIVATE_"));
    let mut approve = pilot_args("approve");
    approve.extend(["--candidate", candidate, "--actor", "Author", "--accept"]);
    assert!(!demo.run(&approve).status.success());
    publish(&demo, &approved, "blocked.md", false);
    publish(&demo, &independent, "independent.md", true);
    let context = demo.json(&[
        "translation",
        "context",
        "--target",
        "en-GB",
        "--chapter",
        "1",
        "--scene",
        "1",
        "--budget",
        "20000",
    ]);
    assert!(!context.to_string().contains("PRIVATE_"));
    assert!(!blocked.to_string().contains("PRIVATE_"));

    let old_audit = clean["active_audits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|audit| audit["role"] == "private_continuity")
        .unwrap();
    let group = &blocked["groups"][0];
    let file = demo._directory.path().join("private-continuity.json");
    fs::write(&file, json!({"schema_version":1,"review_sha256":blocked["review_sha256"],"role":"private_continuity",
        "reviewed_groups":[group["group_id"]],"supersedes":[old_audit["sha256"]],"revision_reason":"Review the disputed disclosure.",
        "findings":[{"id":uuid::Uuid::new_v4(),"group_id":group["group_id"],"category":"continuity","severity":"major",
            "source":group["source"][0]["reference"],"rationale":PRIVATE_AUDIT,"suggested_repair":OTHER_VALUE}]}).to_string()).unwrap();
    let mut audit = pilot_args("audit");
    audit.extend([
        file.to_str().unwrap(),
        "--alignment",
        alignment,
        "--actor",
        "Reviewer",
        "--accept",
    ]);
    let audit = demo.json(&audit);
    let audit_sha = audit["sha256"].as_str().unwrap();
    assert!(
        !demo
            .run(&[
                "translation",
                "pilot",
                "show-audit",
                "--target",
                "en-GB",
                "--audit",
                audit_sha
            ])
            .status
            .success()
    );
    let restricted = demo.json(&[
        "translation",
        "pilot",
        "show-audit",
        "--target",
        "en-GB",
        "--audit",
        audit_sha,
        "--allow-private",
    ]);
    assert_eq!(
        restricted["report"]["findings"][0]["rationale"],
        PRIVATE_AUDIT
    );
    let track = TranslationTrack::from("en-GB".parse::<narrative_core::Locale>().unwrap());
    let progress = pilot::review_progress(&project, &track, &alignment.parse().unwrap()).unwrap();
    let safe = serde_json::to_value(progress).unwrap();
    assert!(
        safe.to_string()
            .contains("confirmed canon continuity conflict")
    );
    assert!(
        safe.to_string()
            .contains("Review the private continuity report")
    );
    assert!(!safe.to_string().contains("PRIVATE_"));

    // Resolve the synthetic merge while retaining the human audit on the exact pair.
    fs::rename(records.join(format!("{}.json", second.id)), &isolated).unwrap();
    assert_eq!(demo.json(&prepare)["continuity_review_required"], false);
    let progress = pilot::review_progress(&project, &track, &alignment.parse().unwrap()).unwrap();
    assert!(
        progress
            .approval_blocker
            .unwrap()
            .contains("unresolved blocking or major finding")
    );
}

fn publish(demo: &Demo, approval: &Value, file: &str, allowed: bool) {
    let output = demo._directory.path().join(file);
    let mut args = pilot_args("publish");
    args.extend([
        output.to_str().unwrap(),
        "--approval",
        approval["sha256"].as_str().unwrap(),
        "--accept",
    ]);
    let result = demo.run(&args);
    assert_eq!(
        result.status.success(),
        allowed,
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(output.exists(), allowed);
}

/// The source still states what the author corrected. The translation status says that continuity
/// needs a review without saying why, and withdrawing the correction clears it.
fn corrected_fact_holds_back_translation(demo: &Demo, project: &Project, prepare: &[&str]) {
    let file = demo._directory.path().join("gate.md");
    fs::write(
        &file,
        "+++\nschema_version = 1\nkind = 'object'\nname = 'Gate'\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&file, None).unwrap();
    let subject = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id;
    let chapter = project.chapter(1).unwrap();
    let block = &chapter.revision().scenes[0].blocks[0];
    let source = chapter
        .revision()
        .source_ref(chapter.chapter().document_id, block);
    let quote = source.byte_range.slice(chapter.source()).unwrap();
    let (property, revision) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let records: narrative_project::knowledge::Records = serde_json::from_value(json!({
        "schema_version": 1, "project_id": project.config().project_id,
        "properties": [{"id": property, "subject_id": subject, "predicate": "state",
            "argument_key": null, "value_type": "text", "cardinality": "single"}],
        "assertions": [{"id": uuid::Uuid::new_v4(), "revision_id": revision, "revision_number": 1,
            "previous": null, "property_id": property, "value": {"kind": "text", "text": "guarded"},
            "modality": "as_stated", "polarity": "positive", "attribution": {"kind": "narrator"},
            "epistemic_status": {"kind": "observation"}, "authority": "draft",
            "branch": {"kind": "main"}, "supports": [{"id": uuid::Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"}, "provenance": {"kind": "text", "anchor": {
                    "source": source, "quote": quote,
                    "span_sha256": ContentHash::of(quote.as_bytes())}}}]}],
        "usages": [],
    }))
    .unwrap();
    let saved = project.save_knowledge_draft(None, &records).unwrap();
    let decide = |revision, disposition| {
        let records = project.load_knowledge().unwrap().unwrap().records;
        let binding = records.assertion_review_binding(revision).unwrap();
        project
            .review_knowledge(&binding, disposition, "Author")
            .unwrap();
    };
    decide(revision, Disposition::Approved);
    let corrected = project
        .propose_fact_correction(
            &saved,
            &records.assertions[0].reference().unwrap(),
            serde_json::from_value(json!({"kind": "text", "text": PRIVATE_VALUE})).unwrap(),
            PRIVATE_VALUE,
        )
        .unwrap();
    assert_eq!(demo.json(prepare)["continuity_review_required"], false);
    decide(corrected.revision.id, Disposition::Approved);
    let held = demo.json(prepare);
    assert_eq!(held["continuity_review_required"], true);
    assert!(!held.to_string().contains(PRIVATE_VALUE));
    let outdated = demo.json(&["knowledge", "outdated"]);
    assert_eq!(outdated[0]["quote"], quote);
    decide(corrected.revision.id, Disposition::Withdrawn);
    assert_eq!(demo.json(prepare)["continuity_review_required"], false);
}
