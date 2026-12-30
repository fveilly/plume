//! What a character has, is and believes at a moment, from reviewed changes and observations.

use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Error, Project,
    canon::{CanonError, CanonRecord},
    knowledge::{
        AssertionRevision, Branch, Disposition, NarrativeScope, OrderCheck, Outcome, PropertyState,
        Records, Resolution, ReviewReceipt, SceneBoundary, StateAtScene, StateQuery, StateView,
        StoreError, Value as FactValue,
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::PathBuf};
use uuid::Uuid;

/// One paragraph for each event. The storm is told in the last chapter.
const CHAPTERS: [(&str, &str); 2] = [
    (
        "crossing.md",
        "\u{feff}Camille left with the register.\r\n\r\nThe crew reached the quay.\r\n\r\nNora met them there.\r\n\r\nCamille learned to read runes.\r\n",
    ),
    (
        "storm.md",
        "The storm had taken the register.\n\nThe lamp went out.\n",
    ),
];
const LEFT: (usize, usize) = (1, 0);
const QUAY: (usize, usize) = (1, 1);
const MET: (usize, usize) = (1, 2);
const RUNES: (usize, usize) = (1, 3);
const STORM: (usize, usize) = (2, 0);

struct Book {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
    camille: Uuid,
    nora: Uuid,
    register: Uuid,
}

fn at(tick: i64) -> Value {
    json!({"kind": "exact", "tick": tick})
}

fn undated() -> Value {
    json!({"kind": "unknown"})
}

fn text(value: &str) -> Value {
    json!({"kind": "text", "text": value})
}

fn yes(value: bool) -> Value {
    json!({"kind": "boolean", "value": value})
}

fn since(event: &CanonRecord) -> Value {
    json!({"kind": "since", "event_id": event.id})
}

fn seen_at(event: &CanonRecord) -> Value {
    json!({"kind": "observed_at", "event_id": event.id})
}

fn value(json: Value) -> FactValue {
    serde_json::from_value(json).unwrap()
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("crossing");
        let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        for (name, text) in CHAPTERS {
            let file = scratch.path().join(name);
            fs::write(&file, text).unwrap();
            project.import(&file).unwrap();
        }
        let entity = |kind: &str, name: &str| {
            let file = scratch.path().join("entity.md");
            fs::write(
                &file,
                format!("+++\nschema_version = 1\nkind = '{kind}'\nname = '{name}'\n+++\n"),
            )
            .unwrap();
            let candidate = project.propose_entity(&file, None).unwrap();
            project
                .approve_entity_candidate(candidate.id, &candidate.revision)
                .unwrap()
                .id
        };
        Self {
            camille: entity("character", "Camille"),
            nora: entity("character", "Nora"),
            register: entity("object", "The register"),
            scratch,
            root,
            project,
        }
    }

    fn entity(&self, id: Uuid) -> Value {
        let revision = self.project.catalog_entity(id, None).unwrap().revision;
        json!({"entity_id": id, "revision": revision})
    }

    fn passage(&self, (chapter, block): (usize, usize)) -> SourceRef {
        let chapter = self.project.chapter(chapter).unwrap();
        let revision = chapter.revision();
        revision.source_ref(
            chapter.chapter().document_id,
            &revision.scenes[0].blocks[block],
        )
    }

    fn event_as(
        &self,
        state: &str,
        place: (usize, usize),
        time: Value,
        before: &[&CanonRecord],
    ) -> CanonRecord {
        self.revise(None, state, place, time, before)
    }

    fn revise(
        &self,
        base: Option<&CanonRecord>,
        state: &str,
        place: (usize, usize),
        time: Value,
        before: &[&CanonRecord],
    ) -> CanonRecord {
        let evidence = self.passage(place);
        let links: Vec<_> = before
            .iter()
            .map(|target| {
                json!({"relation": "precedes", "evidence": evidence, "target": {
                    "kind": "record", "record_id": target.id, "revision": target.revision}})
            })
            .collect();
        let definition = json!({"schema_version": 1, "authority": "manuscript", "story_time": time,
            "entry": {"kind": "event", "title": format!("Event {place:?}"), "state": state},
            "evidence": [evidence], "dependencies": links});
        let file = self.scratch.path().join("event.json");
        fs::write(&file, definition.to_string()).unwrap();
        let base = base.map(|record| (record.id, record.revision.clone()));
        let candidate = self.project.propose_canon(&file, base, "Author").unwrap();
        self.project
            .review_canon(candidate.id, &candidate.revision, "Author", true)
            .unwrap()
    }

    fn event(&self, place: (usize, usize), time: Value, before: &[&CanonRecord]) -> CanonRecord {
        self.event_as("occurred", place, time, before)
    }

    fn records(&self) -> (Option<ContentHash>, Records) {
        match self.project.load_knowledge().unwrap() {
            Some(saved) => (Some(saved.sha256), saved.records),
            None => (
                None,
                serde_json::from_value(json!({"schema_version": 1,
                    "project_id": self.project.config().project_id,
                    "properties": [], "assertions": [], "usages": []}))
                .unwrap(),
            ),
        }
    }

    fn property(&self, subject: Uuid, predicate: &str, key: Option<&str>, kind: &str) -> Uuid {
        let (head, mut records) = self.records();
        let id = Uuid::new_v4();
        records.properties.push(
            serde_json::from_value(
                json!({"id": id, "subject_id": subject, "predicate": predicate,
                "argument_key": key, "value_type": kind, "persistence": "until_transition",
                "cardinality": if key.is_some() { "members" } else { "single" }}),
            )
            .unwrap(),
        );
        self.project
            .save_knowledge_draft(head.as_ref(), &records)
            .unwrap();
        id
    }

    /// Saves a pending record. `extra` replaces any of its fields.
    fn draft(
        &self,
        property: Uuid,
        value: Value,
        scope: Value,
        place: (usize, usize),
        extra: Value,
    ) -> Uuid {
        let (head, mut records) = self.records();
        let source = self.passage(place);
        let chapter = self.project.chapter(place.0).unwrap();
        let quote = source.byte_range.slice(chapter.source()).unwrap();
        let revision = Uuid::new_v4();
        let mut record = json!({"id": Uuid::new_v4(), "revision_id": revision,
            "revision_number": 1, "previous": null, "property_id": property, "value": value,
            "story_scope": scope, "modality": "as_stated", "polarity": "positive",
            "attribution": {"kind": "narrator"}, "epistemic_status": {"kind": "observation"},
            "authority": "draft", "branch": {"kind": "main"}, "supports": [{"id": Uuid::new_v4(),
                "relation": "establishes", "state": "active", "basis": {"kind": "candidate"},
                "attribution": {"kind": "narrator"}, "provenance": {"kind": "text", "anchor": {
                    "source": source, "quote": quote,
                    "span_sha256": ContentHash::of(quote.as_bytes())}}}]});
        for (key, value) in extra.as_object().unwrap() {
            record[key] = value.clone();
        }
        records
            .assertions
            .push(serde_json::from_value::<AssertionRevision>(record).unwrap());
        self.project
            .save_knowledge_draft(head.as_ref(), &records)
            .unwrap();
        revision
    }

    fn approve(&self, revision: Uuid) -> ReviewReceipt {
        let binding = self.records().1.assertion_review_binding(revision).unwrap();
        self.project
            .review_knowledge(&binding, Disposition::Approved, "Author")
            .unwrap()
    }

    fn fact(&self, property: Uuid, value: Value, scope: Value, place: (usize, usize)) -> Uuid {
        let revision = self.draft(property, value, scope, place, json!({}));
        self.approve(revision);
        revision
    }

    fn query(&self, character: Uuid, event: &CanonRecord, chapter: usize) -> StateQuery {
        StateQuery {
            at: self.project.canon_scene(chapter, 1).unwrap(),
            character_id: character,
            boundary: SceneBoundary::Event { event_id: event.id },
            history: false,
            later_passages: true,
            view: StateView::Approved,
            limit: 50,
        }
    }

    fn ask(&self, query: StateQuery) -> StateAtScene {
        self.project
            .character_state_at(query, NarrativeScope::Author)
            .unwrap()
    }

    fn state(&self, character: Uuid, event: &CanonRecord) -> StateAtScene {
        self.ask(self.query(character, event, 1))
    }
}

fn find(states: &[PropertyState], id: Uuid) -> &Outcome {
    &states.iter().find(|state| state.id == id).unwrap().outcome
}

fn settled(states: &[PropertyState], id: Uuid) -> Value {
    let outcome = find(states, id);
    assert_eq!(outcome.resolution, Resolution::Resolved, "{outcome:?}");
    json!(outcome.value)
}

fn possible(outcome: &Outcome) -> BTreeSet<String> {
    outcome
        .possible
        .iter()
        .map(|value| match value {
            Some(FactValue::Text { text }) => text.clone(),
            Some(other) => json!(other).to_string(),
            None => "unknown".into(),
        })
        .collect()
}

#[test]
fn a_change_holds_from_its_event_until_the_next_and_never_reaches_back() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let storm = book.event(STORM, undated(), &[&quay]);
    let left = book.event(LEFT, at(1), &[&storm]);
    let carried = book.property(book.camille, "carries", None, "text");
    book.fact(carried, text("the register"), seen_at(&left), LEFT);
    book.fact(carried, text("nothing"), since(&storm), STORM);

    // An earlier question keeps its answer, and names what ends it.
    let start = book.state(book.camille, &left);
    let outcome = find(&start.properties, carried);
    assert_eq!(settled(&start.properties, carried), text("the register"));
    assert!(!outcome.carried && !outcome.estimated);
    assert_eq!(outcome.until.as_ref().unwrap().id, storm.id);
    // Nobody repeats at the quay that the storm took it.
    let end = book.state(book.camille, &quay);
    let outcome = find(&end.properties, carried);
    assert_eq!(settled(&end.properties, carried), text("nothing"));
    assert!(outcome.carried && outcome.until.is_none());
    assert_eq!(outcome.since.as_ref().unwrap().id, storm.id);

    // The scene at the quay does not know the later chapter yet, and says so.
    let mut so_far = book.query(book.camille, &quay, 1);
    so_far.later_passages = false;
    let so_far = book.ask(so_far);
    assert!(so_far.later_omitted);
    assert_eq!(settled(&so_far.properties, carried), text("the register"));

    // A later record that disagrees is a conflict. Neither wins for being the last.
    book.fact(carried, text("the register"), seen_at(&quay), QUAY);
    let end = book.state(book.camille, &quay);
    let outcome = find(&end.properties, carried);
    assert_eq!(outcome.resolution, Resolution::Conflicting);
    assert_eq!(outcome.value, None);
    assert_eq!(
        possible(outcome),
        BTreeSet::from(["nothing".into(), "the register".into()])
    );
    assert_eq!(outcome.basis.len(), 2);
}

#[test]
fn unordered_changes_stay_open_only_where_they_meet() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let storm = book.event(STORM, undated(), &[&quay]);
    let met = book.event(MET, undated(), &[&quay]);
    let left = book.event(LEFT, at(1), &[&storm, &met]);
    let mood = book.property(book.camille, "mood", None, "text");
    let [swims, sails, reads] = ["swimming", "sailing", "reading runes"]
        .map(|skill| book.property(book.camille, "can", Some(skill), "boolean"));
    book.fact(swims, yes(true), seen_at(&left), LEFT);
    book.fact(sails, yes(true), since(&storm), STORM);
    book.fact(reads, yes(true), since(&met), MET);
    book.fact(mood, text("angry"), since(&storm), STORM);
    book.fact(mood, text("calm"), since(&met), MET);

    // Each skill is its own value, so the order of the lessons does not matter.
    let state = book.state(book.camille, &quay);
    for skill in [swims, sails, reads] {
        assert_eq!(settled(&state.properties, skill), yes(true));
    }
    let outcome = find(&state.properties, mood);
    assert_eq!(outcome.resolution, Resolution::Ambiguous);
    assert_eq!(
        possible(outcome),
        BTreeSet::from(["angry".into(), "calm".into()])
    );
    // Before either event nothing is known, and neither change is claimed.
    let start = book.state(book.camille, &left);
    let outcome = find(&start.properties, mood);
    assert_eq!(outcome.resolution, Resolution::Unknown);
    assert!(outcome.until.is_none() && outcome.possible.is_empty());

    // Being calm at the quay means that the meeting came last. An undated scene leaves it open.
    book.fact(mood, text("calm"), seen_at(&quay), QUAY);
    let state = book.state(book.camille, &quay);
    assert_eq!(settled(&state.properties, mood), text("calm"));
    let since = &find(&state.properties, mood).since;
    assert_eq!(since.as_ref().unwrap().id, met.id);
    let mut scene = book.query(book.camille, &quay, 1);
    scene.boundary = SceneBoundary::End;
    let scene = book.ask(scene);
    let outcome = find(&scene.properties, mood);
    assert_eq!(outcome.resolution, Resolution::Ambiguous);
    assert_eq!(possible(outcome).len(), 3);
}

#[test]
fn a_handover_moves_one_object_and_a_belief_follows_its_own_history() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let met = book.event(MET, at(6), &[]);
    let storm = book.event(STORM, at(4), &[]);
    let left = book.event(LEFT, at(1), &[]);
    let keeper = book.property(book.register, "kept by", None, "entity");
    let entity = |id| json!({"kind": "entity", "entity": book.entity(id)});
    book.fact(keeper, entity(book.camille), since(&left), LEFT);
    book.fact(keeper, entity(book.nora), since(&storm), STORM);
    for character in [book.camille, book.nora] {
        let state = book.state(character, &quay);
        assert_eq!(state.properties[0].subject_id, book.register);
        assert_eq!(settled(&state.properties, keeper), entity(book.nora));
        assert_eq!(state.names[&book.register], "The register");
        let state = book.state(character, &left);
        assert_eq!(settled(&state.properties, keeper), entity(book.camille));
    }

    // Camille thinks the register is safe until she meets Nora, then no longer knows.
    let believes = |value: Value, event: &CanonRecord, place| {
        let belief = json!({"epistemic_status":
            {"kind": "belief", "holder": book.entity(book.camille)}});
        book.approve(book.draft(keeper, value, since(event), place, belief));
    };
    believes(entity(book.camille), &left, LEFT);
    believes(json!({"kind": "unknown"}), &met, MET);
    let state = book.ask(book.query(book.camille, &storm, 2));
    assert_eq!(settled(&state.properties, keeper), entity(book.nora));
    assert_eq!(settled(&state.beliefs, keeper), entity(book.camille));
    let belief = find(&state.beliefs, keeper);
    assert_eq!(belief.since.as_ref().unwrap().id, left.id);
    assert_eq!(belief.until.as_ref().unwrap().id, met.id);
    let state = book.state(book.camille, &quay);
    let belief = find(&state.beliefs, keeper);
    assert_eq!(belief.resolution, Resolution::Unknown);
    assert_eq!(belief.since.as_ref().unwrap().id, met.id);
    // Sharing the scene tells Nora nothing.
    assert!(
        book.ask(book.query(book.nora, &storm, 2))
            .beliefs
            .is_empty()
    );
}

#[test]
fn estimates_plans_doubts_and_edited_passages_are_not_taken_for_facts() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let about = json!({"kind": "approximate", "earliest": 4, "latest": 6});
    let storm = book.event(STORM, about, &[]);
    let left = book.event(LEFT, at(1), &[]);
    let plan = book.event_as("planned", MET, at(5), &[]);
    let rumour = book.event_as("uncertain", RUNES, at(7), &[]);
    let coat = book.property(book.camille, "coat", None, "text");
    let hat = book.property(book.camille, "hat", None, "text");
    let boots = book.property(book.camille, "boots", None, "text");
    for property in [coat, hat, boots] {
        book.fact(property, text("dry"), seen_at(&left), LEFT);
    }
    book.fact(coat, text("wet"), since(&storm), STORM);
    book.fact(hat, text("new"), since(&plan), MET);
    book.fact(boots, text("lost"), since(&rumour), RUNES);
    let state = book.state(book.camille, &quay);
    assert_eq!(settled(&state.properties, coat), text("wet"));
    assert!(find(&state.properties, coat).estimated);
    assert_eq!(settled(&state.properties, hat), text("dry"));
    assert!(!find(&state.properties, hat).estimated);
    let outcome = find(&state.properties, boots);
    assert_eq!(outcome.resolution, Resolution::Ambiguous);
    assert_eq!(
        possible(outcome),
        BTreeSet::from(["dry".into(), "lost".into()])
    );

    // With its passage edited, the storm may no longer wet the coat.
    let file = book.root.join("manuscript").join(CHAPTERS[1].0);
    fs::write(&file, CHAPTERS[1].1.replace("taken", "spared")).unwrap();
    let state = book.state(book.camille, &quay);
    let outcome = find(&state.properties, coat);
    assert_eq!(outcome.resolution, Resolution::Ambiguous);
    assert_eq!(
        possible(outcome),
        BTreeSet::from(["dry".into(), "wet".into()])
    );
    assert_eq!(
        fs::read(book.root.join("manuscript").join(CHAPTERS[0].0)).unwrap(),
        CHAPTERS[0].1.as_bytes()
    );
}

#[test]
fn proposals_and_alternatives_are_previewed_without_touching_the_approved_state() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let storm = book.event(STORM, at(4), &[]);
    let left = book.event(LEFT, at(1), &[]);
    let coat = book.property(book.camille, "coat", None, "text");
    let hat = book.property(book.camille, "hat", None, "text");
    book.fact(coat, text("red"), since(&left), LEFT);
    let hat_now = book.fact(hat, text("straw"), since(&left), LEFT);
    // A pending change, a pending correction, and an alternative version of the departure.
    let torn = book.draft(coat, text("torn"), since(&storm), STORM, json!({}));
    let (head, records) = book.records();
    let base = records
        .assertions
        .iter()
        .find(|record| record.revision_id == hat_now)
        .unwrap()
        .reference()
        .unwrap();
    let corrected = book
        .project
        .propose_fact_correction(&head.unwrap(), &base, value(text("felt")), "Always felt.")
        .unwrap();
    let version = Uuid::new_v4();
    let branch = json!({"branch": Branch::Alternative { id: version }});
    book.draft(coat, text("green"), since(&left), LEFT, branch);

    let approved = book.state(book.camille, &quay);
    assert_eq!(settled(&approved.properties, coat), text("red"));
    assert_eq!(settled(&approved.properties, hat), text("straw"));
    assert!(approved.properties.iter().all(|row| row.before.is_none()));
    assert!(!json!(approved).to_string().contains("green"));
    let drafts = approved.drafts.unwrap();
    assert_eq!(
        drafts.pending,
        BTreeSet::from([torn, corrected.revision.id])
    );
    assert_eq!(drafts.alternatives, BTreeSet::from([version]));

    let ask = |view| {
        let mut query = book.query(book.camille, &quay, 1);
        query.view = view;
        book.project
            .character_state_at(query, NarrativeScope::Author)
    };
    let before = |state: &StateAtScene, id| {
        let row = state.properties.iter().find(|row| row.id == id).unwrap();
        row.before.as_ref().map(|before| json!(before.value))
    };
    let all = ask(StateView::Proposed { revisions: None }).unwrap();
    assert_eq!(settled(&all.properties, coat), text("torn"));
    assert_eq!(before(&all, coat), Some(text("red")));
    assert_eq!(settled(&all.properties, hat), text("felt"));
    let one = ask(StateView::Proposed {
        revisions: Some(BTreeSet::from([corrected.revision.id])),
    })
    .unwrap();
    assert_eq!(settled(&one.properties, coat), text("red"));
    assert_eq!(before(&one, coat), None);
    assert_eq!(before(&one, hat), Some(text("straw")));
    let other = ask(StateView::Alternative { id: version }).unwrap();
    assert_eq!(settled(&other.properties, coat), text("green"));
    assert_eq!(before(&other, coat), Some(text("red")));
    assert_eq!(settled(&other.properties, hat), text("straw"));
    assert!(matches!(
        ask(StateView::Alternative { id: Uuid::new_v4() }),
        Err(Error::Canon(CanonError::Unknown(_)))
    ));
    assert!(matches!(
        ask(StateView::Proposed {
            revisions: Some(BTreeSet::from([hat_now]))
        }),
        Err(Error::Knowledge(StoreError::StaleReview))
    ));

    // Approval makes the preview real, and the earlier moment keeps its own answer.
    book.approve(torn);
    let state = book.state(book.camille, &quay);
    assert_eq!(settled(&state.properties, coat), text("torn"));
    let state = book.state(book.camille, &left);
    assert_eq!(settled(&state.properties, coat), text("red"));
}

#[test]
fn a_reader_grant_sees_only_disclosed_changes_and_no_drafts() {
    let book = Book::new();
    let first = book.project.canon_scene(1, 1).unwrap();
    let second = book.project.canon_scene(2, 1).unwrap();
    let disclose = |scene: &_| json!({"visibility": {"kind": "disclosed", "reader_from": scene}});
    let coat = book.property(book.camille, "coat", None, "text");
    let keeper = book.property(book.register, "kept by", None, "entity");
    let entity = |id| json!({"kind": "entity", "entity": book.entity(id)});
    let always = json!({"kind": "timeless"});
    let red = book.approve(book.draft(coat, text("red"), always.clone(), LEFT, disclose(&first)));
    let hidden = book.approve(book.draft(
        keeper,
        entity(book.camille),
        always.clone(),
        LEFT,
        json!({}),
    ));
    let seen = book.approve(book.draft(keeper, entity(book.nora), always, QUAY, disclose(&first)));
    let later = book.approve(book.draft(
        coat,
        text("SECRET"),
        json!({"kind": "timeless"}),
        STORM,
        disclose(&second),
    ));
    let receipts = [red.id, hidden.id, seen.id, later.id];
    let ask = |character_id, view| {
        book.project.character_state_at(
            StateQuery {
                at: first.clone(),
                character_id,
                boundary: SceneBoundary::End,
                history: false,
                later_passages: false,
                view,
                limit: 50,
            },
            NarrativeScope::Reader {
                assertion_receipts: &receipts,
                event_revisions: &[],
            },
        )
    };
    let state = ask(book.camille, StateView::Approved).unwrap();
    assert_eq!(settled(&state.properties, coat), text("red"));
    // Nothing disclosed links Camille to the register.
    assert_eq!(state.properties.len(), 1);
    assert!(state.drafts.is_none() && state.names.is_empty() && !state.later_omitted);
    assert!(!json!(state).to_string().contains("SECRET"));
    let state = ask(book.nora, StateView::Approved).unwrap();
    assert_eq!(settled(&state.properties, keeper), entity(book.nora));
    assert!(ask(book.camille, StateView::Proposed { revisions: None }).is_err());

    // While a correction waits, a reader gets no answer rather than one that may be wrong.
    let (head, records) = book.records();
    let base = records.assertions[0].reference().unwrap();
    book.project
        .propose_fact_correction(&head.unwrap(), &base, value(text("blue")), "Always blue.")
        .unwrap();
    let state = ask(book.camille, StateView::Approved).unwrap();
    assert!(state.properties.is_empty() && state.observations.is_empty());
}

#[test]
fn a_contradictory_chronology_keeps_the_order_of_changes_open() {
    let book = Book::new();
    let quay = book.event(QUAY, at(9), &[]);
    let storm = book.event(STORM, at(4), &[]);
    let met = book.event(MET, undated(), &[&storm]);
    let left = book.event(LEFT, undated(), &[&met]);
    let coat = book.property(book.camille, "coat", None, "text");
    book.fact(coat, text("dry"), seen_at(&left), LEFT);
    book.fact(coat, text("wet"), since(&storm), STORM);
    let state = book.state(book.camille, &quay);
    assert_eq!(state.order, OrderCheck::Checked);
    assert_eq!(settled(&state.properties, coat), text("wet"));

    // The departure gets a date while the storm cannot be checked. Then the storm comes back.
    let file = book.root.join("manuscript").join(CHAPTERS[1].0);
    fs::write(&file, CHAPTERS[1].1.replace("taken", "spared")).unwrap();
    book.revise(Some(&left), "occurred", LEFT, at(6), &[&met]);
    fs::write(&file, CHAPTERS[1].1).unwrap();
    let state = book.state(book.camille, &quay);
    assert_eq!(state.order, OrderCheck::Conflicting);
    let outcome = find(&state.properties, coat);
    assert_eq!(outcome.resolution, Resolution::Ambiguous);
    assert_eq!(
        possible(outcome),
        BTreeSet::from(["dry".into(), "wet".into(), "unknown".into()])
    );
}
