use narrative_core::ContentHash;
use narrative_editor::{Editor, Error, OpenAiPlan, Prepare, SceneBinding};
use narrative_project::Project;
use narrative_providers::{
    Attempt, AuthMode, BillingMode, MockProvider, OpenAiConfig, OpenAiResponseMetadata, Outcome,
    PauseReason, RateLimitWindow, SubscriptionPreview, Transport,
};
use narrative_workflows::{Begin, Completion, Model, ReviewOptions, Status};
use std::{fs, path::PathBuf};

const SOURCE: &str =
    "\u{feff}# Gare\r\n\r\nLes voyageur attendent.\r\n\r\nMaëlle garde la lettre.\n";

struct Fixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    editor: Editor,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Drafts");
        let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
        let files = [
            directory.path().join("Station.md"),
            directory.path().join("Au revoir.md"),
        ];
        fs::write(&files[0], SOURCE).unwrap();
        fs::write(&files[1], "La porte se ferme.\n").unwrap();
        editor.import(None, &files).unwrap();
        fs::write(root.join("STYLE.md"), "Gardez une voix simple.\n").unwrap();
        Self {
            _directory: directory,
            root,
            editor,
        }
    }
}

#[test]
fn desktop_watcher_publishes_settled_edits_and_rejects_a_stale_draft() {
    let fixture = Fixture::new();
    let editor = &fixture.editor;
    let id = editor.workspace().unwrap().chapters[0].document_id;
    let known = editor.watch_disk(None, Some(id)).unwrap();
    let before = editor.chapter(id).unwrap();
    let file = fixture.root.join("manuscript/Station.md");
    let external = SOURCE.replace("lettre", "clé de cuivre");
    fs::write(&file, &external).unwrap();
    let pending = editor.watch_disk(Some(known.generation), Some(id)).unwrap();
    assert!(pending.workspace.is_none());
    assert!(editor.save(&before.binding, "Unsaved draft\n").is_err());
    let changed = editor
        .watch_disk(Some(pending.generation), Some(id))
        .unwrap();
    let chapter = editor.chapter(id).unwrap();
    assert_eq!(
        changed.workspace.unwrap().chapters[0].revision_id,
        Some(chapter.binding.revision_id)
    );
    assert_eq!(chapter.text, external);
    assert_ne!(chapter.binding, before.binding);
    assert!(editor.save(&before.binding, "Unsaved draft\n").is_err());
    assert_eq!(fs::read(&file).unwrap(), external.as_bytes());
    let project = Project::open(&fixture.root).unwrap();
    let manifest = project.manifest().unwrap();
    assert_eq!(
        project
            .load_snapshot(&manifest.chapters[0].revisions[0])
            .unwrap(),
        SOURCE
    );

    let parked = fixture.root.join("station-backup.md");
    fs::rename(&file, &parked).unwrap();
    let remaining_id = editor.workspace().unwrap().chapters[0].document_id;
    let removed = editor
        .watch_disk(Some(changed.generation), Some(remaining_id))
        .unwrap();
    assert!(!removed.unavailable);
    let remaining = removed.workspace.unwrap().chapters;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].document_id, remaining_id);
    assert_ne!(remaining_id, id);
    let missing = editor
        .watch_disk(Some(removed.generation), Some(id))
        .unwrap();
    assert!(missing.unavailable);
    assert!(missing.workspace.is_none());
    assert!(matches!(editor.chapter(id), Err(Error::MissingChapterFile)));
    assert!(matches!(
        editor.save(&chapter.binding, "Unsaved draft\n"),
        Err(Error::MissingChapterFile)
    ));
    let scene = chapter.scenes[0].id;
    assert!(matches!(
        editor.save_scene(&chapter.binding, scene, "Unsaved scene\n"),
        Err(Error::MissingChapterFile)
    ));
    assert!(!file.exists());
    let stats = editor.manuscript_statistics(None, None).unwrap();
    assert_eq!(stats.chapter_count, 1);
    assert_eq!(stats.chapters[0].document_id, remaining_id);
    assert_eq!(
        project.manifest().unwrap().chapters[0].latest().unwrap().id,
        chapter.binding.revision_id
    );
    fs::rename(&parked, &file).unwrap();
    let restored = editor
        .watch_disk(Some(removed.generation), Some(id))
        .unwrap();
    assert!(!restored.unavailable);
    let restored_chapters = restored.workspace.unwrap().chapters;
    assert_eq!(restored_chapters.len(), 2);
    assert_eq!(restored_chapters[0].document_id, id);
    assert_eq!(editor.chapter(id).unwrap().binding, chapter.binding);

    let extra = "Voici un nouveau chapitre.\r\n";
    fs::write(fixture.root.join("manuscript/Arrivée.md"), extra).unwrap();
    assert!(
        editor
            .watch_disk(Some(restored.generation), Some(id))
            .unwrap()
            .workspace
            .is_none()
    );
    let appended = editor
        .watch_disk(Some(restored.generation), Some(id))
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(appended.chapters.len(), 3);
    assert_eq!(appended.chapters[2].file_name, "Arrivée.md");
    assert_eq!(
        editor
            .chapter(appended.chapters[2].document_id)
            .unwrap()
            .text,
        extra
    );
}

#[tokio::test]
async fn assisted_passage_revises_then_refines_only_its_exact_selection() {
    use narrative_editor::{PassageConnection, PassageTurn, RangeBuffer};
    use narrative_workflows::authoring::{self, Error as AuthoringError};
    use serde_json::{Value, from_value, json, to_value};
    use uuid::Uuid;

    let fixture = Fixture::new();
    let id = fixture.editor.workspace().unwrap().chapters[0].document_id;
    let chapter = fixture.editor.chapter(id).unwrap();
    let passage = "Maëlle garde la lettre.";
    let visible = chapter
        .text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let start = visible[..visible.find(passage).unwrap()]
        .encode_utf16()
        .count();
    let buffer_for = |chapter: &narrative_editor::ChapterView| -> RangeBuffer {
        from_value(json!({
            "saved": {"document_id": id, "revision_id": chapter.binding.revision_id, "sha256": chapter.binding.revision_sha256},
            "scene_id": null, "text": chapter.text,
        })).unwrap()
    };
    let pinned = fixture
        .editor
        .pin_range(
            &buffer_for(&chapter),
            narrative_core::ByteRange {
                start,
                end: start + passage.encode_utf16().count(),
            },
        )
        .unwrap();
    let connection = PassageConnection::Simulation;
    let view = fixture
        .editor
        .start_passage_revision(
            pinned.scope_sha256,
            "Mettre en majuscules".into(),
            &connection,
        )
        .unwrap();
    let turn = PassageTurn {
        id: view.session.id,
        instruction: "Mettre en majuscules".into(),
        refine: false,
        research: false,
        notes: Vec::new(),
        context: Default::default(),
    };
    let plan = |turn: &PassageTurn| -> (Uuid, ContentHash, Value) {
        let value = to_value(
            fixture
                .editor
                .preview_passage_revision(turn, &connection)
                .unwrap(),
        )
        .unwrap();
        (
            from_value(value["run_id"].clone()).unwrap(),
            from_value(value["approval"].clone()).unwrap(),
            value,
        )
    };
    let (run, approval, preview) = plan(&turn);
    assert_eq!(preview["passage"], passage);
    assert!(!preview.to_string().contains("Les voyageur"));
    let paid = PassageConnection::OpenAi(OpenAiPlan {
        model: "fixture-model".into(),
        context_window: 8192,
        max_output_tokens: 1024,
        effort: None,
    });
    assert!(matches!(
        fixture
            .editor
            .generate_passage_revision(&turn, &paid, run, &approval)
            .await,
        Err(Error::Authoring(AuthoringError::ApprovalRequired))
    ));
    let first = fixture
        .editor
        .generate_passage_revision(&turn, &connection, run, &approval)
        .await
        .unwrap();
    assert_eq!(
        first.candidates[0].diff.hunks[0].after,
        passage.to_uppercase()
    );
    assert_eq!(
        fs::read(fixture.root.join("manuscript/Station.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(
        fixture
            .editor
            .generate_passage_revision(&turn, &connection, run, &approval)
            .await
            .is_err()
    );

    // A new version starts from the manuscript again, not from the proposal.
    let afresh = PassageTurn {
        id: turn.id,
        instruction: "Mettre en majuscules".into(),
        refine: false,
        research: false,
        notes: Vec::new(),
        context: Default::default(),
    };
    let (run, approval, preview) = plan(&afresh);
    assert_eq!(preview["passage"], passage);
    assert!(preview.get("original").is_none());
    let again = fixture
        .editor
        .generate_passage_revision(&afresh, &connection, run, &approval)
        .await
        .unwrap();
    assert!(again.candidates[1].proposal.parents.is_empty());
    assert_eq!(
        again.session.active_candidate,
        Some(again.candidates[1].reference.clone())
    );

    let follow_up = PassageTurn {
        id: turn.id,
        instruction: "Mettre en minuscules".into(),
        refine: true,
        research: false,
        notes: Vec::new(),
        context: Default::default(),
    };
    let (run, approval, preview) = plan(&follow_up);
    assert_eq!(preview["passage"], passage.to_uppercase());
    assert_eq!(preview["original"], passage);
    let refined = fixture
        .editor
        .generate_passage_revision(&follow_up, &connection, run, &approval)
        .await
        .unwrap();
    let proposed = &refined.candidates[2];
    assert_eq!(
        proposed.proposal.parents,
        [again.candidates[1].reference.clone()]
    );
    assert_eq!(proposed.diff.hunks[0].before, passage);
    assert_eq!(proposed.diff.hunks[0].after, passage.to_lowercase());
    let project = Project::open(&fixture.root).unwrap();
    assert_eq!(project.passage_run_storage().ids().unwrap().len(), 3);
    authoring::reject(&project, turn.id, &first.candidates[0].reference.sha256).unwrap();
    assert_eq!(
        fs::read(fixture.root.join("manuscript/Station.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(
        authoring::apply(
            &project,
            turn.id,
            &proposed.reference.sha256,
            &ContentHash::of(b"wrong"),
            &buffer_for(&chapter)
        )
        .is_err()
    );
    authoring::apply(
        &project,
        turn.id,
        &proposed.reference.sha256,
        &proposed.diff.result_sha256,
        &buffer_for(&chapter),
    )
    .unwrap();
    let changed = fixture.editor.chapter(id).unwrap();
    assert_eq!(
        changed.text,
        SOURCE.replace(passage, &passage.to_lowercase())
    );
    assert_eq!(
        fs::read(fixture.root.join("manuscript/Au revoir.md")).unwrap(),
        b"La porte se ferme.\n"
    );
    authoring::undo(&project, turn.id, &buffer_for(&changed)).unwrap();
    assert_eq!(
        fixture.editor.chapter(id).unwrap().text.as_bytes(),
        SOURCE.as_bytes()
    );
    let history = to_value(
        Editor::open(&fixture.root)
            .unwrap()
            .ai_change_history()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(history.as_array().unwrap().len(), 2);
    assert_eq!(history[0]["kind"], "passage");
    assert_eq!(history[0]["undone"], true);
    assert_eq!(history[0]["groups"][0]["approved"], true);
    assert_eq!(history[1]["groups"][0]["approved"], false);
}

#[tokio::test]
async fn assisted_insertion_uses_same_scene_context_and_preserves_surrounding_bytes() {
    use narrative_core::ByteRange;
    use narrative_editor::{PassageConnection, PassageTurn, RangeBuffer};
    use narrative_workflows::authoring;
    use serde_json::{Value, from_value, json, to_value};
    use uuid::Uuid;

    let fixture = Fixture::new();
    let editor = &fixture.editor;
    let id = editor.workspace().unwrap().chapters[0].document_id;
    let saved = editor.chapter(id).unwrap();
    let source = format!("{SOURCE}\n***\n\nHors de la scène.\n");
    let chapter = editor.save(&saved.binding, &source).unwrap();
    let buffer_for = |chapter: &narrative_editor::ChapterView| -> RangeBuffer {
        from_value(json!({
            "saved": {"document_id": id, "revision_id": chapter.binding.revision_id, "sha256": chapter.binding.revision_sha256},
            "scene_id": null, "text": chapter.text,
        })).unwrap()
    };
    let caret = source
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .split_once(" garde la lettre.")
        .unwrap()
        .0
        .encode_utf16()
        .count();
    let buffer = buffer_for(&chapter);
    let pinned = editor
        .pin_range(
            &buffer,
            ByteRange {
                start: caret,
                end: caret,
            },
        )
        .unwrap();
    let connection = PassageConnection::Simulation;
    let session = editor
        .start_passage_insertion(
            pinned.scope_sha256,
            "Ajoute une transition".into(),
            &connection,
        )
        .unwrap();
    let mut turn = PassageTurn {
        id: session.session.id,
        instruction: "Ajoute une transition".into(),
        refine: false,
        research: false,
        notes: Vec::new(),
        context: Default::default(),
    };
    let preview = |turn: &PassageTurn| -> (Uuid, ContentHash, Value) {
        let value = to_value(editor.preview_passage_revision(turn, &connection).unwrap()).unwrap();
        (
            from_value(value["run_id"].clone()).unwrap(),
            from_value(value["approval"].clone()).unwrap(),
            value,
        )
    };
    let (run, approval, context) = preview(&turn);
    assert_eq!(context["passage"], "");
    assert!(
        context["insertion_context"]["before"]
            .as_str()
            .unwrap()
            .ends_with("Maëlle")
    );
    let after = context["insertion_context"]["after"].as_str().unwrap();
    assert!(after.starts_with(" garde la lettre."));
    assert!(!after.contains("Hors de la scène"));
    let first = editor
        .generate_passage_revision(&turn, &connection, run, &approval)
        .await
        .unwrap();
    assert_eq!(first.candidates[0].diff.hunks[0].before, "");
    turn.refine = true;
    turn.instruction = "Mettre en majuscules".into();
    let (run, approval, context) = preview(&turn);
    assert_eq!(context["passage"], " [simulation]");
    let refined = editor
        .generate_passage_revision(&turn, &connection, run, &approval)
        .await
        .unwrap();
    let next = &refined.candidates[1];
    let project = Project::open(&fixture.root).unwrap();
    authoring::apply(
        &project,
        turn.id,
        &next.reference.sha256,
        &next.diff.result_sha256,
        &buffer,
    )
    .unwrap();
    let edited = editor.chapter(id).unwrap();
    assert_eq!(
        edited.text,
        source.replacen("Maëlle garde", "Maëlle [SIMULATION] garde", 1)
    );
    authoring::undo(&project, turn.id, &buffer_for(&edited)).unwrap();
    assert_eq!(editor.chapter(id).unwrap().text, source);
}

#[test]
fn blank_chapter_can_be_written_reopened_and_revised_without_touching_other_chapters() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("Drafts");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let id = uuid::Uuid::new_v4();
    let blank = editor.create_blank_chapter(None, id, "La gare.md").unwrap();
    assert!(blank.text.is_empty());
    assert!(blank.layout_resolved);
    assert_eq!(blank.binding.revision_sha256, ContentHash::of(b""));
    assert!(
        editor
            .create_blank_chapter(None, uuid::Uuid::new_v4(), "LA GARE.md")
            .is_err()
    );
    assert!(
        editor
            .create_blank_chapter(None, uuid::Uuid::new_v4(), "../Outside.md")
            .is_err()
    );
    let saved = editor.save(&blank.binding, SOURCE).unwrap();
    let second = uuid::Uuid::new_v4();
    editor
        .create_blank_chapter(None, second, "La nuit.md")
        .unwrap();

    let editor = Editor::open(&root).unwrap();
    assert_eq!(
        editor
            .create_blank_chapter(None, id, "La gare.md")
            .unwrap()
            .binding,
        saved.binding
    );
    assert_eq!(
        editor
            .workspace()
            .unwrap()
            .chapters
            .iter()
            .map(|chapter| chapter.document_id)
            .collect::<Vec<_>>(),
        [id, second]
    );
    assert_eq!(editor.chapter(id).unwrap().text, SOURCE);

    let visible = SOURCE.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let passage = "Maëlle garde la lettre.";
    let offset = visible.find(passage).unwrap();
    let start = visible[..offset].encode_utf16().count();
    let buffer = |chapter: &narrative_editor::ChapterView| {
        serde_json::json!({
            "saved": {"document_id": id, "revision_id": chapter.binding.revision_id, "sha256": chapter.binding.revision_sha256},
            "scene_id": null, "text": chapter.text,
        })
    };
    let current = buffer(&saved);
    let pin = editor
        .pin_range(
            &serde_json::from_value(current.clone()).unwrap(),
            (start..start + passage.encode_utf16().count()).into(),
        )
        .unwrap();
    assert_eq!(pin.selected_text, passage);
    let call = |command| {
        editor
            .authoring(serde_json::from_value(command).unwrap())
            .unwrap()
    };
    let started = call(serde_json::json!({"operation": "start", "options": {
        "scope": pin.scope_sha256, "target_read_sha256": pin.scope_sha256, "instruction": "Revise this passage",
        "constraints": [], "references": [],
        "budget": {"input_cap": 6000, "context_window": 8192, "output_reserve": 1024},
    }}));
    let session = &started["session"]["id"];
    let turn = serde_json::json!({"mode": "manual", "instruction": null});
    let preview = call(serde_json::json!({"operation": "preview", "id": session, "turn": turn}));
    let replacement = "Maëlle cache la lettre.";
    let draft = call(
        serde_json::json!({"operation": "stage", "id": session, "turn": turn,
            "approval": preview["approval_sha256"], "replacement": replacement, "label": "Passage revision",
        }),
    );
    let candidate = &draft["candidates"][0];
    assert_eq!(candidate["diff"]["hunks"][0]["before"], passage);
    assert_eq!(candidate["diff"]["hunks"][0]["after"], replacement);
    assert_eq!(editor.chapter(id).unwrap().text, SOURCE);
    call(serde_json::json!({"operation": "apply", "id": session,
        "proposal": candidate["reference"]["sha256"], "result": candidate["diff"]["result_sha256"], "buffer": current,
    }));
    let applied = editor.chapter(id).unwrap();
    assert_eq!(applied.text, SOURCE.replace(passage, replacement));
    call(serde_json::json!({"operation": "undo", "id": session, "buffer": buffer(&applied)}));
    assert_eq!(editor.chapter(id).unwrap().text, SOURCE);
    assert!(editor.chapter(second).unwrap().text.is_empty());

    let project = Project::open(&root).unwrap();
    let original = &project.manifest().unwrap().chapters[0].revisions[0];
    assert_eq!(project.load_snapshot(original).unwrap(), "");
}

#[test]
fn reviewed_import_refuses_a_late_change_before_writing_any_chapter() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("Drafts");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let files = [
        directory.path().join("Second.md"),
        directory.path().join("First.md"),
    ];
    fs::write(&files[0], SOURCE).unwrap();
    fs::write(&files[1], "La porte se ferme.\n").unwrap();
    let initial = editor.preview_import(None, &files).unwrap();
    assert!(editor.workspace().unwrap().chapters.is_empty());
    fs::write(&files[1], "La porte reste ouverte.\n").unwrap();
    assert!(matches!(
        editor.import_reviewed(None, &files, &initial.preview_sha256),
        Err(Error::Project(narrative_project::Error::StaleImportPreview))
    ));
    assert_eq!(fs::read_dir(root.join("manuscript")).unwrap().count(), 0);
    assert_eq!(
        fs::read_dir(root.join(".narrative/snapshots"))
            .unwrap()
            .count(),
        0
    );

    let refreshed = editor.preview_import(None, &files).unwrap();
    let result = editor
        .import_reviewed(None, &files, &refreshed.preview_sha256)
        .unwrap();
    let names: Vec<_> = result
        .chapters
        .iter()
        .map(|chapter| chapter.file_name.as_str())
        .collect();
    assert_eq!(names, ["Second.md", "First.md"]);
    assert_eq!(
        editor.chapter(result.chapters[0].document_id).unwrap().text,
        SOURCE
    );
    assert_eq!(
        fs::read_to_string(&files[1]).unwrap(),
        "La porte reste ouverte.\n"
    );
}

#[test]
fn author_scene_creation_preserves_source_and_counts_prose_across_scopes() {
    let fixture = Fixture::new();
    let workspace = fixture.editor.workspace().unwrap();
    let before = fixture
        .editor
        .chapter(workspace.chapters[0].document_id)
        .unwrap();
    let baseline = fixture
        .editor
        .manuscript_statistics(None, Some(&before.binding))
        .unwrap();
    let original_scene = before.scenes[0].id;
    let markdown = "## Thé\n\nA **lantern**.";
    let proposal = fixture
        .editor
        .prepare_scene_creation(&before.binding, Some(original_scene), markdown)
        .unwrap();
    assert_eq!(
        fixture
            .editor
            .chapter(before.binding.document_id)
            .unwrap()
            .text,
        SOURCE
    );
    let result = fixture.editor.apply_scene_creation(&proposal).unwrap();
    assert_eq!(result.chapter.scenes[0].id, original_scene);
    assert_eq!(result.chapter.scenes[1].id, result.scene_id);
    assert!(result.chapter.text.starts_with(SOURCE));
    assert_eq!(
        fixture
            .editor
            .apply_scene_creation(&proposal)
            .unwrap()
            .chapter
            .binding,
        result.chapter.binding
    );
    assert!(
        fixture
            .editor
            .prepare_scene_creation(&before.binding, Some(original_scene), markdown)
            .is_err()
    );
    let statistics = fixture
        .editor
        .manuscript_statistics(None, Some(&result.chapter.binding))
        .unwrap();
    assert_eq!(statistics.chapter_count, 2);
    assert_eq!(statistics.chapters[0].text, result.chapter.statistics);
    assert_eq!(
        statistics.book.words,
        statistics
            .chapters
            .iter()
            .map(|chapter| chapter.text.words)
            .sum::<usize>()
    );
    let scene_counts = fixture
        .editor
        .chapter_scene_statistics(&result.chapter.binding)
        .unwrap();
    assert_eq!(scene_counts[1].id, result.scene_id);
    assert_eq!(scene_counts[1].text, statistics.scenes[1].text);
    assert!(
        fixture
            .editor
            .chapter_scene_statistics(&before.binding)
            .is_err()
    );
    assert_eq!(
        statistics.scenes[1].text,
        narrative_editor::TextStatistics {
            words: 3,
            characters: 13
        }
    );
    assert_eq!(statistics.book.words, baseline.book.words + 3);
    assert_eq!(
        statistics.chapter.unwrap().characters,
        baseline.chapter.unwrap().characters + 13
    );
    assert_eq!(
        narrative_editor::text_statistics("Thé 👩‍👧‍👧"),
        narrative_editor::TextStatistics {
            words: 1,
            characters: 5
        }
    );
}

#[test]
fn a_chapter_moves_among_those_the_author_sees() {
    let fixture = Fixture::new();
    let editor = &fixture.editor;
    for name in ["Trois.md", "Quatre.md"] {
        editor
            .create_blank_chapter(None, uuid::Uuid::new_v4(), name)
            .unwrap();
    }
    let names = |workspace: &narrative_editor::Workspace| -> Vec<String> {
        let chapters = workspace.chapters.iter();
        chapters.map(|it| it.file_name.clone()).collect()
    };
    let before = editor.workspace().unwrap();
    let [first, second, third, fourth] = names(&before).try_into().unwrap();
    let ids: Vec<_> = before.chapters.iter().map(|it| it.document_id).collect();
    // A chapter whose file is missing is hidden, and keeps its place.
    fs::remove_file(fixture.root.join("manuscript").join(&second)).unwrap();
    let moved = editor.move_chapter(ids[3], Some(ids[2])).unwrap();
    assert_eq!(names(&moved), [&*first, &*fourth, &*third]);
    let moved = editor.move_chapter(ids[0], None).unwrap();
    assert_eq!(names(&moved), [&*fourth, &*third, &*first]);
    assert!(
        editor
            .move_chapter(ids[0], Some(uuid::Uuid::nil()))
            .is_err()
    );
    assert_eq!(names(&editor.workspace().unwrap()), names(&moved));
}

#[test]
fn saved_chapter_uses_stable_identity_and_preserves_exact_history() {
    let fixture = Fixture::new();
    let workspace = fixture.editor.workspace().unwrap();
    let id = workspace.chapters[0].document_id;
    let chapter = fixture.editor.chapter(id).unwrap();
    let project = Project::open(&fixture.root).unwrap();
    let original = project.chapter(1).unwrap();
    project.move_chapter(id, 2).unwrap();
    let edited = SOURCE.replace("attendent", "patientent");
    let saved = fixture.editor.save(&chapter.binding, &edited).unwrap();
    assert_eq!(saved.text, edited);
    assert_ne!(saved.binding.revision_id, chapter.binding.revision_id);
    assert_eq!(project.load_snapshot(original.revision()).unwrap(), SOURCE);
    assert_eq!(
        fs::read_to_string(fixture.root.join("manuscript/Au revoir.md")).unwrap(),
        "La porte se ferme.\n"
    );
    let mut wrong = saved.binding.clone();
    wrong.revision_sha256 = ContentHash::of(b"different bytes");
    assert!(fixture.editor.save(&wrong, "Incorrect binding.").is_err());
    assert!(fixture.editor.save(&chapter.binding, "Old draft.").is_err());
    assert_eq!(
        Editor::open(&fixture.root)
            .unwrap()
            .chapter(id)
            .unwrap()
            .text,
        edited
    );
}

#[test]
fn scene_save_preserves_the_surrounding_chapter_and_rejects_boundary_changes() {
    let fixture = Fixture::new();
    let id = fixture.editor.workspace().unwrap().chapters[0].document_id;
    let initial = fixture.editor.chapter(id).unwrap();
    let source = "\u{feff}# Gare\r\n\r\nLe quai est prêt.\r\n\r\n***\r\n\r\nMaëlle garde la lettre.\r\n\r\n***\n\nLa nuit tombe.\n";
    let chapter = fixture.editor.save(&initial.binding, source).unwrap();
    let [first, selected, last] = chapter.scenes.as_slice() else {
        panic!("expected three scenes");
    };
    let project = Project::open(&fixture.root).unwrap();
    let before = project.chapter(1).unwrap();
    let original_scene = selected.byte_range.slice(source).unwrap();
    let edited_scene = original_scene.replace("la lettre", "la lettre cachetée");

    assert!(matches!(
        fixture
            .editor
            .save_scene(&chapter.binding, selected.id, original_scene.trim_end()),
        Err(Error::Project(narrative_project::Error::Patch(
            narrative_project::PatchError::ChangesStructure
        )))
    ));
    assert_eq!(fixture.editor.chapter(id).unwrap().binding, chapter.binding);
    assert_eq!(
        fixture
            .editor
            .save_scene(&chapter.binding, selected.id, original_scene)
            .unwrap()
            .binding,
        chapter.binding
    );

    let revised = fixture
        .editor
        .save_scene(&chapter.binding, selected.id, &edited_scene)
        .unwrap();
    assert_eq!(revised.scenes[0].id, first.id);
    assert_eq!(revised.scenes[1].id, selected.id);
    assert_eq!(revised.scenes[2].id, last.id);
    assert_eq!(
        revised.scenes[0].byte_range.slice(&revised.text),
        first.byte_range.slice(source)
    );
    assert_eq!(
        revised.scenes[2].byte_range.slice(&revised.text),
        last.byte_range.slice(source)
    );
    assert_eq!(
        revised.text,
        format!(
            "{}{}{}",
            &source[..selected.byte_range.start],
            edited_scene,
            &source[selected.byte_range.end..]
        )
    );
    assert_eq!(project.load_snapshot(before.revision()).unwrap(), source);
    assert!(
        project
            .chapter(1)
            .unwrap()
            .revision()
            .applied_patch_id
            .is_none()
    );

    assert!(
        fixture
            .editor
            .save_scene(&chapter.binding, selected.id, original_scene)
            .is_err()
    );
    project
        .set_passage_lock(1, revised.scenes[1].blocks[0].id, true)
        .unwrap();
    assert!(matches!(
        fixture
            .editor
            .save_scene(&revised.binding, selected.id, original_scene),
        Err(Error::Project(narrative_project::Error::Patch(
            narrative_project::PatchError::Locked(_)
        )))
    ));
    assert_eq!(
        Editor::open(&fixture.root)
            .unwrap()
            .chapter(id)
            .unwrap()
            .text,
        revised.text
    );
}

#[test]
fn workbench_reopens_context_and_proposals_and_tracks_explicit_acceptance() {
    let fixture = Fixture::new();
    let chapter = fixture
        .editor
        .chapter(fixture.editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    let original = &chapter.binding;
    let request = Prepare {
        selection: SceneBinding {
            document_id: original.document_id,
            revision_id: original.revision_id,
            revision_sha256: original.revision_sha256.clone(),
            scene_id: chapter.scenes[0].id,
        },
        task: "proofread".into(),
        blocks: vec![chapter.scenes[0].blocks[1].id],
        input_cap: 6000,
        openai: None,
        local: None,
    };
    let prepared = fixture.editor.prepare(&request, None).unwrap();
    let id = prepared.inspection.workflow.id;
    assert_eq!(prepared.inspection.workflow.status, Status::Pending);
    let project = Project::open(&fixture.root).unwrap();
    let Begin::Started(execution) =
        narrative_workflows::begin(&project, id, &MockProvider, None).unwrap()
    else {
        panic!("expected a pending review");
    };
    let response = serde_json::json!({"replacements":[{"selection_index":1,"text":"Les voyageurs attendent.\r\n"}]}).to_string();
    let run = uuid::Uuid::new_v4();
    execution
        .finish(
            &project,
            &MockProvider,
            Completion::Response(&response),
            Some(run),
        )
        .unwrap();
    project
        .record_provider_attempt(
            run,
            1,
            &serde_json::json!({"attempt": 1, "result": {"usage": {"input_tokens": 9}}}),
            true,
        )
        .unwrap();

    let reopened = Editor::open(&fixture.root).unwrap();
    assert_eq!(
        reopened.workflows(original.document_id).unwrap()[0].status,
        Status::NeedsReview
    );
    assert_eq!(
        reopened.workflows(original.document_id).unwrap()[0].applied_revision,
        None
    );
    let view = reopened.inspect(id).unwrap();
    assert_eq!(view.usage[0]["result"]["usage"]["input_tokens"], 9);
    assert!(view.patch_applicable);
    assert_eq!(reopened.chapter(original.document_id).unwrap().text, SOURCE);
    let patch = view.inspection.patch.unwrap();
    assert_eq!(patch.hunks[0].before, "Les voyageur attendent.\r\n");
    assert!(matches!(
        reopened.accept_patch(id, &patch.patch_id, &ContentHash::of(b"wrong diff")),
        Err(Error::ChangedPatch)
    ));
    let accepted = reopened
        .accept_patch(id, &patch.patch_id, &patch.result_sha256)
        .unwrap();
    assert_eq!(accepted.text, SOURCE.replace("voyageur", "voyageurs"));
    let again = Editor::open(&fixture.root).unwrap();
    let inspected = again.inspect(id).unwrap();
    assert_eq!(
        inspected.applied_revision,
        Some(accepted.binding.revision_id)
    );
    assert_eq!(
        again.workflows(original.document_id).unwrap()[0].applied_revision,
        inspected.applied_revision
    );
    assert!(!inspected.patch_applicable);
    assert!(matches!(
        again.prepare(&request, None),
        Err(Error::ChangedChapter)
    ));
    assert_eq!(
        again
            .accept_patch(id, &patch.patch_id, &patch.result_sha256)
            .unwrap()
            .binding,
        accepted.binding
    );
}

#[tokio::test]
async fn desktop_reopens_provider_reported_limits_from_a_paused_attempt() {
    let fixture = Fixture::new();
    let project = Project::open(&fixture.root).unwrap();
    let chapter = fixture
        .editor
        .chapter(fixture.editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    let prepared = fixture
        .editor
        .prepare(
            &Prepare {
                selection: SceneBinding {
                    document_id: chapter.binding.document_id,
                    revision_id: chapter.binding.revision_id,
                    revision_sha256: chapter.binding.revision_sha256.clone(),
                    scene_id: chapter.scenes[0].id,
                },
                task: "literary_review".into(),
                blocks: vec![],
                input_cap: 6000,
                openai: Some(OpenAiPlan {
                    model: "fixture-model".into(),
                    context_window: 8192,
                    max_output_tokens: 512,
                    effort: None,
                }),
                local: None,
            },
            None,
        )
        .unwrap();
    assert!(prepared.usage.is_empty());
    let record = prepared.inspection.workflow;
    let config = OpenAiConfig::new("fixture-model".into(), 8192, 512).unwrap();
    assert!(matches!(
        narrative_workflows::begin(&project, record.id, &config, None),
        Err(narrative_workflows::Error::ApprovalRequired)
    ));
    let Begin::Started(execution) =
        narrative_workflows::begin(&project, record.id, &config, Some(&record.plan_sha256))
            .unwrap()
    else {
        panic!("expected an approved workflow");
    };
    let (run_id, attempt) = execution
        .dispatch(
            &project,
            |_| async {
                let mut attempt = Attempt::new(Outcome::HttpError);
                attempt.metadata.http_status = Some(429);
                attempt.metadata.pause_reason = Some(PauseReason::RateLimited);
                attempt.metadata.openai_response = Some(OpenAiResponseMetadata {
                    organization: Some("org-fixture".into()),
                    requests: Some(RateLimitWindow {
                        limit: Some(60),
                        remaining: Some(0),
                        reset_after: Some("1s".into()),
                    }),
                    ..OpenAiResponseMetadata::default()
                });
                attempt
            },
            std::future::pending(),
        )
        .await
        .unwrap();
    execution
        .finish(&project, &config, Completion::from(&attempt), Some(run_id))
        .unwrap();

    let reopened = Editor::open(&fixture.root)
        .unwrap()
        .inspect(record.id)
        .unwrap();
    assert_eq!(reopened.inspection.workflow.status, Status::Paused);
    assert_eq!(reopened.usage.len(), 1);
    let receipt = &reopened.usage[0];
    assert_eq!(receipt["provider"], "openai_responses");
    assert_eq!(receipt["billing_mode"], "metered_api");
    assert_eq!(
        receipt["result"]["openai_response"],
        serde_json::json!({
            "organization": "org-fixture",
            "requests": { "limit": 60, "remaining": 0, "reset_after": "1s" },
            "tokens": null,
            "project_tokens": null,
        })
    );
    assert_eq!(project.chapter(1).unwrap().source(), SOURCE);
}

#[tokio::test]
async fn desktop_previews_local_inference_and_requires_its_saved_approval() {
    let fixture = Fixture::new();
    let workspace = fixture.editor.workspace().unwrap();
    let chapter = fixture
        .editor
        .chapter(workspace.chapters[0].document_id)
        .unwrap();
    let mut request: Prepare = serde_json::from_value(serde_json::json!({
        "selection": {
            "document_id": chapter.binding.document_id,
            "revision_id": chapter.binding.revision_id,
            "revision_sha256": chapter.binding.revision_sha256,
            "scene_id": chapter.scenes[0].id,
        },
        "task": "literary_review",
        "blocks": [],
        "input_cap": 6000,
        "local": { "endpoint": "http://127.0.0.1:8080", "model": "fixture", "context_window": 4096, "max_output_tokens": 512 },
    })).unwrap();
    let view = fixture.editor.prepare(&request, None).unwrap().inspection;
    assert_eq!(view.route.provider, Transport::LlamaCpp);
    assert_eq!(view.route.billing_mode, BillingMode::Local);
    assert_eq!(view.route.auth_mode, AuthMode::None);
    assert_eq!(view.route.connection, "http://127.0.0.1:8080/");
    assert_eq!(view.plan.options.input_cap, 3456);
    let id = view.workflow.id;
    let reopened = Editor::open(&fixture.root).unwrap();
    assert_eq!(reopened.inspect(id).unwrap().inspection.plan, view.plan);
    assert!(matches!(reopened.run_mock(id), Err(Error::RemoteRun)));
    assert!(matches!(
        reopened.run_remote(id, &view.plan.context_sha256).await,
        Err(Error::Workflow(
            narrative_workflows::Error::ApprovalRequired
        ))
    ));
    assert_eq!(
        reopened.inspect(id).unwrap().inspection.workflow.status,
        Status::Pending
    );
    assert!(!fixture.root.join(".narrative/usage").exists());

    request.local.as_mut().unwrap().endpoint = "http://192.0.2.1:8080".into();
    assert!(matches!(
        reopened.prepare(&request, None),
        Err(Error::LocalProvider(
            narrative_providers::LocalError::Endpoint
        ))
    ));
    request.openai = Some(OpenAiPlan {
        model: "fixture".into(),
        context_window: 4096,
        max_output_tokens: 512,
        effort: None,
    });
    assert!(matches!(
        reopened.prepare(&request, None),
        Err(Error::MultipleConnections)
    ));
}

#[tokio::test]
async fn desktop_metered_recovery_archives_the_checkpoint_before_separate_approval() {
    let fixture = Fixture::new();
    let project = Project::open(&fixture.root).unwrap();
    let connection_id = uuid::Uuid::new_v4();
    let preview = SubscriptionPreview {
        model: "fixture-subscription",
        connection: &connection_id.to_string(),
    };
    let planned = narrative_workflows::prepare_review(
        &project,
        1,
        1,
        ReviewOptions {
            input_cap: 6000,
            pins: vec![],
            excludes: vec![],
            query: None,
        },
        Model::Subscription {
            connection_id,
            model: preview.model.into(),
        },
        &preview,
    )
    .unwrap();
    let id = planned.workflow.id;
    let Begin::Finished(paused) = narrative_workflows::begin_with_pause(
        &project,
        id,
        &preview,
        None,
        Some(PauseReason::AllowanceExhausted),
    )
    .unwrap() else {
        panic!("the subscription restriction must pause the run")
    };
    let reopened = Editor::open(&fixture.root).unwrap();
    let current = reopened.inspect(id).unwrap().inspection;
    assert_eq!(current.workflow, paused);
    assert_eq!(
        current.route.billing_mode,
        BillingMode::SubscriptionAllowance
    );

    let recovered = reopened
        .prepare_metered_recovery(
            id,
            &OpenAiPlan {
                model: "fixture-metered".into(),
                context_window: 8192,
                max_output_tokens: 512,
                effort: None,
            },
        )
        .unwrap()
        .inspection;
    assert_eq!(recovered.workflow.status, Status::Pending);
    assert_eq!(recovered.previous_checkpoint, Some(paused));
    assert_eq!(recovered.plan.selection, planned.plan.selection);
    assert_eq!(recovered.route.billing_mode, BillingMode::MeteredApi);
    assert!(matches!(
        reopened.run_remote(id, &planned.workflow.plan_sha256).await,
        Err(Error::Workflow(
            narrative_workflows::Error::ApprovalRequired
        ))
    ));
    assert!(!fixture.root.join(".narrative/usage").exists());
    assert_eq!(
        fs::read_to_string(fixture.root.join("manuscript/Station.md")).unwrap(),
        SOURCE
    );
}
#[test]
fn desktop_renames_keep_revision_identity_and_refuse_stale_names() {
    let fixture = Fixture::new();
    let id = fixture.editor.workspace().unwrap().chapters[0].document_id;
    let chapter = fixture.editor.chapter(id).unwrap();
    let scene = chapter.scenes[0].id;
    let renamed = fixture
        .editor
        .rename_chapter(&chapter.binding, &chapter.file_name, "La gare.md")
        .unwrap();
    assert_eq!(renamed.binding, chapter.binding);
    assert_eq!(renamed.file_name, "La gare.md");
    assert_eq!(
        fs::read(fixture.root.join("manuscript/La gare.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert!(!fixture.root.join("manuscript/Station.md").exists());
    assert!(
        fixture
            .editor
            .rename_chapter(&chapter.binding, &chapter.file_name, "Other.md")
            .is_err()
    );
    assert!(
        fixture
            .editor
            .rename_chapter(&chapter.binding, &renamed.file_name, "../Other.md")
            .is_err()
    );

    let named = fixture
        .editor
        .rename_scene(&renamed.binding, scene, None, Some("Sur le quai".into()))
        .unwrap();
    assert_eq!(named.binding, chapter.binding);
    assert_eq!(named.text, chapter.text);
    assert_eq!(named.scenes[0].title.as_deref(), Some("Sur le quai"));
    assert!(
        fixture
            .editor
            .rename_scene(&renamed.binding, scene, None, Some("Stale dialog".into()))
            .is_err()
    );
    let reopened = Editor::open(&fixture.root).unwrap();
    assert_eq!(
        reopened.chapter(id).unwrap().scenes[0].title.as_deref(),
        Some("Sur le quai")
    );
    let cleared = reopened
        .rename_scene(&renamed.binding, scene, Some("Sur le quai"), None)
        .unwrap();
    assert!(cleared.scenes[0].title.is_none());
    assert_eq!(cleared.binding, chapter.binding);
}

#[test]
fn desktop_preview_renders_the_draft_safely_without_writing_a_revision() {
    let fixture = Fixture::new();
    let chapter = fixture
        .editor
        .chapter(fixture.editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    fs::write(
        fixture.root.join("manuscript/carte du quai.png"),
        b"\x89PNG\r\n\x1a\n",
    )
    .unwrap();
    fs::write(
        fixture.root.parent().unwrap().join("escape.png"),
        b"\x89PNG\r\n\x1a\n",
    )
    .unwrap();
    let markdown = "# Heading\n\n**bold** and ~~strike~~\n\n- [x] A task\n\n| A | B |\n| - | - |\n| one | two |\n\n[valid](https://example.invalid) [bad](javascript:alert%281%29)\n\n![Map](carte%20du%20quai.png) ![Remote](https://example.invalid/image.png) ![Outside](../../escape.png)\n\n<script>alert(1)</script>";
    let html = fixture.editor.markdown_preview(None, markdown).unwrap();
    assert!(html.contains("<h1>Heading</h1>"));
    assert!(html.contains("<strong>bold</strong>"));
    assert!(html.contains("<del>strike</del>"));
    assert!(html.contains("<table>"));
    assert!(html.contains("type=\"checkbox\""));
    assert!(html.contains("href=\"https://example.invalid\""));
    assert!(!html.contains("href=\"javascript:"));
    assert_eq!(html.matches("src=\"data:image/png;base64,").count(), 1);
    assert!(!html.contains("src=\"https:"));
    assert!(!html.contains("<script>"));
    let multilingual = "\u{feff}# Écume 🚢\n\nDeuxième paragraphe\n\n<!--plume-preview:999-->";
    let preview = fixture.editor.markdown_preview(None, multilingual).unwrap();
    let paragraph = multilingual.find("Deuxième").unwrap();
    assert!(preview.contains("<!--plume-preview:3-->"));
    assert!(preview.contains(&format!("<!--plume-preview:{paragraph}-->")));
    assert!(!preview.contains("<!--plume-preview:999-->"));
    assert_eq!(
        fixture
            .editor
            .chapter(chapter.binding.document_id)
            .unwrap()
            .binding,
        chapter.binding
    );
}

#[tokio::test]
async fn a_passage_revision_may_consult_the_book_within_its_approved_plan() {
    use narrative_editor::{PassageConnection, PassageTurn, RangeBuffer};
    use serde_json::{Value, from_value, json, to_value};
    use uuid::Uuid;

    let fixture = Fixture::new();
    let id = fixture.editor.workspace().unwrap().chapters[0].document_id;
    let chapter = fixture.editor.chapter(id).unwrap();
    let passage = "Maëlle garde la lettre.";
    let visible = chapter
        .text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let start = visible[..visible.find(passage).unwrap()]
        .encode_utf16()
        .count();
    let buffer: RangeBuffer = from_value(json!({
        "saved": {"document_id": id, "revision_id": chapter.binding.revision_id, "sha256": chapter.binding.revision_sha256},
        "scene_id": null, "text": chapter.text,
    }))
    .unwrap();
    let pinned = fixture
        .editor
        .pin_range(
            &buffer,
            narrative_core::ByteRange {
                start,
                end: start + passage.encode_utf16().count(),
            },
        )
        .unwrap();
    let connection = PassageConnection::Simulation;
    let view = fixture
        .editor
        .start_passage_revision(
            pinned.scope_sha256,
            "Mettre en majuscules".into(),
            &connection,
        )
        .unwrap();
    let mut turn = PassageTurn {
        id: view.session.id,
        instruction: "Mettre en majuscules".into(),
        refine: false,
        research: false,
        notes: Vec::new(),
        context: Default::default(),
    };
    let preview = |turn: &PassageTurn| -> Value {
        to_value(
            fixture
                .editor
                .preview_passage_revision(turn, &connection)
                .unwrap(),
        )
        .unwrap()
    };
    assert!(preview(&turn).get("research").is_none());
    turn.research = true;
    let plan = preview(&turn);
    assert_eq!(plan["research"]["rounds"], 6);
    let run: Uuid = from_value(plan["run_id"].clone()).unwrap();
    let approval: ContentHash = from_value(plan["approval"].clone()).unwrap();
    // The ceiling is part of what the author approves.
    turn.research = false;
    assert!(
        fixture
            .editor
            .generate_passage_revision(&turn, &connection, run, &approval)
            .await
            .is_err()
    );
    turn.research = true;
    let staged = fixture
        .editor
        .generate_passage_revision(&turn, &connection, run, &approval)
        .await
        .unwrap();
    assert_eq!(
        staged.candidates[0].diff.hunks[0].after,
        passage.to_uppercase()
    );
    let project = Project::open(&fixture.root).unwrap();
    let lookup = project.provider_attempt(run, 1).unwrap().unwrap();
    assert_eq!(lookup["result"]["tool_calls"][0]["name"], "list_chapters");
    let answer = project.provider_attempt(run, 2).unwrap().unwrap();
    assert_eq!(answer["state"], "finished");
    assert!(answer["result"].get("tool_calls").is_none());
    assert!(project.provider_attempt(run, 3).unwrap().is_none());
    assert_eq!(
        fs::read(fixture.root.join("manuscript/Station.md")).unwrap(),
        SOURCE.as_bytes()
    );
}
