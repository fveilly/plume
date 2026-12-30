use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{Editor, OpenAiPlan, PassageConnection, SpecialistTurn, StylistRequest};
use narrative_project::{Project, SceneLayoutEdit};
use serde_json::{Value, json};
use std::fs;

const SOURCE: &str = "\u{feff}La porte reste fermée.\r\n\r\n***\r\n\r\n🦊 Maëlle dit vite vite.\r\n\r\nPuis vite vite, sans lever les yeux.\r\n";

#[test]
fn desktop_stylist_reopens_findings_and_applies_only_the_explicitly_reviewed_range() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let chapter = editor.chapter(book.document).unwrap();
    let scene = &chapter.scenes[1];
    let report = editor
        .stylist(StylistRequest::Check {
            binding: chapter.binding.clone(),
            scene_id: Some(scene.id),
            selection_utf16: ByteRange::from(0..0),
        })
        .unwrap();
    assert_eq!(report["route"], "specialist-local-v1");
    assert_eq!(report["scene"]["scene_id"], json!(scene.id));
    assert_eq!(report["findings"].as_array().unwrap().len(), 2);
    let run = report["run_id"].clone();
    let first = &report["findings"][0];
    let later = &report["findings"][1];
    assert_eq!(first["finding"]["quote"], "vite vite");
    assert_ne!(first["source"]["byte_range"], later["source"]["byte_range"]);
    let kept = command(
        &editor,
        json!({"operation":"decide","run":run,"finding":first["id"],"disposition":"intentional"}),
    )
    .unwrap();
    let selected_range = scene.byte_range.slice(SOURCE).unwrap();
    let start = selected_range.replace("\r\n", "\n").find("Maëlle").unwrap();
    let visible = selected_range.replace("\r\n", "\n");
    let selection_start = visible[..start].encode_utf16().count();
    let selected_text = "Maëlle dit vite vite.";
    let selection_end = selection_start + selected_text.encode_utf16().count();
    let selection = editor
        .stylist(StylistRequest::Check {
            binding: chapter.binding,
            scene_id: Some(scene.id),
            selection_utf16: ByteRange::from(selection_start..selection_end),
        })
        .unwrap();
    assert_eq!(selection["findings"].as_array().unwrap().len(), 1);
    assert_eq!(selection["findings"][0]["source"], first["source"]);

    let reopened = Editor::open(&book.root).unwrap();
    let history = command(
        &reopened,
        json!({"operation":"list","document_id":book.document}),
    )
    .unwrap();
    assert_eq!(history.as_array().unwrap().len(), 2);
    let old = command(&reopened, json!({"operation":"show","run":run})).unwrap();
    assert_eq!(old["decisions"], json!([kept]));
    let draft = command(
        &reopened,
        json!({"operation":"preview_repair","run":run,"finding":later["id"],"replacement":"vite"}),
    )
    .unwrap();
    assert_eq!(
        draft["proposal"]["review"]["hunks"][0]["byte_range"],
        later["source"]["byte_range"]
    );
    assert_eq!(fs::read(book.manuscript()).unwrap(), SOURCE.as_bytes());
    let mut apply = json!({"operation":"apply_repair","run":run,"repair":draft["id"],"result":draft["proposal"]["review"]["result_sha256"],"accept":false});
    assert!(command(&reopened, apply.clone()).is_err());
    assert_eq!(fs::read(book.manuscript()).unwrap(), SOURCE.as_bytes());
    apply["accept"] = json!(true);
    let saved = command(&reopened, apply).unwrap();
    let expected = SOURCE.replace("Puis vite vite,", "Puis vite,");
    assert_eq!(saved["chapter"]["text"], expected);
    assert_eq!(fs::read(book.manuscript()).unwrap(), expected.as_bytes());
    let reviewed = command(&reopened, json!({"operation":"show","run":run})).unwrap();
    assert_eq!(reviewed["applied_repairs"], json!([draft["id"]]));
}

#[test]
fn desktop_stylist_rejects_repair_on_a_byte_identical_successor() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let chapter = editor.chapter(book.document).unwrap();
    let report = editor
        .stylist(StylistRequest::Check {
            binding: chapter.binding.clone(),
            scene_id: Some(chapter.scenes[1].id),
            selection_utf16: ByteRange::from(0..0),
        })
        .unwrap();
    let run = &report["run_id"];
    let finding = &report["findings"][0]["id"];
    let proposal =
        json!({"operation":"preview_repair","run":run,"finding":finding,"replacement":"vite"});
    let draft = command(&editor, proposal.clone()).unwrap();
    let project = Project::open(&book.root).unwrap();
    project
        .edit_scene_layout(
            1,
            chapter.binding.revision_id,
            SceneLayoutEdit::SplitBefore(chapter.scenes[1].blocks[1].id),
        )
        .unwrap();
    let next = editor.chapter(book.document).unwrap();
    assert_eq!(
        next.binding.revision_sha256,
        chapter.binding.revision_sha256
    );
    assert_ne!(next.binding.revision_id, chapter.binding.revision_id);
    assert!(command(&editor, proposal).is_err());
    assert!(command(&editor, json!({"operation":"apply_repair","run":run,"repair":draft["id"],"result":draft["proposal"]["review"]["result_sha256"],"accept":true})).is_err());
    assert_eq!(
        command(&editor, json!({"operation":"show","run":run})).unwrap()["current"],
        false
    );
    assert_eq!(fs::read(book.manuscript()).unwrap(), SOURCE.as_bytes());
}

#[test]
fn specialist_catalog_lists_builtins_and_keeps_project_overrides_explicit() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let builtins = editor.stylist(StylistRequest::Catalog).unwrap();
    let directory = book.root.join("specialists");
    fs::create_dir(&directory).unwrap();
    let mut definition: Value = serde_json::from_str(include_str!(
        "../../narrative-project/src/specialist/stylist.json"
    ))
    .unwrap();
    definition["name"] = json!("Dialogue editor");
    let override_bytes = serde_json::to_vec(&definition).unwrap();
    fs::write(directory.join("editorial.stylist.json"), &override_bytes).unwrap();
    definition["id"] = json!("project.dialogue");
    fs::write(
        directory.join("project.dialogue.json"),
        serde_json::to_vec(&definition).unwrap(),
    )
    .unwrap();
    fs::write(directory.join("project.broken.json"), b"{}").unwrap();
    let mut translator: Value = serde_json::from_str(include_str!(
        "../../narrative-project/src/specialist/translator.json"
    ))
    .unwrap();
    translator["name"] = json!("House translator");
    fs::write(
        directory.join("translation.translator.json"),
        serde_json::to_vec(&translator).unwrap(),
    )
    .unwrap();
    translator["id"] = json!("project.translator");
    fs::write(
        directory.join("project.translator.json"),
        serde_json::to_vec(&translator).unwrap(),
    )
    .unwrap();

    let catalog = editor.stylist(StylistRequest::Catalog).unwrap();
    assert_eq!(catalog["roles"].as_array().unwrap().len(), 6);
    assert_eq!(catalog["roles"][0], builtins["roles"][0]);
    assert_eq!(catalog["roles"][1]["name"], "Dialogue editor");
    assert_eq!(catalog["roles"][1]["project_local"], true);
    assert_eq!(
        catalog["roles"][1]["binding"]["sha256"],
        json!(ContentHash::of(&override_bytes))
    );
    assert_eq!(catalog["roles"][5]["binding"]["id"], "project.dialogue");
    // Translation passes have their own roles, which cannot read a manuscript.
    let passes = catalog["translation_roles"].as_array().unwrap();
    assert_eq!(passes.len(), 2);
    assert_eq!(passes[0]["name"], "House translator");
    assert_eq!(passes[0]["project_local"], true);
    assert_eq!(passes[1], builtins["translation_roles"][1]);
    assert_eq!(passes[1]["binding"]["id"], "translation.bilingual_reviewer");
    assert_eq!(
        catalog["unavailable"],
        json!(["project.broken", "project.translator"])
    );
}

#[tokio::test]
async fn desktop_specialists_bind_each_role_and_route_to_the_exact_saved_selection() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let catalog = editor.stylist(StylistRequest::Catalog).unwrap();
    let chapter = editor.chapter(book.document).unwrap();
    let selected = "Maëlle dit vite vite.";
    let scene = &chapter.scenes[1];
    let visible = scene
        .byte_range
        .slice(SOURCE)
        .unwrap()
        .replace("\r\n", "\n");
    let start = visible[..visible.find(selected).unwrap()]
        .encode_utf16()
        .count();
    let connection = PassageConnection::Simulation;
    let metered = PassageConnection::OpenAi(OpenAiPlan {
        model: "synthetic-model".into(),
        context_window: 8192,
        max_output_tokens: 3000,
        effort: None,
    });
    let project = Project::open(&book.root).unwrap();
    let roles = catalog["roles"].as_array().unwrap();
    assert_eq!(
        roles
            .iter()
            .map(|role| role["binding"]["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "editorial.literary_editor",
            "editorial.stylist",
            "editorial.character_specialist",
            "editorial.worldbuilding_specialist",
            "editorial.beta_reader"
        ]
    );
    for (index, role) in roles.iter().enumerate() {
        let payload = json!({
            "role": role["binding"], "binding": chapter.binding, "scene_id": scene.id,
            "selection_utf16": { "start": start, "end": start + selected.encode_utf16().count() },
            "question": if index % 2 == 0 { "Que penser du dialogue ?" } else { "" },
        });
        let turn: SpecialistTurn = serde_json::from_value(payload.clone()).unwrap();
        let preview =
            serde_json::to_value(editor.preview_specialist(&turn, &connection).unwrap()).unwrap();
        assert_eq!(preview["context"][0]["text"], selected);
        assert!(!preview.to_string().contains("porte reste fermée"));
        let run = serde_json::from_value(preview["run_id"].clone()).unwrap();
        let approval = serde_json::from_value(preview["approval"].clone()).unwrap();
        let mut changed = payload;
        changed["role"] = roles[(index + 1) % roles.len()]["binding"].clone();
        let changed_role: SpecialistTurn = serde_json::from_value(changed).unwrap();
        assert!(
            editor
                .run_specialist(&changed_role, &connection, run, &approval)
                .await
                .is_err()
        );
        assert!(
            editor
                .run_specialist(&turn, &metered, run, &approval)
                .await
                .is_err()
        );
        assert!(project.provider_attempt(run, 1).unwrap().is_none());
        let metered_preview =
            serde_json::to_value(editor.preview_specialist(&turn, &metered).unwrap()).unwrap();
        assert_eq!(metered_preview["route"]["billing_mode"], "metered_api");
        // The connection's own limit applies below the role's cap.
        assert_eq!(metered_preview["output_limit"], 3000);

        let report = editor
            .run_specialist(&turn, &connection, run, &approval)
            .await
            .unwrap();
        assert_eq!(json!(report.role), role["binding"]);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(
            report.findings[0].source.byte_range.slice(SOURCE),
            Some(selected)
        );
        let execution = report.execution.as_ref().unwrap();
        assert_eq!(execution.route["provider"], "mock");
        assert_eq!(
            project.provider_attempt(run, 1).unwrap().unwrap()["state"],
            "finished"
        );
        assert!(
            editor
                .run_specialist(&turn, &connection, run, &approval)
                .await
                .is_err()
        );

        let reopened = Editor::open(&book.root).unwrap();
        let restored = command(&reopened, json!({"operation":"show","run":report.run_id})).unwrap();
        assert_eq!(restored["role"], role["binding"]);
        assert_eq!(restored["findings"][0]["finding"]["quote"], selected);
    }
    assert_eq!(fs::read(book.manuscript()).unwrap(), SOURCE.as_bytes());
}

fn command(editor: &Editor, spec: Value) -> Result<Value, narrative_editor::Error> {
    editor.stylist(serde_json::from_value(spec).unwrap())
}

struct Book {
    _scratch: tempfile::TempDir,
    root: std::path::PathBuf,
    document: uuid::Uuid,
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("manuscript");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let file = scratch.path().join("dialogue.md");
        fs::write(&file, SOURCE).unwrap();
        project.import(&file).unwrap();
        let document = project.chapter(1).unwrap().chapter().document_id;
        Self {
            _scratch: scratch,
            root,
            document,
        }
    }

    fn manuscript(&self) -> std::path::PathBuf {
        self.root.join("manuscript/dialogue.md")
    }
}
