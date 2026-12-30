use narrative_editor::{Editor, Error, ManuscriptSettings, TranslationRequest};
use narrative_project::{
    Project, RevisionBinding, TranslationTrack,
    knowledge::{Disposition, Records},
};
use narrative_translation::{
    alignment::{self, AlignmentGroup, AlignmentPlan, Mapping},
    calibration::{self, Curation},
    pilot::{self, ReviewStage},
    workbench,
};
use serde_json::{Value, json};
use std::fs;
use uuid::Uuid;

const SOURCE: &str = "Maëlle observe.\r\n\r\nMaëlle observe le quai vide.\r\n";
const TARGET: &str = "\u{feff}Maëlle waits.\r\n\r\nShe watches the clock.\r\n\r\nMaëlle finds the platform empty.\r\n";

struct Fixture {
    scratch: tempfile::TempDir,
    editor: Editor,
    project: Project,
    source: RevisionBinding,
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
        let file = scratch.path().join("chapter.md");
        fs::write(&file, SOURCE).unwrap();
        editor.import(None, &[file]).unwrap();
        let project = Project::open(&root).unwrap();
        let chapter = project.chapter(1).unwrap();
        let source = RevisionBinding::new(chapter.chapter().document_id, chapter.revision());
        Self {
            scratch,
            editor,
            project,
            source,
        }
    }

    fn request(&self, command: Value) -> Result<workbench::View, Error> {
        self.editor
            .translation(serde_json::from_value::<TranslationRequest>(command).unwrap())
    }
}

#[test]
fn manuscript_settings_persist_without_rewriting_source_or_reusing_another_locale_approval() {
    let fixture = Fixture::new();
    let root = fixture.scratch.path().join("book");
    let initial = fixture.project.manuscript_settings();
    assert_eq!(initial.name, "book");
    let source = &fixture.source;
    let approve = || {
        fixture.project.approve_translation_source(
            source.document_id,
            source.revision_id,
            &source.sha256,
            "Author",
        )
    };
    let original_approval = root.join(approve().unwrap().relative_path());
    let original_bytes = fs::read(&original_approval).unwrap();
    let new_settings = ManuscriptSettings {
        name: "Les guetteurs de l’aube".into(),
        source_locale: "en-GB".parse().unwrap(),
    };
    let update = |expected| {
        fixture.editor.update_manuscript_settings(
            expected,
            ManuscriptSettings {
                name: new_settings.name.clone(),
                source_locale: new_settings.source_locale.clone(),
            },
        )
    };
    let updated = update(&initial).unwrap();
    assert_eq!(updated.project_id, fixture.project.config().project_id);
    assert_eq!(updated.name, new_settings.name);
    assert_eq!(updated.source_locale, "en-GB");
    assert_eq!(updated.scene_separator, "***");
    assert!(matches!(
        update(&initial),
        Err(Error::Project(
            narrative_project::Error::StaleManuscriptSettings
        ))
    ));
    let reopened = Editor::open(&root).unwrap().workspace().unwrap();
    assert_eq!(reopened.name, updated.name);
    assert_eq!(reopened.source_locale, updated.source_locale);

    let project = fixture.project.reopen().unwrap();
    let chapter = project.chapter(1).unwrap();
    assert_eq!(chapter.revision().id, source.revision_id);
    assert_eq!(chapter.revision().sha256, source.sha256);
    assert_eq!(chapter.source().as_bytes(), SOURCE.as_bytes());
    assert_eq!(
        fs::read(root.join("manuscript/chapter.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(
        project
            .translation_source_approval(&chapter)
            .unwrap()
            .is_none()
    );
    let english = approve().unwrap();
    assert_eq!(english.source_locale.as_str(), "en-GB");
    assert_ne!(root.join(english.relative_path()), original_approval);
    let saved = project
        .translation_source_approval(&chapter)
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(saved.relative_path(), english.relative_path());
    assert_eq!(fs::read(&original_approval).unwrap(), original_bytes);

    fixture
        .editor
        .update_manuscript_settings(&new_settings, initial)
        .unwrap();
    assert_eq!(
        root.join(approve().unwrap().relative_path()),
        original_approval
    );
}

#[test]
fn desktop_starts_a_target_in_the_selected_edition_without_touching_source() {
    let fixture = Fixture::new();
    let track = json!({"target": "en-GB", "edition": "fixture-edition"});
    let document_id = fixture.source.document_id;
    let inspected = fixture
        .request(json!({"operation": "inspect", "track": track, "document_id": document_id}))
        .unwrap();
    assert_eq!(inspected.source_text, SOURCE);
    assert!(inspected.target.is_none());
    let command = json!({"operation": "save_draft", "track": track, "edit": {
        "source": inspected.source, "target": null, "scope": null, "text": TARGET
    }});
    let saved = fixture.request(command.clone()).unwrap();
    assert_eq!(saved.target_text, TARGET);
    assert!(saved.target.is_some());
    assert!(matches!(
        fixture.request(command),
        Err(Error::Translation(workbench::Error::StalePair))
    ));
    let default = fixture.request(json!({"operation": "inspect", "track": {"target": "en-GB"}, "document_id": document_id})).unwrap();
    assert!(default.target.is_none());
    assert_eq!(fixture.project.chapter(1).unwrap().source(), SOURCE);
}

#[test]
fn desktop_reviews_exact_groups_and_saves_a_new_target_with_stale_history() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let track: TranslationTrack = "en-GB".parse::<narrative_core::Locale>().unwrap().into();
    let chapter = project.chapter(1).unwrap();
    let path = fixture.scratch.path().join("target.md");
    fs::write(&path, TARGET).unwrap();
    let draft = project
        .import_translation_draft(&track, fixture.source.clone(), None, &path)
        .unwrap();
    let terms = fixture.scratch.path().join("book/translations/en-GB");
    fs::write(
        terms.join("track.json"),
        include_bytes!("../../../fixtures/translation/track.json"),
    )
    .unwrap();
    fs::write(
        terms.join("glossary.json"),
        include_bytes!("../../../fixtures/translation/glossary.json"),
    )
    .unwrap();
    fs::write(terms.join("STYLE.md"), "Use British English.").unwrap();
    fs::write(terms.join("POLICY.md"), "Keep the character's name.").unwrap();
    project
        .approve_translation_source(
            fixture.source.document_id,
            fixture.source.revision_id,
            &fixture.source.sha256,
            "Fixture author",
        )
        .unwrap();
    let source_blocks = &chapter.revision().scenes[0].blocks;
    let target_blocks = &draft.revision.scenes[0].blocks;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let record = alignment::record(
        project,
        &track,
        AlignmentPlan {
            schema_version: 1,
            source: fixture.source.clone(),
            target: draft.target.clone(),
            groups: vec![
                AlignmentGroup {
                    group_id: first,
                    source_blocks: vec![source_blocks[0].id],
                    target_blocks: vec![target_blocks[0].id, target_blocks[1].id],
                    reordered: false,
                    rationale: "Split the action into two paragraphs.".into(),
                },
                AlignmentGroup {
                    group_id: second,
                    source_blocks: vec![source_blocks[1].id],
                    target_blocks: vec![target_blocks[2].id],
                    reordered: false,
                    rationale: String::new(),
                },
            ],
        },
        None,
    )
    .unwrap();
    let source_id = fixture.source.document_id;
    let inspect = || {
        fixture.request(json!({"operation": "inspect", "track": {"target": "en-GB"}, "document_id": source_id, "alignment": record.sha256})).unwrap()
    };
    let opened = inspect();
    assert_eq!(opened.groups[0].id, first);
    assert_eq!(opened.groups[0].mapping, Mapping::OneToMany);
    assert_eq!(
        opened.groups[0].source.unwrap().slice(&opened.source_text),
        Some("Maëlle observe.\r\n")
    );
    assert!(opened.groups[0].editable);
    assert_eq!(
        opened.progress.as_ref().unwrap().stage,
        ReviewStage::Translated
    );
    let term = &opened.progress.as_ref().unwrap().term_inventory.entries[0];
    let approved_term = fixture.request(json!({"operation": "approve_term", "track": {"target": "en-GB"},
        "document_id": source_id, "alignment": record.sha256, "entry_id": term.definition.entry_id, "revision": term.revision
    })).unwrap();
    assert!(approved_term.progress.as_ref().unwrap().blockers.is_empty());

    for group in [first, second] {
        calibration::approve(
            project,
            &track,
            record.sha256.clone(),
            group,
            Curation {
                provenance: "Synthetic translation".into(),
                rights: "Test fixture".into(),
                tags: vec!["rhythm".into()],
                approved_by: "Fixture author".into(),
            },
        )
        .unwrap();
    }
    let settings = || serde_json::from_value(json!({"target": "en-GB"})).unwrap();
    let examples = fixture
        .editor
        .translation_examples(settings(), source_id, &record.sha256, first)
        .unwrap();
    let [example] = examples.as_slice() else {
        panic!("expected a related example distinct from the current group")
    };
    assert_eq!(example.approval.group_id, second);
    assert_eq!(
        example.source_passages[0].text,
        "Maëlle observe le quai vide.\r\n"
    );

    let review = pilot::prepare(project, &track, &record.sha256).unwrap();
    let save_audit =
        |role: &str, findings: Value, supersedes: Value| {
            pilot::audit(project, &track, &record.sha256, serde_json::from_value(json!({
            "schema_version": 1, "review_sha256": review.review_sha256, "role": role,
            "reviewed_groups": [first, second], "findings": findings, "supersedes": supersedes,
            "revision_reason": "Rechecked the source and target."
        })).unwrap(), "Fixture reviewer").unwrap().sha256
        };
    let bilingual = save_audit(
        "bilingual",
        json!([{
            "id": Uuid::new_v4(), "group_id": first, "category": "literary_quality", "severity": "major",
            "source": review.groups[0].source[0].reference, "rationale": "Recheck the rhythm."
        }]),
        json!([]),
    );
    let continuity = save_audit("private_continuity", json!([]), json!([]));
    let native = save_audit("native_literary", json!([]), json!([]));
    let audited = inspect().progress.unwrap();
    assert_eq!(audited.stage, ReviewStage::Audited);
    assert!(audited.approval_blocker.is_some());
    assert!(audited.audits.iter().any(|audit| {
        audit
            .findings
            .iter()
            .any(|finding| finding.group_id == first)
    }));
    let bilingual = save_audit("bilingual", json!([]), json!([bilingual]));
    assert_eq!(
        inspect().progress.unwrap().stage,
        ReviewStage::ApprovalReady
    );
    let candidate = pilot::finalize(
        project,
        &track,
        &record.sha256,
        vec![bilingual, continuity, native],
    )
    .unwrap();
    pilot::approve(
        project,
        &track,
        candidate.sha256,
        "Fixture author",
        vec![],
        None,
    )
    .unwrap();
    assert_eq!(inspect().progress.unwrap().stage, ReviewStage::Approved);
    fs::write(terms.join("POLICY.md"), "Read the new policy.").unwrap();
    let changed = inspect().progress.unwrap();
    assert_eq!(changed.stage, ReviewStage::Translated);
    assert!(changed.audits.is_empty());
    fs::write(terms.join("POLICY.md"), "Keep the character's name.").unwrap();

    let mut command = json!({"operation": "save_draft", "track": {"target": "en-GB"}, "edit": {
        "source": opened.source, "target": opened.target, "scope": {"alignment": record.sha256, "group_id": first},
        "text": "Maëlle waits.\r\n\r\n***\r\n\r\nShe checks the clock.\r\n"
    }});
    assert!(fixture.request(command.clone()).is_err());
    command["edit"]["text"] = json!("Maëlle waits.\r\n\r\nShe checks the clock.\r\n");
    let edited = fixture.request(command.clone()).unwrap();
    assert_eq!(edited.target_text, TARGET.replace("watches", "checks"));
    assert_eq!(edited.source_text, SOURCE);
    assert_ne!(edited.target, opened.target);
    assert!(edited.progress.is_none());
    assert!(matches!(
        fixture.request(command),
        Err(Error::Translation(workbench::Error::StalePair))
    ));
    let historical = inspect();
    assert_eq!(historical.target_text, TARGET);
    assert!(historical.groups.iter().all(|group| !group.editable));
    assert!(!historical.target_current && historical.progress.is_none());
    assert!(matches!(
        fixture
            .editor
            .translation_examples(settings(), source_id, &record.sha256, first),
        Err(Error::Translation(workbench::Error::StalePair))
    ));
    assert_eq!(project.chapter(1).unwrap().source(), SOURCE);
}

#[test]
fn desktop_links_selected_target_words_to_an_approved_fact() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let track: TranslationTrack = "en-GB".parse::<narrative_core::Locale>().unwrap().into();
    let chapter = project.chapter(1).unwrap();
    let draft = project
        .save_manual_translation_draft(&track, fixture.source.clone(), None, TARGET)
        .unwrap();
    let blocks = &chapter.revision().scenes[0].blocks;
    let targets = &draft.revision.scenes[0].blocks;
    let groups =
        [(&blocks[0], &targets[..2]), (&blocks[1], &targets[2..])].map(|(source, targets)| {
            AlignmentGroup {
                group_id: Uuid::new_v4(),
                source_blocks: vec![source.id],
                target_blocks: targets.iter().map(|block| block.id).collect(),
                reordered: false,
                rationale: "Fixture alignment.".into(),
            }
        });
    let first = groups[0].group_id;
    let alignment = alignment::record(
        project,
        &track,
        AlignmentPlan {
            schema_version: 1,
            source: fixture.source.clone(),
            target: draft.target.clone(),
            groups: groups.into(),
        },
        None,
    )
    .unwrap()
    .sha256;
    let assertion = approve_place(&fixture);

    let facts = |command: Value| {
        fixture
            .editor
            .translation_facts(serde_json::from_value(command).unwrap())
    };
    let target = json!({"target": "en-GB", "edition": null});
    let read =
        || facts(json!({"operation": "groups", "track": target, "alignment": alignment})).unwrap();
    let before = read();
    assert_eq!(before["facts"][0]["assertion"], assertion);
    assert_eq!(before["facts"][0]["title"], "Maëlle · place");
    assert_eq!(before["groups"], json!({}));

    let link = |words: &str, group: Uuid| {
        let start = TARGET.find(words).unwrap();
        facts(json!({"operation": "link", "track": target, "link": {
            "alignment": alignment, "group_id": group, "assertion": assertion,
            "relation": "depends_on", "rationale": "She is on the platform.",
            "target": {"range": {"start": start, "end": start + words.len()}}}}))
    };
    // A selection must stay inside one paragraph of the open group.
    assert!(link("platform", first).is_err());
    assert!(link("waits.\r\n\r\nShe", first).is_err());
    let linked = link(" watches the clock", first).unwrap();
    let reason = &linked["groups"][first.to_string()][0];
    assert_eq!(reason["basis"], "target_passage");
    assert_eq!(reason["quote"], "watches the clock");
    assert_eq!(reason["to_check"], false);
    assert_eq!(linked, read());

    let report = facts(json!({"operation": "impact", "change_sha256": null})).unwrap();
    let opened = &report["tracks"][0];
    assert_eq!(opened["track"], target);
    assert_eq!(opened["chapters"][0]["groups"], json!([]));
    assert_eq!(opened["chapters"][0]["unaffected_groups"], 2);

    facts(json!({"operation": "unlink", "track": target, "link": reason["link"]})).unwrap();
    assert_eq!(read(), before);
    assert_eq!(project.chapter(1).unwrap().source(), SOURCE);
}

/// Approves that Maëlle is on the platform, without evidence from the manuscript.
fn approve_place(fixture: &Fixture) -> Value {
    let project = &fixture.project;
    let file = fixture.scratch.path().join("maelle.md");
    fs::write(
        &file,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&file, None).unwrap();
    let entity = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    let (property, revision) = (Uuid::new_v4(), Uuid::new_v4());
    let records: Records = serde_json::from_value(json!({
        "schema_version": 1, "project_id": project.config().project_id,
        "properties": [{"id": property, "subject_id": entity.id, "predicate": "place",
            "argument_key": null, "value_type": "text", "cardinality": "single"}],
        "assertions": [{"id": Uuid::new_v4(), "revision_id": revision, "revision_number": 1,
            "previous": null, "property_id": property,
            "value": {"kind": "text", "text": "le quai"}, "modality": "as_stated",
            "polarity": "positive", "attribution": {"kind": "narrator"},
            "epistemic_status": {"kind": "observation"}, "authority": "draft",
            "branch": {"kind": "main"}, "supports": [{"id": Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"},
                "provenance": {"kind": "manual", "note": "Fixture fact."}}]}],
        "usages": [],
    }))
    .unwrap();
    project.save_knowledge_draft(None, &records).unwrap();
    let binding = records.assertion_review_binding(revision).unwrap();
    project
        .review_knowledge(&binding, Disposition::Approved, "Author")
        .unwrap();
    serde_json::to_value(records.assertions[0].reference().unwrap()).unwrap()
}
