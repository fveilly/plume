use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    Error, PatchError, Project, RangeBuffer, RevisionBinding, SceneLayoutEdit,
    authoring::EditTarget,
};
use std::{fs, path::PathBuf};

const SAVED: &str = "\u{feff}# Gare\r\n\r\nMaëlle 🌕 et The\u{301}o attendent.\r\n\r\nLa lampe brille.\r\n\r\n***\r\n\r\nLa porte reste fermée.\r\n";

struct Book {
    _temp: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".to_owned()).unwrap();
        for (name, text) in [("Gare.md", SAVED), ("Quai.md", "Le quai est calme.\n")] {
            let path = temp.path().join(name);
            fs::write(&path, text).unwrap();
            project.import(&path).unwrap();
        }
        Self {
            _temp: temp,
            root,
            project,
        }
    }

    fn buffer(&self, chapter: usize, working: &str) -> RangeBuffer {
        let frozen = self.project.chapter(chapter).unwrap();
        RangeBuffer {
            saved: RevisionBinding::new(frozen.chapter().document_id, frozen.revision()),
            scene_id: None,
            text: working.to_owned(),
        }
    }
}

fn selection(text: &str, needle: &str) -> ByteRange {
    let start = text.find(needle).unwrap();
    let units = |end: usize| {
        let prefix = &text[..end];
        prefix
            .strip_prefix('\u{feff}')
            .unwrap_or(prefix)
            .replace("\r\n", "\n")
            .encode_utf16()
            .count()
    };
    (units(start)..units(start + needle.len())).into()
}

fn range_id(pinned: &narrative_project::PinnedRange) -> uuid::Uuid {
    let EditTarget::Ranges { ranges, .. } = &pinned.scope.target else {
        panic!("expected a range grant");
    };
    ranges[0].id
}

#[test]
fn pinned_unsaved_selection_accepts_exact_bytes_and_undo_preserves_prior_typing() {
    let book = Book::new();
    let unsaved = SAVED.replace("brille", "vacille");
    let buffer = book.buffer(1, &unsaved);
    let selected = "🌕 et The\u{301}o";
    let where_to_edit = selection(&unsaved, selected);
    let split = ByteRange {
        start: where_to_edit.start + 1,
        end: where_to_edit.end,
    };
    assert!(matches!(
        book.project.pin_range(&buffer, split),
        Err(Error::Patch(PatchError::InvalidRange))
    ));
    let pinned = book.project.pin_range(&buffer, where_to_edit).unwrap();
    assert_eq!(pinned.selected_text, selected);
    let other = book.buffer(2, "Le quai est calme.\n");
    assert!(
        book.project
            .propose_range(
                &pinned.scope_sha256,
                uuid::Uuid::new_v4(),
                "Hors cadre".into()
            )
            .is_err()
    );
    let reopened = Project::open(&book.root).unwrap();
    let reviewed = reopened
        .propose_range(&pinned.scope_sha256, range_id(&pinned), "et Zoé".to_owned())
        .unwrap();
    assert_eq!(reviewed.review.schema_version, 2);
    assert_eq!(reviewed.review.hunks[0].before, selected);
    assert_eq!(book.project.chapter(1).unwrap().source(), SAVED);
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        1
    );
    let mut typed = book.buffer(1, &unsaved);
    typed.text.push_str("Encore.\n");
    for changed in [&typed, &other] {
        assert!(matches!(
            book.project.apply_range(
                &reviewed.review.patch_id,
                &reviewed.review.result_sha256,
                changed
            ),
            Err(Error::Patch(PatchError::ChangedRangeBuffer))
        ));
    }
    assert!(
        book.project
            .apply_range(
                &reviewed.review.patch_id,
                &ContentHash::of(b"wrong diff"),
                &buffer
            )
            .is_err()
    );
    book.project
        .move_chapter(buffer.saved.document_id, 2)
        .unwrap();
    let applied = reopened
        .apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer,
        )
        .unwrap();
    let current = book.project.chapter(2).unwrap();
    assert_eq!(current.source(), unsaved.replace(selected, "et Zoé"));
    assert_eq!(current.chapter().revisions.len(), 3);
    let history = &current.chapter().revisions;
    assert_eq!(current.revision().parent_revision_id, Some(history[1].id));
    assert_eq!(book.project.load_snapshot(&history[0]).unwrap(), SAVED);
    assert_eq!(book.project.load_snapshot(&history[1]).unwrap(), unsaved);
    assert!(matches!(
        book.project.apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer
        ),
        Err(Error::Patch(PatchError::Stale(_)))
    ));
    book.project.undo_chapter(2, applied.revision_id).unwrap();
    assert_eq!(book.project.chapter(2).unwrap().source(), unsaved);
    assert_eq!(book.project.chapter(1).unwrap().source(), other.text);
}

#[test]
fn a_byte_identical_layout_revision_rejects_an_older_range_review() {
    let book = Book::new();
    let original = book.project.chapter(1).unwrap();
    let anchor = original.revision().scenes[0].blocks.last().unwrap().id;
    let old_buffer = book.buffer(1, SAVED);
    let pinned = book
        .project
        .pin_range(&old_buffer, selection(SAVED, "brille"))
        .unwrap();
    let review = book
        .project
        .propose_range(&pinned.scope_sha256, range_id(&pinned), "vacille".into())
        .unwrap()
        .review;

    let split = book
        .project
        .edit_scene_layout(
            1,
            old_buffer.saved.revision_id,
            SceneLayoutEdit::SplitBefore(anchor),
        )
        .unwrap();
    assert_eq!(split.revision_sha256, old_buffer.saved.sha256);
    assert_ne!(split.revision_id, old_buffer.saved.revision_id);
    let current_buffer = book.buffer(1, SAVED);
    assert!(matches!(
        book.project.apply_range(&review.patch_id, &review.result_sha256, &old_buffer),
        Err(Error::Patch(PatchError::Stale(id))) if id == split.revision_id
    ));
    assert!(matches!(
        book.project
            .apply_range(&review.patch_id, &review.result_sha256, &current_buffer),
        Err(Error::Patch(PatchError::ChangedRangeBuffer))
    ));
    let current = book.project.chapter(1).unwrap();
    assert_eq!(current.revision().id, split.revision_id);
    assert_eq!(current.source(), SAVED);
    assert_eq!(
        book.project.load_snapshot(original.revision()).unwrap(),
        SAVED
    );
}

#[test]
fn cross_block_and_caret_edits_keep_structure_and_recheck_locks() {
    let book = Book::new();
    let buffer = book.buffer(1, SAVED);
    let selected = "attendent.\r\n\r\nLa lampe";
    let pinned = book
        .project
        .pin_range(&buffer, selection(SAVED, selected))
        .unwrap();
    let reviewed = book
        .project
        .propose_range(
            &pinned.scope_sha256,
            range_id(&pinned),
            "écoutent.\r\n\r\nLe phare".to_owned(),
        )
        .unwrap();
    let original = book.project.chapter(1).unwrap();
    let passage = original.revision().scenes[0].blocks[1].id;
    book.project.set_passage_lock(1, passage, true).unwrap();
    assert!(
        matches!(book.project.apply_range(&reviewed.review.patch_id, &reviewed.review.result_sha256, &buffer), Err(Error::Patch(PatchError::Locked(id))) if id == passage)
    );
    book.project.set_passage_lock(1, passage, false).unwrap();
    book.project
        .apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer,
        )
        .unwrap();
    let expected = SAVED.replace(selected, "écoutent.\r\n\r\nLe phare");
    let exact = book.project.chapter(1).unwrap();
    assert_eq!(exact.source(), expected);
    assert_eq!(
        exact.revision().scenes[1].id,
        original.revision().scenes[1].id
    );
    assert_eq!(
        exact.revision().scenes[1].sha256,
        original.revision().scenes[1].sha256
    );

    let buffer = book.buffer(1, &expected);
    let caret = selection(&expected, "Le phare").start;
    let pinned = book
        .project
        .pin_range(&buffer, (caret..caret).into())
        .unwrap();
    assert!(matches!(
        book.project.propose_range(
            &pinned.scope_sha256,
            range_id(&pinned),
            "***\r\n\r\n".to_owned()
        ),
        Err(Error::Patch(PatchError::ChangesStructure))
    ));
    let reviewed = book
        .project
        .propose_range(
            &pinned.scope_sha256,
            range_id(&pinned),
            "Au loin, ".to_owned(),
        )
        .unwrap();
    book.project
        .apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer,
        )
        .unwrap();
    assert_eq!(
        book.project.chapter(1).unwrap().source(),
        expected.replace("Le phare", "Au loin, Le phare")
    );
}

#[test]
fn reverting_an_unsaved_range_to_disk_bytes_still_keeps_its_undo_parent() {
    let book = Book::new();
    let mut buffer = book.buffer(1, "\r\nLa porte reste entrouverte.\r\n");
    let chapter = book.project.chapter(1).unwrap();
    buffer.scene_id = Some(chapter.revision().scenes[1].id);
    let pinned = book
        .project
        .pin_range(&buffer, selection(&buffer.text, "entrouverte"))
        .unwrap();
    let reviewed = book
        .project
        .propose_range(&pinned.scope_sha256, range_id(&pinned), "fermée".to_owned())
        .unwrap();
    assert_eq!(reviewed.review.result_sha256, buffer.saved.sha256);
    let applied = book
        .project
        .apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer,
        )
        .unwrap();
    assert_eq!(book.project.chapter(1).unwrap().source(), SAVED);
    book.project.undo_chapter(1, applied.revision_id).unwrap();
    assert_eq!(
        book.project.chapter(1).unwrap().source(),
        SAVED.replace("fermée", "entrouverte")
    );
}

#[test]
fn a_rehashed_artifact_with_drifted_anchors_is_refused() {
    let book = Book::new();
    let buffer = book.buffer(1, SAVED);
    let pinned = book
        .project
        .pin_range(&buffer, selection(SAVED, "attendent"))
        .unwrap();
    let reviewed = book
        .project
        .propose_range(&pinned.scope_sha256, range_id(&pinned), "écoutent".into())
        .unwrap();
    let authoring = book.root.join(".narrative/authoring");
    let original =
        fs::read(authoring.join(format!("patch-{}.json", reviewed.review.patch_id))).unwrap();
    let mut record: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let op = &mut record["patch"]["operations"][0];
    op["left_anchor"]["sha256"] = serde_json::json!(ContentHash::of(b"wrong anchor bytes"));
    let altered = serde_json::to_vec_pretty(&record).unwrap();
    let new_id = ContentHash::of(&altered);
    fs::write(authoring.join(format!("patch-{new_id}.json")), altered).unwrap();
    assert!(matches!(
        book.project
            .apply_range(&new_id, &reviewed.review.result_sha256, &buffer),
        Err(Error::Patch(PatchError::InvalidRangeProposal))
    ));
    assert_eq!(book.project.chapter(1).unwrap().source(), SAVED);
}

#[cfg(windows)]
#[test]
fn recovery_publishes_the_working_parent_with_the_range_revision_once() {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    let book = Book::new();
    let unsaved = SAVED.replace("brille", "vacille");
    let buffer = book.buffer(1, &unsaved);
    let pinned = book
        .project
        .pin_range(&buffer, selection(&unsaved, "attendent"))
        .unwrap();
    let reviewed = book
        .project
        .propose_range(
            &pinned.scope_sha256,
            range_id(&pinned),
            "écoutent".to_owned(),
        )
        .unwrap();
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(book.root.join(".narrative/manifest.json"))
        .unwrap();
    assert!(
        matches!(book.project.apply_range(&reviewed.review.patch_id, &reviewed.review.result_sha256, &buffer), Err(Error::Io { path, .. }) if path.ends_with("manifest.json"))
    );
    drop(guard);
    let changed = RangeBuffer {
        saved: buffer.saved.clone(),
        scene_id: None,
        text: format!("{unsaved}\nPlus tard."),
    };
    assert!(matches!(
        book.project.apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &changed
        ),
        Err(Error::Patch(PatchError::ChangedRangeBuffer))
    ));
    assert_eq!(
        book.project.manifest().unwrap().chapters[0].revisions.len(),
        1
    );
    let applied = book
        .project
        .apply_range(
            &reviewed.review.patch_id,
            &reviewed.review.result_sha256,
            &buffer,
        )
        .unwrap();
    assert_eq!(
        book.project.chapter(1).unwrap().chapter().revisions.len(),
        3
    );
    book.project.undo_chapter(1, applied.revision_id).unwrap();
    assert_eq!(book.project.chapter(1).unwrap().source(), unsaved);
}
