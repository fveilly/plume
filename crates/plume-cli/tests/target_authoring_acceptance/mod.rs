use super::{
    Demo, Value, approve_blockwise_translation, fs, glossary_demo, json, pilot_args,
    save_pilot_audit, session_options, session_stage, write_drafting_rules,
};
use narrative_project::{Project, TranslationTrack};
use std::path::Path;

const SOURCE: &str =
    "\u{feff}« Attends, Éloïse », murmure Zoë.\r\n\r\n***\r\n\r\nLa cloche sonne.\r\n";
const TARGET: &str = "\u{feff}🪶 By the quay.\r\n‘Wait, E\u{301}loïse,’ whispers Zoë.\r\n\r\n***\r\n\r\nThe bell rings.\r\n";
const SELECTION: &str = "Wait, E\u{301}loïse";
const REPLACEMENT: &str = "Wait here,’ she says.\r\n\r\n‘E\u{301}loïse";

#[test]
fn target_authoring_acceptance_refines_and_reapproves_only_the_bound_translation() {
    let (demo, glossary) = glossary_demo(SOURCE);
    write_drafting_rules(glossary.parent().unwrap());
    let project = Project::open(&demo.project).unwrap();
    let old = approve_blockwise_translation(&demo, &project, 1, TARGET);
    let old_binding = &old["artifact"]["binding"];
    let source = serde_json::from_value(old_binding["source"].clone()).unwrap();
    let old_alignment = old_binding["alignment_sha256"].as_str().unwrap();
    let previous = read_alignment(&demo, old_alignment);
    let first = &previous["alignment"]["plan"]["groups"][0];
    let second = &previous["alignment"]["plan"]["groups"][1];
    let mut prepare = pilot_args("prepare");
    prepare.extend(["--alignment", old_alignment]);
    let old_audits = demo.json(&prepare)["active_audits"].clone();
    assert_eq!(old_audits.as_array().unwrap().len(), 3);
    let historical = demo._directory.path().join("published-before.md");
    let published = publish(&demo, &old, &historical);
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );

    let track: TranslationTrack = "en-GB".parse::<narrative_core::Locale>().unwrap().into();
    let document = project.chapter(1).unwrap().chapter().document_id;
    let other: TranslationTrack = "en-US".parse::<narrative_core::Locale>().unwrap().into();
    let edition = TranslationTrack {
        target: track.target.clone(),
        name: Some("review-copy".parse().unwrap()),
    };
    let other_text = "‘Hold up, Éloïse,’ Zoë whispers.\r\n\r\n***\r\n\r\nA bell rings.\r\n";
    let other_file = demo._directory.path().join("other.md");
    fs::write(&other_file, other_text).unwrap();
    let independent = project
        .import_translation_draft(&other, source, None, &other_file)
        .unwrap();
    let edition_draft = project
        .import_translation_draft(&edition, independent.source.clone(), None, &other_file)
        .unwrap();

    let draft = project.translation_draft(&track, document, None).unwrap().0;
    let group_source = draft.revision.scenes[0].blocks[0]
        .byte_range
        .slice(TARGET)
        .unwrap();
    let editor = group_source
        .strip_prefix('\u{feff}')
        .unwrap_or(group_source)
        .replace("\r\n", "\n");
    let start = editor[..editor.find(SELECTION).unwrap()]
        .encode_utf16()
        .count();
    let buffer = json!({"target":draft.target,"alignment":old_alignment,"group_id":first["group_id"],"text":group_source});
    let mut options = json!({"track":track,"buffer":buffer,
        "selection_utf16":{"start":start,"end":start + SELECTION.encode_utf16().count()}});
    let pin_file = demo._directory.path().join("target-pin.json");
    let pin_args = ["author", "pin-target", "--spec", pin_file.to_str().unwrap()];
    options["track"] = json!(edition);
    fs::write(&pin_file, options.to_string()).unwrap();
    assert!(!demo.run(&pin_args).status.success());
    options["track"] = json!(track);
    let valid_selection = options["selection_utf16"].clone();
    options["selection_utf16"]["start"] = json!(1);
    fs::write(&pin_file, options.to_string()).unwrap();
    assert!(!demo.run(&pin_args).status.success());
    options["selection_utf16"] = valid_selection;
    fs::write(&pin_file, options.to_string()).unwrap();
    let pinned = demo.json(&pin_args);
    assert_eq!(pinned["selected_text"], SELECTION);

    let session_file = demo._directory.path().join("target-session.json");
    let mut spec = session_options(&pinned);
    spec["constraints"] = json!(["Keep the French character name.", "Preserve the whisper."]);
    spec["target_read_sha256"] = Value::Null;
    fs::write(&session_file, spec.to_string()).unwrap();
    let start = [
        "author",
        "start-target",
        "--spec",
        session_file.to_str().unwrap(),
    ];
    assert!(!demo.run(&start).status.success());
    spec["target_read_sha256"] = pinned["scope_sha256"].clone();
    fs::write(&session_file, spec.to_string()).unwrap();
    let session = demo.json(&start);
    let id = session["session"]["id"].as_str().unwrap();
    let preview = demo.json(&["author", "preview", id]);
    assert_eq!(preview["context"]["request"]["target_locale"], "en-GB");
    assert_eq!(
        preview["context"]["request"]["evidence"][0]["text"],
        SELECTION
    );
    let evidence = preview["context"]["request"]["evidence"]
        .as_array()
        .unwrap();
    assert!(
        evidence
            .iter()
            .any(|entry| entry["role"] == "aligned_source"
                && entry["text"].as_str().unwrap().contains("murmure Zoë"))
    );
    assert!(!preview.to_string().contains("La cloche sonne."));
    let unsafe_edit = demo._directory.path().join("extra-scene.md");
    fs::write(&unsafe_edit, "Wait.\n\n***\n\nUntracked scene").unwrap();
    assert!(
        !demo
            .run(&[
                "author",
                "stage",
                id,
                "--approve",
                preview["approval_sha256"].as_str().unwrap(),
                "--from",
                unsafe_edit.to_str().unwrap()
            ])
            .status
            .success()
    );

    let first_draft = session_stage(&demo, id, "draft", None, "Hold on, E\u{301}loïse");
    let refinement = session_stage(
        &demo,
        id,
        "refine",
        Some("Make the direction gentler."),
        "Please wait, E\u{301}loïse",
    );
    let chosen = session_stage(
        &demo,
        id,
        "refine",
        Some("Give the name its own beat."),
        REPLACEMENT,
    );
    assert_eq!(
        refinement["proposal"]["parents"][0],
        first_draft["reference"]
    );
    assert_eq!(chosen["proposal"]["parents"][0], refinement["reference"]);
    assert_eq!(chosen["diff"]["hunks"][0]["before"], SELECTION);
    let alternative = session_stage(&demo, id, "regenerate", None, "REJECTED_TARGET_VARIANT");
    assert_eq!(
        alternative["proposal"]["parents"],
        chosen["proposal"]["parents"]
    );
    let rejected = alternative["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "reject", id, rejected]);
    let proposal = chosen["reference"]["sha256"].as_str().unwrap();
    demo.success(&["author", "select", id, proposal]);
    let turn = demo.json(&["author", "preview", id, "--mode", "manual"]);
    assert_eq!(turn["base"], chosen["reference"]);
    assert!(!turn.to_string().contains("REJECTED_TARGET_VARIANT"));
    assert_eq!(
        project.translation_draft(&track, document, None).unwrap().2,
        TARGET
    );
    let competing_session = demo.json(&start);
    let competing_id = competing_session["session"]["id"].as_str().unwrap();
    let competing = session_stage(&demo, competing_id, "draft", None, "Stay, E\u{301}loïse");

    let buffer_file = demo._directory.path().join("target-buffer.json");
    let mut wrong = buffer.clone();
    wrong["group_id"] = second["group_id"].clone();
    fs::write(&buffer_file, wrong.to_string()).unwrap();
    let apply = [
        "author",
        "apply-target",
        id,
        "--proposal",
        proposal,
        "--result",
        chosen["diff"]["result_sha256"].as_str().unwrap(),
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ];
    assert!(!demo.run(&apply).status.success());
    fs::write(&buffer_file, buffer.to_string()).unwrap();
    let accepted = demo.json(&apply);
    assert_eq!(demo.json(&apply), accepted);
    let stale = demo.run(&[
        "author",
        "apply-target",
        competing_id,
        "--proposal",
        competing["reference"]["sha256"].as_str().unwrap(),
        "--result",
        competing["diff"]["result_sha256"].as_str().unwrap(),
        "--buffer",
        buffer_file.to_str().unwrap(),
        "--accept",
    ]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("target or alignment changed"));
    let current = project.translation_draft(&track, document, None).unwrap();
    let expected = TARGET.replace(SELECTION, REPLACEMENT);
    assert_eq!(current.2, expected);
    assert_eq!(json!(current.0.target), accepted["draft"]["target"]);
    assert_eq!(
        current.0.revision.parent_revision_id,
        Some(draft.target.revision_id)
    );
    assert_eq!(
        project
            .translation_draft(&track, document, Some(draft.target.revision_id))
            .unwrap()
            .2,
        TARGET
    );
    let reopened = demo.json(&["author", "inspect", id]);
    assert_eq!(
        reopened["session"]["working_revision"],
        accepted["draft"]["target"]
    );
    assert_eq!(
        reopened["session"]["reviews"][0]["disposition"]["status"],
        "rejected"
    );
    assert_eq!(project.chapter(1).unwrap().source(), SOURCE);
    assert_eq!(
        json!(narrative_project::RevisionBinding::new(
            document,
            project.chapter(1).unwrap().revision()
        )),
        old_binding["source"]
    );
    for (track, frozen) in [(&other, independent), (&edition, edition_draft)] {
        let current = project.translation_draft(track, document, None).unwrap();
        assert_eq!(current.0.target, frozen.target);
        assert_eq!(current.2, other_text);
    }

    let aligned = accepted["reconciliation"]["alignment_sha256"]
        .as_str()
        .unwrap();
    let current_alignment = read_alignment(&demo, aligned);
    let groups = &current_alignment["alignment"]["plan"]["groups"];
    assert_eq!(groups[0]["group_id"], first["group_id"]);
    assert_eq!(groups[0]["source_blocks"], first["source_blocks"]);
    assert_eq!(groups[0]["target_blocks"].as_array().unwrap().len(), 2);
    assert_eq!(groups[1], *second);
    assert_eq!(current_alignment["review"]["source_current"], true);
    assert_eq!(current_alignment["review"]["target_current"], true);
    assert_eq!(
        current_alignment["review"]["groups"][0]["mapping"],
        "one_to_many"
    );
    assert_eq!(
        read_alignment(&demo, old_alignment)["review"]["target_current"],
        false
    );
    assert!(!demo.run(&prepare).status.success());
    let rejected_export = demo._directory.path().join("rejected-export.md");
    assert!(!publish(&demo, &old, &rejected_export).status.success());
    assert!(!rejected_export.exists());

    let new_approval = reapprove(&demo, aligned, &old_audits);
    assert_ne!(new_approval["sha256"], old["sha256"]);
    let output = demo._directory.path().join("published-after.md");
    let published = publish(&demo, &new_approval, &output);
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );
    assert_eq!(fs::read(output).unwrap(), expected.as_bytes());
    assert_eq!(fs::read(historical).unwrap(), TARGET.as_bytes());
    assert!(!demo.project.join(".narrative/usage").exists());
}

#[test]
fn target_authoring_acceptance_keeps_target_additions_pending_author_review() {
    use narrative_translation::alignment::{self, AlignmentGroup, AlignmentPlan};
    use narrative_workflows::authoring::{self, Mode, Turn};
    use uuid::Uuid;

    let (demo, _) = glossary_demo("Éloïse attend.\r\n");
    let project = Project::open(&demo.project).unwrap();
    let chapter = project.chapter(1).unwrap();
    let source =
        narrative_project::RevisionBinding::new(chapter.chapter().document_id, chapter.revision());
    let track: TranslationTrack = "en-GB".parse::<narrative_core::Locale>().unwrap().into();
    let target_text = "Éloïse waits.\r\n\r\nThe coach does not arrive.\r\n";
    let file = demo._directory.path().join("with-addition.md");
    fs::write(&file, target_text).unwrap();
    let draft = project
        .import_translation_draft(&track, source.clone(), None, &file)
        .unwrap();
    let blocks = &draft.revision.scenes[0].blocks;
    let group = Uuid::new_v4();
    let addition = Uuid::new_v4();
    let plan = AlignmentPlan {
        schema_version: 1,
        source,
        target: draft.target.clone(),
        groups: vec![
            AlignmentGroup {
                group_id: group,
                source_blocks: vec![chapter.revision().scenes[0].blocks[0].id],
                target_blocks: vec![blocks[0].id],
                reordered: false,
                rationale: String::new(),
            },
            AlignmentGroup {
                group_id: addition,
                source_blocks: vec![],
                target_blocks: vec![blocks[1].id],
                reordered: false,
                rationale: "An approved closing beat in this edition.".to_owned(),
            },
        ],
    };
    let previous_review = alignment::check(&project, &track, &plan)
        .unwrap()
        .review_sha256;
    let old = alignment::record(
        &project,
        &track,
        plan,
        Some((previous_review.clone(), "Author")),
    )
    .unwrap();
    let buffer = json!({"target":draft.target,"alignment":old.sha256,"group_id":group,
        "text":blocks[0].byte_range.slice(target_text).unwrap()});
    let pinned = authoring::pin_target(
        &project,
        serde_json::from_value(json!({
            "track":track,"buffer":buffer,"selection_utf16":{"start":7,"end":12}
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(pinned.selected_text, "waits");
    let start = authoring::start_target(
        &project,
        serde_json::from_value(session_options(&json!(pinned))).unwrap(),
    )
    .unwrap();
    let id = start.session.id;
    let turn = Turn {
        mode: Mode::Draft,
        instruction: None,
    };
    let preview = authoring::preview(&project, id, &turn).unwrap();
    let staged = authoring::stage(
        &project,
        id,
        &turn,
        &preview.approval_sha256,
        "listens".to_owned(),
        None,
    )
    .unwrap();
    let candidate = &staged.candidates[0];
    let applied = authoring::apply_target(
        &project,
        id,
        &candidate.reference.sha256,
        &candidate.diff.result_sha256,
        &serde_json::from_value(buffer).unwrap(),
    )
    .unwrap();
    assert!(applied.reconciliation.alignment_sha256.is_none());
    let review = applied.reconciliation.pending_review.unwrap();
    assert_eq!(review.additions_requiring_approval, [addition]);
    assert_ne!(review.review_sha256, previous_review);
    let next = applied.reconciliation.pending_plan.unwrap();
    assert_eq!(next.groups[1].target_blocks, [blocks[1].id]);
    assert_eq!(
        next.groups[1].rationale,
        old.alignment.plan.groups[1].rationale
    );
    let approved = alignment::record(
        &project,
        &track,
        next,
        Some((review.review_sha256, "Author")),
    )
    .unwrap();
    assert_eq!(approved.alignment.plan.target, applied.draft.target);
    assert_eq!(
        project
            .translation_draft(&track, chapter.chapter().document_id, None)
            .unwrap()
            .2,
        "Éloïse listens.\r\n\r\nThe coach does not arrive.\r\n"
    );
}

fn read_alignment(demo: &Demo, alignment: &str) -> Value {
    demo.json(&[
        "translation",
        "align",
        "show",
        alignment,
        "--target",
        "en-GB",
    ])
}

fn publish(demo: &Demo, approval: &Value, path: &Path) -> std::process::Output {
    let mut args = pilot_args("publish");
    args.extend([
        path.to_str().unwrap(),
        "--approval",
        approval["sha256"].as_str().unwrap(),
        "--accept",
    ]);
    demo.run(&args)
}

fn reapprove(demo: &Demo, alignment: &str, old_audits: &Value) -> Value {
    let mut prepare = pilot_args("prepare");
    prepare.extend(["--alignment", alignment]);
    let prepared = demo.json(&prepare);
    assert_eq!(prepared["active_audits"], json!([]));
    let mut finalize = pilot_args("finalize");
    finalize.extend(["--alignment", alignment]);
    assert!(!demo.run(&finalize).status.success());
    let mut stale = finalize.clone();
    for audit in old_audits.as_array().unwrap() {
        stale.extend(["--audit", audit["sha256"].as_str().unwrap()]);
    }
    assert!(!demo.run(&stale).status.success());
    let audits: Vec<_> = ["bilingual", "private_continuity", "native_literary"]
        .into_iter()
        .map(|role| save_pilot_audit(demo, &prepared, role, json!([])))
        .collect();
    for audit in &audits {
        finalize.extend(["--audit", audit["sha256"].as_str().unwrap()]);
    }
    let candidate = demo.json(&finalize);
    let mut approve = pilot_args("approve");
    approve.extend([
        "--candidate",
        candidate["sha256"].as_str().unwrap(),
        "--actor",
        "Author",
        "--accept",
    ]);
    demo.json(&approve)
}
