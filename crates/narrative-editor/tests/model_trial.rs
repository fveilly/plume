use narrative_editor::{
    AssistantRequest, Editor, EditorialTurn, ModelTrialRequest, OpenAiPlan, PassageConnection,
    TrialSource, TrialTask,
};
use narrative_project::Project;
use narrative_workflows::{
    editorial_review::EditorialReview,
    model_trial::{Configuration, ModelTrial, Outcome},
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const CHAPTER: &str = "# Gare\n\nMaëlle ferme le guichet. « Encore une minute », dit-elle.\n\n***\n\nLe porteur traverse le quai. Le vent tombe.\n";

struct Book {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    document: Uuid,
}

#[tokio::test]
async fn chat_insertion_freezes_an_exact_cursor_and_reopens_through_conversation_history() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let original = editor.chapter(book.document).unwrap();
    let text = "\u{feff}# Gare\r\n\r\nMaëlle voit 💡 sur le quai.\r\n";
    let chapter = editor.save(&original.binding, text).unwrap();
    let offset = "# Gare\n\nMaëlle voit 💡".encode_utf16().count();
    let source = |offset_utf16| {
        json!({"task":"insert", "binding":chapter.binding,
        "scene_id":null, "offset_utf16":offset_utf16, "instruction":"Écris une transition."})
    };
    let simulated = preview(
        &editor,
        &evaluate(&editor, book.document),
        &PassageConnection::Simulation,
    )["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let configurations = json!([{"model": simulated}, {"model": "fixture-large"}]);
    assert!(
        create(&editor, source(offset - 1), configurations.clone()).is_err(),
        "a cursor inside a UTF-16 surrogate pair is invalid"
    );
    let trial = create(&editor, source(offset), configurations).unwrap();
    let point = text.find(" sur").unwrap();
    assert_eq!(trial["scope"]["range"], json!({"start":point,"end":point}));
    assert_eq!(trial["scope"]["target"]["kind"], "insertion");
    assert_eq!(trial["source"], text.replace(" sur", "│ sur"));
    let id = uuid(&trial["id"]);
    let assistant =
        |command| editor.assistant(serde_json::from_value::<AssistantRequest>(command).unwrap());
    let conversation = assistant(json!({"operation":"new"})).unwrap()["id"].clone();
    let turn = json!({"id":Uuid::new_v4(), "text":"/compare Écris une transition.",
        "source":chapter.binding, "context":trial["scope"], "reply":{"kind":"comparison","trial":id}});
    let mut invalid = turn.clone();
    invalid["context"]["range"]["start"] = json!(0);
    assert!(assistant(json!({"operation":"append","id":conversation,"turn":invalid})).is_err());
    assistant(json!({"operation":"append","id":conversation,"turn":turn})).unwrap();

    let edited = editor
        .save(&chapter.binding, "# Gare\n\nUn autre passage.\n")
        .unwrap();
    let index = waiting(&trial, &simulated);
    let plan = serde_json::to_value(
        editor
            .preview_model_trial_run(id, index, TrialTask::Insert, &PassageConnection::Simulation)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(plan["prompt_sha256"], trial["prompt_sha256"]);
    assert!(plan["context"][1]["text"].as_str().unwrap().ends_with("💡"));
    assert!(
        plan["context"][2]["text"]
            .as_str()
            .unwrap()
            .ends_with(" sur le quai.\r\n")
    );
    let shown = run(&editor, &trial, index, TrialTask::Insert)
        .await
        .unwrap();
    assert!(shown["variants"][index]["finished"].as_bool().unwrap());
    assert!(shown["variants"][index].get("configuration").is_none());
    assert_eq!(
        editor.chapter(book.document).unwrap().binding,
        edited.binding
    );
    let reopened = Editor::open(&book.root).unwrap();
    let history = reopened
        .assistant(serde_json::from_value(json!({"operation":"show","id":conversation})).unwrap())
        .unwrap();
    assert_eq!(
        history["turns"][0]["reply"],
        json!({"kind":"comparison","trial":id})
    );
    assert_eq!(
        command(&reopened, json!({"operation":"show","id":id})).unwrap()["scope"],
        trial["scope"]
    );
}

impl Book {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let file = scratch.path().join("chapter.md");
        fs::write(&file, CHAPTER).unwrap();
        project.import(&file).unwrap();
        let document = project.chapter(1).unwrap().chapter().document_id;
        Self {
            _scratch: scratch,
            root,
            document,
        }
    }
}

fn evaluate(editor: &Editor, document: Uuid) -> EditorialTurn {
    let chapter = editor.chapter(document).unwrap();
    serde_json::from_value(json!({"kind":"evaluate","binding": chapter.binding,
        "scope":{"kind":"chapter"}, "focus":null, "refresh":true}))
    .unwrap()
}

fn preview(editor: &Editor, turn: &EditorialTurn, connection: &PassageConnection) -> Value {
    serde_json::to_value(editor.preview_editorial_review(turn, connection).unwrap()).unwrap()
}

fn metered(model: &str, effort: Option<&str>) -> PassageConnection {
    PassageConnection::OpenAi(OpenAiPlan {
        model: model.into(),
        context_window: 8192,
        max_output_tokens: 1024,
        effort: effort.map(str::to_owned),
    })
}

fn command(editor: &Editor, value: Value) -> Result<Value, narrative_editor::Error> {
    editor.model_trial(serde_json::from_value::<ModelTrialRequest>(value).unwrap())
}

fn create(
    editor: &Editor,
    source: Value,
    configurations: Value,
) -> Result<Value, narrative_editor::Error> {
    editor.create_model_trial(
        serde_json::from_value::<TrialSource>(source).unwrap(),
        "",
        serde_json::from_value(configurations).unwrap(),
        &PassageConnection::Simulation,
    )
}

fn uuid(value: &Value) -> Uuid {
    serde_json::from_value(value.clone()).unwrap()
}

/// The position of the variant with `model`, among those still waiting.
fn waiting(trial: &Value, model: &str) -> usize {
    trial["variants"]
        .as_array()
        .unwrap()
        .iter()
        .position(|variant| {
            !variant["finished"].as_bool().unwrap() && variant["configuration"]["model"] == model
        })
        .unwrap()
}

/// Runs the variant at `index` on the simulation.
async fn run(
    editor: &Editor,
    trial: &Value,
    index: usize,
    task: TrialTask,
) -> Result<Value, narrative_editor::Error> {
    let id = uuid(&trial["id"]);
    let plan = serde_json::to_value(editor.preview_model_trial_run(
        id,
        index,
        task,
        &PassageConnection::Simulation,
    )?)
    .unwrap();
    editor
        .run_model_trial(
            id,
            index,
            task,
            &PassageConnection::Simulation,
            uuid(&plan["run_id"]),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
}

fn other(model: &str, effort: Option<&str>) -> Configuration {
    Configuration {
        connection: None,
        model: model.into(),
        effort: effort.map(str::to_owned),
    }
}

/// Stores a copy of `review` as if another configuration had produced it.
fn copy_with(book: &Book, review: Uuid, model: &str, effort: Option<&str>) -> Uuid {
    let project = Project::open(&book.root).unwrap();
    let mut copy = EditorialReview::read(&project, review).unwrap();
    copy.id = Uuid::new_v4();
    copy.configuration.model = model.into();
    copy.configuration.effort = effort.map(str::to_owned);
    copy.create(&project).unwrap();
    copy.id
}

#[test]
fn previews_on_other_settings_share_the_prompt_and_record_effort() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let turn = evaluate(&editor, book.document);
    let low = preview(&editor, &turn, &metered("fixture-small", Some("low")));
    let high = preview(&editor, &turn, &metered("fixture-large", Some("high")));
    let simulated = preview(&editor, &turn, &PassageConnection::Simulation);
    assert_eq!(low["prompt_sha256"], high["prompt_sha256"]);
    assert_eq!(low["prompt_sha256"], simulated["prompt_sha256"]);
    assert_ne!(low["approval"], high["approval"]);
    assert_eq!(high["model"], "fixture-large");
}

#[tokio::test]
async fn review_comparisons_freeze_the_request_run_blind_and_keep_each_choice() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let turn = evaluate(&editor, book.document);
    let plan = preview(&editor, &turn, &PassageConnection::Simulation);
    let simulated = plan["model"].as_str().unwrap().to_owned();
    let source = json!({"task": "review", "turn": turn});

    // Invalid sets are refused before anything is stored.
    for configurations in [
        json!([{"model": "same"}, {"model": " same "}]),
        json!([{"model": "bad model"}, {"model": "other"}]),
        json!([{"model": "a", "effort": "Very High"}, {"model": "b"}]),
        json!([{"model": "a"}, {"model": "b"}, {"model": "c"}, {"model": "d"}, {"model": "e"}]),
    ] {
        assert!(create(&editor, source.clone(), configurations).is_err());
    }
    let list = json!({"operation": "list", "document_id": book.document});
    assert_eq!(command(&editor, list.clone()).unwrap(), json!([]));

    // A task may start without settings and receive them later, under a name.
    let named = editor
        .create_model_trial(
            serde_json::from_value(source.clone()).unwrap(),
            " Revue du chapitre ",
            Vec::new(),
            &PassageConnection::Simulation,
        )
        .unwrap();
    assert_eq!(named["name"], "Revue du chapitre");
    assert_eq!(named["variants"], json!([]));
    assert!(
        editor
            .create_model_trial(
                serde_json::from_value(source.clone()).unwrap(),
                &"x".repeat(101),
                Vec::new(),
                &PassageConnection::Simulation,
            )
            .is_err()
    );
    let book_wide = command(&editor, json!({"operation": "list"})).unwrap();
    assert_eq!(book_wide[0]["name"], "Revue du chapitre");
    assert_eq!(book_wide[0]["total"], 0);
    command(&editor, json!({"operation": "delete", "id": named["id"]})).unwrap();

    let trial = create(
        &editor,
        source,
        json!([{"model": simulated}, {"model": "fixture-large", "effort": "high"}]),
    )
    .unwrap();
    let id = uuid(&trial["id"]);
    assert_eq!(trial["task"], "review");
    assert_eq!(trial["prompt_sha256"], plan["prompt_sha256"]);
    assert_eq!(trial["runnable"], true);
    assert!(book.root.join(".narrative/trials/.gitignore").exists());

    // Later edits to the manuscript do not change what the models receive.
    let chapter = editor.chapter(book.document).unwrap();
    editor
        .save(
            &chapter.binding,
            &CHAPTER.replace("Le vent tombe.", "La pluie commence."),
        )
        .unwrap();

    let large = waiting(&trial, "fixture-large");
    let metered_plan = serde_json::to_value(
        editor
            .preview_model_trial_run(
                id,
                large,
                TrialTask::Review,
                &metered("fixture-large", Some("high")),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(metered_plan["prompt_sha256"], plan["prompt_sha256"]);
    assert!(
        editor
            .preview_model_trial_run(
                id,
                large,
                TrialTask::Replace,
                &PassageConnection::Simulation
            )
            .is_err()
    );
    // Settings other than the variant's are refused before anything is sent.
    assert!(
        run(&editor, &trial, large, TrialTask::Review)
            .await
            .is_err()
    );

    let index = waiting(&trial, &simulated);
    let shown = run(&editor, &trial, index, TrialTask::Review)
        .await
        .unwrap();
    let finished = &shown["variants"][index];
    assert_eq!(finished["finished"], true);
    assert!(finished["assessment"]["overall"].is_string());
    assert!(
        finished.get("configuration").is_none(),
        "finished results stay blind"
    );
    assert!(shown["variants"][large]["configuration"].is_object());
    assert!(
        run(&editor, &trial, index, TrialTask::Review)
            .await
            .is_err()
    );

    let project = Project::open(&book.root).unwrap();
    let reviews = EditorialReview::list(&project, book.document).unwrap();
    assert_eq!(reviews.len(), 1);
    let review = &reviews[0];
    assert_eq!(
        review
            .execution
            .prompt_sha256
            .as_ref()
            .map(|hash| hash.to_string()),
        plan["prompt_sha256"].as_str().map(str::to_owned)
    );
    assert!(review.assessment.recommendations.iter().all(|item| {
        item.references
            .iter()
            .all(|reference| !reference.quote.contains("pluie"))
    }));
    assert!(
        command(
            &editor,
            json!({"operation": "decide", "id": id, "chosen": index})
        )
        .is_err(),
        "two results are needed"
    );

    let copy = copy_with(&book, review.id, "fixture-large", Some("high"));
    assert!(
        ModelTrial::record(
            &project,
            id,
            large,
            &other("fixture-small", None),
            Outcome::Review(copy),
            None
        )
        .is_err()
    );
    ModelTrial::record(
        &project,
        id,
        large,
        &other("fixture-large", Some("high")),
        Outcome::Review(copy),
        None,
    )
    .unwrap();

    let decided = command(
        &editor,
        json!({"operation": "decide", "id": id, "chosen": large, "notes": " Plus précis. "}),
    )
    .unwrap();
    assert_eq!(decided["revealed"], true);
    assert_eq!(decided["verdict"]["notes"], "Plus précis.");
    assert_eq!(
        decided["variants"][large]["configuration"]["effort"],
        "high"
    );
    assert_eq!(decided["variants"][index]["simulated"], true);

    // The favourite may change; the earlier choice keeps its time.
    let changed = command(
        &editor,
        json!({"operation": "decide", "id": id, "chosen": index}),
    )
    .unwrap();
    assert_eq!(changed["verdict"]["chosen"], index);
    assert_eq!(changed["verdict"]["earlier"][0]["chosen"], large);

    // Settings already compared run again only when asked.
    let add = json!({"operation": "add", "id": id, "configurations": [{"model": simulated}]});
    assert!(command(&editor, add.clone()).is_err());
    let mut repeat = add;
    repeat["repeat"] = json!(true);
    let added = command(&editor, repeat).unwrap();
    assert_eq!(added["variants"].as_array().unwrap().len(), 3);
    assert_eq!(added["revealed"], true, "a waiting run hides nothing yet");
    let rerun = run(&editor, &added, 2, TrialTask::Review).await.unwrap();
    assert_eq!(
        rerun["revealed"], false,
        "a new result hides the settings again"
    );
    assert!(rerun["variants"][large].get("configuration").is_none());
    let again = command(
        &editor,
        json!({"operation": "decide", "id": id, "chosen": 2}),
    )
    .unwrap();
    assert_eq!(again["revealed"], true);
    assert_eq!(again["variants"][2]["repeat"], true);
    assert_eq!(again["verdict"]["earlier"].as_array().unwrap().len(), 2);

    let rows = command(&editor, list.clone()).unwrap();
    assert_eq!(rows[0]["task"], "review");
    assert_eq!(rows[0]["completed"], 3);

    // Deleting a comparison hides it and clears its notes; the reviews stay.
    command(&editor, json!({"operation": "delete", "id": id})).unwrap();
    command(&editor, json!({"operation": "delete", "id": id})).unwrap();
    assert_eq!(command(&editor, list).unwrap(), json!([]));
    assert!(command(&editor, json!({"operation": "show", "id": id})).is_err());
    let stored =
        fs::read_to_string(book.root.join(format!(".narrative/trials/{id}.json"))).unwrap();
    assert!(!stored.contains("Plus précis"));
    assert!(!stored.contains("\"frozen\""));
    assert_eq!(
        EditorialReview::list(&project, book.document)
            .unwrap()
            .len(),
        3
    );
}

fn utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

#[tokio::test]
async fn writing_comparisons_keep_candidate_texts_beside_the_frozen_passage() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let chapter = editor.chapter(book.document).unwrap();
    let simulated = preview(
        &editor,
        &evaluate(&editor, book.document),
        &PassageConnection::Simulation,
    )["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let passage = "Le porteur traverse le quai.";
    let start = CHAPTER.find(passage).unwrap();
    let selection = json!({"kind": "selection", "scene_id": null,
        "selection_utf16": {"start": utf16(CHAPTER, start), "end": utf16(CHAPTER, start + passage.len())}});
    let configurations = json!([{"model": simulated}, {"model": "fixture-large"}]);

    let replace = |instruction: &str| json!({"task": "replace", "binding": chapter.binding, "scope": selection, "instruction": instruction});
    assert!(create(&editor, replace("  "), configurations.clone()).is_err());
    let scene = json!({"task": "replace", "binding": chapter.binding,
        "scope": {"kind": "scene", "scene_id": chapter.scenes[1].id}, "instruction": "Plus sobre."});
    assert!(create(&editor, scene, configurations.clone()).is_err());

    let trial = create(&editor, replace("Plus sobre."), configurations.clone()).unwrap();
    let id = uuid(&trial["id"]);
    assert_eq!(trial["task"], "replace");
    assert_eq!(trial["source"], passage);
    assert_eq!(trial["instruction"], "Plus sobre.");
    let index = waiting(&trial, &simulated);
    assert!(
        run(&editor, &trial, index, TrialTask::Review)
            .await
            .is_err()
    );
    let shown = run(&editor, &trial, index, TrialTask::Replace)
        .await
        .unwrap();
    assert_eq!(
        shown["variants"][index]["text"],
        format!("{passage} [simulation]")
    );
    assert_eq!(
        editor.chapter(book.document).unwrap().binding,
        chapter.binding,
        "a comparison never edits the manuscript"
    );

    let project = Project::open(&book.root).unwrap();
    let large = waiting(&trial, "fixture-large");
    assert!(
        ModelTrial::record(
            &project,
            id,
            large,
            &other("fixture-large", None),
            Outcome::Review(Uuid::new_v4()),
            None
        )
        .is_err(),
        "a writing comparison records texts"
    );
    ModelTrial::record(
        &project,
        id,
        large,
        &other("fixture-large", None),
        Outcome::Text("Le porteur passe.".into()),
        Some(json!({"latency_ms": 12, "usage": {"input_tokens": 40, "output_tokens": 6}})),
    )
    .unwrap();
    let report = editor.model_trial_report(id, false).unwrap();
    assert_eq!(report["source"], passage);
    assert_eq!(report["variants"][large]["text"], "Le porteur passe.");
    for field in ["latency_ms", "usage", "configuration", "actual_model"] {
        assert!(report["variants"][large].get(field).is_none());
    }
    let named = editor.model_trial_report(id, true).unwrap();
    assert_eq!(named["variants"][large]["latency_ms"], 12);
    assert_eq!(named["variants"][large]["usage"]["output_tokens"], 6);
    assert_eq!(
        named["variants"][large]["configuration"]["model"],
        "fixture-large"
    );
    assert_eq!(named["revealed"], false);
    assert_eq!(named["settings_visible"], true);
    let blind = command(&editor, json!({"operation":"show","id":id})).unwrap();
    assert!(blind["variants"][large].get("configuration").is_none());
    let decided = command(
        &editor,
        json!({"operation": "decide", "id": id, "chosen": large, "notes": "42 tokens"}),
    )
    .unwrap();
    assert_eq!(decided["variants"][large]["text"], "Le porteur passe.");
    assert_eq!(decided["variants"][large]["usage"]["output_tokens"], 6);
    assert_eq!(decided["variants"][index]["simulated"], true);
    let anonymous = editor.model_trial_report(id, false).unwrap();
    assert_eq!(
        anonymous, report,
        "revealing a comparison does not expose its measurements or choice in an anonymous export"
    );

    // A continuation reads the end of the scene; its instruction is optional.
    let trial = create(
        &editor,
        json!({"task": "continue", "binding": chapter.binding, "scene_id": chapter.scenes[0].id}),
        configurations,
    )
    .unwrap();
    assert_eq!(trial["task"], "continue");
    assert!(
        trial["source"]
            .as_str()
            .unwrap()
            .contains("Encore une minute")
    );
    assert_eq!(
        trial["instruction"],
        "Continue the scene from where it ends."
    );
    let index = waiting(&trial, &simulated);
    let shown = run(&editor, &trial, index, TrialTask::Continue)
        .await
        .unwrap();
    assert!(
        shown["variants"][index]["text"]
            .as_str()
            .unwrap()
            .contains("[simulation]")
    );
}

#[test]
fn comparisons_recorded_before_frozen_requests_stay_readable() {
    let book = Book::new();
    let editor = Editor::open(&book.root).unwrap();
    let simulated = preview(
        &editor,
        &evaluate(&editor, book.document),
        &PassageConnection::Simulation,
    )["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let trial = create(
        &editor,
        json!({"task": "review", "turn": evaluate(&editor, book.document)}),
        json!([{"model": simulated}, {"model": "fixture-large"}]),
    )
    .unwrap();
    let id = uuid(&trial["id"]);
    let path = book.root.join(format!(".narrative/trials/{id}.json"));
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let object = record.as_object_mut().unwrap();
    object.remove("task");
    object.remove("frozen");
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();

    let shown = command(&editor, json!({"operation": "show", "id": id})).unwrap();
    assert_eq!(shown["task"], "review");
    assert_eq!(shown["runnable"], false);
    let current = editor.chapter(book.document).unwrap();
    editor
        .save(&current.binding, "# La gare\n\nUne nouvelle version.\n")
        .unwrap();
    let report = editor.model_trial_report(id, false).unwrap();
    assert_eq!(report["source"], CHAPTER);
    assert!(report["variants"][0].get("configuration").is_none());
    assert!(
        command(
            &editor,
            json!({"operation": "add", "id": id, "configurations": [{"model": "other"}]})
        )
        .is_err()
    );
    assert!(
        editor
            .preview_model_trial_run(id, 0, TrialTask::Review, &PassageConnection::Simulation)
            .is_err()
    );
}
