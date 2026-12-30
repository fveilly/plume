//! A retroactive correction of a fact, from its impact to its repairs and approval (KT05, KT08).

use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    Error, PatchEdit, PatchProposal, Project, ReferenceState, RevisionBinding,
    canon::{Authority, Visibility},
    change_impact::{
        ChangeError, Classification, FactUse, Limits, Link, Mutation, NamedRevision, Node, Request,
        Review, ReviewStatus as ImpactStatus,
        repairs::{
            Disposition as Choice, Group, Issue, RepairError, Request as RepairRequest, ScenePatch,
            StageStatus,
        },
    },
    knowledge::{
        AssertionRef, AssertionRevision, Attribution, Branch, Cardinality, Discovery, Disposition,
        EpistemicStatus, FactRole, KnowledgeBindings, LiteraryRelation, LiteraryUsage, Modality,
        Persistence, Polarity, Precision, Property, Provenance, Records, ReviewStatus,
        SourceAnchor, StoreError, StoryScope, Support, SupportBasis, SupportRelation, SupportState,
        Value, ValueType,
    },
};
use serde_json::json;
use std::{fs, path::PathBuf};
use uuid::Uuid;

const CHAPTERS: [(&str, &str); 3] = [
    (
        "arrival.md",
        "\u{feff}Camille a quatorze ans.\r\n\r\nLa mer reste calme.\r\n",
    ),
    (
        "register.md",
        "À quatorze ans, Camille ne peut pas signer.\n\nLe registre attend.\n",
    ),
    (
        "door.md",
        "Sans signature, la porte reste close.\n\nOn la dit trop jeune.\n\nLe vent tombe.\n",
    ),
];
const OLD_AGE: &str = "Camille a quatorze ans.";
const CANNOT_SIGN: &str = "À quatorze ans, Camille ne peut pas signer.";
const CLOSED: &str = "Sans signature, la porte reste close.";
const YOUNG: &str = "On la dit trop jeune.";

struct Book {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
    age: AssertionRef,
    signature: AssertionRef,
    usages: Vec<Uuid>,
}

fn years(amount: &str) -> Value {
    Value::Quantity {
        amount: amount.into(),
        unit: "year".into(),
        precision: Precision::Exact,
    }
}

fn anchor(project: &Project, chapter: usize, quote: &str) -> SourceAnchor {
    let chapter = project.chapter(chapter).unwrap();
    let start = chapter.source().find(quote).unwrap();
    let range = ByteRange {
        start,
        end: start + quote.len(),
    };
    let revision = chapter.revision();
    let block = revision
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.start <= start && range.end <= block.byte_range.end)
        .unwrap();
    let mut source = revision.source_ref(chapter.chapter().document_id, block);
    source.byte_range = range;
    SourceAnchor {
        source,
        span_sha256: ContentHash::of(quote.as_bytes()),
        quote: quote.into(),
    }
}

fn property(subject_id: Uuid, predicate: &str, value_type: ValueType) -> Property {
    Property {
        id: Uuid::new_v4(),
        subject_id,
        predicate: predicate.into(),
        argument_key: None,
        value_type,
        cardinality: Cardinality::Single,
        persistence: Persistence::ObservationOnly,
    }
}

fn assertion(property_id: Uuid, value: Value, support: SourceAnchor) -> AssertionRevision {
    AssertionRevision {
        id: Uuid::new_v4(),
        revision_id: Uuid::new_v4(),
        revision_number: 1.try_into().unwrap(),
        previous: None,
        property_id,
        value,
        story_scope: StoryScope::Unknown,
        modality: Modality::AsStated,
        polarity: Polarity::Positive,
        attribution: Attribution::Narrator,
        epistemic_status: EpistemicStatus::Observation,
        authority: Authority::Draft,
        review_status: ReviewStatus::Pending,
        visibility: Visibility::AuthorOnly,
        branch: Branch::Main,
        supports: vec![Support {
            id: Uuid::new_v4(),
            relation: SupportRelation::Establishes,
            state: SupportState::Active,
            basis: SupportBasis::Candidate,
            attribution: Attribution::Narrator,
            provenance: Provenance::Text { anchor: support },
        }],
        qualification: None,
    }
}

fn usage(
    property_id: Uuid,
    assertion: Option<AssertionRef>,
    target: SourceAnchor,
    discovery: Discovery,
) -> LiteraryUsage {
    LiteraryUsage {
        id: Uuid::new_v4(),
        property_id,
        assertion,
        target,
        relation: LiteraryRelation::DependsOn,
        discovery,
        rationale: "Synthetic link.".into(),
        story_scope: StoryScope::Unknown,
        review_status: ReviewStatus::Pending,
        visibility: Visibility::AuthorOnly,
        branch: Branch::Main,
    }
}

impl Book {
    /// Chapter 1 states an age. Chapter 2 relies on it to say Camille cannot sign, and chapter 3
    /// relies on that. Chapter 3 also has a suggested use of the age nobody reviewed.
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        for (name, text) in CHAPTERS {
            let file = scratch.path().join(name);
            fs::write(&file, text).unwrap();
            project.import(&file).unwrap();
        }
        let file = scratch.path().join("camille.md");
        fs::write(
            &file,
            "+++\nschema_version = 1\nkind = \"character\"\nname = \"Camille\"\n+++\n",
        )
        .unwrap();
        let candidate = project.propose_entity(&file, None).unwrap();
        let camille = project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
            .id;
        let properties = vec![
            property(camille, "age", ValueType::Quantity),
            property(camille, "may_sign", ValueType::Boolean),
        ];
        let (age_slot, sign_slot) = (properties[0].id, properties[1].id);
        let mut age = assertion(age_slot, years("14"), anchor(&project, 1, OLD_AGE));
        age.story_scope = StoryScope::ObservedAt {
            event_id: Uuid::new_v4(),
        };
        let signature = assertion(
            sign_slot,
            Value::Boolean { value: false },
            anchor(&project, 2, CANNOT_SIGN),
        );
        let (age_pin, sign_pin) = (age.reference().unwrap(), signature.reference().unwrap());
        let mut elsewhere = usage(
            age_slot,
            None,
            anchor(&project, 3, "Le vent tombe."),
            Discovery::Manual,
        );
        elsewhere.story_scope = StoryScope::ObservedAt {
            event_id: Uuid::new_v4(),
        };
        let usages = vec![
            usage(
                age_slot,
                Some(age_pin.clone()),
                anchor(&project, 2, CANNOT_SIGN),
                Discovery::Manual,
            ),
            usage(
                sign_slot,
                Some(sign_pin.clone()),
                anchor(&project, 3, CLOSED),
                Discovery::Manual,
            ),
            usage(
                age_slot,
                Some(age_pin.clone()),
                anchor(&project, 3, YOUNG),
                Discovery::SemanticCandidate,
            ),
            usage(
                age_slot,
                Some(age_pin.clone()),
                anchor(&project, 2, "Le registre attend."),
                Discovery::SemanticCandidate,
            ),
            elsewhere,
        ];
        let ids = usages.iter().map(|usage| usage.id).collect::<Vec<_>>();
        let records: Records = serde_json::from_value(json!({
            "schema_version": 1,
            "project_id": project.config().project_id,
            "properties": properties,
            "assertions": [age, signature],
            "usages": usages,
        }))
        .unwrap();
        project.save_knowledge_draft(None, &records).unwrap();
        for pin in [&age_pin, &sign_pin] {
            approve(&project, pin.revision.id);
        }
        for (index, disposition) in [
            (0, Disposition::Approved),
            (1, Disposition::Approved),
            (3, Disposition::Rejected),
        ] {
            let binding = records.usage_review_binding(ids[index]).unwrap();
            project
                .review_knowledge(&binding, disposition, "Author")
                .unwrap();
        }
        Self {
            scratch,
            root,
            project,
            age: age_pin,
            signature: sign_pin,
            usages: ids,
        }
    }

    fn records(&self) -> (ContentHash, Records) {
        let saved = self.project.load_knowledge().unwrap().unwrap();
        (saved.sha256, saved.records)
    }

    fn correct(&self, amount: &str) -> AssertionRef {
        self.project
            .propose_fact_correction(
                &self.records().0,
                &self.age,
                years(amount),
                "She was always older.",
            )
            .unwrap()
    }

    fn preview(&self, candidate: &AssertionRef) -> (ContentHash, Review) {
        let receipt = self
            .project
            .preview_change_impact(request(candidate))
            .unwrap();
        let review = self
            .project
            .review_change_impact(&receipt.change_sha256)
            .unwrap();
        (receipt.change_sha256, review)
    }

    fn source(&self, chapter: usize) -> RevisionBinding {
        let chapter = self.project.chapter(chapter).unwrap();
        RevisionBinding::new(chapter.chapter().document_id, chapter.revision())
    }

    fn blocks_translation(&self, chapter: usize) -> bool {
        self.project
            .canon_blocks_translation(&self.source(chapter))
            .unwrap()
    }
}

fn approve(project: &Project, revision_id: Uuid) {
    let records = project.load_knowledge().unwrap().unwrap().records;
    let binding = records.assertion_review_binding(revision_id).unwrap();
    project
        .review_knowledge(&binding, Disposition::Approved, "Author")
        .unwrap();
}

fn request(candidate: &AssertionRef) -> Request {
    Request {
        schema_version: 1,
        candidates: vec![
            serde_json::from_value::<Mutation>(json!({
                "kind": "fact", "assertion_id": candidate.assertion_id,
                "revision": candidate.revision,
            }))
            .unwrap(),
        ],
        scan_documents: None,
        limits: Limits::default(),
    }
}

fn found(review: &Review, id: Uuid) -> &FactUse {
    let facts = review.report.facts.as_ref().unwrap();
    facts.uses.iter().find(|item| item.id == id).unwrap()
}

#[test]
fn a_correction_reaches_direct_transitive_and_uncertain_uses_without_changing_the_book() {
    let book = Book::new();
    let candidate = book.correct("16");
    let knowledge = fs::read(book.root.join("bible/knowledge.json")).unwrap();
    let (_, review) = book.preview(&candidate);
    let age = Node::Fact(book.age.assertion_id);
    let signature = Node::Fact(book.signature.assertion_id);
    let overlay = &review.report.overlay[0];
    assert_eq!(overlay.active.node, age);
    assert!(overlay.before.contains("\"14\"") && overlay.after.contains("\"16\""));

    let facts = review.report.facts.as_ref().unwrap();
    assert_eq!(facts.uses.len(), 5);
    // The passage that establishes the old value is itself affected.
    let evidence = &facts.uses[0];
    assert_eq!(
        evidence.role,
        FactRole::Evidence(SupportRelation::Establishes)
    );
    assert_eq!(evidence.quote, OLD_AGE);

    let direct = found(&review, book.usages[0]);
    assert_eq!((direct.fact, direct.path.len()), (age, 0));
    assert!(matches!(direct.classification, Classification::ReviewOnly));
    assert_eq!(direct.names, NamedRevision::Active);
    assert_eq!(direct.current.as_ref(), Some(&direct.source));

    let transitive = found(&review, book.usages[1]);
    assert_eq!((transitive.fact, transitive.root), (signature, age));
    let [step] = transitive.path[..] else {
        panic!("one link reaches the signature");
    };
    let edge = &review.report.dependencies.edges[step];
    assert!(matches!(edge.link, Link::SharedPassage));
    assert_eq!(edge.evidence.as_ref(), Some(&direct.source));

    let uncertain = found(&review, book.usages[2]);
    assert!(matches!(
        uncertain.classification,
        Classification::PossibleImpact
    ));
    assert_eq!(uncertain.discovery, Some(Discovery::SemanticCandidate));
    // A rejected suggestion and a use recorded for another moment stay out.
    assert!(
        !facts
            .uses
            .iter()
            .any(|item| book.usages[3..].contains(&item.id))
    );
    let coverage = &facts.coverage;
    assert_eq!(
        (
            coverage.approved_facts,
            coverage.facts_reached,
            coverage.reviewed_links,
            coverage.unreviewed_links,
            coverage.outside_validity,
        ),
        (2, 2, 4, 1, 1)
    );
    assert!(
        review
            .report
            .labels
            .iter()
            .any(|label| label.node == age && label.title == "Camille · age")
    );
    assert_eq!(
        fs::read(book.root.join("bible/knowledge.json")).unwrap(),
        knowledge
    );
    for (name, text) in CHAPTERS {
        assert_eq!(
            fs::read(book.root.join("manuscript").join(name)).unwrap(),
            text.as_bytes()
        );
    }
}

#[test]
fn facts_follow_a_change_to_their_subject_and_an_unreviewed_link_carries_nothing_further() {
    let book = Book::new();
    let file = book.scratch.path().join("camille.md");
    let active = &book.project.catalog_entities(None).unwrap()[0];
    fs::write(
        &file,
        "+++\nschema_version = 1\nkind = \"character\"\nname = \"Camille\"\n[properties]\nrole = \"clerk\"\n+++\n",
    )
    .unwrap();
    let candidate = book
        .project
        .propose_entity(&file, Some((active.id, active.revision.clone())))
        .unwrap();
    let receipt = book
        .project
        .preview_change_impact(Request {
            candidates: vec![Mutation::Entity {
                candidate_id: candidate.id,
                revision: candidate.revision,
            }],
            ..request(&book.age)
        })
        .unwrap();
    assert_eq!(
        (receipt.reviewed_fact_links, receipt.unreviewed_fact_links),
        (4, 1)
    );

    // Without the author's approval the shared passage links nothing.
    let records = book.records().1;
    book.project
        .review_knowledge(
            &records.usage_review_binding(book.usages[0]).unwrap(),
            Disposition::Withdrawn,
            "Author",
        )
        .unwrap();
    let (_, review) = book.preview(&book.correct("16"));
    assert_eq!(review.report.facts.unwrap().coverage.facts_reached, 1);
}

#[test]
fn a_proposal_replaces_nothing_until_its_own_review_and_a_rejected_one_can_be_followed() {
    let book = Book::new();
    let before = book.records().1;
    let first = book.correct("15");
    let (hash, review) = book.preview(&first);
    assert_eq!(review.status, ImpactStatus::NeedsReview);
    let stale = book.project.propose_fact_correction(
        &book.records().0,
        &first,
        years("17"),
        "Not approved.",
    );
    assert!(matches!(
        stale,
        Err(Error::Knowledge(StoreError::StaleReview))
    ));
    assert!(matches!(
        book.project
            .propose_fact_correction(&book.records().0, &book.age, years("14"), "Same."),
        Err(Error::Knowledge(StoreError::UnchangedFact))
    ));
    // A suggested use of the approved value can still be reviewed while a correction waits.
    let records = book.records().1;
    book.project
        .review_knowledge(
            &records.usage_review_binding(book.usages[2]).unwrap(),
            Disposition::Approved,
            "Author",
        )
        .unwrap();
    book.project
        .review_knowledge(
            &records.assertion_review_binding(first.revision.id).unwrap(),
            Disposition::Rejected,
            "Author",
        )
        .unwrap();
    assert_eq!(
        book.project.review_change_impact(&hash).unwrap().status,
        ImpactStatus::Stale
    );
    assert!(matches!(
        book.project.preview_change_impact(request(&first)),
        Err(Error::ChangeImpact(ChangeError::StaleCandidate(_)))
    ));

    let second = book.correct("16");
    let (_, review) = book.preview(&second);
    assert!(review.report.overlay[0].before.contains("\"14\""));
    approve(&book.project, second.revision.id);
    let facts = book.project.approved_facts().unwrap();
    assert_eq!(
        facts.active(book.age.assertion_id).unwrap().value,
        years("16")
    );
    // Earlier values and their evidence stay as they were saved.
    let after = book.records().1;
    assert_eq!(after.assertions[..2], before.assertions[..]);
    assert_eq!(after.usages, before.usages);
}

#[test]
fn repairs_report_linked_passages_and_passages_left_behind_hold_back_translation() {
    let book = Book::new();
    let candidate = book.correct("16");
    let (change_sha256, review) = book.preview(&candidate);
    assert!((1..=3).all(|chapter| !book.blocks_translation(chapter)));

    let chapter = book.project.chapter(2).unwrap();
    let scene = &chapter.revision().scenes[0];
    let block = &scene.blocks[0];
    let stage = book
        .project
        .stage_repairs(RepairRequest {
            schema_version: 1,
            change_sha256,
            groups: vec![Group {
                id: Uuid::new_v4(),
                title: "Signature".into(),
                rationale: "She is old enough.".into(),
                disposition: Choice::Selected,
                requires: Vec::new(),
                patches: vec![ScenePatch {
                    document_id: chapter.chapter().document_id,
                    scene_id: scene.id,
                    proposal: patch(&chapter, block, "À seize ans, Camille hésite à signer.\n"),
                }],
            }],
        })
        .unwrap();
    assert_eq!(stage.status, StageStatus::ValidatedWithOpenIssues);
    let (edited, untouched, uncertain) = stage
        .stage
        .issues
        .iter()
        .find_map(|issue| match issue {
            Issue::FactLinks {
                edited,
                untouched,
                uncertain,
            } => Some((edited, untouched, uncertain)),
            _ => None,
        })
        .unwrap();
    // The edited passage uses the age and establishes the signature.
    assert!(edited.contains(&book.usages[0]) && edited.len() == 2);
    assert!(untouched.contains(&book.usages[1]) && untouched.len() == 2);
    assert_eq!(uncertain, &[book.usages[2]]);

    // A repair never approves the corrected fact.
    assert!(matches!(
        book.project
            .commit_repairs_with_worldbuilding(&stage.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::DecisionActivationScope))
    ));
    book.project
        .commit_repairs(&stage.stage_sha256, "Author", true)
        .unwrap();
    assert_eq!(
        book.project
            .approved_facts()
            .unwrap()
            .active(book.age.assertion_id)
            .unwrap()
            .value,
        years("14")
    );
    approve(&book.project, candidate.revision.id);

    // Chapter 1 still states the old age. Chapter 2 was repaired; chapter 3 uses another fact.
    let outdated = book.project.approved_facts().unwrap().outdated();
    assert_eq!(outdated.len(), 1);
    assert_eq!(outdated[0].quote, OLD_AGE);
    assert_eq!(
        (&outdated[0].relied_on, &outdated[0].current),
        (&years("14"), &years("16"))
    );
    assert_eq!(
        (1..=3)
            .map(|chapter| book.blocks_translation(chapter))
            .collect::<Vec<_>>(),
        [true, false, false]
    );
    // The replaced passage stays readable at its own revision.
    let records = book.records().1;
    let replaced = &records.usages[0].target;
    assert_eq!(replaced.source, found(&review, book.usages[0]).source);
    assert_eq!(
        KnowledgeBindings::new(&book.project)
            .unwrap()
            .anchor_state(replaced)
            .unwrap(),
        ReferenceState::Stale
    );

    // The author can say the passage is right beside the corrected fact.
    let (expected, mut records) = book.records();
    let settled = usage(
        records.properties[0].id,
        Some(candidate),
        anchor(&book.project, 1, OLD_AGE),
        Discovery::Manual,
    );
    let id = settled.id;
    records.usages.push(settled);
    book.project
        .save_knowledge_draft(Some(&expected), &records)
        .unwrap();
    assert!(book.blocks_translation(1));
    book.project
        .review_knowledge(
            &records.usage_review_binding(id).unwrap(),
            Disposition::Approved,
            "Author",
        )
        .unwrap();
    assert!(!book.blocks_translation(1));
}

#[test]
fn reports_saved_before_facts_were_recorded_still_open_and_compare() {
    let book = Book::new();
    let file = book.scratch.path().join("camille.md");
    let active = &book.project.catalog_entities(None).unwrap()[0];
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("Camille", "Nora");
    fs::write(&file, text).unwrap();
    let candidate = book
        .project
        .propose_entity(&file, Some((active.id, active.revision.clone())))
        .unwrap();
    let receipt = book
        .project
        .preview_change_impact(Request {
            candidates: vec![Mutation::Entity {
                candidate_id: candidate.id,
                revision: candidate.revision,
            }],
            ..request(&book.age)
        })
        .unwrap();
    let directory = book.root.join(".narrative/change-impact");
    let bytes = fs::read(directory.join(format!("{}.json", receipt.change_sha256))).unwrap();
    let mut report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    report.as_object_mut().unwrap().remove("facts").unwrap();
    report["base"]
        .as_object_mut()
        .unwrap()
        .remove("facts")
        .unwrap();
    let earlier = serde_json::to_vec(&report).unwrap();
    let hash = ContentHash::of(&earlier);
    fs::write(directory.join(format!("{hash}.json")), earlier).unwrap();
    book.correct("16");
    let status = |hash| book.project.review_change_impact(hash).unwrap().status;
    assert_eq!(status(&hash), ImpactStatus::NeedsReview);
    assert_eq!(status(&receipt.change_sha256), ImpactStatus::Stale);
}

fn patch(
    chapter: &narrative_project::FrozenChapter,
    block: &narrative_project::Block,
    text: &str,
) -> PatchProposal {
    let revision = chapter.revision();
    PatchProposal {
        schema_version: 1,
        base_revision_id: revision.id,
        base_revision: revision.sha256.clone(),
        operations: vec![PatchEdit::ReplaceBlock {
            block_id: block.id,
            expected_before_hash: block.sha256.clone(),
            text: text.into(),
        }],
    }
}

#[test]
fn several_decisions_are_kept_together_or_not_at_all() {
    let book = Book::new();
    let records = book.records().1;
    let mut bindings: Vec<_> = [&book.age, &book.signature]
        .map(|pin| records.assertion_review_binding(pin.revision.id).unwrap())
        .into();
    let known = book.project.knowledge_reviews().unwrap();
    let mut forged = bindings.clone();
    forged[1].property.sha256 = ContentHash::of(b"something else");
    let withdraw = |bindings: &[_]| {
        book.project
            .review_all_knowledge(bindings, Disposition::Withdrawn, "Author")
    };
    assert!(withdraw(&forged).is_err());
    assert_eq!(book.project.knowledge_reviews().unwrap(), known);

    // A decision named twice is taken once.
    bindings.push(bindings[0].clone());
    let receipts = withdraw(&bindings).unwrap();
    assert_eq!(receipts[0], receipts[2]);
    let now = book.project.knowledge_reviews().unwrap();
    assert_eq!(now.len(), known.len() + 2);
    assert_eq!(now[known.len()..], receipts[..2]);
    // Repeating it changes nothing.
    assert_eq!(withdraw(&bindings).unwrap(), receipts);
    assert_eq!(book.project.knowledge_reviews().unwrap(), now);
}

#[test]
fn a_withdrawn_fact_takes_its_earlier_versions_along_and_returns_only_with_its_passage() {
    let book = Book::new();
    let corrected = book.correct("15");
    approve(&book.project, corrected.revision.id);
    let active = || {
        let facts = book.project.approved_facts().unwrap();
        facts
            .active(book.age.assertion_id)
            .map(|record| record.value.clone())
    };
    let withdraw = |id| book.project.withdraw_fact(id, "Author");
    // Only the version in force can be taken back, and the one before it does not return.
    assert!(withdraw(book.age.revision.id).is_err());
    assert_eq!(active(), Some(years("15")));
    withdraw(corrected.revision.id).unwrap();
    assert_eq!(active(), None);
    book.project
        .restore_fact(corrected.revision.id, "Author")
        .unwrap();
    assert_eq!(active(), Some(years("15")));
    assert!(
        book.project
            .restore_fact(corrected.revision.id, "Author")
            .is_err()
    );

    // A fact read from a passage follows it through an edit elsewhere in the chapter.
    let signature = book.signature.revision.id;
    let edit = |from: &str, to: &str| {
        let chapter = book.project.chapter(2).unwrap();
        let text = chapter.source().replace(from, to);
        book.project
            .save_chapter(2, chapter.revision().id, &text)
            .unwrap();
    };
    withdraw(signature).unwrap();
    edit("Le registre attend.", "Le registre attend encore.");
    book.project.restore_fact(signature, "Author").unwrap();
    let facts = book.project.approved_facts().unwrap();
    let restored = facts.active(book.signature.assertion_id).unwrap();
    assert_ne!(restored.revision_id, signature);
    withdraw(restored.revision_id).unwrap();
    edit(CANNOT_SIGN, "Camille signe.");
    assert!(matches!(
        book.project.restore_fact(restored.revision_id, "Author"),
        Err(Error::Knowledge(StoreError::UnverifiedSupport))
    ));
}
