use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Decision, DecisionError, DecisionRevision, DecisionStatus, Error, Project, ReferenceState,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Barrier};
use uuid::Uuid;

const FIRST: &str = "Ouvrir la lettre au second signal.";
const SUCCESSOR: &str = "Attendre l’aube avant d’ouvrir la lettre.";
const AUTHOR: &str = "Synthetic author";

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

    fn propose(&self, definition: &Value) -> Decision {
        self.project
            .propose_decision(
                &self.file("candidate.json", definition.to_string()),
                None,
                AUTHOR,
            )
            .unwrap()
    }

    fn approve(&self, candidate: &Decision) -> Decision {
        self.project
            .approve_decision(candidate.summary.id, &candidate.version.revision, AUTHOR)
            .unwrap()
    }

    fn add_source(&self) -> SourceRef {
        let chapter = self.file(
            "chapter.md",
            "Maëlle attend le second signal.\r\n\r\nLe second signal est écrit sur un billet.\r\n",
        );
        self.project.import(&chapter).unwrap();
        let frozen = self.project.chapter(1).unwrap();
        let revision = frozen.revision();
        revision.source_ref(frozen.chapter().document_id, &revision.scenes[0].blocks[0])
    }
}

fn definition(text: &str) -> Value {
    json!({"schema_version": 1, "scope": {"kind": "book"}, "decision": text,
        "rationale": "Garder l’attente de Maëlle cohérente.", "visibility": "author_only",
        "constraints": ["La lettre reste fermée jusque-là."], "alternatives": ["Ouvrir la lettre au premier signal."]})
}

fn decision_link(id: Uuid, revision: &DecisionRevision) -> Value {
    json!({"kind": "decision", "decision_id": id, "revision": revision})
}

#[test]
fn reopen_preview_and_approval_preserve_the_active_decision_and_its_history() {
    let fixture = Fixture::new();
    let reference = fixture.add_source();
    let mut original = definition(FIRST);
    original["evidence"] = json!([reference]);
    let bytes = format!(
        "\u{feff}{}\r\n",
        serde_json::to_string_pretty(&original).unwrap()
    );
    let path = fixture.file("original.json", &bytes);
    let proposed = fixture
        .project
        .propose_decision(&path, None, AUTHOR)
        .unwrap();
    let id = proposed.summary.id;
    assert_eq!(proposed.status, DecisionStatus::Proposed);
    assert!(fixture.project.decisions(false).unwrap().is_empty());
    assert_eq!(
        proposed.version.revision.sha256,
        ContentHash::of(bytes.as_bytes())
    );
    let active = fixture.approve(&proposed);
    let active_revision = active.version.revision;

    let mut dependent = definition("Le garde annonce la règle près du quai.");
    dependent["dependencies"] = json!([decision_link(id, &active_revision)]);
    let dependent = fixture.propose(&dependent);
    let dependent = fixture.approve(&dependent);
    let mut ignored = definition("Un autre auteur envisage une carte.");
    ignored["dependencies"] = json!([decision_link(id, &active_revision)]);
    fixture.propose(&ignored);

    let opened = fixture
        .project
        .reopen_decision(id, &active_revision, AUTHOR)
        .unwrap();
    assert_eq!(opened.status, DecisionStatus::Reopened);
    assert_ne!(opened.version.revision.id, active_revision.id);
    assert_eq!(opened.version.revision.sha256, active_revision.sha256);
    assert_eq!(
        fixture.project.decision(id, None).unwrap().version.revision,
        active_revision
    );
    let changed = fixture.file("next.json", original.to_string().replace(FIRST, SUCCESSOR));
    let successor = fixture
        .project
        .revise_decision(id, &opened.version.revision, &changed, AUTHOR)
        .unwrap();
    assert_eq!(successor.version.base.as_ref(), Some(&active_revision));
    assert_eq!(
        successor.version.parent.as_ref(),
        Some(&opened.version.revision)
    );
    let registry = fixture.root.join("bible/decisions/index.json");
    let manuscript = fixture.root.join("manuscript/chapter.md");
    let registry_before = fs::read(&registry).unwrap();
    let manuscript_before = fs::read(&manuscript).unwrap();
    let preview = fixture
        .project
        .preview_decision_impact(id, &successor.version.revision)
        .unwrap();
    assert_eq!(preview.active_revision.as_ref(), Some(&active_revision));
    assert_eq!(preview.before.unwrap().decision, FIRST);
    assert_eq!(preview.after.decision, SUCCESSOR);
    assert_eq!(preview.coverage.scope, "direct_explicit_references");
    assert_eq!(preview.coverage.active_decisions_checked, 1);
    assert_eq!(preview.evidence.len(), 2);
    assert!(preview.evidence.iter().all(
        |evidence| evidence.reference == reference && evidence.state == ReferenceState::Current
    ));
    assert_eq!(preview.dependents.len(), 1);
    let impact = &preview.dependents[0];
    assert_eq!(impact.decision_id, dependent.summary.id);
    assert_eq!(impact.revision, dependent.version.revision);
    assert_eq!(impact.pinned_target, active_revision);
    assert_eq!(impact.state, ReferenceState::Current);
    assert_eq!(impact.classification, "review_only");
    assert_eq!(fs::read(&registry).unwrap(), registry_before);
    assert_eq!(fs::read(&manuscript).unwrap(), manuscript_before);

    assert!(matches!(
        fixture
            .project
            .approve_decision(id, &opened.version.revision, AUTHOR),
        Err(Error::Decision(DecisionError::Stale(_)))
    ));
    let accepted = fixture.approve(&successor);
    assert_eq!(accepted.status, DecisionStatus::Approved);
    let reopened = Project::open(&fixture.root).unwrap();
    assert_eq!(
        reopened.decision(id, None).unwrap().version.revision,
        accepted.version.revision
    );
    let historical = reopened.decision(id, Some(active_revision.id)).unwrap();
    assert_eq!(historical.status, DecisionStatus::Superseded);
    assert_eq!(historical.json.as_bytes(), bytes.as_bytes());
    assert_eq!(historical.version.events.last().unwrap().actor, AUTHOR);
    assert_eq!(
        reopened
            .decision(dependent.summary.id, None)
            .unwrap()
            .version
            .revision,
        dependent.version.revision
    );
    assert_eq!(fs::read(manuscript).unwrap(), manuscript_before);
    let follow_up = reopened
        .reopen_decision(id, &accepted.version.revision, AUTHOR)
        .unwrap();
    let report = reopened
        .preview_decision_impact(id, &follow_up.version.revision)
        .unwrap();
    assert_eq!(report.dependents[0].state, ReferenceState::Stale);
    assert_eq!(report.dependents[0].pinned_target, active_revision);
}

#[test]
fn provisional_and_rejected_successors_leave_the_previous_approval_in_force() {
    let fixture = Fixture::new();
    let base = fixture.approve(&fixture.propose(&definition(FIRST)));
    let id = base.summary.id;
    let candidate = fixture
        .project
        .propose_decision(
            &fixture.file("proposal.json", definition(SUCCESSOR).to_string()),
            Some((id, Some(base.version.revision.clone()))),
            AUTHOR,
        )
        .unwrap();
    let revision = &candidate.version.revision;
    let provisional = fixture
        .project
        .mark_decision_provisional(id, revision, AUTHOR)
        .unwrap();
    assert_eq!(provisional.status, DecisionStatus::Provisional);
    assert_eq!(
        fixture
            .project
            .decision(id, None)
            .unwrap()
            .definition
            .decision,
        FIRST
    );
    let rejected = fixture
        .project
        .reject_decision(id, revision, AUTHOR)
        .unwrap();
    assert_eq!(rejected.status, DecisionStatus::Rejected);
    assert!(matches!(
        fixture.project.approve_decision(id, revision, AUTHOR),
        Err(Error::Decision(DecisionError::NoCandidate(_)))
    ));
    assert_eq!(
        fixture.project.decision(id, None).unwrap().version.revision,
        base.version.revision
    );
    assert_eq!(
        fixture
            .project
            .decision(id, Some(revision.id))
            .unwrap()
            .status,
        DecisionStatus::Rejected
    );
}

#[test]
fn preview_reports_stale_evidence_and_dependency_revisions_and_approval_refuses_them() {
    let fixture = Fixture::new();
    let reference = fixture.add_source();
    let entity = fixture
        .project
        .propose_entity(
            &fixture.file(
                "person.md",
                "+++\nschema_version = 1\nkind = \"character\"\nname = \"Maëlle\"\n+++\n",
            ),
            None,
        )
        .unwrap();
    let entity = fixture
        .project
        .approve_entity_candidate(entity.id, &entity.revision)
        .unwrap();
    let mut proposal = definition(FIRST);
    proposal["evidence"] = json!([reference]);
    proposal["dependencies"] =
        json!([{"kind": "entity", "entity_id": entity.id, "revision": entity.revision}]);
    let initial = fixture.approve(&fixture.propose(&proposal));
    let id = initial.summary.id;
    let draft = fixture
        .project
        .reopen_decision(id, &initial.version.revision, AUTHOR)
        .unwrap();

    fixture
        .project
        .save_chapter(1, reference.revision_id, "Maëlle attend à l’aube.\n")
        .unwrap();
    let corrected = fixture.file(
        "rename.md",
        "+++\nschema_version = 1\nkind = \"character\"\nname = \"Maëlle Perrin\"\n+++\n",
    );
    let corrected = fixture
        .project
        .propose_entity(&corrected, Some((entity.id, entity.revision)))
        .unwrap();
    fixture
        .project
        .approve_entity_candidate(corrected.id, &corrected.revision)
        .unwrap();
    let preview = fixture
        .project
        .preview_decision_impact(id, &draft.version.revision)
        .unwrap();
    assert_eq!(preview.evidence.len(), 2);
    assert_eq!(preview.dependencies.len(), 2);
    assert!(
        preview
            .evidence
            .iter()
            .all(|entry| entry.state == ReferenceState::Stale)
    );
    assert!(
        preview
            .dependencies
            .iter()
            .all(|entry| entry.state == ReferenceState::Stale)
    );
    assert!(matches!(
        fixture
            .project
            .approve_decision(id, &draft.version.revision, AUTHOR),
        Err(Error::Decision(DecisionError::InvalidEvidence(_)))
    ));
    let mut without_evidence = proposal;
    without_evidence["evidence"] = json!([]);
    let revised = fixture
        .project
        .revise_decision(
            id,
            &draft.version.revision,
            &fixture.file("revised.json", without_evidence.to_string()),
            AUTHOR,
        )
        .unwrap();
    assert!(matches!(
        fixture
            .project
            .approve_decision(id, &revised.version.revision, AUTHOR),
        Err(Error::Decision(DecisionError::InvalidDependency(_)))
    ));
    assert_eq!(
        fixture.project.decision(id, None).unwrap().version.revision,
        initial.version.revision
    );
}

#[test]
fn concurrent_acceptance_of_one_candidate_records_one_supersession() {
    let fixture = Fixture::new();
    let active = fixture.approve(&fixture.propose(&definition(FIRST)));
    let id = active.summary.id;
    let candidate = fixture
        .project
        .reopen_decision(id, &active.version.revision, AUTHOR)
        .unwrap();
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let apply = || {
            barrier.wait();
            fixture.approve(&candidate)
        };
        let a = scope.spawn(apply);
        let b = scope.spawn(apply);
        assert_eq!(
            a.join().unwrap().version.revision,
            b.join().unwrap().version.revision
        );
    });
    let current = fixture.project.decision(id, None).unwrap();
    assert_eq!(current.version.events.len(), 2);
    assert_eq!(current.status, DecisionStatus::Approved);
    let previous = fixture
        .project
        .decision(id, Some(active.version.revision.id))
        .unwrap();
    assert_eq!(previous.version.events.len(), 3);
    assert_eq!(previous.status, DecisionStatus::Superseded);
}
