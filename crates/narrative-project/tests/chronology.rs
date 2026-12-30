//! Contradictions between recorded dates and delays, and what must not count as one (KT04, KT10).

use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Error, PatchEdit, PatchProposal, Project, RevisionBinding,
    canon::{AuditFinding, CanonError, CanonRecord, CanonStatus},
    change_impact::{
        Limits, Mutation, Request,
        repairs::{
            Disposition as Choice, Group, Issue, Request as RepairRequest, ScenePatch, StageStatus,
        },
    },
    chronology::{Certainty, Conflict, Order, Reason, Statement},
    knowledge::{
        AssertionRef, Chronology, Disposition, EventPair, NarrativeScope, Records, SceneBoundary,
        StateQuery, StateView, Value as FactValue,
    },
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

/// The second chapter goes back to the departure.
const CHAPTERS: [(&str, &str); 3] = [
    (
        "harbour.md",
        "\u{feff}The ferry docked three days after it left.\r\n\r\nCamille, sixteen now, walked home.\r\n",
    ),
    (
        "earlier.md",
        "The ferry left the island.\n\nCamille was fourteen.\n\nLong before that, the well was dug.\n",
    ),
    ("gate.md", "The gate was shut before noon.\n"),
];
const DOCKED: (usize, usize) = (1, 0);
const GATE: (usize, usize) = (3, 0);
const HOME: (usize, usize) = (1, 1);
const LEFT: (usize, usize) = (2, 0);
const YOUNG: (usize, usize) = (2, 1);
const WELL: (usize, usize) = (2, 2);

struct Book {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

fn at(tick: i64) -> Value {
    json!({"kind": "exact", "tick": tick})
}

fn about(earliest: i64, latest: i64) -> Value {
    json!({"kind": "approximate", "earliest": earliest, "latest": latest})
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("voyage");
        let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        for (name, text) in CHAPTERS {
            let file = scratch.path().join(name);
            fs::write(&file, text).unwrap();
            project.import(&file).unwrap();
        }
        Self {
            scratch,
            root,
            project,
        }
    }

    fn passage(&self, (chapter, block): (usize, usize)) -> SourceRef {
        let chapter = self.project.chapter(chapter).unwrap();
        let revision = chapter.revision();
        revision.source_ref(
            chapter.chapter().document_id,
            &revision.scenes[0].blocks[block],
        )
    }

    fn event(&self, title: &str, place: (usize, usize), time: Value) -> Value {
        json!({"schema_version": 1, "authority": "manuscript", "story_time": time,
            "entry": {"kind": "event", "title": title, "state": "occurred"},
            "evidence": [self.passage(place)], "dependencies": []})
    }

    fn before(&self, target: &CanonRecord, place: (usize, usize), gap: Value) -> Value {
        let mut link = json!({"relation": "precedes", "evidence": self.passage(place),
            "target": {"kind": "record", "record_id": target.id, "revision": target.revision}});
        if !gap.is_null() {
            link["gap"] = gap;
        }
        link
    }

    fn propose(
        &self,
        definition: &Value,
        base: Option<&CanonRecord>,
    ) -> narrative_project::Result<CanonRecord> {
        let file = self.scratch.path().join("event.json");
        fs::write(&file, definition.to_string()).unwrap();
        self.project.propose_canon(
            &file,
            base.map(|record| (record.id, record.revision.clone())),
            "Author",
        )
    }

    fn accept(&self, candidate: &CanonRecord) -> narrative_project::Result<CanonRecord> {
        self.project
            .review_canon(candidate.id, &candidate.revision, "Author", true)
    }

    fn approve(&self, definition: &Value) -> CanonRecord {
        self.accept(&self.propose(definition, None).unwrap())
            .unwrap()
    }

    fn check(&self) -> Chronology {
        self.project
            .check_chronology(None, None, NarrativeScope::Author)
            .unwrap()
    }

    fn place(
        &self,
        first: &CanonRecord,
        second: &CanonRecord,
    ) -> narrative_project::chronology::Placement {
        let pair = EventPair {
            first: first.id,
            second: second.id,
        };
        self.project
            .check_chronology(None, Some(pair), NarrativeScope::Author)
            .unwrap()
            .placement
            .unwrap()
    }

    /// The gate shuts at a known time, after the ferry docked.
    fn arrival(&self, gate: i64) -> (CanonRecord, CanonRecord) {
        let gate = self.approve(&self.event("The gate shuts", GATE, at(gate)));
        let mut docked = self.event("The ferry docks", DOCKED, json!({"kind": "unknown"}));
        docked["dependencies"] = json!([self.before(&gate, GATE, Value::Null)]);
        (gate, self.approve(&docked))
    }

    fn departure(&self, docked: &CanonRecord, time: Value) -> Value {
        let mut left = self.event("The ferry leaves", LEFT, time);
        let three_days = json!({"at_least": 3, "at_most": 3});
        left["dependencies"] = json!([self.before(docked, DOCKED, three_days)]);
        left
    }

    fn blocks_translation(&self, chapter: usize) -> bool {
        let chapter = self.project.chapter(chapter).unwrap();
        self.project
            .canon_blocks_translation(&RevisionBinding::new(
                chapter.chapter().document_id,
                chapter.revision(),
            ))
            .unwrap()
    }

    /// Another program edits the last chapter. Its recorded passages wait until it is restored.
    fn rewrite(&self, from: &str, to: &str) {
        let file = self.root.join("manuscript").join(CHAPTERS[2].0);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(from));
        fs::write(file, text.replace(from, to)).unwrap();
    }
}

/// A date or a delay, without its passage.
fn said(conflict: &Conflict, names: &[(&CanonRecord, &str)]) -> Vec<String> {
    let name = |id: &Uuid| {
        names
            .iter()
            .find(|(record, _)| record.id == *id)
            .map_or("?", |(_, name)| *name)
    };
    let mut said: Vec<_> = conflict
        .statements
        .iter()
        .map(|statement| match statement {
            Statement::Time { event_id, .. } => name(event_id).to_owned(),
            Statement::Order { before, after, .. } => {
                format!("{} < {}", name(before), name(after))
            }
        })
        .collect();
    said.sort();
    said
}

#[test]
fn a_possible_deadline_narrows_the_dates_and_an_impossible_one_names_its_passages() {
    let book = Book::new();
    let (gate, docked) = book.arrival(6);
    let left = book.approve(&book.departure(&docked, about(2, 4)));
    let well = book.approve(&book.event("The well is dug", WELL, json!({"kind": "unknown"})));

    // The ferry leaves on day 2, 3 or 4, and docks on day 5, 6 or 7. Only day 5 beats the gate.
    let found = book.check();
    assert!(found.complete && found.conflicts.is_empty());
    assert_eq!(found.checked_events, 4);
    let mut windows: Vec<_> = found
        .windows
        .iter()
        .map(|item| (item.event_id, item.earliest, item.latest, item.estimated))
        .collect();
    let mut expected = vec![
        (docked.id, Some(5), Some(5), true),
        (left.id, Some(2), Some(2), true),
    ];
    windows.sort();
    expected.sort();
    assert_eq!(windows, expected);
    let placed = book.place(&left, &gate);
    assert_eq!(placed.order, Order::Before);
    assert_eq!((placed.at_least, placed.at_most), (Some(4), Some(4)));
    assert_eq!(book.place(&gate, &left).order, Order::After);
    assert_eq!(book.place(&well, &left).order, Order::Unknown);

    // A gate on day 4 leaves no time for the crossing. The first date is only an estimate, so
    // this is a possible contradiction, and it holds nothing back.
    let strict = Book::new();
    let (gate, docked) = strict.arrival(4);
    let left = strict.approve(&strict.departure(&docked, about(2, 4)));
    let names = [(&gate, "gate"), (&docked, "docked"), (&left, "left")];
    let found = strict.check();
    let [conflict] = &found.conflicts[..] else {
        panic!("expected one conflict: {found:?}")
    };
    assert_eq!(conflict.certainty, Certainty::Possible);
    assert_eq!(
        said(conflict, &names),
        ["docked < gate", "gate", "left", "left < docked"]
    );
    assert!(found.windows.is_empty());
    assert_eq!(strict.place(&left, &gate).order, Order::Conflicting);
    assert!(!strict.blocks_translation(1));

    // With an exact departure it is certain. No single link shows it: approval is refused, and
    // the private audit names every statement with its passage.
    let certain = Book::new();
    let (gate, docked) = certain.arrival(4);
    let left = certain
        .propose(&certain.departure(&docked, at(2)), None)
        .unwrap();
    let refused = certain.accept(&left);
    assert!(matches!(refused, Err(Error::Canon(CanonError::Conflict))));
    let receipt = certain
        .project
        .audit_canon(left.id, &left.revision)
        .unwrap();
    let audit = certain
        .project
        .restricted_canon_audit(&receipt.audit_sha256)
        .unwrap();
    let [AuditFinding::ChronologyConflict { statements }] = &audit.findings[..] else {
        panic!("expected one finding: {:?}", audit.findings)
    };
    let evidence: Vec<_> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Order { evidence, .. } => Some(evidence.clone()),
            Statement::Time { .. } => None,
        })
        .collect();
    assert_eq!(evidence.len(), 2);
    assert!(
        [DOCKED, GATE]
            .iter()
            .all(|place| evidence.contains(&certain.passage(*place)))
    );
    assert_eq!(statements.len(), 4);
    assert!(certain.check().conflicts.is_empty());
    certain.approve(&certain.departure(&docked, at(0)));
    assert!(certain.check().conflicts.is_empty());
    assert_eq!(gate.id, audit_gate(statements));
}

fn audit_gate(statements: &[Statement]) -> Uuid {
    statements
        .iter()
        .find_map(|statement| match statement {
            Statement::Time { event_id, time } if time_is(*time, 4) => Some(*event_id),
            _ => None,
        })
        .unwrap()
}

fn time_is(time: narrative_project::canon::StoryTime, expected: i64) -> bool {
    time == narrative_project::canon::StoryTime::Exact { tick: expected }
}

#[test]
fn a_flashback_or_a_changed_passage_is_not_a_contradiction() {
    let book = Book::new();
    // Told in the first chapter, the arrival comes after the departure of the second.
    let (gate, docked) = book.arrival(4);
    let left = book.approve(&book.departure(&docked, json!({"kind": "unknown"})));
    let found = book.check();
    assert!(found.conflicts.is_empty() && found.complete);
    assert!(found.unchecked.is_empty());

    // While the gate's passage reads differently, the gate says nothing about the crossing.
    let mut day_two = book.event("The ferry leaves", LEFT, at(2));
    day_two["dependencies"] = json!([book.before(&docked, LEFT, json!({"at_least": 3}))]);
    book.rewrite("The gate was shut", "The gate stood open");
    let moved = book.propose(&day_two, Some(&left)).unwrap();
    let left = book.accept(&moved).unwrap();
    let found = book.check();
    assert!(found.conflicts.is_empty());
    assert!(
        found
            .unchecked
            .iter()
            .any(|item| item.event_id == gate.id && item.reason == Reason::PassageChanged)
    );
    assert!(!book.blocks_translation(2));

    // Once the author restores it, the contradiction is certain and holds back every chapter it involves.
    book.rewrite("The gate stood open", "The gate was shut");
    let found = book.check();
    assert_eq!(found.conflicts.len(), 1);
    assert_eq!(found.conflicts[0].certainty, Certainty::Confirmed);
    assert!((1..=3).all(|chapter| book.blocks_translation(chapter)));
    let named: Vec<_> = found.events.iter().map(|event| event.id).collect();
    for event in [&gate, &docked, &left] {
        assert!(named.contains(&event.id));
    }
    for (name, text) in CHAPTERS {
        assert_eq!(
            fs::read(book.root.join("manuscript").join(name)).unwrap(),
            text.as_bytes()
        );
    }
}

#[test]
fn an_order_told_from_the_later_event_counts_until_its_event_is_withdrawn() {
    let book = Book::new();
    let left = book.approve(&book.event("The ferry leaves", LEFT, at(10)));
    let mut docked = book.event("The ferry docks", DOCKED, at(12));
    let link = |gap| {
        let mut link = book.before(&left, DOCKED, gap);
        link["relation"] = json!("follows");
        json!([link])
    };
    docked["dependencies"] = link(json!({"at_least": 3}));
    // Two days do not leave room for the three the text states.
    let candidate = book.propose(&docked, None).unwrap();
    assert!(matches!(
        book.accept(&candidate),
        Err(Error::Canon(CanonError::Conflict))
    ));
    docked["dependencies"] = link(json!({"at_least": 2}));
    let docked = book.approve(&docked);
    assert_eq!(book.place(&left, &docked).at_least, Some(2));

    // An edit to another paragraph of the chapter moves the passage without changing it.
    let base = book.project.chapter(2).unwrap().revision().id;
    let text = CHAPTERS[1].1.replace(
        "Camille was fourteen.",
        "That day, Camille turned fourteen.",
    );
    book.project.save_chapter(2, base, &text).unwrap();
    assert!(book.check().unchecked.is_empty());
    assert_eq!(book.place(&left, &docked).at_least, Some(2));

    let withdraw = |record: &CanonRecord| {
        book.project
            .withdraw_canon(record.id, &record.revision, "Author")
    };
    assert_eq!(withdraw(&docked).unwrap().status, CanonStatus::Withdrawn);
    assert_eq!(withdraw(&docked).unwrap().status, CanonStatus::Withdrawn);
    let known: Vec<_> = book.check().events.iter().map(|event| event.id).collect();
    assert!(!known.contains(&docked.id));
    // What the author approved stays readable.
    let kept = book
        .project
        .canon_record(docked.id, Some(docked.revision.id))
        .unwrap();
    assert_eq!(kept.json, docked.json);
}

#[test]
fn a_link_to_an_earlier_version_or_a_plan_never_confirms_a_contradiction() {
    let book = Book::new();
    let gate = book.approve(&book.event("The gate shuts", GATE, json!({"kind": "unknown"})));
    let mut docked = book.event("The ferry docks", DOCKED, json!({"kind": "unknown"}));
    docked["dependencies"] = json!([book.before(&gate, DOCKED, Value::Null)]);
    let docked = book.approve(&docked);
    // The author now says the gate shut first. The older link still names the previous version.
    let mut first = book.event("The gate shuts", GATE, json!({"kind": "unknown"}));
    first["dependencies"] = json!([book.before(&docked, GATE, Value::Null)]);
    let candidate = book.propose(&first, Some(&gate)).unwrap();
    book.accept(&candidate).unwrap();
    let found = book.check();
    assert_eq!(found.conflicts.len(), 1);
    assert_eq!(found.conflicts[0].certainty, Certainty::Possible);
    let [link] = &found.unchecked[..] else {
        panic!("expected the outdated link")
    };
    assert_eq!(link.reason, Reason::EarlierVersion);
    assert_eq!(
        (link.event_id, link.linked_event_id),
        (docked.id, Some(gate.id))
    );

    let mut plan = book.event("A planned return", LEFT, at(-50));
    plan["entry"]["state"] = json!("planned");
    let plan = book.approve(&plan);
    let mut late = book.event("The well is dug", WELL, at(0));
    late["dependencies"] = json!([book.before(&plan, WELL, Value::Null)]);
    book.approve(&late);
    let found = book.check();
    assert_eq!(found.conflicts.len(), 1);
    assert!(
        found
            .unchecked
            .iter()
            .any(|item| item.event_id == plan.id && item.reason == Reason::Planned)
    );
}

#[test]
fn delays_need_ordered_bounds_on_a_precedence_link() {
    let book = Book::new();
    let gate = book.approve(&book.event("The gate shuts", GATE, at(9)));
    let mut docked = book.event("The ferry docks", DOCKED, at(5));
    for gap in [
        json!({}),
        json!({"at_least": 0}),
        json!({"at_most": 0}),
        json!({"at_least": -2, "at_most": 3}),
        json!({"at_least": 4, "at_most": 3}),
    ] {
        docked["dependencies"] = json!([book.before(&gate, GATE, gap)]);
        assert!(matches!(
            book.propose(&docked, None),
            Err(Error::Canon(CanonError::InvalidGap))
        ));
    }
    let mut link = book.before(&gate, GATE, json!({"at_least": 1}));
    link["relation"] = json!("causes");
    docked["dependencies"] = json!([link]);
    assert!(matches!(
        book.propose(&docked, None),
        Err(Error::Canon(CanonError::InvalidGap))
    ));
    // Two exact dates agree with their order but not with the delay between them.
    docked["dependencies"] = json!([book.before(&gate, GATE, json!({"at_most": 3}))]);
    let late = book.propose(&docked, None).unwrap();
    assert!(book.accept(&late).is_err());
    docked["dependencies"] = json!([book.before(&gate, GATE, json!({"at_most": 4}))]);
    book.approve(&docked);
    assert!(book.check().conflicts.is_empty());
}

#[test]
fn a_new_date_shows_the_contradictions_it_creates_beyond_its_own_links() {
    let book = Book::new();
    let (gate, docked) = book.arrival(4);
    let left = book.approve(&book.departure(&docked, at(0)));
    let moved = book
        .propose(&book.departure(&docked, at(2)), Some(&left))
        .unwrap();
    let request = Request {
        schema_version: 1,
        candidates: vec![Mutation::Canon {
            record_id: moved.id,
            revision: moved.revision.clone(),
        }],
        scan_documents: None,
        limits: Limits::default(),
    };
    let receipt = book.project.preview_change_impact(request).unwrap();
    let report = book
        .project
        .review_change_impact(&receipt.change_sha256)
        .unwrap()
        .report;
    let continuity = report.continuity.unwrap();
    // The arrival has no date of its own, so its link with the departure proves nothing.
    assert!(
        continuity
            .links
            .iter()
            .all(|link| { link.after == narrative_project::change_impact::Assessment::Unresolved })
    );
    let shift = continuity.chronology.unwrap();
    assert!(shift.complete && shift.settled.is_empty());
    let names = [(&gate, "gate"), (&docked, "docked"), (&left, "left")];
    assert_eq!(shift.introduced.len(), 1);
    assert_eq!(shift.introduced[0].certainty, Certainty::Confirmed);
    assert_eq!(
        said(&shift.introduced[0], &names),
        ["docked < gate", "gate", "left", "left < docked"]
    );
    assert!(book.check().conflicts.is_empty());

    let chapter = book.project.chapter(2).unwrap();
    let scene = &chapter.revision().scenes[0];
    let patch = ScenePatch {
        document_id: chapter.chapter().document_id,
        scene_id: scene.id,
        proposal: PatchProposal {
            schema_version: 1,
            base_revision_id: chapter.revision().id,
            base_revision: chapter.revision().sha256.clone(),
            operations: vec![PatchEdit::ReplaceBlock {
                block_id: scene.blocks[2].id,
                expected_before_hash: scene.blocks[2].sha256.clone(),
                text: "Long before, the well was dug.\n".into(),
            }],
        },
    };
    let stage = book
        .project
        .stage_repairs(RepairRequest {
            schema_version: 1,
            change_sha256: receipt.change_sha256,
            groups: vec![Group {
                id: Uuid::new_v4(),
                title: "Leave later".into(),
                rationale: "The ferry leaves two days later.".into(),
                disposition: Choice::Selected,
                patches: vec![patch],
                requires: Vec::new(),
            }],
        })
        .unwrap();
    assert_eq!(stage.status, StageStatus::Blocked);
    assert!(stage.stage.issues.iter().any(
        |issue| matches!(issue, Issue::Chronology { conflict } if conflict == &shift.introduced[0])
    ));
}

#[test]
fn growing_older_keeps_both_ages_while_a_correction_replaces_only_its_own() {
    let book = Book::new();
    let file = book.scratch.path().join("camille.md");
    fs::write(
        &file,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Camille'\n+++\n",
    )
    .unwrap();
    let candidate = book.project.propose_entity(&file, None).unwrap();
    let camille = book
        .project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id;
    let home = book.approve(&book.event("Camille walks home", HOME, at(730)));
    let mut young = book.event("Camille leaves", YOUNG, at(0));
    young["dependencies"] = json!([book.before(&home, HOME, Value::Null)]);
    let young = book.approve(&young);

    let property = Uuid::new_v4();
    let age = |amount: &str, event: &CanonRecord, place: (usize, usize)| {
        let source = book.passage(place);
        let chapter = book.project.chapter(place.0).unwrap();
        let quote = source.byte_range.slice(chapter.source()).unwrap();
        json!({"id": Uuid::new_v4(), "revision_id": Uuid::new_v4(), "revision_number": 1,
            "previous": null, "property_id": property, "value": years(amount),
            "story_scope": {"kind": "observed_at", "event_id": event.id},
            "modality": "as_stated", "polarity": "positive", "attribution": {"kind": "narrator"},
            "epistemic_status": {"kind": "observation"}, "authority": "draft",
            "review_status": "pending", "branch": {"kind": "main"}, "supports": [{"id": Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"}, "provenance": {"kind": "text", "anchor": {
                    "source": source, "quote": quote,
                    "span_sha256": ContentHash::of(quote.as_bytes())}}}]})
    };
    let records: Records = serde_json::from_value(json!({
        "schema_version": 1, "project_id": book.project.config().project_id,
        "properties": [{"id": property, "subject_id": camille, "predicate": "age",
            "argument_key": null, "value_type": "quantity", "cardinality": "single"}],
        "assertions": [age("14", &young, YOUNG), age("16", &home, HOME)], "usages": [],
    }))
    .unwrap();
    book.project.save_knowledge_draft(None, &records).unwrap();
    let approve = |revision: Uuid| {
        let records = book.project.load_knowledge().unwrap().unwrap().records;
        let binding = records.assertion_review_binding(revision).unwrap();
        book.project
            .review_knowledge(&binding, Disposition::Approved, "Author")
            .unwrap();
    };
    for record in &records.assertions {
        approve(record.revision_id);
    }
    let age_at = |event: &CanonRecord, chapter: usize, history: bool| {
        let state = book
            .project
            .character_state_at(
                StateQuery {
                    at: book.project.canon_scene(chapter, 1).unwrap(),
                    character_id: camille,
                    boundary: SceneBoundary::Event { event_id: event.id },
                    history,
                    later_passages: false,
                    view: StateView::Approved,
                    limit: 10,
                },
                NarrativeScope::Author,
            )
            .unwrap();
        let old = state
            .observations
            .iter()
            .filter(|row| row.historical)
            .count();
        (state.properties[0].outcome.value.clone(), old)
    };
    assert_eq!(age_at(&young, 2, true), (Some(years_value("14")), 0));
    assert_eq!(age_at(&home, 1, true), (Some(years_value("16")), 0));
    assert!(book.check().conflicts.is_empty());
    let before = serde_json::to_value(book.check()).unwrap();

    // The author decides that Camille was fifteen all along when she left.
    let expected = book.project.load_knowledge().unwrap().unwrap().sha256;
    let pinned: AssertionRef = records.assertions[0].reference().unwrap();
    let corrected = book
        .project
        .propose_fact_correction(&expected, &pinned, years_value("15"), "Fifteen all along.")
        .unwrap();
    approve(corrected.revision.id);
    assert_eq!(age_at(&young, 2, true), (Some(years_value("15")), 1));
    assert_eq!(age_at(&home, 1, true), (Some(years_value("16")), 0));
    // The correction happens in the history of the book, not in the story.
    assert_eq!(serde_json::to_value(book.check()).unwrap(), before);
    assert_eq!(book.place(&young, &home).at_least, Some(730));
}

fn years(amount: &str) -> Value {
    json!({"kind": "quantity", "amount": amount, "unit": "year", "precision": "exact"})
}

fn years_value(amount: &str) -> FactValue {
    serde_json::from_value(years(amount)).unwrap()
}
