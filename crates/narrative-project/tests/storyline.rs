//! The line of events and the moves an author makes on it.

use narrative_core::{SCHEMA_VERSION, SourceRef};
use narrative_project::{
    Error, Project,
    canon::{
        Authority, CanonError, CanonRecord, CanonStatus, Definition, Dependency, Endpoint, Entry,
        EventState, Relation, StoryTime, Visibility,
    },
    chronology::Order,
    knowledge::{EventPair, NarrativeScope},
    storyline::Place,
};
use std::fs;
use uuid::Uuid;

const TEXT: &str =
    "The bell rings.\n\nThe ferry leaves.\n\nThe storm breaks.\n\nThe lamp goes out.\n";
const TITLES: [&str; 4] = ["Bell", "Ferry", "Storm", "Lamp"];

struct Book {
    _scratch: tempfile::TempDir,
    project: Project,
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("project");
        let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        let file = scratch.path().join("chapter.md");
        fs::write(&file, TEXT).unwrap();
        project.import(&file).unwrap();
        Self {
            _scratch: scratch,
            project,
        }
    }

    fn passage(&self, block: usize) -> SourceRef {
        let chapter = self.project.chapter(1).unwrap();
        let revision = chapter.revision();
        revision.source_ref(
            chapter.chapter().document_id,
            &revision.scenes[0].blocks[block],
        )
    }

    fn event(&self, block: usize, time: StoryTime, state: EventState) -> Definition {
        Definition {
            schema_version: SCHEMA_VERSION,
            entry: Entry::Event {
                title: TITLES[block].into(),
                state,
                participants: Vec::new(),
                location: None,
            },
            authority: Authority::Manuscript,
            story_time: time,
            visibility: Visibility::AuthorOnly,
            evidence: vec![self.passage(block)],
            dependencies: Vec::new(),
        }
    }

    fn record(&self, block: usize, time: StoryTime, place: Option<Place>) -> CanonRecord {
        self.project
            .record_event(
                self.event(block, time, EventState::Occurred),
                place,
                "Author",
            )
            .unwrap()
    }

    /// Bell, then ferry, then storm, then lamp.
    fn chain(&self) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = Vec::new();
        for block in 0..4 {
            let place = ids.last().map(|last| after(*last));
            ids.push(self.record(block, StoryTime::Unknown, place).id);
        }
        ids
    }

    /// The line in short: `>` where the order is known, `?` where it is not, then the others.
    fn line(&self) -> String {
        let events = self.project.storyline().unwrap().events;
        let mut text = String::new();
        for (index, event) in events.iter().enumerate() {
            text += match (index, event.placed, event.follows_previous) {
                (0, ..) => "",
                (_, false, _) => " | ",
                (_, _, true) => " > ",
                (_, _, false) => " ? ",
            };
            text += &event.title;
        }
        text
    }

    fn move_to(&self, id: Uuid, place: Option<Place>) {
        let preview = self.project.preview_event_move(id, place).unwrap();
        assert!(!preview.blocked && preview.conflicts.is_empty());
        self.project
            .move_event(id, place, &preview.approval, "Author")
            .unwrap();
    }

    fn is_before(&self, first: Uuid, second: Uuid) -> bool {
        self.project
            .check_chronology(
                None,
                Some(EventPair { first, second }),
                NarrativeScope::Author,
            )
            .unwrap()
            .placement
            .unwrap()
            .order
            == Order::Before
    }
}

fn after(id: Uuid) -> Place {
    Place {
        after: Some(id),
        before: None,
    }
}

fn between(after: Uuid, before: Uuid) -> Option<Place> {
    Some(Place {
        after: Some(after),
        before: Some(before),
    })
}

#[test]
fn moving_an_event_rewrites_its_links_and_keeps_the_order_of_the_others() {
    let book = Book::new();
    let [bell, ferry, storm, lamp] = book.chain()[..] else {
        panic!("four events")
    };
    assert_eq!(book.line(), "Bell > Ferry > Storm > Lamp");

    // The preview writes nothing, and names what no longer holds.
    let place = between(storm, lamp);
    let preview = book.project.preview_event_move(ferry, place).unwrap();
    assert!(preview.changed);
    assert_eq!(preview.removed.len(), 1);
    assert_eq!(
        (preview.removed[0].before, preview.removed[0].after),
        (ferry, storm)
    );
    assert_eq!(book.line(), "Bell > Ferry > Storm > Lamp");
    book.move_to(ferry, place);
    assert_eq!(book.line(), "Bell > Storm > Ferry > Lamp");
    let checked = book
        .project
        .check_chronology(None, None, NarrativeScope::Author)
        .unwrap();
    assert!(checked.conflicts.is_empty() && checked.unchecked.is_empty());
    // An approval for an order that changed since is refused.
    assert!(matches!(
        book.project
            .move_event(bell, Some(after(lamp)), &preview.approval, "Author"),
        Err(Error::Canon(CanonError::StaleReview))
    ));

    // Both ends of the line, then off the line.
    book.move_to(bell, Some(after(lamp)));
    assert_eq!(book.line(), "Storm > Ferry > Lamp > Bell");
    let first = Place {
        after: None,
        before: Some(storm),
    };
    book.move_to(lamp, Some(first));
    assert_eq!(book.line(), "Lamp > Storm > Ferry > Bell");
    book.move_to(storm, None);
    assert_eq!(book.line(), "Lamp > Ferry > Bell | Storm");
    // Its approved text and passage are the ones of the first version.
    let record = book.project.canon_record(storm, None).unwrap();
    assert_eq!(record.definition.evidence, [book.passage(2)]);

    // The place an event already has changes nothing.
    let same = book
        .project
        .preview_event_move(ferry, between(lamp, bell))
        .unwrap();
    assert!(!same.changed);
    // Neighbours that are no longer side by side are a line the author has not seen.
    assert!(
        book.project
            .preview_event_move(storm, between(lamp, bell))
            .is_err()
    );
}

#[test]
fn an_edit_elsewhere_or_a_withdrawal_leaves_the_line_in_order() {
    let book = Book::new();
    let [bell, ferry, storm, lamp] = book.chain()[..] else {
        panic!("four events")
    };
    // The passages are carried to the new revision, and links can still change.
    let base = book.project.chapter(1).unwrap().revision().id;
    let text = TEXT.replace("The storm breaks.", "The storm breaks at last.");
    book.project.save_chapter(1, base, &text).unwrap();
    // The storm lost its passage, so nothing holds the two halves together.
    assert_eq!(book.line(), "Bell > Ferry | Storm | Lamp");
    book.move_to(lamp, Some(after(ferry)));
    assert_eq!(book.line(), "Bell > Ferry > Lamp | Storm");
    assert!(
        book.project
            .preview_event_move(storm, Some(after(lamp)))
            .is_err()
    );

    let ferry = book.project.canon_record(ferry, None).unwrap();
    book.project
        .withdraw_event(ferry.id, &ferry.revision, "Author")
        .unwrap();
    assert_eq!(book.line(), "Bell > Lamp | Storm");
    assert!(book.is_before(bell, lamp));
}

#[test]
fn events_taken_back_together_leave_the_others_in_order() {
    let version = |book: &Book, id: Uuid| {
        let record = book.project.canon_record(id, None).unwrap();
        (id, record.revision)
    };
    // Two neighbours go: what they held together stays in order through one new link.
    let book = Book::new();
    let [bell, ferry, storm, lamp] = book.chain()[..] else {
        panic!("four events")
    };
    let gone = [version(&book, storm), version(&book, ferry)];
    let stale = [gone[0].clone(), (ferry, gone[0].1.clone())];
    assert!(matches!(
        book.project.withdraw_events(&stale, "Author"),
        Err(Error::Canon(CanonError::StaleReview))
    ));
    assert_eq!(book.line(), "Bell > Ferry > Storm > Lamp");
    let kept = version(&book, bell);
    book.project.withdraw_events(&gone, "Author").unwrap();
    assert_eq!(book.line(), "Bell > Lamp");
    assert!(book.is_before(bell, lamp));
    assert_eq!(version(&book, bell), kept);
    let links = book.project.canon_record(lamp, None).unwrap().definition;
    assert_eq!(links.dependencies.len(), 1);
    // An event taken back is no longer there to take back.
    assert!(book.project.withdraw_events(&gone, "Author").is_err());

    // The ends of the line go, and the author can still move what is left.
    let book = Book::new();
    let ids = book.chain();
    let gone = [version(&book, ids[0]), version(&book, ids[3])];
    book.project.withdraw_events(&gone, "Author").unwrap();
    assert_eq!(book.line(), "Ferry > Storm");
    book.move_to(ids[1], Some(after(ids[2])));
    assert_eq!(book.line(), "Storm > Ferry");
}

#[test]
fn dates_place_events_and_refuse_a_move_against_them() {
    let book = Book::new();
    let at = |tick| StoryTime::Exact { tick };
    let bell = book.record(0, at(5), None).id;
    let ferry = book.record(1, at(2), None).id;
    assert_eq!(book.line(), "Ferry > Bell");
    let place = Some(after(bell));
    let preview = book.project.preview_event_move(ferry, place).unwrap();
    assert!(preview.blocked && !preview.conflicts.is_empty());
    assert!(matches!(
        book.project
            .move_event(ferry, place, &preview.approval, "Author"),
        Err(Error::Canon(CanonError::Conflict))
    ));
    assert_eq!(book.line(), "Ferry > Bell");

    // A refused creation leaves nothing behind.
    let late = book.event(2, at(1), EventState::Occurred);
    assert!(book.project.record_event(late, place, "Author").is_err());
    assert_eq!(book.line(), "Ferry > Bell");
    // A plan has no place, even when one is given.
    let plan = book.event(3, StoryTime::Unknown, EventState::Planned);
    let plan = book.project.record_event(plan, place, "Author").unwrap();
    assert_eq!(book.line(), "Ferry > Bell | Lamp");
    assert!(book.project.preview_event_move(plan.id, place).is_err());
}

#[test]
fn a_writer_checks_each_event_against_those_it_recorded_before() {
    let book = Book::new();
    let at = |tick| StoryTime::Exact { tick };
    let follows = |mut definition: Definition, target: &CanonRecord| {
        definition.dependencies.push(Dependency {
            relation: Relation::Follows,
            target: Endpoint::Record {
                record_id: target.id,
                revision: target.revision.clone(),
            },
            evidence: definition.evidence[0].clone(),
            gap: None,
        });
        definition
    };
    let event = |block, tick| book.event(block, at(tick), EventState::Occurred);
    {
        let mut writer = book.project.canon_writer().unwrap();
        let bell = writer.record(&event(0, 5), "Author").unwrap();
        // It would follow the bell and happen before it.
        assert!(matches!(
            writer.record(&follows(event(1, 2), &bell), "Author"),
            Err(Error::Canon(CanonError::Conflict))
        ));
        let storm = writer
            .record(&follows(event(2, 7), &bell), "Author")
            .unwrap();
        assert_eq!(storm.status, CanonStatus::Approved);
        writer
            .record(&follows(event(3, 9), &storm), "Author")
            .unwrap();
    }
    assert_eq!(book.line(), "Bell > Storm > Lamp");
    // What was refused stays in the records, as with any other refusal.
    let status = |status| {
        let records = book.project.canon_records().unwrap().into_iter();
        records.filter(|record| record.status == status).count()
    };
    assert_eq!(status(CanonStatus::Rejected), 1);
    assert_eq!(status(CanonStatus::Approved), 3);
}

#[test]
fn events_without_any_order_wait_beside_the_first_one_told() {
    let book = Book::new();
    let storm = book.record(2, StoryTime::Unknown, None).id;
    assert_eq!(book.line(), "Storm");
    let ferry = book.record(1, StoryTime::Unknown, None).id;
    assert_eq!(book.line(), "Ferry | Storm");
    book.move_to(storm, Some(after(ferry)));
    assert_eq!(book.line(), "Ferry > Storm");
    // An event placed at the start says nothing about the one it does not touch.
    let first = Place {
        after: None,
        before: Some(ferry),
    };
    let lamp = book.record(3, StoryTime::Unknown, Some(first)).id;
    assert_eq!(book.line(), "Lamp > Ferry > Storm");
    assert!(book.is_before(lamp, storm));
}

#[test]
fn a_corrected_event_keeps_its_place_its_neighbours_and_its_history() {
    let book = Book::new();
    let [bell, ferry, storm, lamp] = book.chain()[..] else {
        panic!("four events")
    };
    let page = |name: &str| {
        let page = book
            .project
            .propose_wiki_page(name.into(), "character".into(), "", None)
            .unwrap();
        let page = book
            .project
            .approve_entity_candidate(page.id, &page.revision);
        page.unwrap().id
    };
    let (ann, tom) = (page("Ann"), page("Tom"));
    let people = |id: Uuid| {
        let events = book.project.storyline().unwrap().events;
        let event = events.into_iter().find(|event| event.id == id).unwrap();
        event.participants
    };
    let first = book.project.canon_record(ferry, None).unwrap().revision;
    let correct = |revision, title: &str, people: &[Uuid]| {
        book.project
            .correct_event(ferry, revision, title, people, "Author")
    };
    correct(&first, " The ferry waits ", &[ann, tom]).unwrap();
    assert_eq!(book.line(), "Bell > The ferry waits > Storm > Lamp");
    assert_eq!(people(ferry), [ann, tom]);
    assert!(book.is_before(bell, ferry) && book.is_before(ferry, storm));
    // Asking for what is there changes nothing. An answer about another version is refused.
    correct(&first, "The ferry waits", &[ann, tom]).unwrap();
    assert!(matches!(
        correct(&first, "The ferry sinks", &[tom]),
        Err(Error::Canon(CanonError::StaleReview))
    ));
    assert!(matches!(
        correct(&first, "", &[tom]),
        Err(Error::Canon(CanonError::StaleReview))
    ));
    let second = book.project.canon_record(ferry, None).unwrap();
    assert!(correct(&second.revision, "The ferry waits", &[Uuid::new_v4()]).is_err());
    assert_eq!(second.definition.dependencies.len(), 1);
    let earlier = book.project.canon_record(ferry, Some(first.id)).unwrap();
    assert!(matches!(earlier.definition.entry, Entry::Event { title, .. } if title == "Ferry"));

    // Moves still work around it, and a second correction keeps the order too.
    book.move_to(lamp, between(bell, ferry));
    assert_eq!(book.line(), "Bell > Lamp > The ferry waits > Storm");
    let now = book.project.canon_record(ferry, None).unwrap().revision;
    correct(&now, "The ferry turns back", &[tom]).unwrap();
    assert_eq!(book.line(), "Bell > Lamp > The ferry turns back > Storm");
    assert_eq!(people(ferry), [tom]);

    // A page that has gone stays recorded without being shown, and comes back.
    let head = book.project.catalog_entity(tom, None).unwrap().revision;
    book.project.retire_entity(tom, &head, None).unwrap();
    assert!(people(ferry).is_empty());
    let now = book.project.canon_record(ferry, None).unwrap().revision;
    correct(&now, "The ferry is lost", &[ann]).unwrap();
    book.project.restore_entity(tom).unwrap();
    assert_eq!(people(ferry), [tom, ann]);

    // A passage that reads otherwise has to be answered first.
    let base = book.project.chapter(1).unwrap().revision().id;
    let text = TEXT.replace("The ferry leaves.", "The ferry leaves late.");
    book.project.save_chapter(1, base, &text).unwrap();
    let now = book.project.canon_record(ferry, None).unwrap().revision;
    assert!(correct(&now, "The ferry leaves late", &[ann]).is_err());
}

/// Dates every file a minute back, as in a project left alone.
fn age(directory: &std::path::Path) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            age(&path);
        } else {
            let file = fs::File::options().write(true).open(&path).unwrap();
            let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            file.set_modified(before).unwrap();
        }
    }
}

#[test]
fn what_is_kept_in_memory_follows_the_files() {
    let book = Book::new();
    let root = book._scratch.path().join("project");
    let ids = book.chain();
    let built = std::cell::Cell::new(0);
    let line = || {
        let view = book.project.remembered(|| {
            built.set(built.get() + 1);
            Ok::<_, Error>(book.line())
        });
        view.unwrap()
    };
    // Files written a moment ago could still change without showing it.
    assert_eq!(*line(), "Bell > Ferry > Storm > Lamp");
    line();
    assert_eq!(built.get(), 2);
    age(&root);
    line();
    assert_eq!(*line(), "Bell > Ferry > Storm > Lamp");
    assert_eq!(built.get(), 3);
    // Every view of the project shares what is kept, and another program does not.
    let again = book.project.reopen().unwrap();
    let kept = again.remembered(|| -> Result<String, Error> { unreachable!() });
    assert_eq!(*kept.unwrap(), "Bell > Ferry > Storm > Lamp");
    let other = Book {
        _scratch: tempfile::tempdir().unwrap(),
        project: Project::open(&root).unwrap(),
    };
    other.move_to(ids[0], Some(after(ids[3])));
    assert_eq!(*line(), "Ferry > Storm > Lamp > Bell");
    assert_eq!(built.get(), 4);
    // A record that is damaged later is not answered from memory.
    age(&root);
    assert_eq!(book.project.approved_canon().unwrap().len(), 4);
    let record = format!("bible/canon/records/{}.json", ids[1]);
    fs::write(root.join(record), "{}").unwrap();
    assert!(book.project.approved_canon().is_err());
    assert!(
        book.project
            .remembered(|| book.project.storyline())
            .is_err()
    );
}
