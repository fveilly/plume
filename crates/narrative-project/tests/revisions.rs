use narrative_core::ContentHash;
use narrative_project::{
    BlockKind, Error, IdentityDiagnostic, ImportDisposition, ImportSourceStatus, Project, Revision,
};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct TestBook {
    _directory: tempfile::TempDir,
    project: Project,
    root: PathBuf,
    incoming: PathBuf,
}

impl TestBook {
    fn new(separator: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), separator.to_owned()).unwrap();
        Self {
            incoming: directory.path().join("chapter.md"),
            _directory: directory,
            project,
            root,
        }
    }

    fn import(&self, bytes: &[u8]) {
        fs::write(&self.incoming, bytes).unwrap();
        assert_eq!(self.project.import(&self.incoming).unwrap(), 1);
    }

    fn working(&self) -> PathBuf {
        self.root.join("manuscript/chapter.md")
    }
}

#[test]
fn import_is_lossless_for_bom_crlf_unicode_and_missing_final_newline() {
    let book = TestBook::new("***");
    let source = "\u{feff}# Chapitre\r\n\r\n— « Où ? »  \r\n\r\n***\r\n\r\nUn cœur";
    book.import(source.as_bytes());
    let frozen = book.project.chapter(1).unwrap();
    assert_eq!(frozen.source().as_bytes(), source.as_bytes());
    assert_eq!(fs::read(book.working()).unwrap(), source.as_bytes());
    let revision = frozen.revision();
    assert_eq!(revision.sha256, ContentHash::of(source.as_bytes()));
    assert_eq!(revision.scenes.len(), 2);
    let heading = &revision.scenes[0].blocks[0];
    assert_eq!(heading.kind, BlockKind::Heading);
    assert_eq!(heading.byte_range.start, 3);
    assert_eq!(revision.scenes[1].byte_range.end, source.len());
    assert_eq!(book.project.index_changed().unwrap(), 0);
    book.import(source.as_bytes());
    let manifest = book.project.manifest().unwrap();
    assert_eq!(manifest.chapters[0].revisions.len(), 1);
    assert_eq!(manifest.chapters[0].latest().unwrap().id, revision.id);
}

#[test]
fn import_preview_checks_exact_approval_and_never_uses_hash_alone() {
    let book = TestBook::new("***");
    let source = b"# Chapter\n\nOriginal text.\n";
    book.import(source);
    let frozen = book.project.chapter(1).unwrap();
    let revision = frozen.revision();
    let paths = std::slice::from_ref(&book.incoming);
    let unapproved = book.project.preview_import(paths).unwrap();
    book.project
        .approve_translation_source(
            frozen.chapter().document_id,
            revision.id,
            &revision.sha256,
            "Author",
        )
        .unwrap();
    let approved = book.project.preview_import(paths).unwrap();
    assert_eq!(
        approved.chapters[0].disposition,
        ImportDisposition::AlreadyImported
    );
    assert_eq!(
        approved.chapters[0].source_status,
        ImportSourceStatus::Verified
    );
    assert!(matches!(
        book.project
            .import_reviewed(paths, &unapproved.preview_sha256),
        Err(Error::StaleImportPreview)
    ));
    assert_eq!(
        book.project
            .import_reviewed(paths, &approved.preview_sha256)
            .unwrap(),
        [1]
    );

    fs::write(book.working(), b"Revised text.\n").unwrap();
    book.project.index_changed().unwrap();
    fs::write(book.working(), source).unwrap();
    book.project.index_changed().unwrap();
    let restored = book.project.preview_import(paths).unwrap();
    assert_eq!(restored.chapters[0].source_sha256, revision.sha256);
    assert_ne!(
        restored.chapters[0]
            .existing_revision
            .as_ref()
            .unwrap()
            .revision_id,
        revision.id
    );
    assert_eq!(
        restored.chapters[0].source_status,
        ImportSourceStatus::Unknown
    );
    assert!(matches!(
        book.project
            .import_reviewed(paths, &approved.preview_sha256),
        Err(Error::StaleImportPreview)
    ));
    assert_eq!(
        book.project.load_snapshot(revision).unwrap().as_bytes(),
        source
    );
}

#[test]
fn import_preview_refuses_duplicate_destinations_and_can_register_an_exact_orphan() {
    let book = TestBook::new("***");
    fs::write(&book.incoming, b"First chapter.\n").unwrap();
    let other_dir = book._directory.path().join("copies");
    fs::create_dir(&other_dir).unwrap();
    let same_name = other_dir.join("CHAPTER.MD");
    fs::write(&same_name, b"Different chapter.\n").unwrap();
    assert!(matches!(
        book.project
            .preview_import(&[book.incoming.clone(), same_name]),
        Err(Error::DuplicateImportName(_))
    ));
    assert!(book.project.manifest().unwrap().chapters.is_empty());

    let paths = std::slice::from_ref(&book.incoming);
    let before = book.project.preview_import(paths).unwrap();
    fs::copy(&book.incoming, book.working()).unwrap();
    assert!(matches!(
        book.project.import_reviewed(paths, &before.preview_sha256),
        Err(Error::StaleImportPreview)
    ));
    let adopt = book.project.preview_import(paths).unwrap();
    assert_eq!(
        adopt.chapters[0].disposition,
        ImportDisposition::RegisterExistingFile
    );
    assert_eq!(adopt.chapters[0].source_status, ImportSourceStatus::Unknown);
    assert_eq!(
        book.project
            .import_reviewed(paths, &adopt.preview_sha256)
            .unwrap(),
        [1]
    );
    assert_eq!(
        book.project.chapter(1).unwrap().source(),
        "First chapter.\n"
    );
}

#[test]
fn recognizes_only_the_configured_top_level_thematic_break() {
    let book = TestBook::new("---");
    let source = "# Heading\n\nText\n---\n\n> ---\n\n~~~\n---\n~~~\n\n***\n\n  ---  \n\nAfter";
    book.import(source.as_bytes());
    let frozen = book.project.chapter(1).unwrap();
    let scenes = &frozen.revision().scenes;
    assert_eq!(scenes.len(), 2);
    let kinds: Vec<_> = scenes[0].blocks.iter().map(|block| block.kind).collect();
    assert_eq!(
        kinds,
        [
            BlockKind::Heading,
            BlockKind::Heading,
            BlockKind::Quote,
            BlockKind::Code,
            BlockKind::ThematicBreak
        ]
    );
    assert_eq!(scenes[1].blocks.len(), 1);
}

#[test]
fn external_changes_preserve_moved_blocks_and_old_revisions() {
    let book = TestBook::new("***");
    let original = "# Chapter\n\nStay put.\n\nMove me.\n\nEdit this.\n\n***\n\nSecond scene.\n";
    book.import(original.as_bytes());
    let before = book.project.chapter(1).unwrap();
    let changed =
        "# Chapter\n\nInserted.\n\nStay put.\n\nEdited.\n\n***\n\nSecond scene.\n\nMove me.\n";
    fs::write(book.working(), changed).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let after = book.project.chapter(1).unwrap();
    assert_eq!(after.chapter().document_id, before.chapter().document_id);
    assert_eq!(
        after.revision().parent_revision_id,
        Some(before.revision().id)
    );
    assert_eq!(
        block_id(&after, "Stay put."),
        block_id(&before, "Stay put.")
    );
    assert_eq!(block_id(&after, "Move me."), block_id(&before, "Move me."));
    assert_ne!(block_id(&after, "Edited."), block_id(&before, "Edit this."));
    assert!(matches!(
        after.revision().identity_diagnostics.first(),
        Some(IdentityDiagnostic::AmbiguousScene { .. })
    ));
    assert_eq!(
        book.project.load_snapshot(before.revision()).unwrap(),
        original
    );

    fs::write(book.working(), original).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let restored = book.project.chapter(1).unwrap();
    assert_eq!(restored.revision().sha256, before.revision().sha256);
    assert_ne!(restored.revision().id, before.revision().id);
    assert_eq!(
        restored.revision().parent_revision_id,
        Some(after.revision().id)
    );
}

#[test]
fn reconciles_contextual_duplicates_and_flags_indistinguishable_occurrences() {
    let book = TestBook::new("***");
    let original = "First.\n\nYes.\n\nMiddle.\n\nYes.\n\nLast.\n\nNo.\n\nNo.\n";
    book.import(original.as_bytes());
    let before = book.project.chapter(1).unwrap();
    fs::write(book.working(), format!("Inserted.\n\n{original}")).unwrap();
    book.project.index_changed().unwrap();
    let after = book.project.chapter(1).unwrap();
    let ids = |revision: &Revision, text: &str| {
        revision.scenes[0]
            .blocks
            .iter()
            .filter(|block| {
                let source = if revision.id == before.revision().id {
                    before.source()
                } else {
                    after.source()
                };
                block.byte_range.slice(source).unwrap().trim() == text
            })
            .map(|block| block.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(before.revision(), "Yes."),
        ids(after.revision(), "Yes.")
    );
    assert_eq!(ids(after.revision(), "No.").len(), 2);
    assert!(
        ids(after.revision(), "No.")
            .iter()
            .all(|id| !ids(before.revision(), "No.").contains(id))
    );
    assert_eq!(
        after
            .revision()
            .identity_diagnostics
            .iter()
            .filter(|item| matches!(item, IdentityDiagnostic::AmbiguousBlock { .. }))
            .count(),
        2
    );
}

#[test]
fn preserves_unambiguous_consecutive_edits_between_exact_neighbors() {
    let book = TestBook::new("***");
    let source = "# Gare\r\n\r\nMaëlle ajuste la clef de cuivre dans la serrure.\r\n\r\nLe gardien attend près du grand panneau de départ.\r\n\r\nLe quai reste vide.";
    book.import(source.as_bytes());
    let before = book.project.chapter(1).unwrap();
    let old = &before.revision().scenes[0].blocks;
    let changed = source
        .replace("Maëlle ajuste", "Maëlle réajuste")
        .replace("serrure.", "serrure !")
        .replace("du grand panneau", "du gros panneau");
    fs::write(book.working(), &changed).unwrap();
    assert_eq!(book.project.index_changed().unwrap(), 1);
    let after = book.project.chapter(1).unwrap();
    let current = &after.revision().scenes[0].blocks;
    assert_eq!(
        current.iter().map(|block| block.id).collect::<Vec<_>>(),
        old.iter().map(|block| block.id).collect::<Vec<_>>()
    );
    assert_ne!(current[1].sha256, old[1].sha256);
    assert_ne!(current[2].sha256, old[2].sha256);
    assert_ne!(current[2].byte_range, old[2].byte_range);
    assert_eq!(
        after.revision().parent_revision_id,
        Some(before.revision().id)
    );
    assert!(after.revision().identity_diagnostics.is_empty());
    assert_eq!(
        book.project.load_snapshot(before.revision()).unwrap(),
        source
    );
    assert_eq!(after.source().as_bytes(), changed.as_bytes());
}

#[test]
fn split_and_merge_candidates_are_visible_without_inheriting_any_id() {
    let book = TestBook::new("***");
    let source = "Le quai est vide.\n\nMaëlle ferme à clef la porte du quai. Le train disparaît derrière la colline.\n\nLe silence revient.";
    book.import(source.as_bytes());
    let initial = book.project.chapter(1).unwrap();
    let parent = initial.revision().scenes[0].blocks[1].id;
    let split_text = source.replace("quai. Le train", "quai.\n\nLe train");
    fs::write(book.working(), split_text).unwrap();
    book.project.index_changed().unwrap();
    let split = book.project.chapter(1).unwrap();
    let parts: Vec<_> = split.revision().scenes[0].blocks[1..3]
        .iter()
        .map(|part| part.id)
        .collect();
    assert!(parts.iter().all(|id| *id != parent));
    for part in &parts {
        assert!(split.revision().identity_diagnostics.iter().any(|entry| matches!(
            entry, IdentityDiagnostic::AmbiguousEditedBlock { new_block_id, candidate_block_ids, .. }
            if new_block_id == part && candidate_block_ids == &[parent]
        )));
    }

    fs::write(book.working(), source).unwrap();
    book.project.index_changed().unwrap();
    let merged = book.project.chapter(1).unwrap();
    let new_id = merged.revision().scenes[0].blocks[1].id;
    assert_ne!(new_id, parent);
    assert!(!parts.contains(&new_id));
    assert!(merged.revision().identity_diagnostics.iter().any(|entry| matches!(
        entry, IdentityDiagnostic::AmbiguousEditedBlock { new_block_id, candidate_block_ids, .. }
        if *new_block_id == new_id && candidate_block_ids == &parts
    )));
}

#[test]
fn plausible_competitors_and_unanchored_edits_get_fresh_ids() {
    let book = TestBook::new("***");
    let original = "Le quai est vide.\n\nMaëlle tourne lentement la clef dans la serrure rouge.\n\nMaëlle tourne lentement la clef dans la serrure ronde.\n\nLe silence revient.";
    book.import(original.as_bytes());
    let before = book.project.chapter(1).unwrap();
    let candidates: Vec<_> = before.revision().scenes[0].blocks[1..3]
        .iter()
        .map(|block| block.id)
        .collect();
    let changed = original
        .replace("rouge", "rose")
        .replace("ronde", "rouillée");
    fs::write(book.working(), changed).unwrap();
    book.project.index_changed().unwrap();
    let after = book.project.chapter(1).unwrap();
    for block in &after.revision().scenes[0].blocks[1..3] {
        assert!(!candidates.contains(&block.id));
        assert!(after.revision().identity_diagnostics.iter().any(|entry| matches!(
            entry, IdentityDiagnostic::AmbiguousEditedBlock { new_block_id, candidate_block_ids, .. }
            if *new_block_id == block.id && candidate_block_ids == &candidates
        )));
    }

    let isolated = TestBook::new("***");
    let text = "Maëlle tourne lentement la clef dans la serrure rouge.";
    isolated.import(text.as_bytes());
    let before = isolated.project.chapter(1).unwrap().revision().scenes[0].blocks[0].id;
    fs::write(isolated.working(), text.replace("rouge", "rose")).unwrap();
    isolated.project.index_changed().unwrap();
    let current = isolated.project.chapter(1).unwrap();
    assert_ne!(current.revision().scenes[0].blocks[0].id, before);
    assert!(matches!(
        &current.revision().identity_diagnostics[0],
        IdentityDiagnostic::AmbiguousEditedBlock { candidate_block_ids, .. }
        if candidate_block_ids == &[before]
    ));
}

#[test]
fn invalid_encoding_and_nondestructive_import_conflicts_are_reported() {
    let book = TestBook::new("***");
    fs::write(&book.incoming, [0xff, 0xfe, 0x41, 0x00]).unwrap();
    assert!(matches!(
        book.project.import(&book.incoming),
        Err(Error::Utf8 { .. })
    ));
    assert!(!book.working().exists());
    book.import(b"original\n");
    fs::write(&book.incoming, b"overwrite attempt\n").unwrap();
    assert!(matches!(
        book.project.import(&book.incoming),
        Err(Error::ImportConflict(_))
    ));
    assert_eq!(fs::read(book.working()).unwrap(), b"original\n");
}

#[test]
fn corrupt_snapshots_and_manifest_path_traversal_are_rejected() {
    let book = TestBook::new("***");
    book.import(b"Manuscript\n");
    let manifest = book.project.manifest().unwrap();
    let revision = manifest.chapters[0].latest().unwrap();
    fs::write(
        book.root
            .join(format!(".narrative/snapshots/{}.md", revision.sha256)),
        "Changed blob.",
    )
    .unwrap();
    assert!(matches!(
        book.project.chapter(1),
        Err(Error::CorruptSnapshot(_))
    ));

    let mut manifest = manifest;
    manifest.schema_version = 1;
    manifest.chapters[0].file_name = "../outside.md".to_owned();
    fs::write(
        book.root.join(".narrative/manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        book.project.chapter(1),
        Err(Error::InvalidFileName(_))
    ));
}

#[cfg(unix)]
#[test]
fn refuses_to_follow_links_out_of_the_project() {
    use std::os::unix::fs::symlink;

    let book = TestBook::new("***");
    fs::write(&book.incoming, "Outside manuscript").unwrap();
    symlink(&book.incoming, book.working()).unwrap();
    assert!(matches!(
        book.project.import(&book.incoming),
        Err(Error::UnsafePath(_))
    ));
}

fn block_id(chapter: &narrative_project::FrozenChapter, text: &str) -> Uuid {
    chapter
        .revision()
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.slice(chapter.source()).unwrap().trim() == text)
        .unwrap()
        .id
}
