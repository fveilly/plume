use narrative_core::ContentHash;
use narrative_project::{
    Error, FrozenChapter, PatchEdit, PatchOperation, PatchProposal, Project, SceneLayoutEdit,
    change_impact::{
        Limits, Mutation, Request,
        repairs::{
            Disposition, Group, Issue, RepairError, Request as RepairRequest, ScenePatch,
            StageStatus,
        },
    },
};
use std::{fs, path::PathBuf, sync::Barrier};
use uuid::Uuid;

const FIRST: &str = "\u{feff}Maëlle attend.\r\n\r\nLa lampe vacille.\r\n\r\nMaëlle sourit.\r\n";
const SECOND: &str = "Maëlle arrive.\r\n\r\nLe port ferme.\r\n";

struct Fixture {
    scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
    change: Request,
    impact: ContentHash,
}

impl Fixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Drafts");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        for (name, text) in [("first.md", FIRST), ("second.md", SECOND)] {
            let path = scratch.path().join(name);
            fs::write(&path, text).unwrap();
            project.import(&path).unwrap();
        }
        let chapter = project.chapter(1).unwrap();
        let revision = chapter.revision();
        project
            .edit_scene_layout(
                1,
                revision.id,
                SceneLayoutEdit::SplitBefore(revision.scenes[0].blocks[2].id),
            )
            .unwrap();

        let entity = scratch.path().join("entity.md");
        let original = "+++\nschema_version = 1\nkind = 'character'\nname = 'Maëlle'\n+++\n";
        fs::write(&entity, original).unwrap();
        let candidate = project.propose_entity(&entity, None).unwrap();
        let active = project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap();
        fs::write(&entity, original.replace("Maëlle", "Nora")).unwrap();
        let candidate = project
            .propose_entity(&entity, Some((active.id, active.revision)))
            .unwrap();
        let change = Request {
            schema_version: 1,
            candidates: vec![Mutation::Entity {
                candidate_id: candidate.id,
                revision: candidate.revision,
            }],
            scan_documents: None,
            limits: Limits::default(),
        };
        let impact = project
            .preview_change_impact(change.clone())
            .unwrap()
            .change_sha256;
        Self {
            scratch,
            root,
            project,
            change,
            impact,
        }
    }

    fn patch(
        &self,
        chapter: usize,
        scene: usize,
        block: usize,
        from: &str,
        to: &str,
    ) -> ScenePatch {
        let frozen = self.project.chapter(chapter).unwrap();
        let revision = frozen.revision();
        let scene = &revision.scenes[scene - 1];
        let block = &scene.blocks[block - 1];
        let replacement = block
            .byte_range
            .slice(frozen.source())
            .unwrap()
            .replace(from, to);
        scene_patch(
            &frozen,
            scene.id,
            vec![PatchEdit::ReplaceBlock {
                block_id: block.id,
                expected_before_hash: block.sha256.clone(),
                text: replacement,
            }],
        )
    }

    fn request(&self, groups: Vec<Group>) -> RepairRequest {
        RepairRequest {
            schema_version: 1,
            change_sha256: self.impact.clone(),
            groups,
        }
    }
}

fn scene_patch(chapter: &FrozenChapter, scene_id: Uuid, operations: Vec<PatchEdit>) -> ScenePatch {
    let revision = chapter.revision();
    ScenePatch {
        document_id: chapter.chapter().document_id,
        scene_id,
        proposal: PatchProposal {
            schema_version: 1,
            base_revision_id: revision.id,
            base_revision: revision.sha256.clone(),
            operations,
        },
    }
}

fn group(title: &str, patches: Vec<ScenePatch>) -> Group {
    Group {
        id: Uuid::new_v4(),
        title: title.into(),
        rationale: "Use the name selected for this scene.".into(),
        disposition: Disposition::Selected,
        requires: Vec::new(),
        patches,
    }
}

#[test]
fn commits_once_under_concurrent_acceptance_and_reverts_with_fresh_revision_ids() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let plan = fixture.request(vec![group(
        "Update both chapters",
        vec![
            fixture.patch(1, 1, 1, "Maëlle", "Nora"),
            fixture.patch(2, 1, 1, "Maëlle", "Nora"),
        ],
    )]);
    let stage = project.stage_repairs(plan).unwrap();
    let hash = &stage.stage_sha256;
    assert!(matches!(
        project.commit_repairs(hash, "Author", false),
        Err(Error::Repair(RepairError::CommitRefused))
    ));
    let barrier = Barrier::new(2);
    let (a, b) = std::thread::scope(|scope| {
        let run = || {
            barrier.wait();
            project.commit_repairs(hash, "Author", true).unwrap()
        };
        let first = scope.spawn(run);
        (run(), first.join().unwrap())
    });
    assert_eq!(a.receipt_sha256, b.receipt_sha256);
    assert_eq!(a.transaction, b.transaction);
    assert_eq!(a.transaction.chapters.len(), 2);
    for (index, original) in [FIRST, SECOND].into_iter().enumerate() {
        let frozen = project.chapter(index + 1).unwrap();
        let before = &a.transaction.chapters[index].before;
        assert_eq!(
            frozen.revision().parent_revision_id,
            Some(before.revision_id)
        );
        assert_eq!(
            frozen.chapter().revisions.len(),
            if index == 0 { 3 } else { 2 }
        );
        assert_eq!(
            project
                .load_snapshot(frozen.chapter().revision(before.revision_id).unwrap())
                .unwrap(),
            original
        );
    }
    assert_eq!(
        project.review_repairs(hash).unwrap().status,
        StageStatus::CommittedWithOpenIssues
    );
    assert!(project.cancel_repairs(hash).is_err());
    assert!(matches!(
        project.revert_repairs(hash, &ContentHash::of(b"wrong receipt"), "Author"),
        Err(Error::Repair(RepairError::ReceiptMismatch))
    ));

    let unrelated = fixture.scratch.path().join("other.md");
    fs::write(&unrelated, "Unrelated work.\r\n").unwrap();
    project.import(&unrelated).unwrap();
    let reversed = project
        .revert_repairs(hash, &a.receipt_sha256, "Author")
        .unwrap();
    assert_eq!(
        project
            .revert_repairs(hash, &a.receipt_sha256, "Author")
            .unwrap()
            .receipt_sha256,
        reversed.receipt_sha256
    );
    for (index, original) in [FIRST, SECOND].into_iter().enumerate() {
        let frozen = project.chapter(index + 1).unwrap();
        let committed = &a.transaction.chapters[index];
        assert_eq!(frozen.source(), original);
        assert_eq!(
            frozen.revision().restored_from_revision_id,
            Some(committed.before.revision_id)
        );
        assert_eq!(
            frozen.revision().parent_revision_id,
            Some(committed.after.revision_id)
        );
        assert_eq!(frozen.revision().sha256, committed.before.sha256);
        assert_ne!(frozen.revision().id, committed.before.revision_id);
    }
    assert_eq!(project.chapter(3).unwrap().source(), "Unrelated work.\r\n");
    assert_eq!(
        project.review_repairs(hash).unwrap().status,
        StageStatus::Reverted
    );
}

#[test]
fn refuses_a_stale_commit_and_revert_without_overwriting_other_chapters() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let plan = fixture.request(vec![group(
        "Update both chapters",
        vec![
            fixture.patch(1, 1, 1, "Maëlle", "Nora"),
            fixture.patch(2, 1, 1, "Maëlle", "Nora"),
        ],
    )]);
    let stage = project.stage_repairs(plan).unwrap();
    let hash = &stage.stage_sha256;
    let second = fixture.root.join("manuscript/second.md");
    fs::write(&second, "External text.\r\n").unwrap();
    assert!(matches!(
        project.commit_repairs(hash, "Author", true),
        Err(Error::Repair(RepairError::StaleImpact))
    ));
    assert_eq!(project.chapter(1).unwrap().source(), FIRST);
    fs::write(&second, SECOND).unwrap();
    let commit = project.commit_repairs(hash, "Author", true).unwrap();
    let current = project.chapter(2).unwrap();
    let saved = project
        .save_chapter(2, current.revision().id, "Intervening revision.\r\n")
        .unwrap();
    let restored = project
        .restore_chapter(2, saved.revision_id, current.revision().id)
        .unwrap();
    assert_eq!(restored.revision_sha256, current.revision().sha256);
    assert_ne!(restored.revision_id, current.revision().id);
    assert!(matches!(
        project.revert_repairs(hash, &commit.receipt_sha256, "Author"),
        Err(Error::Repair(RepairError::RevertConflict(_)))
    ));
    assert_eq!(
        project.chapter(1).unwrap().source(),
        FIRST.replacen("Maëlle", "Nora", 1)
    );
    assert_eq!(
        project.chapter(2).unwrap().revision().id,
        restored.revision_id
    );
}

#[test]
fn stages_joint_diffs_across_manual_scenes_and_chapters_and_preserves_every_live_byte() {
    let fixture = Fixture::new();
    let project = &fixture.project;
    let first = fixture.patch(1, 1, 1, "Maëlle", "Nora");
    let second = fixture.patch(1, 2, 1, "Maëlle", "Nora");
    let third = fixture.patch(2, 1, 1, "Maëlle", "Nora");
    let known = group("Set the Scene 1 name", vec![first]);
    let mut scene = group("Set the Scene 2 name", vec![second]);
    let mut following = group("Set the Chapter 2 name", vec![third]);
    scene.requires = vec![known.id, following.id];
    following.requires = vec![scene.id];
    let order = vec![vec![known.id], vec![following.id, scene.id]];
    let manifest = fs::read(fixture.root.join(".narrative/manifest.json")).unwrap();
    let request = fixture.request(vec![following, scene, known]);
    let path = fixture.scratch.path().join("plan.json");
    fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let review = project.stage_repair_file(&path).unwrap();
    assert_eq!(review.status, StageStatus::ValidatedWithOpenIssues);
    assert_eq!(review.stage.batches, order);
    assert_eq!(review.stage.chapters.len(), 2);
    for (draft, original) in review.stage.chapters.iter().zip([FIRST, SECOND]) {
        assert_eq!(
            draft.result_sha256,
            ContentHash::of(original.replace("Maëlle", "Nora").as_bytes())
        );
        for hunk in &draft.hunks {
            assert_eq!(hunk.byte_range.slice(original), Some(hunk.before.as_str()));
            assert_eq!(hunk.after, hunk.before.replace("Maëlle", "Nora"));
        }
    }
    assert!(matches!(
        review.stage.issues.as_slice(),
        [Issue::PartialCoverage {
            untouched_mentions: 0,
            mentions_in_edited_blocks: 3,
            ..
        }]
    ));
    assert_eq!(
        fs::read(fixture.root.join("manuscript/first.md")).unwrap(),
        FIRST.as_bytes()
    );
    assert_eq!(
        fs::read(fixture.root.join("manuscript/second.md")).unwrap(),
        SECOND.as_bytes()
    );
    assert_eq!(
        fs::read(fixture.root.join(".narrative/manifest.json")).unwrap(),
        manifest
    );
    assert!(!fixture.root.join(".narrative/patches").exists());

    let hash = &review.stage_sha256;
    let archived = Project::open(&fixture.root).unwrap();
    assert_eq!(
        archived.cancel_repairs(hash).unwrap().status,
        StageStatus::Cancelled
    );
    assert_eq!(
        archived.cancel_repairs(hash).unwrap().status,
        StageStatus::Cancelled
    );
    assert_eq!(
        archived.review_repairs(hash).unwrap().stage.chapters[0].result_sha256,
        review.stage.chapters[0].result_sha256
    );
    let restaged = archived.stage_repair_file(&path).unwrap();
    assert_eq!(restaged.status, StageStatus::ValidatedWithOpenIssues);
    assert_ne!(restaged.stage_sha256, *hash);
    let changed = fixture.root.join("manuscript/second.md");
    fs::write(changed, "External edit.\r\n").unwrap();
    assert_eq!(
        archived
            .review_repairs(&restaged.stage_sha256)
            .unwrap()
            .status,
        StageStatus::Stale
    );
    assert_eq!(
        archived.review_repairs(hash).unwrap().status,
        StageStatus::Cancelled
    );
    assert!(matches!(
        archived.stage_repair_file(&path),
        Err(Error::Repair(RepairError::StaleImpact))
    ));
    fs::write(fixture.root.join("manuscript/second.md"), SECOND).unwrap();
    let Mutation::Entity {
        candidate_id,
        revision,
    } = &fixture.change.candidates[0]
    else {
        panic!("expected a pending entity")
    };
    archived
        .reject_entity_candidate(*candidate_id, revision)
        .unwrap();
    assert!(matches!(
        archived.commit_repairs(&restaged.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::StaleImpact))
    ));
    assert_eq!(archived.chapter(1).unwrap().source(), FIRST);
}

#[test]
fn records_rejected_prerequisites_and_joint_overlaps_as_blockers() {
    let fixture = Fixture::new();
    let mut rejected = group(
        "Resolve the name",
        vec![fixture.patch(2, 1, 1, "Maëlle", "Nora")],
    );
    rejected.disposition = Disposition::Rejected;
    let mut next = group(
        "Set the scene name",
        vec![fixture.patch(1, 1, 1, "Maëlle", "Nora")],
    );
    next.requires.push(rejected.id);
    let next_id = next.id;
    let conflicting = group(
        "Choose a different name",
        vec![fixture.patch(1, 1, 1, "Maëlle", "Léa")],
    );
    let review = fixture
        .project
        .stage_repairs(fixture.request(vec![next, rejected, conflicting]))
        .unwrap();
    assert_eq!(review.status, StageStatus::Blocked);
    assert!(
        matches!(review.stage.issues[0], Issue::PrerequisiteNotSelected { group, disposition: Disposition::Rejected, .. } if group == next_id)
    );
    assert!(review.stage.issues.iter().any(|issue| matches!(issue, Issue::InvalidChapterPatch { reason, .. } if reason.contains("overlap"))));
    assert!(review.stage.chapters.is_empty());
    assert_eq!(fixture.project.chapter(1).unwrap().source(), FIRST);
}

#[test]
fn verifies_locked_blocks_and_exact_scene_scope_and_rejects_unsupported_edits() {
    let mut fixture = Fixture::new();
    let locked = fixture.patch(1, 1, 1, "Maëlle", "Nora");
    let [PatchEdit::ReplaceBlock { block_id, .. }] = locked.proposal.operations.as_slice() else {
        panic!("expected a replacement")
    };
    fixture
        .project
        .set_passage_lock(1, *block_id, true)
        .unwrap();
    fixture.impact = fixture
        .project
        .preview_change_impact(fixture.change.clone())
        .unwrap()
        .change_sha256;
    let mut wrong_scene = fixture.patch(1, 2, 1, "Maëlle", "Nora");
    wrong_scene.scene_id = locked.scene_id;
    let first = fixture.project.chapter(1).unwrap();
    let scene = &first.revision().scenes[0];
    let lock = &scene.blocks[0];
    let locked_delete = scene_patch(
        &first,
        scene.id,
        vec![PatchEdit::DeleteBlock {
            block_id: lock.id,
            expected_before_hash: lock.sha256.clone(),
        }],
    );
    let locked_replacement = scene_patch(
        &first,
        scene.id,
        vec![PatchEdit::ReplaceScene {
            scene_id: scene.id,
            expected_before_hash: scene.sha256.clone(),
            text: scene
                .byte_range
                .slice(FIRST)
                .unwrap()
                .replace("Maëlle", "Nora"),
        }],
    );
    let second = fixture.project.chapter(2).unwrap();
    let other = &second.revision().scenes[0];
    let replace_other = |text: &str| {
        scene_patch(
            &second,
            other.id,
            vec![PatchEdit::ReplaceScene {
                scene_id: other.id,
                expected_before_hash: other.sha256.clone(),
                text: text.into(),
            }],
        )
    };
    for (patch, expected) in [
        (locked, "locked"),
        (locked_delete, "locked"),
        (locked_replacement, "locked"),
        (wrong_scene, "outside the authorized scene"),
        (
            replace_other("Le port ferme.\r\n\r\n***\r\n\r\nLe jour baisse.\r\n"),
            "changes block or scene boundaries",
        ),
        (replace_other(" \r\n"), "nonempty scene"),
    ] {
        let review = fixture
            .project
            .stage_repairs(fixture.request(vec![group("Make a repair", vec![patch])]))
            .unwrap();
        assert_eq!(review.status, StageStatus::Blocked);
        assert!(review.stage.issues.iter().any(|issue| matches!(issue, Issue::InvalidChapterPatch { reason, .. } if reason.contains(expected))));
    }
    let mut patch = fixture.patch(2, 1, 1, "Maëlle", "Nora");
    patch.proposal.operations = vec![PatchEdit::ReplaceDocument {
        text: "Replace the whole chapter.".into(),
    }];
    let input = fixture.request(vec![group("Replace an entire chapter", vec![patch])]);
    assert!(matches!(
        fixture.project.stage_repairs(input),
        Err(Error::Repair(RepairError::Unsupported(_)))
    ));
}

#[test]
fn commits_and_reverts_mixed_scene_repairs_with_exact_outside_bytes() {
    let mut fixture = Fixture::new();
    let project = &fixture.project;
    let first = project.chapter(1).unwrap();
    let second = project.chapter(2).unwrap();
    let waiting = &first.revision().scenes[0].blocks[0];
    let lamp = &first.revision().scenes[0].blocks[1];
    let ending = &first.revision().scenes[1];
    let port = &second.revision().scenes[0].blocks[1];
    let insert_after = "\r\nDes pas résonnent.\r\n";
    let insert_before = "Le veilleur se retourne.\r\n\r\n";
    let previous_scene = ending.byte_range.slice(FIRST).unwrap();
    let revision = format!(
        "{}\r\nLe jour baisse.\r\n",
        previous_scene.replace("Maëlle", "Nora")
    );
    project.set_passage_lock(1, waiting.id, true).unwrap();
    fixture.impact = project
        .preview_change_impact(fixture.change.clone())
        .unwrap()
        .change_sha256;
    let prologue = group(
        "Adjust the opening beats",
        vec![scene_patch(
            &first,
            first.revision().scenes[0].id,
            vec![
                PatchEdit::InsertAfter {
                    block_id: waiting.id,
                    expected_before_hash: waiting.sha256.clone(),
                    text: insert_after.into(),
                },
                PatchEdit::DeleteBlock {
                    block_id: lamp.id,
                    expected_before_hash: lamp.sha256.clone(),
                },
            ],
        )],
    );
    let mut aftermath = group(
        "Rewrite the following scene",
        vec![scene_patch(
            &first,
            ending.id,
            vec![PatchEdit::ReplaceScene {
                scene_id: ending.id,
                expected_before_hash: ending.sha256.clone(),
                text: revision.clone(),
            }],
        )],
    );
    aftermath.requires.push(prologue.id);
    let followup = group(
        "Prepare the port scene",
        vec![
            fixture.patch(2, 1, 1, "Maëlle", "Nora"),
            scene_patch(
                &second,
                second.revision().scenes[0].id,
                vec![PatchEdit::InsertBefore {
                    block_id: port.id,
                    expected_before_hash: port.sha256.clone(),
                    text: insert_before.into(),
                }],
            ),
        ],
    );

    let mut expected_first = FIRST.to_owned();
    expected_first.replace_range(ending.byte_range.start..ending.byte_range.end, &revision);
    expected_first.replace_range(lamp.byte_range.start..lamp.byte_range.end, "");
    expected_first.insert_str(waiting.byte_range.end, insert_after);
    let mut expected_second = SECOND.to_owned();
    expected_second.insert_str(port.byte_range.start, insert_before);
    expected_second = expected_second.replace("Maëlle", "Nora");

    let staged = project
        .stage_repairs(fixture.request(vec![aftermath, prologue, followup]))
        .unwrap();
    assert_eq!(
        staged.status,
        StageStatus::ValidatedWithOpenIssues,
        "{:?}",
        staged.stage.issues
    );
    let chapters = &staged.stage.chapters;
    assert_eq!(
        chapters[0].result_sha256,
        ContentHash::of(expected_first.as_bytes())
    );
    assert_eq!(
        chapters[1].result_sha256,
        ContentHash::of(expected_second.as_bytes())
    );
    assert_eq!(
        chapters[0]
            .hunks
            .iter()
            .map(|hunk| hunk.operation)
            .collect::<Vec<_>>(),
        [
            PatchOperation::InsertAfter,
            PatchOperation::DeleteBlock,
            PatchOperation::ReplaceScene
        ]
    );
    assert_eq!(chapters[1].hunks[1].operation, PatchOperation::InsertBefore);
    assert_eq!(chapters[0].hunks[2].before, previous_scene);
    assert!(staged.stage.issues.iter().any(|issue| matches!(
        issue,
        Issue::PartialCoverage {
            untouched_mentions: 1,
            mentions_in_edited_blocks: 2,
            ..
        }
    )));
    assert_eq!(project.chapter(1).unwrap().source(), FIRST);
    assert_eq!(project.chapter(2).unwrap().source(), SECOND);

    let project = Project::open(&fixture.root).unwrap();
    let checked = project.review_repairs(&staged.stage_sha256).unwrap();
    assert_eq!(checked.status, StageStatus::ValidatedWithOpenIssues);
    let committed = project
        .commit_repairs(&staged.stage_sha256, "Author", true)
        .unwrap();
    assert_eq!(
        fs::read(fixture.root.join("manuscript/first.md")).unwrap(),
        expected_first.as_bytes()
    );
    assert_eq!(
        fs::read(fixture.root.join("manuscript/second.md")).unwrap(),
        expected_second.as_bytes()
    );
    let current = project.chapter(1).unwrap();
    assert_eq!(current.revision().scenes[0].blocks[0].id, waiting.id);
    assert_eq!(current.revision().scenes[1].id, ending.id);
    assert_eq!(current.revision().scenes[1].blocks.len(), 2);
    assert_eq!(
        project.chapter(2).unwrap().revision().scenes[0].blocks[2].id,
        port.id
    );
    assert_eq!(project.load_snapshot(first.revision()).unwrap(), FIRST);
    assert_eq!(project.load_snapshot(second.revision()).unwrap(), SECOND);
    let reverted = project
        .revert_repairs(&staged.stage_sha256, &committed.receipt_sha256, "Author")
        .unwrap();
    assert_eq!(reverted.transaction.chapters.len(), 2);
    assert_eq!(project.chapter(1).unwrap().source(), FIRST);
    assert_eq!(project.chapter(2).unwrap().source(), SECOND);
    assert_ne!(
        project.chapter(1).unwrap().revision().id,
        first.revision().id
    );
    assert_eq!(
        project.load_snapshot(current.revision()).unwrap(),
        expected_first
    );
}

#[test]
fn refuses_conflicting_scene_repairs_and_reports_empty_insertions() {
    let fixture = Fixture::new();
    let first = fixture.project.chapter(1).unwrap();
    let scene = &first.revision().scenes[0];
    let anchor = &scene.blocks[0];
    let insert = |text: &str| {
        scene_patch(
            &first,
            scene.id,
            vec![PatchEdit::InsertBefore {
                block_id: anchor.id,
                expected_before_hash: anchor.sha256.clone(),
                text: text.into(),
            }],
        )
    };
    let overwrite = || {
        scene_patch(
            &first,
            scene.id,
            vec![PatchEdit::ReplaceScene {
                scene_id: scene.id,
                expected_before_hash: scene.sha256.clone(),
                text: scene
                    .byte_range
                    .slice(FIRST)
                    .unwrap()
                    .replace("Maëlle", "Nora"),
            }],
        )
    };
    for (patches, reason) in [
        (
            vec![overwrite(), insert("Avant.\r\n\r\n")],
            "overlaps another patch in that scene",
        ),
        (
            vec![insert("Avant.\r\n\r\n"), insert("Autre texte.\r\n\r\n")],
            "overlap at block",
        ),
    ] {
        let stage = fixture
            .project
            .stage_repairs(
                fixture.request(
                    patches
                        .into_iter()
                        .map(|patch| group("Conflicting edit", vec![patch]))
                        .collect(),
                ),
            )
            .unwrap();
        assert_eq!(stage.status, StageStatus::Blocked);
        assert!(stage.stage.issues.iter().any(|issue| matches!(issue,
            Issue::InvalidChapterPatch { reason: message, .. } if message.contains(reason))));
    }
    let no_effect = group("Empty insertion", vec![insert("")]);
    let id = no_effect.id;
    let actual_change = group(
        "Update the lamp",
        vec![fixture.patch(1, 1, 2, "vacille", "s’éteint")],
    );
    let stage = fixture
        .project
        .stage_repairs(fixture.request(vec![no_effect, actual_change]))
        .unwrap();
    assert_eq!(stage.status, StageStatus::Blocked);
    assert!(stage.stage.issues.iter().any(|issue| matches!(issue,
        Issue::GroupHasNoEffect { group } if *group == id)));
    assert_eq!(fixture.project.chapter(1).unwrap().source(), FIRST);
}
