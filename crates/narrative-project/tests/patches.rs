use narrative_core::ContentHash;
use narrative_project::{Block, Error, PatchError, PatchOperation, Project};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const SOURCE: &str = "\u{feff}# Gare\r\n\r\nVoilà, dit Maëlle.\r\n\r\nLa porte grince.\r\n\r\n***\r\n\r\nLe quai reste vide.";

struct TestBook {
    _directory: tempfile::TempDir,
    project: Project,
    root: PathBuf,
    proposal: PathBuf,
}

impl TestBook {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
        let source = directory.path().join("chapter.md");
        fs::write(&source, SOURCE).unwrap();
        project.import(&source).unwrap();
        Self {
            proposal: directory.path().join("proposal.json"),
            _directory: directory,
            project,
            root,
        }
    }

    fn working(&self) -> PathBuf {
        self.root.join("manuscript/chapter.md")
    }

    fn manifest(&self) -> PathBuf {
        self.root.join(".narrative/manifest.json")
    }

    fn write_proposal(&self, operations: Vec<Value>) {
        let manifest = self.project.manifest().unwrap();
        let revision = manifest.chapters[0].latest().unwrap();
        let bytes = serde_json::to_vec(&json!({
            "schema_version": 1,
            "base_revision_id": revision.id,
            "base_revision": revision.sha256,
            "operations": operations,
        }))
        .unwrap();
        fs::write(&self.proposal, bytes).unwrap();
    }

    fn edit_first_paragraph(&self) -> ContentHash {
        let before = self.project.chapter(1).unwrap();
        let paragraph = &before.revision().scenes[0].blocks[1];
        let exact = paragraph.byte_range.slice(SOURCE).unwrap();
        self.write_proposal(vec![replace(paragraph, &exact.replace("Voilà", "Bonjour"))]);
        self.project
            .propose_patch(1, 1, &self.proposal)
            .unwrap()
            .patch_id
    }
}

fn replace(block: &Block, text: &str) -> Value {
    json!({
        "op": "replace_block",
        "block_id": block.id,
        "expected_before_hash": block.sha256,
        "text": text,
    })
}

fn insert(block: &Block, op: &str, text: &str) -> Value {
    let mut operation = replace(block, text);
    operation["op"] = json!(op);
    operation
}

fn delete(block: &Block) -> Value {
    json!({
        "op": "delete_block",
        "block_id": block.id,
        "expected_before_hash": block.sha256,
    })
}

#[test]
fn insertions_and_deletions_preserve_exact_gaps_and_neighboring_ids() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let scene = &original.revision().scenes[0];
    let anchor = &scene.blocks[1];
    let removed = &scene.blocks[2];
    let before = "Avant.\r\n\r\n";
    let after = "\r\nAprès.\r\n";
    book.project.set_passage_lock(1, anchor.id, true).unwrap();
    book.write_proposal(vec![
        delete(removed),
        insert(anchor, "insert_after", after),
        insert(anchor, "insert_before", before),
    ]);

    let review = book.project.propose_patch(1, 1, &book.proposal).unwrap();
    let [insert_before, insert_after, deletion] = review.hunks.as_slice() else {
        panic!("expected three ordered edits");
    };
    assert_eq!(insert_before.operation, PatchOperation::InsertBefore);
    assert_eq!(insert_before.byte_range.start, anchor.byte_range.start);
    assert_eq!(insert_before.byte_range.end, anchor.byte_range.start);
    assert_eq!(insert_after.operation, PatchOperation::InsertAfter);
    assert_eq!(insert_after.byte_range.start, anchor.byte_range.end);
    assert_eq!(insert_after.byte_range.end, anchor.byte_range.end);
    assert_eq!(deletion.operation, PatchOperation::DeleteBlock);
    assert_eq!(deletion.byte_range, removed.byte_range);
    assert!(deletion.after.is_empty());
    assert!(insert_before.before.is_empty());
    assert_eq!(
        insert_before.source_ref.as_ref().unwrap().block_id,
        anchor.id
    );
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    book.project.apply_patch(&review.patch_id).unwrap();
    let combined = [
        &SOURCE[..anchor.byte_range.start],
        before,
        anchor.byte_range.slice(SOURCE).unwrap(),
        after,
        &SOURCE[anchor.byte_range.end..removed.byte_range.start],
        &SOURCE[removed.byte_range.end..],
    ]
    .concat();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.source().as_bytes(), combined.as_bytes());
    assert_eq!(current.revision().scenes[0].blocks[2].id, anchor.id);
    assert_eq!(
        current.revision().scenes[1].id,
        original.revision().scenes[1].id
    );
    assert_eq!(
        current.revision().scenes[1].blocks[0].id,
        original.revision().scenes[1].blocks[0].id
    );
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        SOURCE
    );
}

#[test]
fn deletion_can_remove_the_last_block_of_a_scene() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let block = &original.revision().scenes[1].blocks[0];
    book.write_proposal(vec![delete(block)]);
    let review = book.project.propose_patch(1, 2, &book.proposal).unwrap();
    book.project.apply_patch(&review.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.source(), &SOURCE[..block.byte_range.start]);
    assert_eq!(current.revision().scenes.len(), 1);
    assert_eq!(
        current.revision().scenes[0].id,
        original.revision().scenes[0].id
    );
}

#[test]
fn inserting_after_an_unterminated_final_block_preserves_its_existing_bytes() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let anchor = &original.revision().scenes[1].blocks[0];
    let insertion = "\r\n\r\nLa cloche sonne.";
    book.write_proposal(vec![insert(anchor, "insert_after", insertion)]);
    book.project.set_passage_lock(1, anchor.id, true).unwrap();
    assert!(
        matches!(book.project.propose_patch(1, 2, &book.proposal), Err(Error::Patch(PatchError::Locked(id))) if id == anchor.id)
    );
    book.project.set_passage_lock(1, anchor.id, false).unwrap();

    let patch = book.project.propose_patch(1, 2, &book.proposal).unwrap();
    book.project.apply_patch(&patch.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.source(), format!("{SOURCE}{insertion}"));
    let blocks = &current.revision().scenes[1].blocks;
    assert_eq!(blocks.len(), 2);
    assert_ne!(blocks[0].id, anchor.id);
    assert_eq!(
        blocks[1].byte_range.slice(current.source()),
        Some("La cloche sonne.")
    );
}

#[test]
fn block_insertions_reject_merges_duplicate_positions_and_outside_anchors() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let block = &original.revision().scenes[0].blocks[1];
    let outside = &original.revision().scenes[1].blocks[0];
    let repeated = insert(block, "insert_before", "Avant.\r\n\r\n");
    book.write_proposal(vec![repeated.clone(), repeated]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::Overlap(_)))
    ));
    book.write_proposal(vec![insert(outside, "insert_after", "\r\n\r\nAprès.")]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::OutsideScope(_)))
    ));
    for insertion in ["Introduit ", "Avant.\r\n\r\n***\r\n\r\n", "   "] {
        book.write_proposal(vec![insert(block, "insert_before", insertion)]);
        assert!(
            matches!(
                book.project.propose_patch(1, 1, &book.proposal),
                Err(Error::Patch(PatchError::ChangesStructure))
            ),
            "{insertion:?}"
        );
    }

    book.project.set_passage_lock(1, block.id, true).unwrap();
    book.write_proposal(vec![delete(block)]);
    assert!(
        matches!(book.project.propose_patch(1, 1, &book.proposal), Err(Error::Patch(PatchError::Locked(id))) if id == block.id)
    );
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
}

#[test]
fn scene_replacement_preserves_other_scenes_and_cannot_add_a_separator() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let scene = &original.revision().scenes[1];
    let replacement = "\r\nLe quai se remplit.\r\n\r\nLa cloche sonne.";
    let proposal = |hash: &ContentHash, text: &str| {
        json!({
            "op": "replace_scene",
            "scene_id": scene.id,
            "expected_before_hash": hash,
            "text": text,
        })
    };
    book.write_proposal(vec![proposal(&scene.sha256, replacement)]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::InvalidOperationScope))
    ));
    book.write_proposal(vec![proposal(&ContentHash::of(b"wrong"), replacement)]);
    assert!(matches!(
        book.project.propose_patch(1, 2, &book.proposal),
        Err(Error::Patch(PatchError::SceneBeforeHash(_)))
    ));
    book.write_proposal(vec![proposal(
        &scene.sha256,
        "\r\nUne scène.\r\n\r\n***\r\n\r\nAutre scène.",
    )]);
    assert!(matches!(
        book.project.propose_patch(1, 2, &book.proposal),
        Err(Error::Patch(PatchError::ChangesStructure))
    ));
    book.write_proposal(vec![
        proposal(&scene.sha256, replacement),
        delete(&scene.blocks[0]),
    ]);
    assert!(matches!(
        book.project.propose_patch(1, 2, &book.proposal),
        Err(Error::Patch(PatchError::InvalidOperationScope))
    ));
    book.write_proposal(vec![proposal(&scene.sha256, replacement)]);

    let patch = book.project.propose_patch(1, 2, &book.proposal).unwrap();
    assert_eq!(patch.hunks[0].operation, PatchOperation::ReplaceScene);
    assert_eq!(patch.hunks[0].byte_range, scene.byte_range);
    assert_eq!(
        patch.hunks[0].before,
        scene.byte_range.slice(SOURCE).unwrap()
    );
    book.project.apply_patch(&patch.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(
        current.source(),
        format!("{}{replacement}", &SOURCE[..scene.byte_range.start])
    );
    assert_eq!(current.revision().scenes[1].id, scene.id);
    assert_eq!(current.revision().scenes[1].blocks.len(), 2);
    assert_eq!(
        current.revision().scenes[0].blocks[0].id,
        original.revision().scenes[0].blocks[0].id
    );
}

#[test]
fn whole_document_replacement_is_explicit_and_protects_locked_text() {
    let book = TestBook::new();
    let original = book.project.chapter(1).unwrap();
    let block = &original.revision().scenes[0].blocks[1];
    book.project.set_passage_lock(1, block.id, true).unwrap();
    let replacement = SOURCE.replace("grince", "claque") + "\r\n\r\n***\r\n\r\nDernière scène.";
    book.write_proposal(vec![json!({"op": "replace_document", "text": replacement})]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::InvalidOperationScope))
    ));
    let review = book
        .project
        .propose_document_patch(1, &book.proposal)
        .unwrap();
    assert_eq!(review.scene_id, None);
    assert_eq!(review.hunks[0].operation, PatchOperation::ReplaceDocument);
    assert_eq!(review.hunks[0].before, SOURCE);

    let unlocked_version = replacement.replace("Voilà", "Bonjour");
    book.write_proposal(vec![
        json!({"op": "replace_document", "text": unlocked_version}),
    ]);
    assert!(
        matches!(book.project.propose_document_patch(1, &book.proposal), Err(Error::Patch(PatchError::Locked(id))) if id == block.id)
    );
    book.project.apply_patch(&review.patch_id).unwrap();
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.source(), replacement);
    assert_eq!(current.revision().scenes.len(), 3);
    assert_eq!(current.revision().scenes[0].blocks[1].id, block.id);
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        SOURCE
    );
}

#[test]
fn review_and_apply_preserve_every_unselected_byte_and_prior_revision() {
    let book = TestBook::new();
    let before = book.project.chapter(1).unwrap();
    let revision = before.revision();
    let previous_manifest = fs::read(book.manifest()).unwrap();
    let paragraph = &revision.scenes[0].blocks[1];
    let other_paragraph = &revision.scenes[0].blocks[2];
    let replacement = paragraph
        .byte_range
        .slice(SOURCE)
        .unwrap()
        .replace("Voilà", "Bonjour");
    let other_replacement = other_paragraph
        .byte_range
        .slice(SOURCE)
        .unwrap()
        .replace("grince", "claque");
    book.write_proposal(vec![
        replace(other_paragraph, &other_replacement),
        replace(paragraph, &replacement),
    ]);
    let review = book.project.propose_patch(1, 1, &book.proposal).unwrap();
    let again = book.project.inspect_patch(&review.patch_id).unwrap();
    assert_eq!(review.hunks.len(), 2);
    assert_eq!(
        review.hunks[0].source_ref.as_ref().unwrap().block_id,
        paragraph.id
    );
    assert_eq!(
        review.hunks[0].before,
        paragraph.byte_range.slice(SOURCE).unwrap()
    );
    assert_eq!(again.result_sha256, review.result_sha256);
    assert_eq!(fs::read(book.manifest()).unwrap(), previous_manifest);
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    let locked_untouched = revision.scenes[1].blocks[0].id;
    book.project
        .set_passage_lock(1, locked_untouched, true)
        .unwrap();

    let applied = book.project.apply_patch(&review.patch_id).unwrap();
    assert_eq!(applied.revision_sha256, review.result_sha256);
    let result = book.project.chapter(1).unwrap();
    let expected = SOURCE
        .replace("Voilà", "Bonjour")
        .replace("grince", "claque");
    assert_eq!(fs::read(book.working()).unwrap(), expected.as_bytes());
    assert_eq!(result.source(), expected);
    assert_eq!(result.revision().parent_revision_id, Some(revision.id));
    assert_eq!(result.revision().scenes[0].id, revision.scenes[0].id);
    assert_ne!(result.revision().scenes[0].blocks[1].id, paragraph.id);
    assert_eq!(result.revision().scenes[1].blocks[0].id, locked_untouched);
    assert_eq!(book.project.load_snapshot(revision).unwrap(), SOURCE);
    assert!(matches!(
        book.project.apply_patch(&review.patch_id),
        Err(Error::Patch(PatchError::Stale(_)))
    ));
}

#[test]
fn checks_authorized_scope_hash_overlap_and_replacement_structure() {
    let book = TestBook::new();
    let frozen = book.project.chapter(1).unwrap();
    let revision = frozen.revision();
    let target = &revision.scenes[0].blocks[1];
    let outside = &revision.scenes[1].blocks[0];
    let candidate = replace(target, "Bonjour.\r\n");

    book.write_proposal(vec![candidate.clone(), candidate.clone()]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::Overlap(_)))
    ));
    book.write_proposal(vec![replace(outside, "Autre scène.")]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::OutsideScope(_)))
    ));
    let mut bad_hash = candidate.clone();
    bad_hash["expected_before_hash"] = json!(ContentHash::of(b"wrong"));
    book.write_proposal(vec![bad_hash]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::BeforeHash(_)))
    ));
    let mut missing_block = candidate;
    missing_block["block_id"] = json!(Uuid::new_v4());
    book.write_proposal(vec![missing_block]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::UnknownBlock(_)))
    ));
    for text in [
        "```\r\nFence without closing.\r\n",
        "***\r\n",
        "One.\r\n\r\nTwo.\r\n",
    ] {
        book.write_proposal(vec![replace(target, text)]);
        assert!(
            matches!(
                book.project.propose_patch(1, 1, &book.proposal),
                Err(Error::Patch(PatchError::ChangesStructure))
            ),
            "{text:?}"
        );
    }
    book.write_proposal(vec![replace(
        target,
        target.byte_range.slice(SOURCE).unwrap(),
    )]);
    assert!(matches!(
        book.project.propose_patch(1, 1, &book.proposal),
        Err(Error::Patch(PatchError::NoChanges))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        1
    );
}

#[test]
fn apply_rechecks_passage_locks_and_external_edits_even_after_review() {
    let book = TestBook::new();
    let patch = book.edit_first_paragraph();
    let before = book.project.chapter(1).unwrap();
    let locked = before.revision().scenes[0].blocks[1].id;
    book.project.set_passage_lock(1, locked, true).unwrap();
    assert!(
        matches!(book.project.apply_patch(&patch), Err(Error::Patch(PatchError::Locked(block))) if block == locked)
    );
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    book.project.set_passage_lock(1, locked, false).unwrap();

    let external = SOURCE.replace("Voilà", "Bonsoir");
    fs::write(book.working(), &external).unwrap();
    assert!(matches!(
        book.project.apply_patch(&patch),
        Err(Error::UnindexedChapter(_))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), external.as_bytes());
    book.project.index_changed().unwrap();
    fs::write(book.working(), SOURCE).unwrap();
    book.project.index_changed().unwrap();
    assert!(matches!(
        book.project.apply_patch(&patch),
        Err(Error::Patch(PatchError::Stale(_)))
    ));
    assert_eq!(book.project.chapter(1).unwrap().source(), SOURCE);
}

#[test]
fn an_unresolved_lock_blocks_new_patches_until_reviewed() {
    let book = TestBook::new();
    let before = book.project.chapter(1).unwrap();
    let locked = before.revision().scenes[1].blocks[0].id;
    book.project.set_passage_lock(1, locked, true).unwrap();
    let external = SOURCE.replace("vide", "silencieux");
    fs::write(book.working(), external).unwrap();
    book.project.index_changed().unwrap();
    let current = book.project.chapter(1).unwrap();
    let block = &current.revision().scenes[0].blocks[1];
    book.write_proposal(vec![replace(block, "Bonjour.\r\n")]);
    assert!(
        matches!(book.project.propose_patch(1, 1, &book.proposal), Err(Error::Patch(PatchError::LockDrift(block))) if block == locked)
    );
    book.project.set_passage_lock(1, locked, false).unwrap();
    assert!(book.project.propose_patch(1, 1, &book.proposal).is_ok());
}

#[test]
fn concurrent_acceptances_against_the_same_revision_commit_at_most_once() {
    let book = TestBook::new();
    let first = book.edit_first_paragraph();
    let before = book.project.chapter(1).unwrap();
    let other = &before.revision().scenes[0].blocks[2];
    let replacement = other
        .byte_range
        .slice(SOURCE)
        .unwrap()
        .replace("grince", "claque");
    book.write_proposal(vec![replace(other, &replacement)]);
    let second = book
        .project
        .propose_patch(1, 1, &book.proposal)
        .unwrap()
        .patch_id;

    let ready = std::sync::Barrier::new(2);
    let attempt = |id: ContentHash| {
        let project = Project::open(&book.root).unwrap();
        ready.wait();
        project.apply_patch(&id)
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| attempt(first));
        let b = scope.spawn(|| attempt(second));
        (a.join().unwrap(), b.join().unwrap())
    });
    let final_chapter = book.project.chapter(1).unwrap();
    match (a, b) {
        (Ok(applied), Err(Error::Patch(PatchError::Stale(_)))) => {
            assert_eq!(applied.revision_id, final_chapter.revision().id);
            assert_eq!(final_chapter.source(), SOURCE.replace("Voilà", "Bonjour"));
        }
        (Err(Error::Patch(PatchError::Stale(_))), Ok(applied)) => {
            assert_eq!(applied.revision_id, final_chapter.revision().id);
            assert_eq!(final_chapter.source(), SOURCE.replace("grince", "claque"));
        }
        results => panic!("expected exactly one accepted patch, got {results:?}"),
    }
    assert_eq!(final_chapter.chapter().revisions.len(), 2);
}

#[test]
fn a_stored_proposal_cannot_be_changed_after_review() {
    let book = TestBook::new();
    let id = book.edit_first_paragraph();
    let stored = book.root.join(format!(".narrative/patches/{id}.json"));
    let mut altered = fs::read_to_string(&stored).unwrap();
    altered.push('\n');
    fs::write(stored, altered).unwrap();
    assert!(matches!(
        book.project.apply_patch(&id),
        Err(Error::Patch(PatchError::CorruptPatch(_)))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), SOURCE.as_bytes());
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        1
    );
}

#[test]
fn recovery_records_only_exact_published_bytes_and_never_overwrites_external_work() {
    let book = TestBook::new();
    let patch = book.edit_first_paragraph();
    let before = book.project.chapter(1).unwrap();
    let previous_manifest = fs::read(book.manifest()).unwrap();
    let applied = book.project.apply_patch(&patch).unwrap();
    let after = book.project.chapter(1).unwrap();
    let pending = json!({
        "schema_version": 1,
        "receipt": applied,
        "base_revision_id": before.revision().id,
        "base_revision": before.revision().sha256,
        "revision": after.revision(),
    });
    let journal = book.root.join(".narrative/pending-patch.json");
    let journal_bytes = serde_json::to_vec(&pending).unwrap();

    // Simulate interruption before the manuscript replacement.
    fs::write(book.manifest(), &previous_manifest).unwrap();
    fs::write(book.working(), SOURCE).unwrap();
    fs::write(&journal, &journal_bytes).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 0);
    assert!(!journal.exists());
    assert_eq!(fs::read(book.manifest()).unwrap(), previous_manifest);

    // Simulate interruption after the manuscript replacement, then an external edit.
    fs::write(book.working(), "An external edit").unwrap();
    fs::write(&journal, &journal_bytes).unwrap();
    assert!(matches!(
        book.project.index_changed(),
        Err(Error::Patch(PatchError::PendingConflict(_)))
    ));
    assert_eq!(
        fs::read_to_string(book.working()).unwrap(),
        "An external edit"
    );
    assert_eq!(fs::read(book.manifest()).unwrap(), previous_manifest);
    assert!(journal.exists());

    fs::write(book.working(), after.source()).unwrap();
    let recovered = book.project.apply_patch(&patch).unwrap();
    assert_eq!(recovered.revision_id, applied.revision_id);
    assert_eq!(book.project.chapter(1).unwrap().source(), after.source());
    assert!(!journal.exists());

    // Simulate interruption after the manifest replacement.
    fs::write(&journal, &journal_bytes).unwrap();
    assert_eq!(
        book.project.apply_patch(&patch).unwrap().revision_id,
        applied.revision_id
    );
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        2
    );
    assert!(!journal.exists());
}
