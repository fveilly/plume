use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{
    Error, FrozenChapter, Project, SceneLayoutEdit,
    canon::{Authority, EntityRef, Visibility},
    knowledge::{
        Attribution, Discovery, LiteraryUsage, Property, Provenance, Records, ReviewStatus,
        SourceAnchor, StoreError, SupportBasis, SupportState, Value,
    },
};
use std::{fs, path::PathBuf, sync::Barrier};
use uuid::Uuid;

const SOURCE: &str = include_str!("../../../fixtures/knowledge/the-tide-register.md");
const RECORDS: &str = include_str!("../../../fixtures/knowledge/portable-records.json");

struct Book {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let input = scratch.path().join("register.md");
        fs::write(&input, SOURCE).unwrap();
        project.import(&input).unwrap();
        Self {
            scratch,
            root,
            project,
        }
    }

    fn path(&self) -> PathBuf {
        self.root.join("bible/knowledge.json")
    }

    fn entity(&self, name: &str, kind: &str) -> EntityRef {
        let input = self.scratch.path().join("entity.md");
        fs::write(
            &input,
            format!("+++\nschema_version = 1\nkind = \"{kind}\"\nname = \"{name}\"\n+++\n\nSynthetic catalog note.\n"),
        )
        .unwrap();
        let draft = self.project.propose_entity(&input, None).unwrap();
        let saved = self
            .project
            .approve_entity_candidate(draft.id, &draft.revision)
            .unwrap();
        EntityRef {
            entity_id: saved.id,
            revision: saved.revision,
        }
    }

    /// Bind two fixture assertions and one usage to the project's actual catalog and source.
    fn records(&self) -> Records {
        let camille = self.entity("Camille", "character");
        let ana = self.entity("Ana", "character");
        let register = self.entity("Registre bleu", "object");
        let chapter = self.project.chapter(1).unwrap();
        let mut records: Records = serde_json::from_str(RECORDS).unwrap();
        records.project_id = self.project.config().project_id;
        records.properties.truncate(2);
        for property in &mut records.properties {
            property.subject_id = camille.entity_id;
        }
        records.assertions.remove(4);
        records.assertions.drain(1..3);
        for assertion in &mut records.assertions {
            assertion.review_status = ReviewStatus::Pending;
            assertion.authority = Authority::Draft;
            if let Value::Entity { entity } = &mut assertion.value {
                *entity = register.clone();
            }
            for support in &mut assertion.supports {
                support.basis = SupportBasis::Candidate;
                if let Attribution::Character { speaker } = &mut support.attribution {
                    *speaker = Some(ana.clone());
                }
                if let Provenance::Text { anchor } = &mut support.provenance {
                    bind_anchor(&chapter, anchor);
                }
            }
        }
        records.usages.truncate(1);
        let usage = &mut records.usages[0];
        usage.review_status = ReviewStatus::Pending;
        usage.assertion = Some(records.assertions[1].reference().unwrap());
        bind_anchor(&chapter, &mut usage.target);
        records
    }
}

fn bind_anchor(chapter: &FrozenChapter, anchor: &mut SourceAnchor) {
    let start = chapter.source().find(&anchor.quote).unwrap();
    let range = ByteRange::from(start..start + anchor.quote.len());
    let revision = chapter.revision();
    let block = revision
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.start <= range.start && block.byte_range.end >= range.end)
        .unwrap();
    anchor.source = SourceRef {
        document_id: chapter.chapter().document_id,
        revision_id: revision.id,
        revision_sha256: revision.sha256.clone(),
        block_id: block.id,
        byte_range: range,
    };
}

fn append_usage(records: &mut Records) {
    let mut usage: LiteraryUsage =
        serde_json::from_value(serde_json::to_value(&records.usages[0]).unwrap()).unwrap();
    usage.id = Uuid::new_v4();
    records.usages.push(usage);
}

#[test]
fn portable_drafts_reopen_and_preserve_pinned_history_and_manuscript_bytes() {
    let book = Book::new();
    let manifest = fs::read(book.root.join(".narrative/manifest.json")).unwrap();
    let manuscript = book.root.join("manuscript/register.md");
    let records = book.records();
    assert!(book.project.load_knowledge().unwrap().is_none());
    let first = book.project.save_knowledge_draft(None, &records).unwrap();
    assert_eq!(ContentHash::of(&fs::read(book.path()).unwrap()), first);

    let reopened = Project::open(&book.root).unwrap();
    let mut saved = reopened.load_knowledge().unwrap().unwrap();
    assert_eq!(saved.sha256, first);
    let original = &saved.records.assertions[0];
    let original_pin = original.reference().unwrap();
    let mut successor: narrative_project::knowledge::AssertionRevision =
        serde_json::from_value(serde_json::to_value(original).unwrap()).unwrap();
    successor.revision_id = Uuid::new_v4();
    successor.revision_number = 2_u32.try_into().unwrap();
    successor.previous = Some(original_pin.clone());
    successor.supports[0].state = SupportState::Withdrawn;
    saved.records.assertions.push(successor);
    let second = reopened
        .save_knowledge_draft(Some(&first), &saved.records)
        .unwrap();
    assert_ne!(second, first);

    let latest = reopened.load_knowledge().unwrap().unwrap();
    assert_eq!(
        latest.records.assertions[0].reference().unwrap(),
        original_pin
    );
    assert_eq!(
        latest.records.assertions[0].supports[0].state,
        SupportState::Active
    );
    assert_eq!(
        latest.records.assertions[2].supports[0].state,
        SupportState::Withdrawn
    );
    assert!(latest.records.assertions[2].has_active_support());
    assert_eq!(latest.records.usages[0], records.usages[0]);
    let before = fs::read(book.path()).unwrap();
    assert_eq!(
        reopened
            .save_knowledge_draft(Some(&second), &latest.records)
            .unwrap(),
        second
    );
    assert_eq!(fs::read(book.path()).unwrap(), before);
    assert_eq!(fs::read(manuscript).unwrap(), SOURCE.as_bytes());
    assert_eq!(
        fs::read(book.root.join(".narrative/manifest.json")).unwrap(),
        manifest
    );
}

#[test]
fn concurrent_drafts_from_one_head_allow_only_one_writer() {
    let book = Book::new();
    let head = book
        .project
        .save_knowledge_draft(None, &book.records())
        .unwrap();
    let barrier = Barrier::new(2);
    let write = |predicate: &str| {
        let project = Project::open(&book.root).unwrap();
        let mut records = project.load_knowledge().unwrap().unwrap().records;
        records.properties.push(Property {
            id: Uuid::new_v4(),
            subject_id: records.properties[0].subject_id,
            predicate: predicate.to_owned(),
            argument_key: None,
            value_type: narrative_project::knowledge::ValueType::Text,
            cardinality: narrative_project::knowledge::Cardinality::Single,
            persistence: Default::default(),
        });
        barrier.wait();
        project.save_knowledge_draft(Some(&head), &records)
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(|| write("rank"));
        let second = scope.spawn(|| write("occupation"));
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Err(Error::Knowledge(StoreError::StaleHead))))
                .count(),
            1
        );
    });
    assert_eq!(
        book.project
            .load_knowledge()
            .unwrap()
            .unwrap()
            .records
            .properties
            .len(),
        3
    );
}

#[test]
fn drafts_cannot_approve_records_or_change_saved_history() {
    let book = Book::new();
    let mut records = book.records();
    records.usages[0].review_status = ReviewStatus::Accepted;
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::RequiresReview(_)))
    ));
    assert!(!book.path().exists());
    records.usages[0].review_status = ReviewStatus::Pending;
    records.assertions[0].authority = Authority::Decision;
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::RequiresReview(_)))
    ));
    records.assertions[0].authority = Authority::Draft;
    records.assertions[0].supports[0].basis = SupportBasis::Reviewed;
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::RequiresReview(_)))
    ));
    records.assertions[0].supports[0].basis = SupportBasis::Candidate;
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    let exact = fs::read(book.path()).unwrap();
    records.assertions[0].review_status = ReviewStatus::Accepted;
    assert!(matches!(
        book.project.save_knowledge_draft(Some(&head), &records),
        Err(Error::Knowledge(StoreError::ChangedHistory("assertions")))
    ));
    assert_eq!(fs::read(book.path()).unwrap(), exact);
}

#[test]
fn new_anchors_and_disclosures_require_the_exact_current_project_scope() {
    let book = Book::new();
    let mut records = book.records();
    let subject = records.properties[0].subject_id;
    records.properties[0].subject_id = Uuid::new_v4();
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::InvalidEntity(_)))
    ));
    records.properties[0].subject_id = subject;
    let mut disclosure = book.project.canon_scene(1, 1).unwrap();
    disclosure.scene_id = Uuid::new_v4();
    records.assertions[0].visibility = Visibility::Disclosed {
        reader_from: Some(disclosure),
        narrator_from: None,
        characters: Vec::new(),
    };
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::InvalidDisclosure(_)))
    ));
    records.assertions[0].visibility = Visibility::AuthorOnly;
    let head = book.project.save_knowledge_draft(None, &records).unwrap();

    let original = book.project.chapter(1).unwrap();
    let block = &original.revision().scenes[0].blocks[2];
    let split = book
        .project
        .edit_scene_layout(
            1,
            original.revision().id,
            SceneLayoutEdit::SplitBefore(block.id),
        )
        .unwrap();
    assert_eq!(split.revision_sha256, original.revision().sha256);
    assert_ne!(split.revision_id, original.revision().id);
    append_usage(&mut records);
    assert!(matches!(
        book.project.save_knowledge_draft(Some(&head), &records),
        Err(Error::Knowledge(StoreError::InvalidAnchor(_)))
    ));
    let current = book.project.chapter(1).unwrap();
    bind_anchor(&current, &mut records.usages[1].target);
    records.usages[1].discovery = Discovery::Deterministic {
        proof_sha256: ContentHash::of(b"unverified proof"),
    };
    assert!(matches!(
        book.project.save_knowledge_draft(Some(&head), &records),
        Err(Error::Knowledge(StoreError::RequiresReview(_)))
    ));
    records.usages[1].discovery = Discovery::Manual;
    book.project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    assert_eq!(
        records.usages[0].target.source.revision_id,
        original.revision().id
    );
}

#[test]
fn unsupported_documents_stay_intact() {
    let book = Book::new();
    let mut records = book.records();
    records.project_id = Uuid::new_v4();
    assert!(matches!(
        book.project.save_knowledge_draft(None, &records),
        Err(Error::Knowledge(StoreError::ForeignProject))
    ));
    records.project_id = book.project.config().project_id;
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    let future = br#"{"schema_version":2,"future_field":{"keep":true}}"#;
    fs::write(book.path(), future).unwrap();
    assert!(matches!(book.project.load_knowledge(), Err(Error::Json(_))));
    assert!(matches!(
        book.project.save_knowledge_draft(Some(&head), &records),
        Err(Error::Json(_))
    ));
    assert_eq!(fs::read(book.path()).unwrap(), future);
}

#[cfg(windows)]
#[test]
fn blocked_atomic_replace_preserves_the_saved_document_and_can_be_retried() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    let book = Book::new();
    let mut records = book.records();
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    let exact = fs::read(book.path()).unwrap();
    append_usage(&mut records);
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.path())
        .unwrap();
    assert!(
        matches!(book.project.save_knowledge_draft(Some(&head), &records), Err(Error::Io { path, .. }) if path.ends_with("knowledge.json"))
    );
    assert_eq!(fs::read(book.path()).unwrap(), exact);
    assert_eq!(book.project.load_knowledge().unwrap().unwrap().sha256, head);
    drop(guard);
    let retried = book
        .project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    let latest = Project::open(&book.root)
        .unwrap()
        .load_knowledge()
        .unwrap()
        .unwrap();
    assert_eq!(latest.sha256, retried);
    assert_eq!(latest.records.usages.len(), 2);
}
