use narrative_core::SourceRef;
use narrative_project::{
    Error, Project, ReferenceState,
    canon::CanonRecord,
    change_impact::{Assessment, ChangeError, Limits, Mutation, Request, Review, ReviewStatus},
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

const SOURCE: &str = "\u{feff}The ship waits.\r\n\r\n***\r\n\r\nMara notices the empty lantern.\r\n\r\n***\r\n\r\nThe wind falls.\r\n";

struct Fixture {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Drafts");
        let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        let chapter = scratch.path().join("harbour.md");
        fs::write(&chapter, SOURCE).unwrap();
        project.import(&chapter).unwrap();
        Self {
            scratch,
            root,
            project,
        }
    }

    fn evidence(&self, scene: usize) -> SourceRef {
        let chapter = self.project.chapter(1).unwrap();
        chapter.revision().source_ref(
            chapter.chapter().document_id,
            &chapter.revision().scenes[scene - 1].blocks[0],
        )
    }

    fn event(&self, title: &str, tick: i64, scene: usize) -> Value {
        json!({"schema_version":1, "entry":{"kind":"event","title":title,"state":"occurred"},
            "authority":"manuscript", "story_time":{"kind":"exact","tick":tick}, "evidence":[self.evidence(scene)]})
    }

    fn propose(&self, definition: &Value, before: Option<&CanonRecord>) -> CanonRecord {
        let path = self.scratch.path().join("record.json");
        fs::write(&path, format!("\u{feff}{definition}\r\n")).unwrap();
        self.project
            .propose_canon(
                &path,
                before.map(|record| (record.id, record.revision.clone())),
                "Author",
            )
            .unwrap()
    }

    fn approve(&self, definition: &Value) -> CanonRecord {
        let record = self.propose(definition, None);
        self.project
            .review_canon(record.id, &record.revision, "Author", true)
            .unwrap()
    }

    fn preview(&self, candidates: &[&CanonRecord], edges: usize) -> (Request, Review) {
        let request = Request {
            schema_version: 1,
            candidates: candidates
                .iter()
                .map(|record| Mutation::Canon {
                    record_id: record.id,
                    revision: record.revision.clone(),
                })
                .collect(),
            scan_documents: None,
            limits: Limits {
                dependency_edges: edges,
                ..Limits::default()
            },
        };
        let receipt = self.project.preview_change_impact(request.clone()).unwrap();
        let review = self
            .project
            .review_change_impact(&receipt.change_sha256)
            .unwrap();
        (request, review)
    }
}

fn relation(kind: &str, target: &CanonRecord, evidence: SourceRef) -> Value {
    json!({"relation": kind, "target":{"kind":"record", "record_id":target.id, "revision":target.revision}, "evidence":evidence})
}

#[test]
fn checks_incoming_and_outgoing_precedence_against_the_group_and_respects_the_link_limit() {
    let fixture = Fixture::new();
    let closing = fixture.event("The harbour closes", 30, 3);
    let last = fixture.approve(&closing);
    let mut launching = fixture.event("The ferry leaves", 20, 2);
    launching["dependencies"] = json!([relation("precedes", &last, fixture.evidence(2))]);
    let middle = fixture.approve(&launching);
    let mut arriving = fixture.event("The crew arrives", 10, 1);
    arriving["dependencies"] = json!([relation("precedes", &middle, fixture.evidence(1))]);
    let first = fixture.approve(&arriving);

    launching["story_time"] = json!({"kind":"approximate","earliest":9,"latest":11});
    let uncertain = fixture.propose(&launching, Some(&middle));
    let (_, review) = fixture.preview(&[&uncertain], 12);
    let checks = review.report.continuity.unwrap().links;
    assert_eq!(checks.len(), 2);
    assert_eq!(
        checks
            .iter()
            .find(|item| item.declaring.node
                == narrative_project::change_impact::Node::Record(first.id))
            .unwrap()
            .after,
        Assessment::Unresolved
    );
    assert_eq!(
        checks
            .iter()
            .find(|item| item.declaring.node
                == narrative_project::change_impact::Node::Record(middle.id))
            .unwrap()
            .after,
        Assessment::Consistent
    );
    fixture
        .project
        .review_canon(uncertain.id, &uncertain.revision, "Author", false)
        .unwrap();

    launching["story_time"] = json!({"kind":"exact","tick":5});
    let moved = fixture.propose(&launching, Some(&middle));
    let mut closing_early = closing;
    closing_early["story_time"]["tick"] = json!(4);
    let moved_last = fixture.propose(&closing_early, Some(&last));
    let canon_path = fixture
        .root
        .join(format!("bible/canon/records/{}.json", middle.id));
    let exact = fs::read(&canon_path).unwrap();
    let (request, review) = fixture.preview(&[&moved, &moved_last], 12);
    assert_eq!(review.status, ReviewStatus::NeedsReview);
    assert_eq!(review.report.overlay[0].before, middle.json);
    assert_eq!(review.report.overlay[0].after, moved.json);
    let checks = review.report.continuity.unwrap().links;
    assert_eq!(checks.len(), 2);
    assert!(
        checks
            .iter()
            .all(|item| item.before == Assessment::Consistent
                && item.after == Assessment::ConfirmedConflict)
    );
    assert_eq!(checks[0].target.revision, last.revision);
    assert_eq!(fs::read(canon_path).unwrap(), exact);
    assert_eq!(
        fixture
            .project
            .load_snapshot(fixture.project.chapter(1).unwrap().revision())
            .unwrap(),
        SOURCE
    );
    let (_, limited) = fixture.preview(&[&moved, &moved_last], 1);
    let limited = limited.report.continuity.unwrap();
    assert!(limited.link_limit_reached);
    assert_eq!(limited.links.len(), 1);

    let receipt = fixture
        .project
        .preview_change_impact(request.clone())
        .unwrap();
    fixture
        .project
        .review_canon(moved_last.id, &moved_last.revision, "Author", true)
        .unwrap();
    assert_eq!(
        fixture
            .project
            .review_change_impact(&receipt.change_sha256)
            .unwrap()
            .status,
        ReviewStatus::Stale
    );
    assert!(matches!(
        fixture.project.preview_change_impact(request),
        Err(Error::ChangeImpact(ChangeError::StaleCandidate(_)))
    ));
    let (_, review) = fixture.preview(&[&moved], 12);
    let links = review.report.continuity.unwrap().links;
    assert_eq!(links[0].reference_state, ReferenceState::Stale);
    assert_eq!(links[0].after, Assessment::Unresolved);
    assert_eq!(links[0].target.revision, last.revision);
}

#[test]
fn reports_reader_and_character_shifts_on_separate_axes_and_checks_foreshadowing() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let entity = fixture.scratch.path().join("mara.md");
    fs::write(
        &entity,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Mara'\n+++\n",
    )
    .unwrap();
    let draft = project.propose_entity(&entity, None).unwrap();
    let character = project
        .approve_entity_candidate(draft.id, &draft.revision)
        .unwrap();
    let character_ref = json!({"entity_id":character.id, "revision":character.revision});
    let first = project.canon_scene(1, 1).unwrap();
    let last = project.canon_scene(1, 3).unwrap();
    let mut reveal = fixture.event("PRIVATE: the empty lantern is the signal", 10, 3);
    reveal["visibility"] = json!({"kind":"disclosed", "reader_from":last, "characters":[{"character":character_ref,"from":last,"learned_at":10}]});
    let active = fixture.approve(&reveal);
    let mut clue = fixture.event("Mara examines the lantern", 7, 2);
    clue["dependencies"] = json!([relation("foreshadows", &active, fixture.evidence(2))]);
    fixture.approve(&clue);
    reveal["visibility"]["reader_from"] = json!(first);
    reveal["visibility"]["characters"][0]["from"] = json!(first);
    reveal["visibility"]["characters"][0]["learned_at"] = json!(18);
    let candidate = fixture.propose(&reveal, Some(&active));
    let options = project.change_impact_candidates().unwrap();
    assert_eq!(options.len(), 1);
    assert_eq!(
        serde_json::to_value(&options[0]).unwrap()["changes"],
        json!(["revelation"])
    );

    let (_, preview) = fixture.preview(&[&candidate], 8);
    let result = serde_json::to_value(preview.report.continuity.unwrap()).unwrap();
    assert_eq!(result["audiences"][0]["audience"]["kind"], "reader");
    assert_eq!(result["audiences"][0]["manuscript_order"], "earlier");
    assert_eq!(result["audiences"][0]["story_time"], Value::Null);
    assert_eq!(
        result["audiences"][1]["audience"]["entity_id"],
        json!(character.id)
    );
    assert_eq!(result["audiences"][1]["manuscript_order"], "earlier");
    assert_eq!(result["audiences"][1]["story_time"], "later");
    assert_eq!(result["links"][0]["relation"], "foreshadows");
    assert_eq!(result["links"][0]["before"], "consistent");
    assert_eq!(result["links"][0]["after"], "confirmed_conflict");
    let (_, limited) = fixture.preview(&[&candidate], 1);
    assert!(limited.report.continuity.unwrap().audience_limit_reached);

    use narrative_project::canon::{Audience, CanonQuery};
    let query = project
        .query_canon(CanonQuery {
            audience: Audience::Reader,
            at: first,
            during: None,
            limit: 10,
        })
        .unwrap();
    assert!(query.records.is_empty());
    assert_eq!(
        project
            .canon_record(active.id, Some(active.revision.id))
            .unwrap()
            .json,
        active.json
    );
}
