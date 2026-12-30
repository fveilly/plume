use narrative_editor::{
    Editor, EditorialTurn, OpenAiPlan, PassageConnection, RewriteRef, RewriteTurn,
};
use narrative_project::Project;
use serde_json::{Value, json};
use std::fs;
use uuid::Uuid;

const SOURCE: &str = "\u{feff}# Le guichet\r\n\r\nMaëlle attend attend devant la porte. 🦊\r\n\r\nLe vent tourne.\r\n";

fn project(root: &std::path::Path) -> (Editor, Uuid) {
    let project = Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let path = root.join("source.md");
    fs::write(&path, SOURCE).unwrap();
    project.import(&path).unwrap();
    let id = project.chapter(1).unwrap().chapter().document_id;
    (Editor::open(root).unwrap(), id)
}

fn command(editor: &Editor, value: Value) -> Result<Value, narrative_editor::Error> {
    editor.assistant(serde_json::from_value(value).unwrap())
}

#[tokio::test]
async fn interpretation_uses_scope_metadata_without_manuscript_text() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("interpretation"));
    let turn = serde_json::from_value(json!({
        "kind": "interpret", "binding": editor.chapter(document).unwrap().binding,
        "scope": {"kind": "chapter"}, "instruction": "J’aimerais quelque chose de plus calme ensuite.",
    })).unwrap();
    let connection = PassageConnection::Simulation;
    let plan =
        serde_json::to_value(editor.preview_editorial_review(&turn, &connection).unwrap()).unwrap();
    let context = plan["context"].as_array().unwrap();
    assert_eq!(context.len(), 2);
    assert!(
        !context
            .iter()
            .any(|entry| entry["text"].as_str().unwrap().contains("Maëlle"))
    );
    let result = editor
        .run_editorial_review(
            &turn,
            &connection,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(result["action"]["kind"], "clarify");
    assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
}

#[test]
fn interpretation_names_the_scene_at_the_cursor_without_its_text() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("cursor"));
    let chapter = editor.chapter(document).unwrap();
    let context = |cursor: Value| {
        let mut turn = json!({
            "kind": "interpret", "binding": chapter.binding, "scope": {"kind": "chapter"},
            "instruction": "améliore la scène",
        });
        if !cursor.is_null() {
            turn["cursor_scene"] = cursor;
        }
        let plan = editor
            .preview_editorial_review(
                &serde_json::from_value(turn).unwrap(),
                &PassageConnection::Simulation,
            )
            .unwrap();
        serde_json::to_value(plan).unwrap()["context"].to_string()
    };
    let placed = context(json!(chapter.scenes[0].id));
    assert!(placed.contains("Open scene number: none. Scene at the cursor: 1."));
    assert!(!placed.contains("Maëlle"));
    for cursor in [Value::Null, json!(Uuid::new_v4())] {
        assert!(context(cursor).contains("Scene at the cursor: none."));
    }
    assert!(!context(Value::Null).contains("Scene names"));
}

#[test]
fn interpretation_knows_the_names_of_the_scenes() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("names"));
    let chapter = editor.chapter(document).unwrap();
    let text = "# Le guichet\n\nMaëlle attend.\n\n***\n\n## Le départ\n\nLe train part.\n\n***\n\nPlus rien.\n";
    let chapter = editor.save(&chapter.binding, text).unwrap();
    let chapter = editor
        .rename_scene(
            &chapter.binding,
            chapter.scenes[2].id,
            None,
            Some("Le quai \"vide\"".into()),
        )
        .unwrap();
    let turn = serde_json::from_value(json!({
        "kind": "interpret", "binding": chapter.binding, "scope": {"kind": "chapter"},
        "instruction": "améliore la scène",
    }))
    .unwrap();
    let plan = editor
        .preview_editorial_review(&turn, &PassageConnection::Simulation)
        .unwrap();
    let plan = serde_json::to_value(plan).unwrap();
    let scopes = plan["context"][0]["text"].as_str().unwrap();
    assert!(
        scopes.ends_with(
            r#"Scene names by number, as data: {"2":"Le départ","3":"Le quai \"vide\""}."#
        ),
        "{scopes}"
    );
    assert!(scopes.contains(r#"Name of the open chapter, as data: "Source"."#));
    assert!(!plan["context"].to_string().contains("Maëlle"));
}

#[tokio::test]
async fn an_answer_is_interpreted_with_the_request_and_the_question_before_it() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("answer"));
    let binding = editor.chapter(document).unwrap().binding;
    let connection = PassageConnection::Simulation;
    let turn = |prior: Value| {
        serde_json::from_value::<EditorialTurn>(json!({
            "kind": "interpret", "binding": binding, "scope": {"kind": "chapter"},
            "instruction": "sélection uniquement", "prior": prior,
        }))
        .unwrap()
    };
    let asked = turn(json!({"request": "change maelle par lucie", "question": "Où ?"}));
    let plan = serde_json::to_value(
        editor
            .preview_editorial_review(&asked, &connection)
            .unwrap(),
    )
    .unwrap();
    let context = plan["context"].as_array().unwrap();
    assert_eq!(context.len(), 4);
    let earlier: Value = serde_json::from_str(context[2]["text"].as_str().unwrap()).unwrap();
    assert_eq!(earlier["earlier_request"], "change maelle par lucie");
    assert_eq!(earlier["your_question"], "Où ?");
    assert_eq!(context[3]["text"], "sélection uniquement");
    let result = editor
        .run_editorial_review(
            &asked,
            &connection,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(result["answers"], true);
    for prior in [
        json!({"request": " ", "question": "Où ?"}),
        json!({"request": "change maelle par lucie", "question": "Où\n?"}),
    ] {
        assert!(
            editor
                .preview_editorial_review(&turn(prior), &connection)
                .is_err()
        );
    }

    // The conversation keeps the whole request with the action.
    let id = command(&editor, json!({"operation": "new"})).unwrap()["id"].clone();
    let append = |request: &str| {
        command(
            &editor,
            json!({"operation": "append", "id": id, "turn": {
                "id": Uuid::new_v4(), "text": "sélection uniquement", "source": binding,
                "reply": {"kind": "action", "action": {"kind": "revise", "scope": "active"},
                    "scope": {"kind": "chapter"}, "simulated": false, "request": request},
                "recorded_at_unix_ms": 1, "elapsed_ms": 4200
            }}),
        )
    };
    let request = "change maelle par lucie\n\n> Où ?\nsélection uniquement";
    append(request).unwrap();
    assert!(append(&"a".repeat(4001)).is_err());
    let shown = command(&editor, json!({"operation": "show", "id": id})).unwrap();
    assert_eq!(shown["turns"].as_array().unwrap().len(), 1);
    assert_eq!(shown["turns"][0]["reply"]["request"], request);
    assert!(shown["turns"][0]["recorded_at_unix_ms"].as_u64().unwrap() > 1);
    assert_eq!(shown["turns"][0]["elapsed_ms"], 4200);
}

#[tokio::test]
async fn scene_and_chapter_drafts_preserve_existing_text_until_explicit_application() {
    for kind in ["scene", "chapter"] {
        let scratch = tempfile::tempdir().unwrap();
        let (editor, document) = project(&scratch.path().join(kind));
        let chapter = editor.chapter(document).unwrap();
        let binding = chapter.binding;
        let target = if kind == "scene" {
            json!({"kind": kind, "after_scene_id": chapter.scenes[0].id})
        } else {
            json!({"kind": kind, "file_name": "02-suivant.md"})
        };
        let reservation = command(
            &editor,
            json!({
                "operation": "reserve_creation", "binding": binding, "target": target,
            }),
        )
        .unwrap();
        let turn = serde_json::from_value(json!({
            "kind": "draft_creation", "binding": binding, "grant": reservation["grant_sha256"],
            "instruction": "Écris la suite.",
            "title": "La vie est belle",
            // A new scene may consult the book first; a chapter here does not.
            "research": kind == "scene",
        }))
        .unwrap();
        let mode = PassageConnection::Simulation;
        let preview =
            serde_json::to_value(editor.preview_editorial_review(&turn, &mode).unwrap()).unwrap();
        let draft = editor
            .run_editorial_review(
                &turn,
                &mode,
                serde_json::from_value(preview["run_id"].clone()).unwrap(),
                &serde_json::from_value(preview["approval"].clone()).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(draft["simulated"], true);
        assert_eq!(preview.get("research").is_some(), kind == "scene");
        let run_id = serde_json::from_value(preview["run_id"].clone()).unwrap();
        let lookups = Project::open(&scratch.path().join(kind))
            .unwrap()
            .provider_attempt(run_id, 2)
            .unwrap();
        assert_eq!(lookups.is_some(), kind == "scene");
        assert!(
            draft["creation"]["inserted_text"]
                .as_str()
                .unwrap()
                .contains(if kind == "scene" {
                    "## La vie est belle"
                } else {
                    "# La vie est belle"
                })
        );
        assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
        assert_eq!(editor.workspace().unwrap().chapters.len(), 1);
        let proposal = &draft["creation"]["proposal_sha256"];
        assert_eq!(
            command(
                &editor,
                json!({"operation": "inspect_creation", "proposal": proposal})
            )
            .unwrap()["proposal_sha256"],
            *proposal,
        );
        if kind == "scene" {
            let applied = command(
                &editor,
                json!({"operation": "apply_creation", "proposal": proposal}),
            )
            .unwrap();
            assert!(!applied["scene_id"].is_null());
            let updated = editor.chapter(document).unwrap();
            assert_eq!(updated.scenes.len(), 2);
            assert!(updated.text.starts_with(SOURCE));
        } else {
            let applied = command(
                &editor,
                json!({"operation": "apply_creation", "proposal": proposal}),
            )
            .unwrap();
            assert!(applied["scene_id"].is_null());
            assert_eq!(editor.workspace().unwrap().chapters.len(), 2);
            assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
            assert_ne!(applied["document_id"], json!(document));
        }
    }
}

#[tokio::test]
async fn answers_preserve_source_and_reuse_only_an_exact_assistant_reference() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("first");
    let (editor, document) = project(&root);
    let chapter = editor.chapter(document).unwrap();
    let binding = chapter.binding.clone();
    let ask: EditorialTurn = serde_json::from_value(json!({
        "kind":"ask", "binding":binding, "scope":{"kind":"chapter"}, "question":"Pourquoi cette scène fonctionne-t-elle ?"
    })).unwrap();
    let plan = serde_json::to_value(
        editor
            .preview_editorial_review(&ask, &PassageConnection::Simulation)
            .unwrap(),
    )
    .unwrap();
    let answer = editor
        .run_editorial_review(
            &ask,
            &PassageConnection::Simulation,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(answer["simulated"], true);
    assert!(answer.get("proposal").is_none());
    assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
    assert!(
        Project::open(&root)
            .unwrap()
            .rewrite_run_storage()
            .ids()
            .unwrap()
            .is_empty()
    );

    let conversation = command(&editor, json!({"operation":"new"})).unwrap()["id"].clone();
    let turn = Uuid::new_v4();
    let append = json!({"operation":"append","id":conversation,"turn":{
        "id":turn,"text":"Un avis sur cette scène ?", "source":binding, "context":answer["scope"],
        "reply":{"kind":"text","text":answer["answer"],"simulated":answer["simulated"],
            "references":answer["references"],"execution":answer["execution"]},
    }});
    assert_eq!(
        command(&editor, append.clone()).unwrap()["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        command(&editor, append).unwrap()["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let followup = |scope: Value| {
        serde_json::from_value(json!({
            "kind":"ask","binding":binding,"scope":scope, "question":"Peux-tu préciser ?",
            "prior":{"conversation_id":conversation,"turn_id":turn}
        }))
        .unwrap()
    };
    let in_thread = followup(json!({"kind":"chapter"}));
    let context = |turn, connection| {
        serde_json::to_value(editor.preview_editorial_review(turn, connection).unwrap()).unwrap()["context"].clone()
    };
    assert!(
        context(&in_thread, &PassageConnection::Simulation)
            .to_string()
            .contains("Un avis")
    );
    let selection = followup(
        json!({"kind":"selection","scene_id":null,"selection_utf16":{"start":14,"end":32}}),
    );
    assert!(
        !context(&selection, &PassageConnection::Simulation)
            .to_string()
            .contains("Un avis")
    );
    let paid = PassageConnection::OpenAi(OpenAiPlan {
        model: "test".into(),
        context_window: 8192,
        max_output_tokens: 1024,
        effort: None,
    });
    assert!(!context(&in_thread, &paid).to_string().contains("Un avis"));

    let reopened = Editor::open(&root).unwrap();
    command(
        &reopened,
        json!({"operation":"rename","id":conversation,"title":"Le guichet"}),
    )
    .unwrap();
    assert_eq!(
        command(&reopened, json!({"operation":"list"})).unwrap()[0]["title"],
        "Le guichet"
    );
    let (separate, _) = project(&scratch.path().join("second"));
    assert!(command(&separate, json!({"operation":"show","id":conversation})).is_err());
    command(&reopened, json!({"operation":"delete","id":conversation})).unwrap();
    assert!(command(&reopened, json!({"operation":"show","id":conversation})).is_err());
    assert_eq!(
        command(&reopened, json!({"operation":"list"})).unwrap(),
        json!([])
    );

    // Clearing the history deletes every remaining conversation, once.
    let first = command(&reopened, json!({"operation":"new"})).unwrap()["id"].clone();
    command(&reopened, json!({"operation":"new"})).unwrap();
    assert_eq!(
        command(&reopened, json!({"operation":"clear"})).unwrap(),
        json!({"cleared": 2})
    );
    assert!(command(&reopened, json!({"operation":"show","id":first})).is_err());
    assert_eq!(
        command(&reopened, json!({"operation":"list"})).unwrap(),
        json!([])
    );
    assert_eq!(
        command(&reopened, json!({"operation":"clear"})).unwrap(),
        json!({"cleared": 0})
    );
    assert_eq!(reopened.chapter(document).unwrap().text, SOURCE);
}

#[tokio::test]
async fn stored_edit_links_reopen_exact_diffs_and_fail_after_the_source_changes() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("project");
    let (editor, document) = project(&root);
    let chapter = editor.chapter(document).unwrap();
    let turn: RewriteTurn = serde_json::from_value(json!({
        "target":{"binding":chapter.binding,"scene_id":null}, "instruction":"Rewrite the opening.", "previous":null
    })).unwrap();
    let plan = serde_json::to_value(
        editor
            .preview_rewrite(&turn, &PassageConnection::Simulation)
            .unwrap(),
    )
    .unwrap();
    let generated = serde_json::to_value(
        editor
            .generate_rewrite(
                &turn,
                &PassageConnection::Simulation,
                serde_json::from_value(plan["run_id"].clone()).unwrap(),
                &serde_json::from_value(plan["approval"].clone()).unwrap(),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    let reference: RewriteRef = serde_json::from_value(generated["proposal"].clone()).unwrap();
    let reopened = Editor::open(&root).unwrap();
    assert_eq!(
        reopened.inspect_rewrite(&reference).unwrap()["review"],
        generated
    );
    let conversation = command(&editor, json!({"operation":"new"})).unwrap()["id"].clone();
    let mut handle = generated["proposal"].clone();
    handle["kind"] = json!("rewrite");
    command(
        &editor,
        json!({"operation":"append","id":conversation,"turn":{
            "id":Uuid::new_v4(),"text":"Rewrite the opening.","source":chapter.binding,
            "reply":{"kind":"proposal","reference":handle,"status":"ready"}
        }}),
    )
    .unwrap();
    command(&editor, json!({"operation":"delete","id":conversation})).unwrap();
    assert_eq!(
        reopened.inspect_rewrite(&reference).unwrap()["review"],
        generated
    );
    assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
    editor
        .save(
            &chapter.binding,
            &SOURCE.replace("Le vent tourne.", "La pluie tombe."),
        )
        .unwrap();
    assert!(reopened.inspect_rewrite(&reference).is_err());
}

#[tokio::test]
async fn a_proposal_card_keeps_its_changes_after_the_decision_and_later_edits() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("project"));
    let chapter = editor.chapter(document).unwrap();
    let connection = PassageConnection::Simulation;
    let mut references = Vec::new();
    for _ in 0..2 {
        let turn: RewriteTurn = serde_json::from_value(json!({
            "target": {"binding": chapter.binding, "scene_id": null},
            "instruction": "Réécris l’ouverture.", "previous": null
        }))
        .unwrap();
        let plan =
            serde_json::to_value(editor.preview_rewrite(&turn, &connection).unwrap()).unwrap();
        let generated = editor
            .generate_rewrite(
                &turn,
                &connection,
                serde_json::from_value(plan["run_id"].clone()).unwrap(),
                &serde_json::from_value(plan["approval"].clone()).unwrap(),
            )
            .await
            .unwrap();
        references.push(serde_json::to_value(generated).unwrap()["proposal"].clone());
    }
    let changes = |reference: &Value| {
        let mut proposal = reference.clone();
        proposal["kind"] = json!("rewrite");
        command(
            &editor,
            json!({"operation": "proposal_changes", "proposal": proposal}),
        )
    };
    let approved = |view: &Value| -> Vec<bool> {
        view["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["approved"].as_bool().unwrap())
            .collect()
    };
    let ready = changes(&references[0]).unwrap();
    assert_eq!(approved(&ready), [false, false]);
    assert!(
        ready["groups"][0]["changes"][0]["before"]
            .as_str()
            .unwrap()
            .contains("Maëlle attend")
    );

    let applied = editor
        .apply_rewrite(
            &serde_json::from_value(json!({"proposal": references[0], "groups": [1]})).unwrap(),
        )
        .unwrap();
    editor
        .save(&applied.binding, &applied.text.replace("Maëlle", "Pauline"))
        .unwrap();
    let applied = changes(&references[0]).unwrap();
    assert_eq!(approved(&applied), [false, true]);
    assert_eq!(
        applied["groups"][0]["changes"],
        ready["groups"][0]["changes"]
    );
    // The proposal it replaced can still be read, but not one that never was.
    assert_eq!(approved(&changes(&references[1]).unwrap()), [false, false]);
    let mut unknown = references[1].clone();
    unknown["sha256"] = references[0]["sha256"].clone();
    unknown["run_id"] = json!(Uuid::new_v4());
    assert!(changes(&unknown).is_err());
}

#[test]
fn local_diagnostics_return_revision_bound_link_targets() {
    let scratch = tempfile::tempdir().unwrap();
    let (editor, document) = project(&scratch.path().join("project"));
    let chapter = editor.chapter(document).unwrap();
    let report = command(
        &editor,
        json!({"operation":"diagnostics", "binding":chapter.binding,
        "scope":{"kind":"chapter"}}),
    )
    .unwrap();
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["quote"] == "attend attend")
    );
    for finding in findings {
        let range: narrative_core::ByteRange =
            serde_json::from_value(finding["source"]["byte_range"].clone()).unwrap();
        assert_eq!(range.slice(SOURCE), finding["quote"].as_str());
    }
}

#[tokio::test]
async fn a_version_of_a_passage_is_judged_applied_undone_and_discussed_further() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("opinion");
    let (editor, document) = project(&root);
    let chapter = editor.chapter(document).unwrap();
    let shown = SOURCE.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let old = "Maëlle attend attend devant la porte.";
    let start = shown[..shown.find(old).unwrap()].encode_utf16().count();
    // The author's selection took the space after the sentence.
    let end = start + old.encode_utf16().count() + 1;
    let scope = json!({"kind": "selection", "scene_id": null,
        "selection_utf16": {"start": start, "end": end}});
    let ask = |message: &str, scope: &Value, prior: Value| -> EditorialTurn {
        serde_json::from_value(json!({"kind": "opinion", "binding": chapter.binding,
            "scope": scope, "message": message, "prior": prior}))
        .unwrap()
    };
    let connection = PassageConnection::Simulation;
    let message = "Ma version : « Maëlle patiente devant la porte. » C'est mieux ?";
    let turn = ask(message, &scope, Value::Null);
    let plan =
        serde_json::to_value(editor.preview_editorial_review(&turn, &connection).unwrap()).unwrap();
    let result = editor
        .run_editorial_review(
            &turn,
            &connection,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap();
    let versions = result["opinion"]["versions"].as_array().unwrap();
    assert_eq!(versions[0]["kind"], "yours");
    assert_eq!(versions[0]["text"], "Maëlle patiente devant la porte.");
    assert_eq!(versions[1]["kind"], "other");
    // Only a selection can be replaced by the author's version.
    let whole = ask(message, &json!({"kind": "chapter"}), Value::Null);
    assert!(
        editor
            .preview_editorial_review(&whole, &connection)
            .is_err()
    );

    let conversation = command(&editor, json!({"operation": "new"})).unwrap()["id"].clone();
    let id = Uuid::new_v4();
    command(
        &editor,
        json!({"operation": "append", "id": conversation, "turn": {
            "id": id, "text": "Avis", "source": chapter.binding, "context": result["scope"],
            "reply": {"kind": "opinion", "opinion": result["opinion"], "request": message,
                "scope": scope, "simulated": true, "execution": result["execution"]}}}),
    )
    .unwrap();
    // The next message about the passage knows this exchange, another passage does not.
    let seen = |scope: &Value| {
        let prior = json!({"conversation_id": conversation, "turn_id": id});
        let turn = ask("Et plus court ?", scope, prior);
        let plan = editor.preview_editorial_review(&turn, &connection).unwrap();
        serde_json::to_value(plan).unwrap()["context"].to_string()
    };
    assert!(seen(&scope).contains("Maëlle patiente"));
    let elsewhere = json!({"kind": "selection", "scene_id": null,
        "selection_utf16": {"start": start, "end": end - 5}});
    assert!(!seen(&elsewhere).contains("Maëlle patiente"));

    let take = |version: usize| {
        command(
            &editor,
            json!({"operation": "take_version", "id": conversation, "turn": id, "version": version}),
        )
    };
    let taken = take(0).unwrap()["turns"][0]["reply"]["taken"].clone();
    // Taking it again before deciding does not write another proposal.
    assert_eq!(take(0).unwrap()["turns"][0]["reply"]["taken"], taken);
    assert!(take(7).is_err());
    let reference = &taken[0]["reference"];
    let authoring = |value: Value| {
        let command = serde_json::from_value(value).unwrap();
        serde_json::to_value(editor.authoring(command).unwrap()).unwrap()
    };
    let view = authoring(json!({"operation": "inspect", "id": reference["session_id"]}));
    assert_eq!(
        view["session"]["active_candidate"]["sha256"],
        reference["sha256"]
    );
    let buffer = |chapter: &Value| {
        json!({"saved": {"document_id": document, "revision_id": chapter["binding"]["revision_id"],
            "sha256": chapter["binding"]["revision_sha256"]}, "scene_id": null,
            "text": chapter["text"]})
    };
    let before = serde_json::to_value(editor.chapter(document).unwrap()).unwrap();
    let applied = authoring(json!({"operation": "apply", "id": reference["session_id"],
        "proposal": reference["sha256"], "result": view["candidates"][0]["diff"]["result_sha256"],
        "buffer": buffer(&before)}));
    // The space the selection held is still there.
    assert_eq!(
        applied["text"],
        SOURCE.replace(old, "Maëlle patiente devant la porte.")
    );
    let marked = command(
        &editor,
        json!({"operation": "proposal_status", "id": conversation, "proposal": reference,
            "status": "applied"}),
    )
    .unwrap();
    assert_eq!(marked["turns"][0]["reply"]["taken"][0]["status"], "applied");
    // The passage changed, so another version of it is out of date.
    assert!(take(1).is_err());
    authoring(json!({"operation": "undo", "id": reference["session_id"],
        "buffer": buffer(&applied)}));
    assert_eq!(editor.chapter(document).unwrap().text, SOURCE);
}

/// The passage in the book, the author's own version of it, and that version corrected.
const PASSAGE: &str = "— Cache-la, dit-elle. Ne dis à personne que tu l’as.\n\nSoazig regarda autour d’elle, souleva le couvercle de la huche et enfonça la clé dans la farine.";
const DRAFT: &str = "Jeanne se pencha à l’oreille droite de Soazig.\n\n— Cache-la, souffla-t-elle. Ne dis à personne que tu l’as.\n\nSoazig hocha la tête et enfonça la clé dans la farine.";

struct Opinion {
    editor: Editor,
    path: std::path::PathBuf,
    document: Uuid,
    conversation: Value,
    turn: Uuid,
}

impl Opinion {
    /// A book whose first chapter holds the passage, twice when `repeated`,
    /// and a stored opinion about its first place.
    fn new(root: &std::path::Path, passage: &str, ending: &str, repeated: bool) -> Self {
        let again = if repeated {
            format!("\n\n{passage}")
        } else {
            String::new()
        };
        let source = format!("\u{feff}# La *farine* 🦊\n\nLe vent tourne.\n\n{passage}{again}\n\nFin.[^1]\n\n[^1]: Une note.\n")
            .replace('\n', ending);
        let project = Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let path = root.join("source.md");
        fs::write(&path, &source).unwrap();
        project.import(&path).unwrap();
        let document = project.chapter(1).unwrap().chapter().document_id;
        let editor = Editor::open(root).unwrap();
        let binding = editor.chapter(document).unwrap().binding;
        let written = passage.replace('\n', ending);
        let start = source.find(&written).unwrap();
        let range = json!({"start": start, "end": start + written.len()});
        let conversation = command(&editor, json!({"operation": "new"})).unwrap()["id"].clone();
        let turn = Uuid::new_v4();
        let version = |kind: &str, text: &str| json!({"kind": kind, "note": "", "text": text});
        command(
            &editor,
            json!({"operation": "append", "id": conversation, "turn": {
                "id": turn, "text": "Avis", "source": binding,
                "context": {"source": {"document_id": binding.document_id, "revision_id": binding.revision_id,
                    "sha256": binding.revision_sha256}, "target": {"kind": "selection", "scene_id": null}, "range": range},
                "reply": {"kind": "opinion", "request": "Ma version", "simulated": true, "execution": null,
                    "scope": {"kind": "selection", "scene_id": null, "selection_utf16": {"start": 0, "end": 1}},
                    "opinion": {"opinion": "Un avis.", "gains": [], "losses": [], "conflicts": [], "versions": [
                        version("corrected", &DRAFT.replace("droite", "gauche")), version("yours", DRAFT)]}}}}),
        )
        .unwrap();
        let path = fs::read_dir(root.join("manuscript"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        Self {
            editor,
            path,
            document,
            conversation,
            turn,
        }
    }

    fn take(&self, version: usize, passage: Value) -> Result<Value, narrative_editor::Error> {
        let row = command(
            &self.editor,
            json!({"operation": "take_version", "id": self.conversation, "turn": self.turn,
                "version": version, "passage": passage}),
        )?;
        let taken = row["turns"][0]["reply"]["taken"].as_array().unwrap();
        Ok(taken
            .iter()
            .find(|item| item["version"] == version)
            .unwrap()["reference"]
            .clone())
    }

    fn authoring(&self, value: Value) -> Result<Value, narrative_editor::Error> {
        let answer = self
            .editor
            .authoring(serde_json::from_value(value).unwrap())?;
        Ok(serde_json::to_value(answer).unwrap())
    }

    /// The passage before and after, as the review shows them.
    fn compared(&self, reference: &Value) -> (String, String) {
        let view = self
            .authoring(json!({"operation": "inspect", "id": reference["session_id"]}))
            .unwrap();
        let hunks = view["candidates"][0]["diff"]["hunks"]
            .as_array()
            .unwrap()
            .clone();
        let side = |name: &str| {
            hunks
                .iter()
                .map(|hunk| hunk[name].as_str().unwrap())
                .collect::<String>()
        };
        (side("before"), side("after"))
    }

    fn buffer(&self) -> Value {
        let chapter = self.editor.chapter(self.document).unwrap();
        json!({"saved": {"document_id": self.document, "revision_id": chapter.binding.revision_id,
            "sha256": chapter.binding.revision_sha256}, "scene_id": null, "text": chapter.text})
    }

    fn apply(&self, reference: &Value, buffer: Value) -> Result<Value, narrative_editor::Error> {
        let view =
            self.authoring(json!({"operation": "inspect", "id": reference["session_id"]}))?;
        self.authoring(json!({"operation": "apply", "id": reference["session_id"],
            "proposal": reference["sha256"], "result": view["candidates"][0]["diff"]["result_sha256"],
            "buffer": buffer}))
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.path).unwrap()
    }
}

#[test]
fn a_version_is_compared_with_the_book_before_it_is_applied_and_undone() {
    let scratch = tempfile::tempdir().unwrap();
    let endings = [("\n", false), ("\r\n", false), ("\r\n", true)];
    let versions = [
        (1, DRAFT.to_owned()),
        (0, DRAFT.replace("droite", "gauche")),
    ];
    for (index, ((ending, repeated), (version, text))) in endings
        .iter()
        .flat_map(|ending| versions.iter().map(move |version| (ending, version)))
        .enumerate()
    {
        let root = scratch.path().join(index.to_string());
        let book = Opinion::new(&root, PASSAGE, ending, *repeated);
        let original = book.bytes();
        let written = |text: &str| text.replace('\n', ending);
        let reference = book.take(*version, Value::Null).unwrap();
        // Looking changes nothing, and looking again writes no second proposal.
        assert_eq!(book.bytes(), original);
        assert_eq!(book.take(*version, Value::Null).unwrap(), reference);
        assert_eq!(book.compared(&reference), (written(PASSAGE), written(text)));
        let applied = book.apply(&reference, book.buffer()).unwrap();
        // Only the first place changes, with every other byte as it was.
        let expected = String::from_utf8(original.clone()).unwrap();
        let expected = expected.replacen(&written(PASSAGE), &written(text), 1);
        assert_eq!(applied["text"], expected);
        assert_eq!(book.bytes(), expected.as_bytes());
        assert!(book.apply(&reference, book.buffer()).is_err());
        assert_eq!(book.bytes(), expected.as_bytes());
        book.authoring(json!({"operation": "undo", "id": reference["session_id"],
            "buffer": book.buffer()}))
            .unwrap();
        assert_eq!(book.bytes(), original);
    }
}

#[test]
fn a_changed_passage_is_never_replaced_without_the_author_choosing_it_again() {
    let scratch = tempfile::tempdir().unwrap();
    let book = Opinion::new(&scratch.path().join("changed"), PASSAGE, "\r\n", false);
    let reference = book.take(0, Value::Null).unwrap();
    let before = book.buffer();
    // The author writes in the passage while the comparison is open.
    let edited = before["text"]
        .as_str()
        .unwrap()
        .replace("Cache-la", "Garde-la");
    let binding = serde_json::from_value(json!({"document_id": book.document,
        "revision_id": before["saved"]["revision_id"], "revision_sha256": before["saved"]["sha256"]}))
    .unwrap();
    book.editor.save(&binding, &edited).unwrap();
    let saved = book.bytes();
    assert!(book.apply(&reference, before).is_err());
    assert!(book.apply(&reference, book.buffer()).is_err());
    assert!(book.take(0, Value::Null).is_err());
    assert_eq!(book.bytes(), saved);

    // Selected again, the new words are what the version is compared with.
    let chapter = book.editor.chapter(book.document).unwrap();
    let shown = chapter
        .text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let now = PASSAGE.replace("Cache-la", "Garde-la");
    let start = shown[..shown.find(&now).unwrap()].encode_utf16().count();
    let chosen = json!({"binding": chapter.binding, "scope": {"kind": "selection", "scene_id": null,
        "selection_utf16": {"start": start, "end": start + now.encode_utf16().count()}}});
    let fresh = book.take(0, chosen.clone()).unwrap();
    assert_ne!(fresh, reference);
    assert_eq!(book.take(0, chosen).unwrap(), fresh);
    assert_eq!(book.compared(&fresh).0, now.replace('\n', "\r\n"));
    book.apply(&fresh, book.buffer()).unwrap();
    let text = String::from_utf8(book.bytes()).unwrap();
    assert!(text.contains("oreille gauche") && !text.contains("Garde-la, dit-elle"));
}

#[test]
fn a_draft_already_in_the_book_differs_from_its_correction_by_one_word() {
    let scratch = tempfile::tempdir().unwrap();
    let book = Opinion::new(&scratch.path().join("draft"), DRAFT, "\n", false);
    let (before, after) = book.compared(&book.take(0, Value::Null).unwrap());
    assert_eq!(before.replace("droite", "gauche"), after);
    // There is nothing to change for the draft itself.
    assert!(book.take(1, Value::Null).is_err());
}
