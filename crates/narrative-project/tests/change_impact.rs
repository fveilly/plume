use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Candidate, Decision, Entity, Error, Project, ReferenceState,
    change_impact::{
        Change, ChangeError, ChapterScanState, Limits, Mutation, Node, Request, ReviewStatus,
    },
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

const ORIGINAL: &str =
    "\u{feff}MAE\u{308}LLE salue la garde près du port.\r\n\r\n***\r\n\r\nNora voit le quai.\r\n";

struct Fixture {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Drafts");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        Self {
            scratch,
            root,
            project,
        }
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.scratch.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    fn entity(&self, text: &str) -> Entity {
        let path = self.file("entity.md", text);
        let candidate = self.project.propose_entity(&path, None).unwrap();
        self.project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    }

    fn rename(&self, entity: &Entity, text: &str) -> Candidate {
        let path = self.file("rename.md", text);
        self.project
            .propose_entity(&path, Some((entity.id, entity.revision.clone())))
            .unwrap()
    }

    fn decision(&self, definition: &Value, active: Option<&Decision>) -> Decision {
        let path = self.file("rule.json", format!("\u{feff}{definition}\r\n"));
        let base = active.map(|active| (active.summary.id, Some(active.version.revision.clone())));
        self.project
            .propose_decision(&path, base, "Author")
            .unwrap()
    }

    fn approve(&self, candidate: &Decision) -> Decision {
        self.project
            .approve_decision(candidate.summary.id, &candidate.version.revision, "Author")
            .unwrap()
    }

    fn source(&self) -> SourceRef {
        let frozen = self.project.chapter(1).unwrap();
        let revision = frozen.revision();
        revision.source_ref(frozen.chapter().document_id, &revision.scenes[0].blocks[0])
    }
}

fn entity(name: &str, alias: &str, age: u32) -> String {
    format!(
        "\u{feff}+++\r\nschema_version = 1\r\nkind = 'character'\r\nname = '{name}'\r\naliases = ['{alias}']\r\n[properties]\r\nage = '{age}'\r\n+++\r\n\r\nAu port.\r\n"
    )
}

fn rule(text: &str, dependencies: &[Value], evidence: &[SourceRef]) -> Value {
    json!({"schema_version": 1, "scope": {"kind": "book"}, "decision": text,
        "rationale": "Maintenir la cohérence.", "dependencies": dependencies, "evidence": evidence})
}

fn depends_on(decision: &Decision) -> Value {
    json!({"kind": "decision", "decision_id": decision.summary.id, "revision": decision.version.revision})
}

fn request(candidate: &Candidate) -> Request {
    Request {
        schema_version: 1,
        candidates: vec![Mutation::Entity {
            candidate_id: candidate.id,
            revision: candidate.revision.clone(),
        }],
        scan_documents: None,
        limits: Limits::default(),
    }
}

#[test]
fn freezes_grouped_renames_attributes_and_rules_without_activating_them() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let original = ORIGINAL.replace("Nora voit le quai.", "Nora voit le quai. La Vigie attend.");
    project
        .import(&fixture.file("first.md", &original))
        .unwrap();
    project
        .import(&fixture.file("second.md", "Maëlle attend.\r\n"))
        .unwrap();
    let with_locale_form = |name, age| {
        entity(name, "la garde", age).replace(
            "[properties]",
            "[locale_forms]\r\n'fr-FR' = ['La Vigie']\r\n[properties]",
        )
    };
    let target = fixture.entity(&with_locale_form("Maëlle", 20));
    let homonym = fixture.entity(&entity("Maëlle", "la vendeuse", 24));
    let new_markdown = with_locale_form("Nora", 21);
    let rename = fixture.rename(&target, &new_markdown);
    let evidence = fixture.source();
    let dependency = json!({"kind": "entity", "entity_id": target.id, "revision": target.revision});
    let first = fixture.approve(&fixture.decision(
        &rule(
            "La garde ouvre le port.",
            &[dependency],
            std::slice::from_ref(&evidence),
        ),
        None,
    ));
    let second = fixture.approve(&fixture.decision(
        &rule("Le phare s'allume ensuite.", &[depends_on(&first)], &[]),
        None,
    ));
    let third = fixture.approve(&fixture.decision(
        &rule("Le départ suit le phare.", &[depends_on(&second)], &[]),
        None,
    ));
    let canon_path = fixture.file("canon.json", json!({
        "schema_version":1,
        "entry":{"kind":"event", "state":"occurred", "title":"Départ"},
        "authority":"world_bible", "evidence":[evidence],
        "dependencies":[{"relation":"depends_on", "target":depends_on(&third), "evidence":evidence}],
    }).to_string());
    let event = project.propose_canon(&canon_path, None, "Author").unwrap();
    project
        .review_canon(event.id, &event.revision, "Author", true)
        .unwrap();

    let proposed_rule = fixture.decision(
        &rule(
            "Le phare s'allume au crépuscule.",
            &[depends_on(&first)],
            &[],
        ),
        Some(&second),
    );
    let mut request = request(&rename);
    request.candidates.push(Mutation::Decision {
        decision_id: second.summary.id,
        revision: proposed_rule.version.revision.clone(),
    });
    request.scan_documents = Some(vec![evidence.document_id]);
    let manifest = fs::read(fixture.root.join(".narrative/manifest.json")).unwrap();
    let catalog = fs::read(fixture.root.join("bible/catalog.json")).unwrap();
    let decisions = fs::read(fixture.root.join("bible/decisions/index.json")).unwrap();

    let receipt = project.preview_change_impact(request.clone()).unwrap();
    let reopened = Project::open(&fixture.root).unwrap();
    let review = reopened
        .review_change_impact(&receipt.change_sha256)
        .unwrap();
    assert_eq!(review.status, ReviewStatus::NeedsReview);
    assert_eq!(
        project
            .preview_change_impact(request)
            .unwrap()
            .change_sha256,
        receipt.change_sha256
    );
    let report = review.report;
    assert_eq!(report.overlay[0].before, target.markdown);
    assert_eq!(report.overlay[0].after, new_markdown);
    assert!(matches!(
        report.overlay[0].changes.as_slice(),
        [Change::Rename { .. }, Change::Attributes { .. }]
    ));
    assert_eq!(report.overlay[1].before, second.json);
    assert_eq!(report.overlay[1].after, proposed_rule.json);
    assert!(matches!(
        report.overlay[1].changes.as_slice(),
        [Change::Rule { .. }]
    ));
    assert_eq!(receipt.dependent_records, 3);
    let transitive = report
        .dependencies
        .records
        .iter()
        .find(|item| item.affected.node == Node::Record(event.id))
        .unwrap();
    assert_eq!(transitive.root, Node::Decision(second.summary.id));
    assert_eq!(transitive.path.len(), 2);
    let last = &report.dependencies.edges[transitive.path[1]];
    assert_eq!(last.dependent.revision, event.revision);
    assert_eq!(last.pinned_reference.node, Node::Decision(third.summary.id));
    assert_eq!(last.evidence_state, Some(ReferenceState::Current));
    assert!(report.coverage.dependency_graph.missing_or_stale_evidence > 0);

    assert_eq!(receipt.candidate_mentions, 4);
    assert_eq!(receipt.unresolved_mentions, 1);
    let mention = &report.mentions[0];
    assert_eq!(mention.matched_text, "MAE\u{308}LLE");
    assert_eq!(
        mention.source.byte_range.slice(&original),
        Some(mention.matched_text.as_str())
    );
    assert_eq!(mention.changed_entities, [target.id]);
    assert!(mention.possible_entities.contains(&homonym.id));
    let locale_form = report
        .mentions
        .iter()
        .find(|mention| mention.matched_text == "La Vigie")
        .unwrap();
    assert_eq!(locale_form.possible_entities, [target.id]);
    assert_eq!(
        locale_form.source.byte_range.slice(&original),
        Some("La Vigie")
    );
    assert_eq!(
        report.coverage.manuscript.chapters[1].state,
        ChapterScanState::OutsideScope
    );
    assert_eq!(
        fs::read(fixture.root.join("manuscript/first.md")).unwrap(),
        original.as_bytes()
    );
    assert_eq!(
        fs::read(fixture.root.join(".narrative/manifest.json")).unwrap(),
        manifest
    );
    assert_eq!(
        fs::read(fixture.root.join("bible/catalog.json")).unwrap(),
        catalog
    );
    assert_eq!(
        fs::read(fixture.root.join("bible/decisions/index.json")).unwrap(),
        decisions
    );
    assert_eq!(reopened.chapter(1).unwrap().source(), original);
    assert_eq!(
        reopened.catalog_entity(target.id, None).unwrap().revision,
        target.revision
    );
}

#[test]
fn notices_external_edits_and_byte_identical_restores_and_keeps_old_reports() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    project.import(&fixture.file("draft.md", ORIGINAL)).unwrap();
    let frozen = project.chapter(1).unwrap();
    let original = frozen.revision();
    let entity = fixture.entity(&entity("Maëlle", "la garde", 20));
    let candidate = fixture.rename(&entity, &entity.markdown.replace("'Maëlle'", "'Nora'"));
    let request = request(&candidate);
    let report = project.preview_change_impact(request.clone()).unwrap();

    let working = fixture.root.join("manuscript/draft.md");
    fs::write(&working, "Changed outside Plume.\n").unwrap();
    assert_eq!(
        project
            .review_change_impact(&report.change_sha256)
            .unwrap()
            .status,
        ReviewStatus::Stale
    );
    let before_index = project.preview_change_impact(request.clone()).unwrap();
    let before_index = project
        .review_change_impact(&before_index.change_sha256)
        .unwrap()
        .report;
    assert_eq!(
        before_index.coverage.manuscript.chapters[0].state,
        ChapterScanState::StaleWorkingSource
    );
    assert!(before_index.mentions.is_empty());
    project.index_changed().unwrap();
    let updated = project.chapter(1).unwrap();
    project
        .restore_chapter(1, updated.revision().id, original.id)
        .unwrap();
    let restored = project.chapter(1).unwrap();
    assert_eq!(restored.revision().sha256, original.sha256);
    assert_ne!(restored.revision().id, original.id);
    let old = project.review_change_impact(&report.change_sha256).unwrap();
    assert_eq!(old.status, ReviewStatus::Stale);
    assert_eq!(old.report.mentions[0].source.revision_id, original.id);
    assert_eq!(project.load_snapshot(original).unwrap(), ORIGINAL);

    let refreshed = project.preview_change_impact(request.clone()).unwrap();
    project
        .reject_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(
        project
            .review_change_impact(&refreshed.change_sha256)
            .unwrap()
            .status,
        ReviewStatus::Stale
    );
    assert!(matches!(
        project.preview_change_impact(request),
        Err(Error::ChangeImpact(ChangeError::StaleCandidate(_)))
    ));
    let path = fixture.root.join(format!(
        ".narrative/change-impact/{}.json",
        refreshed.change_sha256
    ));
    fs::write(path, b"{}\n").unwrap();
    assert!(matches!(
        project.review_change_impact(&refreshed.change_sha256),
        Err(Error::ChangeImpact(ChangeError::CorruptReport))
    ));
}

#[test]
fn bounds_depth_edges_and_lexical_scans_and_reports_a_stable_id_cycle() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    project.import(&fixture.file("scan.md", ORIGINAL)).unwrap();
    let entity = fixture.entity(&entity("Maëlle", "la garde", 20));
    let rename = fixture.rename(&entity, &entity.markdown.replace("'Maëlle'", "'Nora'"));
    let a = fixture.approve(&fixture.decision(&rule("La porte reste fermée.", &[], &[]), None));
    let b =
        fixture.approve(&fixture.decision(&rule("Le garde attend.", &[depends_on(&a)], &[]), None));
    let a2 = fixture.approve(&fixture.decision(
        &rule("La porte s'ouvre au signal.", &[depends_on(&b)], &[]),
        Some(&a),
    ));
    let a3 = fixture.decision(
        &rule("La porte s'ouvre au second signal.", &[depends_on(&b)], &[]),
        Some(&a2),
    );
    let mut request = request(&rename);
    request.candidates.push(Mutation::Decision {
        decision_id: a3.summary.id,
        revision: a3.version.revision,
    });
    let report = |request| {
        let preview = project.preview_change_impact(request).unwrap();
        project
            .review_change_impact(&preview.change_sha256)
            .unwrap()
            .report
    };
    let full = report(request.clone());
    assert!(full.coverage.dependency_graph.cycle_detected);
    assert_eq!(
        full.coverage
            .dependency_graph
            .stale_or_unresolved_references,
        1
    );
    assert_eq!(full.dependencies.records.len(), 1);
    assert_eq!(
        full.dependencies.records[0].affected.node,
        Node::Decision(b.summary.id)
    );

    request.limits.dependency_depth = 1;
    request.limits.manuscript_bytes = 1;
    let partial = report(request.clone());
    assert!(partial.coverage.dependency_graph.depth_limit_reached);
    assert_eq!(partial.dependencies.edges.len(), 1);
    assert_eq!(
        partial.coverage.manuscript.chapters[0].state,
        ChapterScanState::ByteLimit
    );
    assert!(partial.mentions.is_empty());

    request.limits = Limits {
        dependency_edges: 1,
        mentions: 1,
        ..Limits::default()
    };
    let partial = report(request.clone());
    assert!(partial.coverage.dependency_graph.edge_limit_reached);
    assert_eq!(
        partial.coverage.manuscript.chapters[0].state,
        ChapterScanState::MentionLimit
    );
    assert_eq!(partial.mentions.len(), 1);

    request.limits = Limits::default();
    let preview = project.preview_change_impact(request.clone()).unwrap();
    fs::write(fixture.root.join("BOOK.md"), "A new rule for the author.\n").unwrap();
    assert_eq!(
        project
            .review_change_impact(&preview.change_sha256)
            .unwrap()
            .status,
        ReviewStatus::Stale
    );
    let Mutation::Entity { revision, .. } = &mut request.candidates[0] else {
        panic!("expected a rename")
    };
    revision.sha256 = ContentHash::of(b"wrong revision hash");
    assert!(matches!(
        project.preview_change_impact(request),
        Err(Error::ChangeImpact(ChangeError::StaleCandidate(_)))
    ));
}
