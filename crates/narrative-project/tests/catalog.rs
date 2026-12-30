use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{
    Candidate, CandidateStatus, CatalogError, Error, ImageEdit, ImageSource, NameResolution,
    PageImage, Project,
};
use std::{fs, path::PathBuf, sync::Barrier};

const ORIGINAL: &str = "\u{feff}+++\r\nschema_version = 1\r\nkind = \"character\"\r\nname = \"Maëlle\"\r\naliases = [\"La garde\"]\r\n\r\n[locale_forms]\r\n\"en-GB\" = [\"The guard\"]\r\n\r\n[properties]\r\nrank = \"Capitaine\"\r\n+++\r\n\r\nPréfère attendre sous la marquise.\r\n";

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

    fn draft(&self, name: &str, text: &str) -> PathBuf {
        let path = self.scratch.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn propose(&self, text: &str) -> Candidate {
        self.project
            .propose_entity(&self.draft("candidate.md", text), None)
            .unwrap()
    }
}

fn is_missing(resolution: NameResolution) -> bool {
    matches!(resolution, NameResolution::Missing)
}

#[test]
fn approved_markdown_keeps_exact_bytes_and_stable_identity_across_rename() {
    let fixture = Fixture::new();
    let candidate = fixture.propose(ORIGINAL);
    assert_eq!(candidate.status, CandidateStatus::Pending);
    assert_eq!(
        candidate.revision.sha256,
        ContentHash::of(ORIGINAL.as_bytes())
    );
    assert!(fixture.project.catalog_entities(None).unwrap().is_empty());
    assert!(is_missing(
        fixture.project.catalog_resolve("Maëlle", None).unwrap()
    ));

    let first = fixture
        .project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(first.id, candidate.entity_id);
    assert_eq!(first.markdown.as_bytes(), ORIGINAL.as_bytes());
    assert_eq!(first.metadata.properties["rank"], "Capitaine");
    let repeated = fixture
        .project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(repeated.revision, first.revision);
    assert_eq!(repeated.history.len(), 1);

    let renamed = ORIGINAL.replace("name = \"Maëlle\"", "name = \"Maëlle Perrin\"");
    let draft = fixture.draft("rename.md", &renamed);
    let successor = fixture
        .project
        .propose_entity(&draft, Some((first.id, first.revision.clone())))
        .unwrap();
    assert_eq!(successor.entity_id, first.id);
    assert_eq!(
        fixture
            .project
            .catalog_entity(first.id, None)
            .unwrap()
            .revision,
        first.revision
    );
    let active = fixture
        .project
        .approve_entity_candidate(successor.id, &successor.revision)
        .unwrap();
    assert_eq!(active.id, first.id);
    assert_ne!(active.revision.id, first.revision.id);

    let reopened = Project::open(&fixture.root).unwrap();
    let active = reopened.catalog_entity(first.id, None).unwrap();
    assert_eq!(active.markdown, renamed);
    assert_eq!(active.history.len(), 2);
    let history = reopened
        .catalog_entity(first.id, Some(first.revision.id))
        .unwrap();
    assert_eq!(history.markdown, ORIGINAL);
    assert_eq!(reopened.catalog_entities(Some("PERRIN")).unwrap().len(), 1);
    assert!(is_missing(
        reopened.catalog_resolve("Maëlle", None).unwrap()
    ));
    assert!(
        matches!(reopened.catalog_resolve("LA GARDE", None).unwrap(), NameResolution::Unique { entity_id } if entity_id == first.id)
    );
    let preserved = fixture.root.join(format!(
        "bible/entities/{}/{}.md",
        first.id, first.revision.id
    ));
    assert_eq!(fs::read(preserved).unwrap(), ORIGINAL.as_bytes());
}

#[test]
fn names_are_unicode_normalized_and_approved_homonyms_remain_ambiguous() {
    let fixture = Fixture::new();
    let duplicate = ORIGINAL.replace("[\"La garde\"]", "[\"MAE\u{308}LLE\"]");
    assert!(matches!(
        fixture
            .project
            .propose_entity(&fixture.draft("duplicate.md", &duplicate), None),
        Err(Error::Catalog(CatalogError::DuplicateName(_)))
    ));
    let first = fixture.propose(ORIGINAL);
    fixture
        .project
        .approve_entity_candidate(first.id, &first.revision)
        .unwrap();
    assert!(
        matches!(fixture.project.catalog_resolve("MAE\u{308}LLE", None).unwrap(), NameResolution::Unique { entity_id } if entity_id == first.entity_id)
    );
    assert!(is_missing(
        fixture.project.catalog_resolve("Maelle", None).unwrap()
    ));
    assert!(is_missing(
        fixture.project.catalog_resolve("The guard", None).unwrap()
    ));
    assert!(
        matches!(fixture.project.catalog_resolve("The  Guard", Some(&"en-GB".parse().unwrap())).unwrap(), NameResolution::Unique { entity_id } if entity_id == first.entity_id)
    );

    let second = fixture.propose(&ORIGINAL.replace("kind = \"character\"", "kind = \"station\""));
    fixture
        .project
        .approve_entity_candidate(second.id, &second.revision)
        .unwrap();
    let NameResolution::Ambiguous { entity_ids } =
        fixture.project.catalog_resolve("la garde", None).unwrap()
    else {
        panic!("expected both identities");
    };
    assert_eq!(entity_ids.len(), 2);
    assert!(entity_ids.contains(&first.entity_id) && entity_ids.contains(&second.entity_id));
}

#[test]
fn candidate_review_requires_exact_revision_even_after_a_byte_identical_revert() {
    let fixture = Fixture::new();
    let candidate = fixture.propose(ORIGINAL);
    let deferred = fixture
        .project
        .defer_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(deferred.status, CandidateStatus::Deferred);
    let alternate = fixture.draft("alternate.md", &ORIGINAL.replace("Maëlle", "Mina"));
    let edited = fixture
        .project
        .revise_entity_candidate(candidate.id, &candidate.revision, &alternate)
        .unwrap();
    let original = fixture.draft("original.md", ORIGINAL);
    let restored = fixture
        .project
        .revise_entity_candidate(candidate.id, &edited.revision, &original)
        .unwrap();
    assert_eq!(restored.status, CandidateStatus::Pending);
    assert_eq!(restored.revision.sha256, candidate.revision.sha256);
    assert_ne!(restored.revision.id, candidate.revision.id);
    assert!(matches!(
        fixture
            .project
            .approve_entity_candidate(candidate.id, &candidate.revision),
        Err(Error::Catalog(CatalogError::StaleCandidate(_)))
    ));
    let rejected = fixture
        .project
        .reject_entity_candidate(candidate.id, &restored.revision)
        .unwrap();
    assert_eq!(rejected.status, CandidateStatus::Rejected);
    assert!(fixture.project.catalog_entities(None).unwrap().is_empty());
    let history = fixture
        .project
        .catalog_candidate(candidate.id, Some(edited.revision.id))
        .unwrap();
    assert_eq!(history.metadata.name, "Mina");
    assert!(matches!(
        fixture
            .project
            .approve_entity_candidate(candidate.id, &restored.revision),
        Err(Error::Catalog(CatalogError::ResolvedCandidate(_)))
    ));
}

fn evidence_draft(source: &SourceRef) -> String {
    format!(
        concat!(
            "+++\nschema_version = 1\nkind = \"location\"\nname = \"Le Quai\"\n[[evidence]]\n",
            "document_id = \"{}\"\nrevision_id = \"{}\"\nrevision_sha256 = \"{}\"\nblock_id = \"{}\"\n",
            "byte_range = {{ start = {}, end = {} }}\n+++\n\nLa gare est au nord.\n"
        ),
        source.document_id,
        source.revision_id,
        source.revision_sha256,
        source.block_id,
        source.byte_range.start,
        source.byte_range.end
    )
}

#[test]
fn candidate_evidence_checks_exact_utf8_ranges_and_current_revisions_on_approval() {
    let fixture = Fixture::new();
    let source = "Maëlle garde la lettre.\r\n";
    let file = fixture.draft("chapter.md", source);
    fixture.project.import(&file).unwrap();
    let chapter = fixture.project.chapter(1).unwrap();
    let revision = chapter.revision();
    let block = &revision.scenes[0].blocks[0];
    let exact = revision.source_ref(chapter.chapter().document_id, block);
    let mut invalid = exact.clone();
    invalid.byte_range = ByteRange {
        start: source.find('ë').unwrap() + 1,
        end: block.byte_range.end,
    };
    let incorrect = fixture.draft("misaligned.md", &evidence_draft(&invalid));
    assert!(matches!(
        fixture.project.propose_entity(&incorrect, None),
        Err(Error::Catalog(CatalogError::StaleEvidence(_)))
    ));
    let candidate = fixture.propose(&evidence_draft(&exact));
    assert_eq!(candidate.metadata.evidence, [exact]);
    fixture
        .project
        .save_chapter(1, revision.id, "Maëlle garde une clef.\r\n")
        .unwrap();
    assert!(matches!(
        fixture
            .project
            .approve_entity_candidate(candidate.id, &candidate.revision),
        Err(Error::Catalog(CatalogError::StaleEvidence(_)))
    ));
    assert!(fixture.project.catalog_entities(None).unwrap().is_empty());
    assert_eq!(
        fixture
            .project
            .catalog_candidate(candidate.id, None)
            .unwrap()
            .status,
        CandidateStatus::Pending
    );
    assert_eq!(fixture.project.load_snapshot(revision).unwrap(), source);
}

#[test]
fn competing_author_approvals_against_one_entity_base_publish_only_once() {
    let fixture = Fixture::new();
    let candidate = fixture.propose(ORIGINAL);
    let entity = fixture
        .project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    let base = (entity.id, entity.revision);
    let candidates: Vec<_> = ["Mina", "Lucie"]
        .into_iter()
        .map(|name| {
            let draft = fixture.draft("successor.md", &ORIGINAL.replace("Maëlle", name));
            fixture
                .project
                .propose_entity(&draft, Some(base.clone()))
                .unwrap()
        })
        .collect();
    let barrier = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                scope.spawn(|| {
                    barrier.wait();
                    fixture
                        .project
                        .approve_entity_candidate(candidate.id, &candidate.revision)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(Error::Catalog(CatalogError::StaleEntity(_)))))
            .count(),
        1
    );
    assert_eq!(
        fixture
            .project
            .catalog_entity(entity.id, None)
            .unwrap()
            .history
            .len(),
        2
    );
    assert_eq!(
        fixture
            .project
            .catalog_candidates()
            .unwrap()
            .iter()
            .filter(|candidate| candidate.status == CandidateStatus::Pending)
            .count(),
        1
    );
}

fn page(name: &str, more: &str, body: &str) -> String {
    format!("+++\nschema_version = 1\nkind = \"character\"\nname = \"{name}\"\n{more}+++\n{body}")
}

#[test]
fn a_page_joins_another_one_or_goes_away_and_comes_back_as_it_was() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let add = |text: &str| {
        let candidate = fixture.propose(text);
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    };
    let names = || -> Vec<_> {
        let pages = project.catalog_entities(None).unwrap();
        pages.into_iter().map(|page| page.metadata.name).collect()
    };
    let kept = add(&page("James Forster", "", "Ingénieur.\n"));
    let short = add(&page(
        "Forster",
        "aliases = [\"Jim\"]\n",
        "Aime le whist.\n",
    ));
    let action = add(&page("Actions de Fogg", "", ""));

    // Only the page as the author saw it can go, and never into itself.
    let stale = project.retire_entity(short.id, &kept.revision, None);
    assert!(matches!(
        stale,
        Err(Error::Catalog(CatalogError::StaleEntity(_)))
    ));
    let itself = project.retire_entity(short.id, &short.revision, Some(short.id));
    assert!(matches!(
        itself,
        Err(Error::Catalog(CatalogError::UnknownEntity(_)))
    ));

    project
        .retire_entity(action.id, &action.revision, None)
        .unwrap();
    project
        .retire_entity(short.id, &short.revision, Some(kept.id))
        .unwrap();
    assert_eq!(names(), ["James Forster"]);
    let joined = project.catalog_entity(kept.id, None).unwrap();
    assert_eq!(joined.metadata.aliases, ["Forster", "Jim"]);
    assert_eq!(
        joined.body().unwrap(),
        "Ingénieur.\n\n## Forster\n\nAime le whist.\n"
    );
    for (name, id) in [("Forster", Some(kept.id)), ("Actions de Fogg", None)] {
        let found = match project.catalog_resolve(name, None).unwrap() {
            NameResolution::Unique { entity_id } => Some(entity_id),
            _ => None,
        };
        assert_eq!(found, id);
    }
    let retired = project.retired_pages().unwrap();
    assert_eq!(retired.now(short.id), Some(kept.id));
    assert_eq!(retired.now(action.id), None);
    assert_eq!(retired.now(kept.id), Some(kept.id));
    // Its history can still be read, but nothing new is written there.
    assert_eq!(
        project
            .catalog_entity(short.id, None)
            .unwrap()
            .metadata
            .name,
        "Forster"
    );
    let draft = fixture.draft("late.md", &page("Forster", "", "Trop tard.\n"));
    assert!(
        project
            .propose_entity(&draft, Some((short.id, short.revision.clone())))
            .is_err()
    );

    project.restore_entity(short.id).unwrap();
    project.restore_entity(action.id).unwrap();
    assert_eq!(names(), ["Actions de Fogg", "Forster", "James Forster"]);
    let back = project.catalog_entity(kept.id, None).unwrap();
    assert_eq!(back.markdown, kept.markdown);
    assert_eq!(back.history.len(), 3);
    assert_eq!(
        project.catalog_entity(short.id, None).unwrap().markdown,
        short.markdown
    );
}

#[test]
fn a_page_edited_since_keeps_the_edits_when_another_one_leaves_it() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let add = |text: &str| {
        let candidate = fixture.propose(text);
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap()
    };
    let kept = add(&page("James Forster", "", "Ingénieur.\n"));
    let short = add(&page("Forster", "", "Aime le whist.\n"));
    let other = add(&page("Le grand Forster", "aliases = [\"Forster\"]\n", ""));
    for page in [&short, &other] {
        project
            .retire_entity(page.id, &page.revision, Some(kept.id))
            .unwrap();
    }
    project.add_entity_alias(kept.id, "Jimmy").unwrap();
    project.restore_entity(short.id).unwrap();
    let after = project.catalog_entity(kept.id, None).unwrap();
    // The third page brought the short name too.
    assert_eq!(
        after.metadata.aliases,
        ["Forster", "Le grand Forster", "Jimmy"]
    );
    assert_eq!(after.body().unwrap().trim(), "Ingénieur.");
    project.restore_entity(other.id).unwrap();
    let after = project.catalog_entity(kept.id, None).unwrap();
    assert_eq!(after.metadata.aliases, ["Forster", "Jimmy"]);

    // A page comes back only once the one it joined is there.
    project
        .retire_entity(short.id, &short.revision, Some(kept.id))
        .unwrap();
    let head = project.catalog_entity(kept.id, None).unwrap().revision;
    project
        .retire_entity(kept.id, &head, Some(other.id))
        .unwrap();
    let retired = project.retired_pages().unwrap();
    assert_eq!(retired.now(short.id), Some(other.id));
    assert_eq!(retired.all_of(other.id).len(), 3);
    assert!(matches!(
        project.restore_entity(short.id),
        Err(Error::Catalog(CatalogError::RetiredTarget))
    ));
    project.restore_entity(kept.id).unwrap();
    project.restore_entity(short.id).unwrap();
    assert_eq!(project.catalog_entities(None).unwrap().len(), 3);
}

fn image(tail: &str) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n", tail.as_bytes()].concat()
}

fn added(bytes: Vec<u8>, caption: &str) -> ImageEdit {
    ImageEdit {
        image: ImageSource::New(bytes),
        caption: caption.into(),
    }
}

fn kept(image: &PageImage) -> ImageEdit {
    ImageEdit {
        image: ImageSource::Kept(image.file.clone()),
        caption: image.caption.clone(),
    }
}

#[test]
fn images_stay_with_their_page_and_follow_the_pages_that_join_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Images");
    let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
    let page = |name: &str| {
        let page = project
            .propose_wiki_page(name.into(), "character".into(), "", None)
            .unwrap();
        project
            .approve_entity_candidate(page.id, &page.revision)
            .unwrap()
    };
    let (mara, pilot) = (page("Mara"), page("The pilot"));
    let files = |id| -> Vec<_> {
        let images = project.page_images(id).unwrap();
        images.into_iter().map(|image| image.file).collect()
    };
    assert!(files(mara.id).is_empty() && !root.join("bible/images").exists());

    let first = vec![
        added(image("portrait"), "  At the\n helm "),
        added(image("map"), ""),
        added(image("portrait"), "again"),
    ];
    project.set_page_images(mara.id, &[], first).unwrap();
    let images = project.page_images(mara.id).unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].caption, "At the helm");
    let bytes = project.page_image(&images[0].file).unwrap();
    assert_eq!(bytes, Some(image("portrait")));

    // The same image on two pages is one file, kept until both let it go.
    let shared = vec![added(image("map"), "Hers"), added(image("ship"), "")];
    project.set_page_images(pilot.id, &[], shared).unwrap();
    assert_eq!(fs::read_dir(root.join("bible/images")).unwrap().count(), 3);
    let shown = files(mara.id);
    project
        .set_page_images(mara.id, &shown, vec![kept(&images[0])])
        .unwrap();
    assert!(project.page_image(&images[1].file).unwrap().is_some());

    // An image added since the page was read stays.
    project.set_page_images(mara.id, &[], Vec::new()).unwrap();
    assert_eq!(files(mara.id), [images[0].file.clone()]);

    let theirs = files(pilot.id);
    project
        .retire_entity(pilot.id, &pilot.revision, Some(mara.id))
        .unwrap();
    let all = files(mara.id);
    assert_eq!(all, [&shown[..1], &theirs[..]].concat());
    // Removed from the page that stays, an image does not come back with the other one.
    let left = project.page_images(mara.id).unwrap();
    project
        .set_page_images(mara.id, &all, vec![kept(&left[2]), kept(&left[0])])
        .unwrap();
    assert_eq!(files(mara.id), [theirs[1].clone(), shown[0].clone()]);
    assert_eq!(project.page_image(&theirs[0]).unwrap(), None);
    project.restore_entity(pilot.id).unwrap();
    assert_eq!(files(pilot.id), [theirs[1].clone()]);

    let refused = [
        added(b"<svg/>".to_vec(), ""),
        added(image(&"x".repeat(4 * 1024 * 1024)), ""),
        ImageEdit {
            image: ImageSource::Kept(theirs[0].clone()),
            caption: String::new(),
        },
    ];
    for edit in refused {
        assert!(project.set_page_images(mara.id, &[], vec![edit]).is_err());
    }
    for name in ["../catalog.json", "a.png", "images.json"] {
        assert!(project.page_image(name).is_err());
    }
    assert_eq!(files(mara.id).len(), 2);
}
