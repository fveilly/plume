use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_index::{
    Error,
    knowledge::{
        ReaderGrant, ReferenceKind, Refresh, Scope, Target, approved_references, author_references,
        refresh,
    },
};
use narrative_project::{
    Project, ReferenceState, SceneLayoutEdit,
    canon::{Authority, SceneRef, Visibility},
    knowledge::{
        AssertionRevision, Attribution, Branch, Cardinality, Discovery, Disposition,
        EpistemicStatus, LiteraryRelation, LiteraryUsage, Modality, Polarity, Property, Provenance,
        Records, ReviewStatus, SourceAnchor, Support, SupportBasis, SupportRelation, SupportState,
        Value, ValueType,
    },
};
use rusqlite::{Connection, params};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const SOURCE: &str = include_str!("../../../fixtures/knowledge/the-tide-register.md");
const CURRENT: Scope<'static> = Scope::Author {
    branch: Branch::Main,
    include_history: false,
};
const HISTORY: Scope<'static> = Scope::Author {
    branch: Branch::Main,
    include_history: true,
};

struct Book {
    scratch: tempfile::TempDir,
    project: Project,
    root: PathBuf,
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
            project,
            root,
        }
    }

    fn anchor(&self, quote: &str) -> SourceAnchor {
        self.anchor_in(1, quote)
    }

    fn anchor_in(&self, chapter: usize, quote: &str) -> SourceAnchor {
        let frozen = self.project.chapter(chapter).unwrap();
        let start = frozen.source().find(quote).unwrap();
        let range = ByteRange::from(start..start + quote.len());
        let revision = frozen.revision();
        let block = revision
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .find(|block| {
                block.byte_range.start <= range.start && block.byte_range.end >= range.end
            })
            .unwrap();
        SourceAnchor {
            source: SourceRef {
                document_id: frozen.chapter().document_id,
                revision_id: revision.id,
                revision_sha256: revision.sha256.clone(),
                block_id: block.id,
                byte_range: range,
            },
            span_sha256: ContentHash::of(quote.as_bytes()),
            quote: quote.into(),
        }
    }

    fn records(&self) -> Records {
        let entity = self.scratch.path().join("camille.md");
        fs::write(
            &entity,
            "+++\nschema_version = 1\nkind = \"character\"\nname = \"Camille\"\n+++\n",
        )
        .unwrap();
        let candidate = self.project.propose_entity(&entity, None).unwrap();
        let subject = self
            .project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap();
        let property = Property {
            id: Uuid::new_v4(),
            subject_id: subject.id,
            predicate: "custody.register".into(),
            argument_key: None,
            cardinality: Cardinality::Single,
            value_type: ValueType::Text,
            persistence: Default::default(),
        };
        let disclosed = disclosed(self.project.canon_scene(1, 1).unwrap());
        let assertion = AssertionRevision {
            id: Uuid::new_v4(),
            revision_id: Uuid::new_v4(),
            revision_number: 1_u32.try_into().unwrap(),
            previous: None,
            property_id: property.id,
            value: Value::Text {
                text: "registre bleu".into(),
            },
            story_scope: Default::default(),
            modality: Modality::AsStated,
            polarity: Polarity::Positive,
            attribution: Attribution::Narrator,
            epistemic_status: EpistemicStatus::Observation,
            authority: Authority::Draft,
            review_status: ReviewStatus::Pending,
            visibility: disclosed.clone(),
            branch: Branch::Main,
            supports: vec![
                Support {
                    id: Uuid::new_v4(),
                    relation: SupportRelation::Supports,
                    state: SupportState::Active,
                    basis: SupportBasis::Candidate,
                    attribution: Attribution::Narrator,
                    provenance: Provenance::Text {
                        anchor: self.anchor("À vue d’œil"),
                    },
                },
                Support {
                    id: Uuid::new_v4(),
                    relation: SupportRelation::Establishes,
                    state: SupportState::Active,
                    basis: SupportBasis::Candidate,
                    attribution: Attribution::Narrator,
                    provenance: Provenance::Text {
                        anchor: self.anchor("Camille reçut le registre bleu."),
                    },
                },
            ],
            qualification: None,
        };
        let usage = LiteraryUsage {
            id: Uuid::new_v4(),
            property_id: property.id,
            assertion: Some(assertion.reference().unwrap()),
            target: self.anchor("Sans le registre, Camille ne pouvait ouvrir la salle des cartes."),
            relation: LiteraryRelation::DependsOn,
            discovery: Discovery::Manual,
            rationale: "The map room requires the register.".into(),
            story_scope: Default::default(),
            review_status: ReviewStatus::Pending,
            visibility: disclosed,
            branch: Branch::Main,
        };
        Records {
            schema_version: Default::default(),
            project_id: self.project.config().project_id,
            properties: vec![property],
            assertions: vec![assertion],
            usages: vec![usage],
        }
    }

    fn database(&self) -> PathBuf {
        self.project.search_database_path().unwrap()
    }
}

fn disclosed(scene: SceneRef) -> Visibility {
    Visibility::Disclosed {
        reader_from: Some(scene),
        narrator_from: None,
        characters: Vec::new(),
    }
}

fn duplicate_usage(records: &Records) -> LiteraryUsage {
    let mut usage: LiteraryUsage =
        serde_json::from_value(serde_json::to_value(&records.usages[0]).unwrap()).unwrap();
    usage.id = Uuid::new_v4();
    usage
}

#[test]
fn restored_portable_backup_rebuilds_current_and_historical_knowledge_offline() {
    let book = Book::new();
    let appendix = book.scratch.path().join("appendix.md");
    let historical_text = "\u{feff}# Annexes\r\n\r\nLe registre a quitté l’île.\r\n";
    fs::write(&appendix, historical_text).unwrap();
    book.project.import(&appendix).unwrap();
    let mut records = book.records();
    let mut historical = duplicate_usage(&records);
    historical.target = book.anchor_in(2, "Le registre a quitté l’île.");
    historical.visibility = Visibility::AuthorOnly;
    let old_source = historical.target.source.clone();
    records.usages.push(historical);
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Rebuilt);

    let withdrawn = duplicate_usage(&records);
    records.usages.push(withdrawn);
    book.project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Appended);

    let assertion = records.assertions[0].reference().unwrap();
    let assertion_review = records
        .assertion_review_binding(assertion.revision.id)
        .unwrap();
    let usage_reviews = records
        .usages
        .iter()
        .map(|usage| records.usage_review_binding(usage.id).unwrap())
        .collect::<Vec<_>>();
    let decide = |binding, disposition| {
        book.project
            .review_knowledge(binding, disposition, "Synthetic author")
            .unwrap()
    };
    let approvals = [
        decide(&assertion_review, Disposition::Approved).id,
        decide(&usage_reviews[0], Disposition::Approved).id,
        decide(&usage_reviews[1], Disposition::Approved).id,
        decide(&usage_reviews[2], Disposition::Approved).id,
    ];
    decide(&usage_reviews[2], Disposition::Withdrawn);
    let receipts = book.project.knowledge_reviews().unwrap();

    let current_text = historical_text.replace("quitté", "retrouvé");
    fs::write(book.root.join("manuscript/appendix.md"), &current_text).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    assert_ne!(
        book.project.chapter(2).unwrap().revision().id,
        old_source.revision_id
    );

    let property = Target::Property(records.properties[0].id);
    let passage = Target::Passage(&records.usages[0].target.source);
    let history = Target::Passage(&old_source);
    let at = book.project.canon_scene(1, 2).unwrap();
    let reader = |project: &Project| {
        approved_references(
            project,
            property,
            ReaderGrant {
                project_id: records.project_id,
                at: &at,
                approval_ids: &approvals,
            },
            20,
        )
        .unwrap()
    };
    let queries = [
        (property, CURRENT),
        (Target::Assertion(&assertion), CURRENT),
        (passage, CURRENT),
        (property, HISTORY),
        (history, HISTORY),
    ];
    let query =
        |project: &Project, (target, scope)| author_references(project, target, scope, 20).unwrap();
    let before = queries.map(|entry| query(&book.project, entry));
    assert_eq!(before[0].hits.len(), 3);
    assert_eq!(before[2].hits.len(), 1);
    assert_eq!(before[3].hits.len(), 5);
    assert_eq!(before[4].hits[0].source.as_ref(), Some(&old_source));
    assert_eq!(before[4].hits[0].freshness, Some(ReferenceState::Stale));
    assert!(matches!(
        author_references(&book.project, history, CURRENT, 20),
        Err(Error::StaleKnowledgeScope)
    ));
    let released = reader(&book.project);
    assert_eq!(released.hits.len(), 2);
    assert!(
        released
            .hits
            .iter()
            .any(|hit| hit.id == records.usages[0].id)
    );
    assert!(
        released
            .hits
            .iter()
            .all(|hit| !records.usages[1..].iter().any(|usage| hit.id == usage.id))
    );
    let fts = narrative_index::search(&book.project, "registre", 20).unwrap();

    assert!(book.database().is_file());
    let original = portable_files(&book.root);
    let backup = book.scratch.path().join("Backup");
    restore_files(&backup, &original);
    let restored_root = book.scratch.path().join("Restored");
    restore_files(&restored_root, &portable_files(&backup));
    let restored = Project::open(&restored_root).unwrap();
    assert_eq!(restored.config().project_id, records.project_id);
    let database = restored.search_database_path().unwrap();
    assert!(!database.exists());
    assert_eq!(refresh(&restored).unwrap(), Refresh::Rebuilt);
    assert_eq!(refresh(&restored).unwrap(), Refresh::Unchanged);
    assert_eq!(narrative_index::refresh(&restored).unwrap(), 2);
    let connection = Connection::open(&database).unwrap();
    let integrity: String = connection
        .pragma_query_value(None, "integrity_check", |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    drop(connection);
    assert_eq!(queries.map(|entry| query(&restored, entry)), before);
    assert_eq!(reader(&restored), released);
    assert_eq!(restored.knowledge_reviews().unwrap(), receipts);
    assert_eq!(
        serde_json::to_value(narrative_index::search(&restored, "registre", 20).unwrap()).unwrap(),
        serde_json::to_value(fts).unwrap()
    );
    let manifest = restored.manifest().unwrap();
    let historical = manifest.chapters[1]
        .revision(old_source.revision_id)
        .unwrap();
    assert_eq!(restored.load_snapshot(historical).unwrap(), historical_text);
    assert_eq!(restored.chapter(2).unwrap().source(), current_text);
    assert_eq!(portable_files(&restored_root), original);
}

fn portable_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, relative: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(root.join(relative)).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            if relative == Path::new(".narrative")
                && matches!(
                    name.to_str(),
                    Some(
                        "index.sqlite"
                            | "index.sqlite-wal"
                            | "index.sqlite-shm"
                            | "index.sqlite-journal"
                    )
                )
            {
                continue;
            }
            let path = relative.join(name);
            if entry.file_type().unwrap().is_dir() {
                visit(root, &path, files);
            } else {
                assert!(entry.file_type().unwrap().is_file());
                files.insert(path, fs::read(entry.path()).unwrap());
            }
        }
    }

    let mut files = BTreeMap::new();
    visit(root, Path::new(""), &mut files);
    files
}

fn restore_files(root: &Path, files: &BTreeMap<PathBuf, Vec<u8>>) {
    for (path, bytes) in files {
        let destination = root.join(path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(destination, bytes).unwrap();
    }
}

#[test]
fn scoped_reads_require_independent_review_ids_and_the_exact_granted_scene() {
    let book = Book::new();
    let mut records = book.records();
    let mut private = duplicate_usage(&records);
    private.visibility = Visibility::AuthorOnly;
    records.usages.push(private);
    book.project.save_knowledge_draft(None, &records).unwrap();
    let portable = book.root.join("bible/knowledge.json");
    let before = fs::read(&portable).unwrap();
    let target = Target::Property(records.properties[0].id);
    let at = book.project.canon_scene(1, 2).unwrap();
    let scope = |approval_ids| ReaderGrant {
        project_id: records.project_id,
        at: &at,
        approval_ids,
    };
    assert!(
        approved_references(&book.project, target, scope(&[]), 10)
            .unwrap()
            .hits
            .is_empty()
    );

    let assertion = records
        .assertion_review_binding(records.assertions[0].revision_id)
        .unwrap();
    let usage = records.usage_review_binding(records.usages[0].id).unwrap();
    let private = records.usage_review_binding(records.usages[1].id).unwrap();
    let mut forged = assertion.clone();
    forged.property.sha256 = ContentHash::of(b"wrong property bytes");
    assert!(matches!(
        book.project
            .review_knowledge(&forged, Disposition::Approved, "Author"),
        Err(narrative_project::Error::Knowledge(
            narrative_project::knowledge::StoreError::StaleReview
        ))
    ));
    let assertion_receipt = book
        .project
        .review_knowledge(&assertion, Disposition::Approved, "Author")
        .unwrap();
    let usage_receipt = book
        .project
        .review_knowledge(&usage, Disposition::Approved, "Author")
        .unwrap();
    let private_receipt = book
        .project
        .review_knowledge(&private, Disposition::Approved, "Author")
        .unwrap();
    assert_eq!(
        book.project
            .review_knowledge(&assertion, Disposition::Approved, "Author")
            .unwrap(),
        assertion_receipt,
    );
    assert_eq!(fs::read(&portable).unwrap(), before);
    let only_usage = [usage_receipt.id];
    assert!(
        approved_references(&book.project, target, scope(&only_usage), 10)
            .unwrap()
            .hits
            .is_empty()
    );
    let only_assertion = [assertion_receipt.id];
    let evidence = approved_references(&book.project, target, scope(&only_assertion), 1).unwrap();
    assert_eq!(evidence.hits.len(), 1);
    assert!(!evidence.has_more);
    assert!(matches!(
        evidence.hits[0].kind,
        ReferenceKind::Support { .. }
    ));

    let approvals = [assertion_receipt.id, usage_receipt.id, private_receipt.id];
    let reopened = Project::open(&book.root).unwrap();
    let released = approved_references(&reopened, target, scope(&approvals), 2).unwrap();
    assert_eq!(released.hits.len(), 2);
    assert!(!released.has_more);
    assert!(
        released
            .hits
            .iter()
            .all(|hit| hit.review_status == ReviewStatus::Accepted)
    );
    assert!(
        released
            .hits
            .iter()
            .any(|hit| hit.id == records.usages[0].id)
    );
    let earlier = book.anchor("À vue d’œil");
    assert!(matches!(
        approved_references(
            &reopened,
            Target::Passage(&earlier.source),
            scope(&approvals),
            10
        ),
        Err(Error::StaleKnowledgeScope)
    ));
    assert!(matches!(
        approved_references(
            &reopened,
            target,
            ReaderGrant {
                project_id: Uuid::new_v4(),
                at: &at,
                approval_ids: &approvals,
            },
            10
        ),
        Err(Error::InvalidKnowledgeGrant)
    ));
    let mut edited = reopened.load_knowledge().unwrap().unwrap().records;
    edited.properties[0].predicate = "custody.register.reinterpreted".into();
    fs::write(&portable, serde_json::to_vec(&edited).unwrap()).unwrap();
    let stale = approved_references(&reopened, target, scope(&approvals), 10).unwrap();
    assert!(stale.hits.is_empty());
    assert!(!stale.has_more);
}

#[test]
fn withdrawal_and_successors_do_not_reuse_an_old_approval() {
    let book = Book::new();
    let mut records = book.records();
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    let binding = records
        .assertion_review_binding(records.assertions[0].revision_id)
        .unwrap();
    let old = book
        .project
        .review_knowledge(&binding, Disposition::Approved, "Author")
        .unwrap();
    let at = book.project.canon_scene(1, 2).unwrap();
    let target = Target::Property(records.properties[0].id);
    let query = |approval_ids: &[Uuid]| {
        approved_references(
            &book.project,
            target,
            ReaderGrant {
                project_id: book.project.config().project_id,
                at: &at,
                approval_ids,
            },
            10,
        )
        .unwrap()
    };
    assert_eq!(query(&[old.id]).hits.len(), 1);

    let mut successor: AssertionRevision =
        serde_json::from_value(serde_json::to_value(&records.assertions[0]).unwrap()).unwrap();
    successor.previous = Some(records.assertions[0].reference().unwrap());
    successor.revision_id = Uuid::new_v4();
    successor.revision_number = 2_u32.try_into().unwrap();
    records.assertions.push(successor);
    book.project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    assert!(query(&[old.id]).hits.is_empty());
    let next_binding = records
        .assertion_review_binding(records.assertions[1].revision_id)
        .unwrap();
    let next = book
        .project
        .review_knowledge(&next_binding, Disposition::Approved, "Author")
        .unwrap();
    assert_eq!(query(&[next.id]).hits.len(), 1);
    let withdrawn = book
        .project
        .review_knowledge(&next_binding, Disposition::Withdrawn, "Author")
        .unwrap();
    assert!(query(&[old.id, next.id, withdrawn.id]).hits.is_empty());
    assert_eq!(
        book.project
            .knowledge_reviews()
            .unwrap()
            .iter()
            .map(|receipt| receipt.id)
            .collect::<Vec<_>>(),
        [old.id, next.id, withdrawn.id]
    );
    assert!(matches!(
        book.project
            .review_knowledge(&next_binding, Disposition::Approved, "Author"),
        Err(narrative_project::Error::Knowledge(
            narrative_project::knowledge::StoreError::ConflictingReview
        ))
    ));
}

#[test]
fn changing_support_outside_the_granted_scene_invalidates_scoped_reads() {
    let book = Book::new();
    let input = book.scratch.path().join("notes.md");
    fs::write(&input, "Ana confirme la remise du registre bleu.\n").unwrap();
    book.project.import(&input).unwrap();
    let mut records = book.records();
    records.assertions[0].supports[0].provenance = Provenance::Text {
        anchor: book.anchor_in(2, "Ana confirme la remise"),
    };
    records.usages[0].assertion = Some(records.assertions[0].reference().unwrap());
    book.project.save_knowledge_draft(None, &records).unwrap();
    let assertion = records
        .assertion_review_binding(records.assertions[0].revision_id)
        .unwrap();
    let usage = records.usage_review_binding(records.usages[0].id).unwrap();
    let approved_assertion = book
        .project
        .review_knowledge(&assertion, Disposition::Approved, "Author")
        .unwrap();
    let approved_usage = book
        .project
        .review_knowledge(&usage, Disposition::Approved, "Author")
        .unwrap();
    let at = book.project.canon_scene(1, 2).unwrap();
    let approvals = [approved_assertion.id, approved_usage.id];
    let query = || {
        approved_references(
            &book.project,
            Target::Property(records.properties[0].id),
            ReaderGrant {
                project_id: records.project_id,
                at: &at,
                approval_ids: &approvals,
            },
            10,
        )
        .unwrap()
    };
    assert_eq!(query().hits.len(), 2);
    let notes = book.project.chapter(2).unwrap();
    book.project
        .save_chapter(
            2,
            notes.revision().id,
            "Ana conteste la remise du registre.\n",
        )
        .unwrap();
    assert!(query().hits.is_empty());
}

#[test]
fn malformed_review_history_blocks_scoped_queries_without_leaking_details() {
    let book = Book::new();
    let records = book.records();
    book.project.save_knowledge_draft(None, &records).unwrap();
    let binding = records
        .assertion_review_binding(records.assertions[0].revision_id)
        .unwrap();
    let approved = book
        .project
        .review_knowledge(&binding, Disposition::Approved, "Author")
        .unwrap();
    let review_path = book.root.join("bible/knowledge-reviews.json");
    let mut reviews: serde_json::Value =
        serde_json::from_slice(&fs::read(&review_path).unwrap()).unwrap();
    let duplicate = reviews["receipts"][0].clone();
    reviews["receipts"].as_array_mut().unwrap().push(duplicate);
    fs::write(review_path, serde_json::to_vec(&reviews).unwrap()).unwrap();
    let at = book.project.canon_scene(1, 2).unwrap();
    assert!(matches!(
        approved_references(
            &book.project,
            Target::Property(records.properties[0].id),
            ReaderGrant {
                project_id: records.project_id,
                at: &at,
                approval_ids: &[approved.id]
            },
            10
        ),
        Err(Error::KnowledgeUnavailable)
    ));
}

#[test]
fn property_assertion_and_exact_passage_queries_return_typed_references() {
    let book = Book::new();
    let records = book.records();
    book.project.save_knowledge_draft(None, &records).unwrap();
    let property = records.properties[0].id;
    let target = Target::Property(property);
    let results = author_references(&book.project, target, CURRENT, 10).unwrap();
    assert_eq!(results.hits.len(), 3);
    assert!(!results.has_more);
    assert!(matches!(
        results.hits[0].kind,
        ReferenceKind::Support { .. }
    ));
    assert!(matches!(
        results.hits[2].kind,
        ReferenceKind::LiteraryUsage {
            discovery: Discovery::Manual,
            ..
        }
    ));
    let assertion = records.assertions[0].reference().unwrap();
    assert_eq!(
        author_references(&book.project, Target::Assertion(&assertion), CURRENT, 10).unwrap(),
        results
    );

    let mut source = records.usages[0].target.source.clone();
    source.byte_range.end = source.byte_range.start + "Sans le".len();
    let inverse = author_references(&book.project, Target::Passage(&source), CURRENT, 10).unwrap();
    assert_eq!(inverse.hits, [results.hits.into_iter().last().unwrap()]);
    assert_eq!(inverse.hits[0].freshness, Some(ReferenceState::Current));
    source.revision_sha256 = ContentHash::of(b"wrong");
    assert!(matches!(
        author_references(&book.project, Target::Passage(&source), CURRENT, 10),
        Err(Error::StaleKnowledgeScope)
    ));
    assert!(
        author_references(&book.project, target, CURRENT, 2)
            .unwrap()
            .has_more
    );
}

#[test]
fn reader_preview_filters_hidden_branches_and_future_source_before_truncation() {
    let book = Book::new();
    let mut records = book.records();
    let mut private = duplicate_usage(&records);
    private.visibility = Visibility::AuthorOnly;
    let mut alternative = duplicate_usage(&records);
    let branch = Branch::Alternative { id: Uuid::new_v4() };
    alternative.branch = branch;
    let alternative_id = alternative.id;
    let mut secret = duplicate_usage(&records);
    secret.visibility = disclosed(book.project.canon_scene(1, 3).unwrap());
    records.usages.extend([private, alternative, secret]);
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    let target = Target::Property(records.properties[0].id);
    let first = book.project.canon_scene(1, 1).unwrap();
    let early = author_references(
        &book.project,
        target,
        Scope::ReaderPreview { at: &first },
        1,
    )
    .unwrap();
    assert_eq!(early.hits.len(), 1);
    assert!(!early.has_more);
    assert_eq!(early.hits[0].review_status, ReviewStatus::Pending);
    let second = book.project.canon_scene(1, 2).unwrap();
    let later = author_references(
        &book.project,
        target,
        Scope::ReaderPreview { at: &second },
        3,
    )
    .unwrap();
    assert_eq!(later.hits.len(), 3);
    assert!(!later.has_more);
    let alternative = author_references(
        &book.project,
        target,
        Scope::Author {
            branch,
            include_history: false,
        },
        10,
    )
    .unwrap();
    assert_eq!(alternative.hits.len(), 1);
    assert_eq!(alternative.hits[0].id, alternative_id);

    let mut successor: AssertionRevision =
        serde_json::from_value(serde_json::to_value(&records.assertions[0]).unwrap()).unwrap();
    successor.previous = Some(records.assertions[0].reference().unwrap());
    successor.revision_id = Uuid::new_v4();
    successor.revision_number = 2_u32.try_into().unwrap();
    successor.visibility = Visibility::AuthorOnly;
    records.assertions.push(successor);
    book.project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    let hidden = author_references(
        &book.project,
        target,
        Scope::ReaderPreview { at: &second },
        1,
    )
    .unwrap();
    assert!(hidden.hits.is_empty());
    assert!(!hidden.has_more);
}

#[test]
fn appended_and_clean_projections_are_equivalent_and_rebuild_after_edits() {
    let book = Book::new();
    let mut records = book.records();
    let head = book.project.save_knowledge_draft(None, &records).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Rebuilt);
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Unchanged);
    let target = Target::Property(records.properties[0].id);
    records.usages.push(duplicate_usage(&records));
    book.project
        .save_knowledge_draft(Some(&head), &records)
        .unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Appended);
    let incremented = author_references(&book.project, target, CURRENT, 10).unwrap();

    let portable = book.root.join("bible/knowledge.json");
    let portable_bytes = fs::read(&portable).unwrap();
    fs::remove_file(book.database()).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Rebuilt);
    let rebuilt = author_references(&book.project, target, CURRENT, 10).unwrap();
    assert_eq!(incremented, rebuilt);
    assert_eq!(fs::read(&portable).unwrap(), portable_bytes);
    assert_eq!(
        fs::read(book.root.join("manuscript/register.md")).unwrap(),
        SOURCE.as_bytes()
    );
    let connection = Connection::open(book.database()).unwrap();
    let check: String = connection
        .pragma_query_value(None, "integrity_check", |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    drop(connection);

    records.usages.remove(0);
    fs::write(&portable, serde_json::to_vec(&records).unwrap()).unwrap();
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Rebuilt);
    assert_eq!(
        author_references(&book.project, target, CURRENT, 10)
            .unwrap()
            .hits
            .len(),
        3
    );
    fs::write(&portable, br#"{"schema_version":2}"#).unwrap();
    assert!(matches!(
        author_references(&book.project, target, CURRENT, 10),
        Err(Error::Project(_))
    ));
}

#[test]
fn historical_passages_keep_exact_old_bindings_after_layout_change() {
    let book = Book::new();
    let records = book.records();
    book.project.save_knowledge_draft(None, &records).unwrap();
    let source = &records.usages[0].target.source;
    let target = Target::Passage(source);
    assert_eq!(
        author_references(&book.project, target, CURRENT, 10)
            .unwrap()
            .hits
            .len(),
        1
    );
    let frozen = book.project.chapter(1).unwrap();
    let block = frozen.revision().scenes[0].blocks[2].id;
    let layout = book
        .project
        .edit_scene_layout(1, frozen.revision().id, SceneLayoutEdit::SplitBefore(block))
        .unwrap();
    assert_eq!(layout.revision_sha256, source.revision_sha256);
    assert!(matches!(
        author_references(&book.project, target, CURRENT, 10),
        Err(Error::StaleKnowledgeScope)
    ));
    let historical = author_references(&book.project, target, HISTORY, 10).unwrap();
    assert_eq!(historical.hits[0].source.as_ref(), Some(source));
    assert_eq!(historical.hits[0].freshness, Some(ReferenceState::Stale));
    let current = author_references(
        &book.project,
        Target::Property(records.properties[0].id),
        CURRENT,
        10,
    )
    .unwrap();
    assert!(current.hits.is_empty());
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Unchanged);
}

#[test]
fn interrupted_projection_keeps_the_old_generation_until_retry() {
    let book = Book::new();
    let mut records = book.records();
    let previous = book.project.save_knowledge_draft(None, &records).unwrap();
    refresh(&book.project).unwrap();
    records.usages.push(duplicate_usage(&records));
    records.usages.push(duplicate_usage(&records));
    let current = book
        .project
        .save_knowledge_draft(Some(&previous), &records)
        .unwrap();

    let connection = Connection::open(book.database()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER stop_projection BEFORE INSERT ON knowledge_links
         WHEN NEW.kind = 1 AND NEW.ordinal = 2
         BEGIN SELECT RAISE(ABORT, 'fixture interrupted refresh'); END;",
        )
        .unwrap();
    assert!(matches!(refresh(&book.project), Err(Error::Database(_))));
    let projected: String = connection
        .query_row(
            "SELECT document_sha256 FROM knowledge_generation",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let uses: u32 = connection
        .query_row(
            "SELECT count(*) FROM knowledge_links WHERE kind = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(projected, previous.as_str());
    assert_eq!(uses, 1);
    connection
        .execute_batch("DROP TRIGGER stop_projection")
        .unwrap();
    drop(connection);
    assert_eq!(refresh(&book.project).unwrap(), Refresh::Appended);
    let target = Target::Property(records.properties[0].id);
    assert_eq!(
        author_references(&book.project, target, CURRENT, 10)
            .unwrap()
            .hits
            .len(),
        5
    );
    assert_eq!(
        book.project.load_knowledge().unwrap().unwrap().sha256,
        current
    );
}

#[test]
fn migration_preserves_existing_fts_rows() {
    let book = Book::new();
    let chapter = book.project.chapter(1).unwrap();
    let connection = Connection::open(book.database()).unwrap();
    connection
        .execute_batch(include_str!("../src/schema.sql"))
        .unwrap();
    connection
        .pragma_update(None, "application_id", i32::from_be_bytes(*b"NARS"))
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    let document = chapter.chapter().document_id;
    connection
        .execute(
            "INSERT INTO indexed_documents VALUES (?1, ?2, ?3, 0)",
            params![
                document,
                chapter.revision().id,
                chapter.revision().sha256.as_str()
            ],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO indexed_blocks VALUES (99, ?1, 0, 0)",
            [document],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO manuscript_fts(rowid, search_text) VALUES (99, 'registre')",
            [],
        )
        .unwrap();
    drop(connection);

    assert_eq!(refresh(&book.project).unwrap(), Refresh::Rebuilt);
    assert_eq!(
        narrative_index::search(&book.project, "registre", 10)
            .unwrap()
            .hits
            .len(),
        1
    );
    let connection = Connection::open(book.database()).unwrap();
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);
}
