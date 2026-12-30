use super::{
    Demo, LIST_TERMS, Value, approve_blockwise_translation_in, approve_term_args, fs, json,
    pilot_args_for_locale, write_drafting_rules,
};
use narrative_project::{Project, RevisionBinding};
use uuid::Uuid;

const SOURCE: &str = "La barrière ferme au premier signal.\r\n\r\nLa garde baisse la barrière.\r\n";
const INDEPENDENT: &str = "Au marché, Nora choisit des pommes.\r\n";
const TRANSLATIONS: [(&str, &str, &str); 3] = [
    (
        "en-GB",
        "The gate closes at the first signal.\r\n\r\nThe guard lowers the gate.\r\n",
        "At the market, Nora chooses some apples.\r\n",
    ),
    (
        "de-DE",
        "Beim ersten Signal schließt die Schranke.\r\n\r\nDie Wache senkt die Schranke.\r\n",
        "Auf dem Markt sucht Nora Äpfel aus.\r\n",
    ),
    (
        "it-IT",
        "La barriera si chiude al primo segnale.\r\n\r\nLa guardia abbassa la barriera.\r\n",
        "Al mercato Nora sceglie delle mele.\r\n",
    ),
];

#[test]
fn staged_event_change_stales_only_dependent_approvals_in_three_locales() {
    let demo = Demo::new();
    for (name, text) in [("gate.md", SOURCE), ("market.md", INDEPENDENT)] {
        let file = demo._directory.path().join(name);
        fs::write(&file, text).unwrap();
        demo.success(&["import", file.to_str().unwrap()]);
    }
    let project = Project::open(&demo.project).unwrap();
    let source = project.chapter(1).unwrap();
    let independent = project.chapter(2).unwrap();
    let first = source.revision();
    let scene = &first.scenes[0];
    let document = source.chapter().document_id;
    let reference = first.source_ref(document, &scene.blocks[1]);
    let file = demo._directory.path().join("event.json");
    let mut definition = json!({"schema_version":1,
        "entry":{"kind":"event","state":"occurred","title":"Fermeture de la barrière"},
        "authority":"manuscript","evidence":[reference],"story_time":{"kind":"exact","tick":10},
        "visibility":{"kind":"author_only"}});
    fs::write(&file, definition.to_string()).unwrap();
    let proposed = project.propose_canon(&file, None, "Author").unwrap();
    let original = project
        .review_canon(proposed.id, &proposed.revision, "Author", true)
        .unwrap();
    let naming_file = demo._directory.path().join("english-naming.json");
    let mut naming_definition = json!({"schema_version":1,"scope":{"kind":"locale","locale":"en-GB"},
        "decision":"Use Nora in the British English edition.","rationale":"The current English naming decision."});
    fs::write(&naming_file, naming_definition.to_string()).unwrap();
    let naming = project
        .propose_decision(&naming_file, None, "Author")
        .unwrap();
    let naming = project
        .approve_decision(naming.summary.id, &naming.version.revision, "Author")
        .unwrap();

    let approvals = TRANSLATIONS.map(|(locale, edited, unchanged)| {
        let folder = demo.project.join("translations").join(locale);
        fs::create_dir(&folder).unwrap();
        let mut track: Value =
            serde_json::from_str(include_str!("../../../../fixtures/translation/track.json"))
                .unwrap();
        track["target_locale"] = json!(locale);
        fs::write(folder.join("track.json"), track.to_string()).unwrap();
        let mut glossary = json!({"schema_version":1,"source_locale":"fr-FR","target_locale":locale,"entries":[]});
        if locale == "en-GB" {
            glossary["entries"] = json!([{"entry_id":Uuid::new_v4(),"revision_id":Uuid::new_v4(),
                "source_forms":["Nora"],"target_forms":["Nora"],"kind":"proper_name","scope":{"kind":"book"},
                "policy":"case_by_case","priority":"P0","rationale":"Use the reviewed spelling.",
                "naming_decision":{"decision_id":naming.summary.id,"revision":naming.version.revision}}]);
        }
        fs::write(folder.join("glossary.json"), glossary.to_string()).unwrap();
        write_drafting_rules(&folder);
        if locale == "en-GB" {
            let terms = demo.json(LIST_TERMS);
            demo.success(&approve_term_args(&terms[0]));
        }
        let dependent = approve_blockwise_translation_in(&demo, &project, 1, edited, locale);
        let unaffected = approve_blockwise_translation_in(&demo, &project, 2, unchanged, locale);
        assert_eq!(
            publish(&demo, locale, &dependent, "historical", true).unwrap(),
            edited.as_bytes()
        );
        (dependent, unaffected)
    });
    let approval_bytes = approvals.each_ref().map(|(dependent, unaffected)| {
        [dependent, unaffected].map(|approval| {
            fs::read(demo.project.join(approval["path"].as_str().unwrap())).unwrap()
        })
    });

    definition["story_time"]["tick"] = json!(20);
    fs::write(&file, definition.to_string()).unwrap();
    let successor = project
        .propose_canon(
            &file,
            Some((original.id, original.revision.clone())),
            "Author",
        )
        .unwrap();
    let report = project
        .preview_change_impact(
            serde_json::from_value(json!({"schema_version":1,"candidates":[{
                "kind":"canon","record_id":successor.id,"revision":successor.revision
            }]}))
            .unwrap(),
        )
        .unwrap();
    let block = &scene.blocks[0];
    let text = block
        .byte_range
        .slice(SOURCE)
        .unwrap()
        .replace("premier", "second");
    let stage = project.stage_repairs(serde_json::from_value(json!({"schema_version":1,"change_sha256":report.change_sha256,"groups":[{
        "id":Uuid::new_v4(),"title":"Changer le signal","rationale":"La fermeture suit le second signal.","disposition":"selected",
        "patches":[{"document_id":document,"scene_id":scene.id,"proposal":{
            "schema_version":1,"base_revision_id":first.id,"base_revision":first.sha256,
            "operations":[{"op":"replace_block","block_id":block.id,"expected_before_hash":block.sha256,"text":text}]}}]
    }]})).unwrap()).unwrap();
    let receipt = demo.json(&[
        "change-impact",
        "repair-commit",
        stage.stage_sha256.as_str(),
        "--author",
        "Author",
        "--accept-open-issues",
        "--activate-worldbuilding",
        "--allow-private",
    ]);
    assert_eq!(
        receipt["transaction"]["canon"][0]["reviewed_candidate"],
        json!(successor.revision)
    );
    assert_eq!(
        fs::read(demo.project.join("manuscript/gate.md")).unwrap(),
        SOURCE.replace("premier", "second").as_bytes()
    );
    assert_eq!(project.load_snapshot(first).unwrap(), SOURCE);
    assert_eq!(
        project.chapter(2).unwrap().revision().id,
        independent.revision().id
    );
    let canon = project
        .canon_record(original.id, Some(original.revision.id))
        .unwrap();
    assert_eq!(canon.json, original.json);

    for (((locale, edited, unchanged), (dependent, unaffected)), bytes) in
        TRANSLATIONS.iter().zip(&approvals).zip(&approval_bytes)
    {
        let mut prepare = pilot_args_for_locale("prepare", locale);
        prepare.extend([
            "--alignment",
            dependent["artifact"]["binding"]["alignment_sha256"]
                .as_str()
                .unwrap(),
        ]);
        let stale = demo.run(&prepare);
        assert!(!stale.status.success());
        assert!(
            String::from_utf8_lossy(&stale.stderr).contains("source or target revision is stale")
        );
        assert!(publish(&demo, locale, dependent, "blocked", false).is_none());
        assert_eq!(
            publish(&demo, locale, unaffected, "current", true).unwrap(),
            unchanged.as_bytes()
        );
        assert_eq!(
            fs::read(
                demo._directory
                    .path()
                    .join(format!("{locale}-historical.md"))
            )
            .unwrap(),
            edited.as_bytes()
        );
        for ((approval, expected), target_text) in [dependent, unaffected]
            .into_iter()
            .zip(bytes)
            .zip([edited, unchanged])
        {
            assert_eq!(
                fs::read(demo.project.join(approval["path"].as_str().unwrap())).unwrap(),
                *expected
            );
            let binding = &approval["artifact"]["binding"];
            let target = demo.json(&[
                "translation",
                "draft",
                "show",
                "--target",
                locale,
                "--document",
                binding["source"]["document_id"].as_str().unwrap(),
                "--revision",
                binding["target"]["revision_id"].as_str().unwrap(),
            ]);
            assert_eq!(target["text"], *target_text);
        }
    }
    let current = project.chapter(1).unwrap();
    assert_eq!(
        receipt["transaction"]["chapters"][0]["after"],
        json!(RevisionBinding::new(document, current.revision()))
    );

    naming_definition["decision"] = json!("Use Nóra in the British English edition.");
    fs::write(&naming_file, naming_definition.to_string()).unwrap();
    let new_name = project
        .propose_decision(
            &naming_file,
            Some((naming.summary.id, Some(naming.version.revision))),
            "Author",
        )
        .unwrap();
    project
        .approve_decision(new_name.summary.id, &new_name.version.revision, "Author")
        .unwrap();
    assert_eq!(demo.json(LIST_TERMS)[0]["status"], "stale");
    for ((locale, _, target), (_, approval)) in TRANSLATIONS.iter().zip(&approvals) {
        let result = publish(
            &demo,
            locale,
            approval,
            "after-english-naming",
            *locale != "en-GB",
        );
        if let Some(bytes) = result {
            assert_eq!(bytes, target.as_bytes());
        }
        assert_eq!(
            fs::read(demo._directory.path().join(format!("{locale}-current.md"))).unwrap(),
            target.as_bytes()
        );
    }
}

fn publish(
    demo: &Demo,
    locale: &str,
    approval: &Value,
    suffix: &str,
    allowed: bool,
) -> Option<Vec<u8>> {
    let output = demo._directory.path().join(format!("{locale}-{suffix}.md"));
    let mut args = pilot_args_for_locale("publish", locale);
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
    if allowed {
        Some(fs::read(output).unwrap())
    } else {
        assert!(String::from_utf8_lossy(&result.stderr).contains("publication candidate is stale"));
        None
    }
}
