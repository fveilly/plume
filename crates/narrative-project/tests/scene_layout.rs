use narrative_project::{Block, Error, IdentityDiagnostic, PatchError, Project, SceneLayoutEdit};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct TestBook {
    directory: tempfile::TempDir,
    project: Project,
    root: PathBuf,
}

impl TestBook {
    fn new(source: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
        let incoming = directory.path().join("chapter.md");
        fs::write(&incoming, source).unwrap();
        project.import(&incoming).unwrap();
        Self {
            directory,
            project,
            root,
        }
    }

    fn working(&self) -> PathBuf {
        self.root.join("manuscript/chapter.md")
    }

    fn propose(
        &self,
        scene: usize,
        operations: Vec<Value>,
    ) -> Result<narrative_project::PatchReview, Error> {
        let current = self.project.chapter(1).unwrap();
        let revision = current.revision();
        let path = self.directory.path().join("proposal.json");
        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "schema_version": 1,
                "base_revision_id": revision.id,
                "base_revision": revision.sha256,
                "operations": operations,
            }))
            .unwrap(),
        )
        .unwrap();
        self.project.propose_patch(1, scene, &path)
    }
}

fn block_op(op: &str, block: &Block, text: &str) -> Value {
    json!({
        "op": op,
        "block_id": block.id,
        "expected_before_hash": block.sha256,
        "text": text,
    })
}

#[test]
fn split_creates_a_metadata_revision_and_preserves_duplicate_block_ids() {
    let source = "\u{feff}# Gare\r\n\r\nOui.\r\n\r\nOui.\r\n\r\nSuite.";
    let book = TestBook::new(source);
    let original = book.project.chapter(1).unwrap();
    let before = original.revision();
    let anchor = &before.scenes[0].blocks[2];
    assert!(matches!(
        book.project.edit_scene_layout(1, before.id, SceneLayoutEdit::SplitBefore(Uuid::nil())),
        Err(Error::UnknownSceneBlock(id)) if id == Uuid::nil()
    ));
    let old_ids: Vec<_> = before.scenes[0]
        .blocks
        .iter()
        .map(|block| block.id)
        .collect();
    let split = book
        .project
        .edit_scene_layout(1, before.id, SceneLayoutEdit::SplitBefore(anchor.id))
        .unwrap();
    assert!(split.changed);
    assert_eq!(split.revision_sha256, before.sha256);
    assert_ne!(split.revision_id, before.id);
    let after = book.project.chapter(1).unwrap();
    assert_eq!(after.revision().scenes.len(), 2);
    assert_eq!(after.revision().manual_scene_starts, Some(vec![anchor.id]));
    assert_eq!(
        after.revision().scenes[1].byte_range.start,
        anchor.byte_range.start
    );
    assert_eq!(
        after.revision().scenes[1].byte_range.slice(source),
        Some("Oui.\r\n\r\nSuite.")
    );
    let new_ids: Vec<_> = after
        .revision()
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .map(|block| block.id)
        .collect();
    assert_eq!(new_ids, old_ids);
    assert_eq!(fs::read(book.working()).unwrap(), source.as_bytes());
    assert!(matches!(
        book.project
            .edit_scene_layout(1, before.id, SceneLayoutEdit::Reset),
        Err(Error::StaleRevision { .. })
    ));

    let undone = book.project.undo_chapter(1, split.revision_id).unwrap();
    assert!(undone.changed);
    assert_eq!(
        book.project
            .chapter(1)
            .unwrap()
            .revision()
            .manual_scene_starts,
        None
    );
    let restored = book
        .project
        .restore_chapter(1, undone.revision_id, split.revision_id)
        .unwrap();
    assert!(restored.changed);
    let final_chapter = book.project.chapter(1).unwrap();
    assert_eq!(
        final_chapter.revision().restored_from_revision_id,
        Some(split.revision_id)
    );
    assert_eq!(
        final_chapter.revision().scenes[1].id,
        after.revision().scenes[1].id
    );
    assert_eq!(book.project.load_snapshot(before).unwrap(), source);
}

#[test]
fn joining_ignores_a_delimiter_in_metadata_and_reset_restores_it() {
    let source = "# Gare\n\nOuverte.\n\n***\n\nFermée.\n";
    let book = TestBook::new(source);
    let original = book.project.chapter(1).unwrap();
    let before = original.revision();
    assert_eq!(before.scenes.len(), 2);
    assert!(matches!(
        book.project
            .edit_scene_layout(1, before.id, SceneLayoutEdit::JoinWithPrevious(1)),
        Err(Error::InvalidSceneJoin(1))
    ));
    let joined = book
        .project
        .edit_scene_layout(1, before.id, SceneLayoutEdit::JoinWithPrevious(2))
        .unwrap();
    let together = book.project.chapter(1).unwrap();
    assert_eq!(together.revision().manual_scene_starts, Some(Vec::new()));
    assert_eq!(together.revision().scenes.len(), 1);
    assert_eq!(
        together.revision().scenes[0].byte_range.slice(source),
        Some(source)
    );
    assert_eq!(
        together.revision().scenes[0].blocks[2].id,
        before.scenes[1].blocks[0].id
    );
    let changed = source.replace("Ouverte", "Entrouverte");
    let saved = book
        .project
        .save_chapter(1, joined.revision_id, &changed)
        .unwrap();
    assert_eq!(book.project.chapter(1).unwrap().revision().scenes.len(), 1);
    book.project
        .edit_scene_layout(1, saved.revision_id, SceneLayoutEdit::Reset)
        .unwrap();
    let reset = book.project.chapter(1).unwrap();
    assert_eq!(reset.revision().scenes.len(), 2);
    assert_eq!(reset.revision().manual_scene_starts, None);
    assert_eq!(fs::read_to_string(book.working()).unwrap(), changed);
}

#[test]
fn lost_external_anchors_are_reported_and_require_review() {
    let source = "# Gare\n\nArrivée.\n\nLa cloche sonne.\n\nDépart.\n";
    let book = TestBook::new(source);
    let before = book.project.chapter(1).unwrap();
    let anchor = before.revision().scenes[0].blocks[2].id;
    let split = book
        .project
        .edit_scene_layout(
            1,
            before.revision().id,
            SceneLayoutEdit::SplitBefore(anchor),
        )
        .unwrap();

    let edited = source.replace("Arrivée", "Arrivée tardive");
    fs::write(book.working(), &edited).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    assert_eq!(
        book.project
            .chapter(1)
            .unwrap()
            .revision()
            .manual_scene_starts,
        Some(vec![anchor])
    );
    let corrected = edited.replace("La cloche sonne", "La cloche tonne");
    fs::write(book.working(), &corrected).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let resolved = book.project.chapter(1).unwrap();
    assert_eq!(resolved.revision().scenes[1].blocks[0].id, anchor);
    assert_eq!(resolved.revision().manual_scene_starts, Some(vec![anchor]));
    let edited_anchor = corrected.replace("La cloche tonne", "La pendule retarde");
    fs::write(book.working(), &edited_anchor).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let manifest = book.project.manifest().unwrap();
    let unresolved = manifest.chapters[0].latest().unwrap();
    assert!(unresolved.identity_diagnostics.iter().any(|entry| {
        matches!(entry, IdentityDiagnostic::UnresolvedSceneStart { block_id } if *block_id == anchor)
    }));
    assert_eq!(unresolved.manual_scene_starts, Some(vec![anchor]));
    assert!(
        matches!(book.project.chapter(1), Err(Error::UnresolvedSceneLayout(id)) if id == unresolved.id)
    );
    assert_eq!(
        book.project.load_snapshot(unresolved).unwrap(),
        edited_anchor
    );

    fs::write(book.working(), source).unwrap();
    book.project.index_changed().unwrap();
    let current = book.project.manifest().unwrap();
    let current = current.chapters[0].latest().unwrap();
    assert_eq!(current.sha256, split.revision_sha256);
    assert!(!current.scene_layout_resolved());
    let restored = book
        .project
        .restore_chapter(1, current.id, split.revision_id)
        .unwrap();
    assert!(restored.changed);
    assert_eq!(
        book.project.chapter(1).unwrap().revision().scenes[1].blocks[0].id,
        anchor
    );
}

#[test]
fn scoped_patches_update_manual_anchors_and_keep_bytes_in_the_authorized_scene() {
    let source = "- Anna\n- Boris\n- Claire\n";
    let book = TestBook::new(source);
    let original = book.project.chapter(1).unwrap();
    let before = original.revision();
    let anchor = before.scenes[0].blocks[1].id;
    book.project
        .edit_scene_layout(1, before.id, SceneLayoutEdit::SplitBefore(anchor))
        .unwrap();
    let manual = book.project.chapter(1).unwrap();
    let left = &manual.revision().scenes[0];
    let right = &manual.revision().scenes[1];
    assert_eq!(left.blocks[0].byte_range.end, right.byte_range.start);
    let left_patch = book
        .propose(
            1,
            vec![block_op("insert_after", &left.blocks[0], "- Anaïs\n")],
        )
        .unwrap();
    book.project.apply_patch(&left_patch.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(
        current.revision().scenes[0]
            .byte_range
            .slice(current.source()),
        Some("- Anna\n- Anaïs\n")
    );
    let right = &current.revision().scenes[1];
    assert_eq!(right.blocks[0].id, anchor);

    let right_patch = book
        .propose(
            2,
            vec![block_op("replace_block", &right.blocks[0], "- Basile\n")],
        )
        .unwrap();
    book.project.apply_patch(&right_patch.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    let new_anchor = current.revision().scenes[1].blocks[0].id;
    assert_ne!(new_anchor, anchor);
    assert_eq!(
        current.revision().manual_scene_starts,
        Some(vec![new_anchor])
    );
    assert_eq!(current.source(), "- Anna\n- Anaïs\n- Basile\n- Claire\n");

    let reset = book
        .project
        .edit_scene_layout(1, current.revision().id, SceneLayoutEdit::Reset)
        .unwrap();
    assert_eq!(reset.revision_sha256, current.revision().sha256);
    assert!(matches!(
        book.project.apply_patch(&right_patch.patch_id),
        Err(Error::Patch(PatchError::Stale(_)))
    ));
}

#[test]
fn whole_document_review_rejects_replacements_that_lose_manual_starts() {
    let source = "Le quai est vide.\n\nLa cloche sonne.\n";
    let book = TestBook::new(source);
    let original = book.project.chapter(1).unwrap();
    let anchor = original.revision().scenes[0].blocks[1].id;
    let split = book
        .project
        .edit_scene_layout(
            1,
            original.revision().id,
            SceneLayoutEdit::SplitBefore(anchor),
        )
        .unwrap();
    let path = book.directory.path().join("whole.json");
    let proposal = |text| {
        serde_json::to_vec(&json!({
            "schema_version": 1,
            "base_revision_id": split.revision_id,
            "base_revision": split.revision_sha256,
            "operations": [{ "op": "replace_document", "text": text }],
        }))
        .unwrap()
    };
    fs::write(
        &path,
        proposal(source.replace("La cloche sonne.", "Rien ne bouge.")),
    )
    .unwrap();
    assert!(matches!(
        book.project.propose_document_patch(1, &path),
        Err(Error::Patch(PatchError::UnresolvedManualStart))
    ));
    let changed = source.replace("vide", "silencieux");
    fs::write(&path, proposal(changed.clone())).unwrap();
    let review = book.project.propose_document_patch(1, &path).unwrap();
    book.project.apply_patch(&review.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.source(), changed);
    assert_eq!(current.revision().manual_scene_starts, Some(vec![anchor]));
}

#[test]
fn a_metadata_only_prefix_keeps_its_boundary_when_the_later_scene_is_split() {
    let source = "[gare]: /quai\n\n***\n\nArrivée.\n\nDépart.\n";
    let book = TestBook::new(source);
    let first = book.project.chapter(1).unwrap();
    assert!(first.revision().scenes[0].blocks.is_empty());
    let right = &first.revision().scenes[1];
    book.project
        .edit_scene_layout(
            1,
            first.revision().id,
            SceneLayoutEdit::SplitBefore(right.blocks[1].id),
        )
        .unwrap();
    let manual = book.project.chapter(1).unwrap();
    assert_eq!(manual.revision().scenes.len(), 3);
    let last = &manual.revision().scenes[2].blocks[0];
    let patch = book
        .propose(3, vec![block_op("replace_block", last, "Départ tardif.\n")])
        .unwrap();
    book.project.apply_patch(&patch.patch_id).unwrap();
    let changed = book.project.chapter(1).unwrap();
    assert_eq!(changed.revision().scenes.len(), 3);
    assert!(changed.revision().scenes[0].blocks.is_empty());
    assert_eq!(
        changed.revision().scenes[1].blocks[0].id,
        right.blocks[0].id
    );
}
