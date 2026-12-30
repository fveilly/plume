use narrative_project::{
    CreationPlacement, CreationReview, Error, Project, RevisionBinding, SceneLayoutEdit,
    authoring::EditTarget,
};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const CHAPTER: &str =
    "\u{feff}# Gare\r\n\r\nUne voix attend.\r\n\r\n***\r\n\r\nMaëlle lit la lettre.";

struct Book {
    _directory: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("project");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
        for (name, text) in [("Gare.md", CHAPTER), ("Quai.md", "Le quai reste calme.\n")] {
            let path = directory.path().join(name);
            fs::write(&path, text).unwrap();
            project.import(&path).unwrap();
        }
        Self {
            _directory: directory,
            root,
            project,
        }
    }

    fn stage_chapter(&self, file_name: &str, after: Option<Uuid>, text: &str) -> CreationReview {
        let grant = self
            .project
            .reserve_creation(CreationPlacement::Chapter {
                file_name: file_name.into(),
                after_document_id: after,
            })
            .unwrap();
        self.project
            .propose_creation(&grant.grant_sha256, text)
            .unwrap()
    }

    fn stage_scene(&self, chapter: usize, after: Option<Uuid>, text: &str) -> CreationReview {
        let frozen = self.project.chapter(chapter).unwrap();
        let grant = self
            .project
            .reserve_creation(CreationPlacement::Scene {
                base: RevisionBinding::new(frozen.chapter().document_id, frozen.revision()),
                after_scene_id: after,
            })
            .unwrap();
        self.project
            .propose_creation(&grant.grant_sha256, text)
            .unwrap()
    }
}

#[test]
fn chapter_creation_is_staged_with_explicit_placement_and_applied_once() {
    let book = Book::new();
    let first = book.project.chapter(1).unwrap();
    let body = "\u{feff}# Le passage\r\n\r\nLe jour se lève.";
    let review = book.stage_chapter("Passage.md", Some(first.chapter().document_id), body);
    let EditTarget::NewChapter { document_id, .. } = review.scope.target else {
        panic!("expected a chapter grant");
    };
    assert_eq!(review.chapter, 2);
    assert_eq!(review.inserted_text, body);
    assert!(!book.root.join("manuscript/Passage.md").exists());
    assert_eq!(book.project.manifest().unwrap().chapters.len(), 2);
    let reopened = Project::open(&book.root).unwrap();
    assert_eq!(
        reopened
            .inspect_creation(&review.proposal_sha256)
            .unwrap()
            .result_sha256,
        review.result_sha256
    );
    let applied = reopened.apply_creation(&review.proposal_sha256).unwrap();
    assert_eq!(applied.document_id, document_id);
    assert_eq!(applied.revision_sha256, review.result_sha256);
    assert_eq!(
        reopened
            .apply_creation(&review.proposal_sha256)
            .unwrap()
            .revision_id,
        applied.revision_id
    );
    let manifest = reopened.manifest().unwrap();
    assert_eq!(
        manifest
            .chapters
            .iter()
            .map(|chapter| chapter.file_name.as_str())
            .collect::<Vec<_>>(),
        ["Gare.md", "Passage.md", "Quai.md"]
    );
    let chapter = reopened.chapter(2).unwrap();
    assert_eq!(chapter.chapter().revisions.len(), 1);
    assert_eq!(chapter.revision().parent_revision_id, None);
    assert_eq!(chapter.source(), body);
    assert_eq!(
        reopened.chapter(1).unwrap().revision().id,
        first.revision().id
    );
}

#[test]
fn creation_rejects_stale_order_and_collisions_without_overwriting() {
    let book = Book::new();
    let first = book.project.chapter(1).unwrap().chapter().document_id;
    assert!(matches!(
        book.project.reserve_creation(CreationPlacement::Chapter {
            file_name: "../unsafe.md".into(),
            after_document_id: None,
        }),
        Err(Error::InvalidFileName(_))
    ));
    let review = book.stage_chapter("Attente.md", Some(first), "La foule attend.");
    book.project.move_chapter(first, 2).unwrap();
    assert!(matches!(
        book.project.apply_creation(&review.proposal_sha256),
        Err(Error::StaleCreation)
    ));
    assert!(!book.root.join("manuscript/Attente.md").exists());

    let review = book.stage_chapter("Attente.md", None, "La foule attend.");
    let occupied = book.root.join("manuscript/ATTENTE.MD");
    fs::write(&occupied, "Competing chapter.").unwrap();
    assert!(matches!(
        book.project.apply_creation(&review.proposal_sha256),
        Err(Error::CreationCollision(_))
    ));
    assert_eq!(fs::read_to_string(occupied).unwrap(), "Competing chapter.");
    assert_eq!(book.project.manifest().unwrap().chapters.len(), 2);
}

#[test]
fn automatic_scene_creation_inserts_at_each_position_and_preserves_surrounding_bytes() {
    for selected in [None, Some(0), Some(1)] {
        let book = Book::new();
        let original = book.project.chapter(1).unwrap();
        let ids: Vec<_> = original
            .revision()
            .scenes
            .iter()
            .map(|scene| scene.id)
            .collect();
        let after = selected.map(|index| ids[index]);
        let preview = book.stage_scene(1, after, "Un autre signal.\r\n\r\nLe port se tait.");
        let EditTarget::NewScene { scene_id, .. } = preview.scope.target else {
            panic!("expected a scene grant");
        };
        let index = selected.map_or(0, |index| index + 1);
        assert_eq!(preview.scene, Some(index + 1));
        assert_eq!(book.project.chapter(1).unwrap().source(), CHAPTER);
        let applied = book
            .project
            .apply_creation(&preview.proposal_sha256)
            .unwrap();
        let chapter = book.project.chapter(1).unwrap();
        let text = chapter.source();
        assert_eq!(applied.scene_id, Some(scene_id));
        assert_eq!(chapter.revision().scenes[index].id, scene_id);
        assert_eq!(
            preview.insertion.slice(text).unwrap(),
            preview.inserted_text
        );
        assert_eq!(
            format!(
                "{}{}",
                &text[..preview.insertion.start],
                &text[preview.insertion.end..]
            ),
            CHAPTER
        );
        assert!(text.starts_with('\u{feff}'));
        assert_eq!(
            chapter
                .revision()
                .scenes
                .iter()
                .filter(|scene| scene.id != scene_id)
                .map(|scene| scene.id)
                .collect::<Vec<_>>(),
            ids,
        );
        assert_eq!(
            book.project
                .apply_creation(&preview.proposal_sha256)
                .unwrap()
                .revision_id,
            applied.revision_id
        );
        book.project.undo_chapter(1, applied.revision_id).unwrap();
        assert_eq!(book.project.chapter(1).unwrap().source(), CHAPTER);
    }
}

#[test]
fn scene_creation_supports_manual_boundaries_and_empty_chapters() {
    let book = Book::new();
    let original = book.project.chapter(1).unwrap();
    let revision = original.revision();
    book.project
        .edit_scene_layout(
            1,
            revision.id,
            SceneLayoutEdit::SplitBefore(revision.scenes[0].blocks[1].id),
        )
        .unwrap();
    let layout = book.project.chapter(1).unwrap();
    let ids: Vec<_> = layout
        .revision()
        .scenes
        .iter()
        .map(|scene| scene.id)
        .collect();
    let preview = book.stage_scene(1, Some(ids[0]), "Le port se tait.");
    let applied = book
        .project
        .apply_creation(&preview.proposal_sha256)
        .unwrap();
    let now = book.project.chapter(1).unwrap();
    assert!(now.revision().manual_scene_starts.is_some());
    assert_eq!(now.revision().scenes[1].id, applied.scene_id.unwrap());
    assert_eq!(
        now.revision()
            .scenes
            .iter()
            .filter(|scene| Some(scene.id) != applied.scene_id)
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(
        format!(
            "{}{}",
            &now.source()[..preview.insertion.start],
            &now.source()[preview.insertion.end..]
        ),
        CHAPTER
    );

    let empty = book.stage_chapter("Empty.md", None, "");
    book.project.apply_creation(&empty.proposal_sha256).unwrap();
    let preview = book.stage_scene(1, None, "Premier mot.");
    let applied = book
        .project
        .apply_creation(&preview.proposal_sha256)
        .unwrap();
    let chapter = book.project.chapter(1).unwrap();
    assert_eq!(chapter.source(), "Premier mot.");
    assert_eq!(chapter.revision().scenes.len(), 1);
    assert_eq!(Some(chapter.revision().scenes[0].id), applied.scene_id);
}

#[test]
fn scene_creation_refuses_extra_delimiters_and_working_changes() {
    let book = Book::new();
    let chapter = book.project.chapter(1).unwrap();
    let grant = book
        .project
        .reserve_creation(CreationPlacement::Scene {
            base: RevisionBinding::new(chapter.chapter().document_id, chapter.revision()),
            after_scene_id: Some(chapter.revision().scenes[0].id),
        })
        .unwrap();
    for bad_body in ["\n", "***\n\nLa lampe.", "A\n\n***\n\nB"] {
        assert!(matches!(
            book.project.propose_creation(&grant.grant_sha256, bad_body),
            Err(Error::InvalidCreatedScene)
        ));
    }
    let preview = book
        .project
        .propose_creation(&grant.grant_sha256, "Un passage.")
        .unwrap();
    let tail = &chapter.revision().scenes[1];
    let end_insert = book.stage_scene(1, Some(tail.id), "Une autre lampe.");
    book.project
        .set_passage_lock(1, tail.blocks[0].id, true)
        .unwrap();
    assert!(matches!(
        book.project.apply_creation(&end_insert.proposal_sha256),
        Err(Error::Patch(narrative_project::PatchError::Locked(_)))
    ));
    assert_eq!(book.project.chapter(1).unwrap().source(), CHAPTER);
    let path = book.root.join("manuscript/Gare.md");
    fs::write(&path, "External edit").unwrap();
    assert!(matches!(
        book.project.apply_creation(&preview.proposal_sha256),
        Err(Error::UnindexedChapter(_))
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), "External edit");
}

#[cfg(windows)]
#[test]
fn blank_chapter_retry_recovers_the_same_document_after_manifest_publication_fails() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    let book = Book::new();
    let id = uuid::Uuid::new_v4();
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.root.join(".narrative/manifest.json"))
        .unwrap();
    assert!(matches!(
        book.project.create_blank_chapter(id, "Lampe.md"),
        Err(Error::Io { path, .. }) if path.ends_with("manifest.json")
    ));
    drop(guard);

    assert_eq!(
        fs::read(book.root.join("manuscript/Lampe.md")).unwrap(),
        b""
    );
    book.project.create_blank_chapter(id, "Lampe.md").unwrap();
    let manifest = book.project.manifest().unwrap();
    assert_eq!(manifest.chapters.len(), 3);
    assert_eq!(manifest.chapters[2].document_id, id);
    assert_eq!(manifest.chapters[2].revisions.len(), 1);
    assert!(!book.root.join(".narrative/pending-write.json").exists());
}

#[cfg(windows)]
#[test]
fn chapter_creation_recovery_preserves_conflicting_work_and_replays_once() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    let book = Book::new();
    let body = "La troisième lampe s'allume.";
    let preview = book.stage_chapter("Lampe.md", None, body);
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.root.join(".narrative/manifest.json"))
        .unwrap();
    assert!(
        matches!(book.project.apply_creation(&preview.proposal_sha256), Err(Error::Io { path, .. }) if path.ends_with("manifest.json"))
    );
    drop(guard);
    let journal = book.root.join(".narrative/pending-write.json");
    let pending = fs::read(&journal).unwrap();
    let working = book.root.join("manuscript/Lampe.md");
    assert_eq!(fs::read_to_string(&working).unwrap(), body);
    assert_eq!(book.project.manifest().unwrap().chapters.len(), 2);
    fs::write(&working, "A competing edit.").unwrap();
    assert!(book.project.recover_manuscript_write().is_err());
    assert_eq!(fs::read_to_string(&working).unwrap(), "A competing edit.");
    fs::write(&working, body).unwrap();
    let recovered = book.project.recover_manuscript_write().unwrap().unwrap();
    let applied = book
        .project
        .apply_creation(&preview.proposal_sha256)
        .unwrap();
    assert_eq!(applied.revision_id, recovered.revision_id);
    assert_eq!(book.project.manifest().unwrap().chapters.len(), 3);
    fs::write(&journal, pending).unwrap();
    fs::write(&working, "An edit after publication.").unwrap();
    assert_eq!(
        book.project
            .recover_manuscript_write()
            .unwrap()
            .unwrap()
            .revision_id,
        applied.revision_id
    );
    assert_eq!(
        fs::read_to_string(&working).unwrap(),
        "An edit after publication."
    );
    assert!(!journal.exists());
}
