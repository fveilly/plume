use super::{
    Demo, Value, approve_blockwise_translation_in, fs, json, pilot_args_for_locale,
    write_drafting_rules,
};
use narrative_core::{ContentHash, Locale};
use narrative_project::{
    Project, RevisionBinding, TranslationTrack,
    knowledge::{AssertionRef, Disposition, Records},
};
use narrative_translation::alignment::{self, AlignmentGroup, AlignmentPlan};
use uuid::Uuid;

const SOURCE: &str = "Camille a quatorze ans.\r\n\r\nLa mer reste calme.\r\n";
const MARKET: &str = "Nora choisit des pommes.\r\n";
const LOCALES: [&str; 2] = ["en-GB", "de-DE"];
/// Only the English edition mentions the age beside the sea.
const TRANSLATIONS: [(&str, &str); 2] = [
    (
        "Camille is fourteen.\r\n\r\nThe girl of fourteen watches a calm sea.\r\n",
        "Nora chooses some apples.\r\n",
    ),
    (
        "Camille ist vierzehn.\r\n\r\nDas Meer bleibt ruhig.\r\n",
        "Nora sucht Äpfel aus.\r\n",
    ),
];

struct Editions {
    demo: Demo,
    project: Project,
    age: AssertionRef,
    approvals: Vec<[Value; 2]>,
}

fn track(locale: &str) -> TranslationTrack {
    locale.parse::<Locale>().unwrap().into()
}

fn years(amount: &str) -> narrative_project::knowledge::Value {
    serde_json::from_value(json!({"kind": "quantity", "amount": amount, "unit": "year",
        "precision": "exact"}))
    .unwrap()
}

impl Editions {
    fn new() -> Self {
        let demo = Demo::new();
        for (name, text) in [("sea.md", SOURCE), ("market.md", MARKET)] {
            let file = demo._directory.path().join(name);
            fs::write(&file, text).unwrap();
            demo.success(&["import", file.to_str().unwrap()]);
        }
        let project = Project::open(&demo.project).unwrap();
        let file = demo._directory.path().join("camille.md");
        fs::write(
            &file,
            "+++\nschema_version = 1\nkind = 'character'\nname = 'Camille'\n+++\n",
        )
        .unwrap();
        let candidate = project.propose_entity(&file, None).unwrap();
        let camille = project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
            .id;
        let age = approve_age(&project, camille);
        let approvals = LOCALES
            .iter()
            .zip(TRANSLATIONS)
            .map(|(locale, (sea, market))| {
                let folder = demo.project.join("translations").join(locale);
                fs::create_dir(&folder).unwrap();
                let mut rules: Value = serde_json::from_str(include_str!(
                    "../../../../fixtures/translation/track.json"
                ))
                .unwrap();
                rules["target_locale"] = json!(locale);
                fs::write(folder.join("track.json"), rules.to_string()).unwrap();
                let entries = if *locale == "en-GB" {
                    json!([{"entry_id": Uuid::new_v4(), "revision_id": Uuid::new_v4(),
                        "source_forms": ["Camille"], "target_forms": ["Camille"],
                        "kind": "proper_name", "scope": {"kind": "book"}, "policy": "preserve",
                        "priority": "optional", "rationale": "Keep her name.",
                        "entity_id": camille}])
                } else {
                    json!([])
                };
                fs::write(
                    folder.join("glossary.json"),
                    json!({"schema_version": 1, "source_locale": "fr-FR", "target_locale": locale,
                        "entries": entries})
                    .to_string(),
                )
                .unwrap();
                write_drafting_rules(&folder);
                [(1, sea), (2, market)].map(|(chapter, text)| {
                    approve_blockwise_translation_in(&demo, &project, chapter, text, locale)
                })
            })
            .collect();
        Self {
            demo,
            project,
            age,
            approvals,
        }
    }

    fn alignment(&self, locale: usize, chapter: usize) -> String {
        self.approvals[locale][chapter]["artifact"]["binding"]["alignment_sha256"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn impact(&self, change: Option<&str>) -> Value {
        let mut args = vec!["translation", "facts", "impact", "--allow-private"];
        if let Some(change) = change {
            args.extend(["--change", change]);
        }
        self.demo.json(&args)
    }

    fn held(&self, locale: &str, alignment: &str) -> bool {
        let mut args = pilot_args_for_locale("prepare", locale);
        args.extend(["--alignment", alignment]);
        let mut prepared = self.demo.json(&args);
        // Apart from the passages themselves, nothing may say what the fact states.
        for group in prepared["groups"].as_array_mut().unwrap() {
            for side in ["source", "target"] {
                for passage in group[side].as_array_mut().unwrap() {
                    passage["text"].take();
                }
            }
        }
        for word in ["sixteen", "\"16\"", "older"] {
            assert!(!prepared.to_string().contains(word));
        }
        prepared["continuity_review_required"].as_bool().unwrap()
    }

    fn publishes(&self, approval: &Value, locale: &str, name: &str) -> bool {
        let output = self
            .demo
            ._directory
            .path()
            .join(format!("{locale}-{name}.md"));
        let mut args = pilot_args_for_locale("publish", locale);
        args.extend([
            output.to_str().unwrap(),
            "--approval",
            approval["sha256"].as_str().unwrap(),
            "--accept",
        ]);
        self.demo.run(&args).status.success()
    }

    /// Links English words to the age. Returns None when the command refuses.
    fn link(
        &self,
        alignment: &str,
        group: &Value,
        pin: &AssertionRef,
        quote: &str,
    ) -> Option<Value> {
        let file = self.demo._directory.path().join("assertion.json");
        fs::write(&file, serde_json::to_vec(pin).unwrap()).unwrap();
        let output = self.demo.run(&[
            "translation",
            "facts",
            "link",
            "--target",
            "en-GB",
            "--alignment",
            alignment,
            "--group",
            group.as_str().unwrap(),
            "--assertion",
            file.to_str().unwrap(),
            "--quote",
            quote,
            "--rationale",
            "Names her age.",
            "--actor",
            "Author",
            "--accept",
        ]);
        output
            .status
            .success()
            .then(|| serde_json::from_slice(&output.stdout).unwrap())
    }

    /// Saves a new draft of the first chapter for the current source, aligned block by block.
    fn redraft(&self, locale: &str, text: &str) -> String {
        let track = track(locale);
        let chapter = self.project.chapter(1).unwrap();
        let source = RevisionBinding::new(chapter.chapter().document_id, chapter.revision());
        let (head, _, _) = self
            .project
            .translation_draft(&track, source.document_id, None)
            .unwrap();
        let draft = self
            .project
            .save_manual_translation_draft(
                &track,
                source.clone(),
                Some((head.target.revision_id, head.target.sha256)),
                text,
            )
            .unwrap();
        let blocks = |revision: &narrative_project::Revision| {
            revision
                .scenes
                .iter()
                .flat_map(|scene| &scene.blocks)
                .map(|block| block.id)
                .collect::<Vec<_>>()
        };
        let groups = blocks(chapter.revision())
            .into_iter()
            .zip(blocks(&draft.revision))
            .map(|(source, target)| AlignmentGroup {
                group_id: Uuid::new_v4(),
                source_blocks: vec![source],
                target_blocks: vec![target],
                reordered: false,
                rationale: String::new(),
            })
            .collect();
        alignment::record(
            &self.project,
            &track,
            AlignmentPlan {
                schema_version: 1,
                source,
                target: draft.target,
                groups,
            },
            None,
        )
        .unwrap()
        .sha256
        .to_string()
    }
}

fn approve_age(project: &Project, subject: Uuid) -> AssertionRef {
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let mut source =
        revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    let quote = "Camille a quatorze ans.";
    source.byte_range = (source.byte_range.start..source.byte_range.start + quote.len()).into();
    let (property, assertion) = (Uuid::new_v4(), Uuid::new_v4());
    let records: Records = serde_json::from_value(json!({
        "schema_version": 1, "project_id": project.config().project_id,
        "properties": [{"id": property, "subject_id": subject, "predicate": "age",
            "argument_key": null, "value_type": "quantity", "cardinality": "single"}],
        "assertions": [{"id": Uuid::new_v4(), "revision_id": assertion, "revision_number": 1,
            "previous": null, "property_id": property, "value": years("14"),
            "modality": "as_stated", "polarity": "positive", "attribution": {"kind": "narrator"},
            "epistemic_status": {"kind": "observation"}, "authority": "draft",
            "branch": {"kind": "main"}, "supports": [{"id": Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"}, "provenance": {"kind": "text", "anchor": {
                    "source": source, "quote": quote,
                    "span_sha256": ContentHash::of(quote.as_bytes())}}}]}],
        "usages": [],
    }))
    .unwrap();
    project.save_knowledge_draft(None, &records).unwrap();
    decide(project, assertion, Disposition::Approved);
    records.assertions[0].reference().unwrap()
}

fn decide(project: &Project, revision: Uuid, disposition: Disposition) {
    let records = project.load_knowledge().unwrap().unwrap().records;
    let binding = records.assertion_review_binding(revision).unwrap();
    project
        .review_knowledge(&binding, disposition, "Author")
        .unwrap();
}

/// Each edition's first chapter as (target text, reasons), and the untouched second chapter.
fn affected(report: &Value) -> Vec<Vec<(String, Vec<String>)>> {
    // Editions come back in locale order.
    assert_eq!(report["tracks"][0]["track"]["target"], "de-DE");
    assert_eq!(report["tracks"][1]["track"]["target"], "en-GB");
    [1, 0]
        .into_iter()
        .map(|index| {
            let chapters = &report["tracks"][index]["chapters"];
            assert_eq!(chapters[1]["file_name"], "market.md");
            assert_eq!(chapters[1]["groups"], json!([]));
            assert_eq!(chapters[1]["unplaced"], json!([]));
            assert_eq!(chapters[1]["unaffected_groups"], 1);
            assert_eq!(chapters[1]["approvals"].as_array().unwrap().len(), 1);
            chapters[0]["groups"]
                .as_array()
                .unwrap()
                .iter()
                .map(|group| {
                    (
                        group["target"][0]["text"].as_str().unwrap().trim().into(),
                        group["reasons"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|reason| reason["basis"].as_str().unwrap().into())
                            .collect(),
                    )
                })
                .collect()
        })
        .collect()
}

fn row(text: &str, reasons: &[&str]) -> (String, Vec<String>) {
    (
        text.into(),
        reasons.iter().map(|&item| item.into()).collect(),
    )
}

#[test]
fn a_corrected_fact_names_the_groups_to_revisit_in_each_edition_and_keeps_the_others() {
    let book = Editions::new();
    let english = book.alignment(0, 0);
    let shown = |alignment: &str| {
        book.demo.json(&[
            "translation",
            "facts",
            "show",
            "--target",
            "en-GB",
            "--alignment",
            alignment,
            "--allow-private",
        ])
    };
    let facts = shown(&english);
    assert_eq!(facts["facts"][0]["title"], "Camille · age");
    assert_eq!(facts["facts"][0]["assertion"], json!(book.age));
    let show = |alignment: &str| {
        book.demo.json(&[
            "translation",
            "align",
            "show",
            alignment,
            "--target",
            "en-GB",
        ])
    };
    let groups = &show(&english)["alignment"]["plan"]["groups"];
    let second = &groups[1]["group_id"];

    // Only exact words of this group's translation can be linked, never the manuscript's.
    for quote in ["La mer reste calme.", "Camille is fourteen.", "e", " "] {
        assert!(book.link(&english, second, &book.age, quote).is_none());
    }
    let link = book
        .link(&english, second, &book.age, "girl of fourteen")
        .unwrap();
    assert_eq!(link["link"]["target"]["quote"], "girl of fourteen");
    let again = book
        .link(&english, second, &book.age, "girl of fourteen")
        .unwrap();
    assert_eq!(again["sha256"], link["sha256"]);

    let expected = book.project.load_knowledge().unwrap().unwrap().sha256;
    let corrected = book
        .project
        .propose_fact_correction(&expected, &book.age, years("16"), "She was always older.")
        .unwrap();
    let preview = |mutation: Value| {
        let request = json!({"schema_version": 1, "candidates": [mutation]});
        book.project
            .preview_change_impact(serde_json::from_value(request).unwrap())
            .unwrap()
            .change_sha256
            .to_string()
    };
    let change = preview(
        json!({"kind": "fact", "assertion_id": corrected.assertion_id,
        "revision": corrected.revision}),
    );
    let planned = book.impact(Some(&change));
    assert_eq!(
        affected(&planned),
        [
            vec![
                row("Camille is fourteen.", &["source_passage"]),
                row(
                    "The girl of fourteen watches a calm sea.",
                    &["target_passage"]
                ),
            ],
            vec![row("Camille ist vierzehn.", &["source_passage"])],
        ]
    );
    let reason = &planned["tracks"][1]["chapters"][0]["groups"][0]["reasons"][0];
    assert_eq!(reason["title"], "Camille · age");
    assert_eq!(reason["before"]["amount"], "14");
    assert_eq!(reason["after"]["amount"], "16");
    // A preview holds nothing back.
    assert_eq!(affected(&book.impact(None)), [vec![], vec![]]);
    assert!(!book.held("en-GB", &english));

    decide(&book.project, corrected.revision.id, Disposition::Approved);
    let stale = book.demo.run(&[
        "translation",
        "facts",
        "impact",
        "--change",
        &change,
        "--allow-private",
    ]);
    assert!(!stale.status.success());
    assert_eq!(affected(&book.impact(None)), affected(&planned));
    for (index, locale) in LOCALES.iter().enumerate() {
        let [sea, market] = &book.approvals[index];
        assert!(book.held(locale, &book.alignment(index, 0)));
        assert!(!book.publishes(sea, locale, "sea"));
        assert!(book.publishes(market, locale, "market"));
    }
    // The link now names an earlier revision; a new one must name the current one.
    assert!(book.link(&english, second, &book.age, "calm sea").is_none());

    // The author corrects the manuscript. Both editions keep their earlier wording.
    let base = book.project.chapter(1).unwrap().revision().clone();
    let revised = SOURCE.replace("quatorze", "seize");
    book.project.save_chapter(1, base.id, &revised).unwrap();
    let changed = book.impact(None);
    let german = &changed["tracks"][0]["chapters"][0];
    assert_eq!(german["state"], "source_changed");
    assert_eq!(german["unplaced"][0]["basis"], "unrevised_translation");
    assert_eq!(german["unplaced"].as_array().unwrap().len(), 1);

    // A draft carried over as it was still says fourteen.
    book.redraft("en-GB", TRANSLATIONS[0].0);
    let carried = book.impact(None);
    assert_eq!(
        affected(&carried)[0],
        [
            row("Camille is fourteen.", &["unrevised_translation"]),
            row(
                "The girl of fourteen watches a calm sea.",
                &["target_passage"]
            ),
        ]
    );

    // Each edition clears on its own. The English words outside the passage still hold it back.
    let german = book.redraft("de-DE", &TRANSLATIONS[1].0.replace("vierzehn", "sechzehn"));
    let partial = book.redraft(
        "en-GB",
        &TRANSLATIONS[0].0.replace("is fourteen", "is sixteen"),
    );
    assert_eq!(
        affected(&book.impact(None)),
        [
            vec![row(
                "The girl of fourteen watches a calm sea.",
                &["target_passage"]
            )],
            vec![],
        ]
    );
    assert!(!book.held("de-DE", &german));
    assert!(book.held("en-GB", &partial));

    // The author can keep the words by linking them to the corrected fact, and take that back.
    let group = &show(&partial)["alignment"]["plan"]["groups"][1]["group_id"];
    let kept = book
        .link(&partial, group, &corrected, "girl of fourteen")
        .unwrap();
    assert!(!book.held("en-GB", &partial));
    let unlink = |sha: &Value| {
        book.demo
            .run(&[
                "translation",
                "facts",
                "unlink",
                sha.as_str().unwrap(),
                "--target",
                "en-GB",
                "--actor",
                "Author",
            ])
            .status
            .success()
    };
    assert!(unlink(&kept["sha256"]));
    assert!(!unlink(&kept["sha256"]));
    assert!(book.held("en-GB", &partial));
    let clear = book.redraft("en-GB", &TRANSLATIONS[0].0.replace("fourteen", "sixteen"));
    assert!(!book.held("en-GB", &clear));
    assert_eq!(affected(&book.impact(None)), [vec![], vec![]]);

    // Manuscript snapshots, the link and the other chapter's approvals are as they were.
    assert_eq!(book.project.load_snapshot(&base).unwrap(), SOURCE);
    assert_eq!(
        fs::read(book.demo.project.join("manuscript/sea.md")).unwrap(),
        revised.as_bytes()
    );
    let stored = book.demo.project.join(format!(
        "translations/en-GB/fact-links/{}.json",
        link["sha256"].as_str().unwrap()
    ));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(stored).unwrap()).unwrap(),
        link["link"]
    );
    for (index, locale) in LOCALES.iter().enumerate() {
        assert!(book.publishes(&book.approvals[index][1], locale, "market-again"));
    }
}

#[test]
fn a_changed_entity_reaches_only_the_edition_whose_glossary_names_it() {
    let book = Editions::new();
    let camille = &book.project.catalog_entities(None).unwrap()[0];
    let file = book.demo._directory.path().join("camille.md");
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("'Camille'", "'Camille Roy'");
    fs::write(&file, text).unwrap();
    let candidate = book
        .project
        .propose_entity(&file, Some((camille.id, camille.revision.clone())))
        .unwrap();
    let change = book
        .project
        .preview_change_impact(
            serde_json::from_value(
                json!({"schema_version": 1, "candidates": [{"kind": "entity",
                "candidate_id": candidate.id, "revision": candidate.revision}]}),
            )
            .unwrap(),
        )
        .unwrap()
        .change_sha256
        .to_string();
    // Her age follows her in both editions. The approved name is English only.
    assert_eq!(
        affected(&book.impact(Some(&change))),
        [
            vec![row("Camille is fourteen.", &["source_passage", "term"])],
            vec![row("Camille ist vierzehn.", &["source_passage"])],
        ]
    );
}
