use narrative_editor::research::{
    MAX_RESULT_BYTES, ResearchPlan, ToolProfile, call_research_tool, research_tools,
};
use narrative_project::{Project, RevisionBinding};
use narrative_providers::ToolCall;
use serde_json::{Value, json};
use std::fs;

const FIRST: &str = "\u{feff}# Gare\r\n\r\n🦊 Maëlle ferme le guichet.\r\n\r\n***\r\n\r\nLe porteur traverse le quai.\r\n";

fn book(root: &std::path::Path) -> Project {
    let project = Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    // A second chapter long enough to need more than one page.
    let long = (0..400)
        .map(|line| format!("Ligne {line} du long couloir sous la pluie."))
        .collect::<Vec<_>>()
        .join("\n\n");
    for (name, text) in [
        ("one.md", FIRST.to_owned()),
        ("two.md", format!("# Le train\n\n{long}\n")),
    ] {
        let path = root.join(name);
        fs::write(&path, text).unwrap();
        project.import(&path).unwrap();
    }
    project
}

fn call(project: &Project, name: &str, arguments: Value) -> (Value, Vec<RevisionBinding>) {
    let result = call_research_tool(
        project,
        &ToolCall {
            id: "call".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        },
    );
    assert!(result.text.len() <= MAX_RESULT_BYTES);
    (serde_json::from_str(&result.text).unwrap(), result.sources)
}

#[test]
fn tools_read_the_whole_book_and_name_the_revisions_they_read() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let first = project.chapter(1).unwrap();
    let binding = RevisionBinding::new(first.chapter().document_id, first.revision());

    let names = research_tools()
        .iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "list_chapters",
            "search_manuscript",
            "find_mentions",
            "read_passage",
            "read_scene",
            "story_state",
            "search_story_bible"
        ]
    );

    let (outline, sources) = call(&project, "list_chapters", json!({}));
    assert_eq!(outline["chapters"][0]["title"], "Gare");
    assert_eq!(
        outline["chapters"][0]["scenes"].as_array().unwrap().len(),
        2
    );
    assert_eq!(outline["chapters"][1]["title"], "Le train");
    assert_eq!(sources.len(), 2);

    let (found, sources) = call(
        &project,
        "search_manuscript",
        json!({"query": "porteur traverse"}),
    );
    assert_eq!(found["hits"][0]["chapter"], 1);
    assert_eq!(found["hits"][0]["scene"], 2);
    assert_eq!(found["hits"][0]["paragraph"], 1);
    // A hit carries its whole paragraph, so the model need not read the scene.
    assert_eq!(found["hits"][0]["text"], "Le porteur traverse le quai.");
    assert_eq!(found["occurrences"], 1);
    // Counts ignore case and cover every chapter, beyond the listed hits.
    let (counted, _) = call(
        &project,
        "search_manuscript",
        json!({"query": "LIGNE", "limit": 1}),
    );
    assert_eq!(counted["occurrences"], 400);
    assert_eq!(counted["by_chapter"], json!([{"chapter": 2, "count": 400}]));
    assert_eq!(counted["hits"].as_array().unwrap().len(), 1);
    assert_eq!(sources, std::slice::from_ref(&binding));

    let (scene, sources) = call(&project, "read_scene", json!({"chapter": 1, "scene": 2}));
    assert!(
        scene["text"]
            .as_str()
            .unwrap()
            .contains("Le porteur traverse le quai.")
    );
    assert_eq!(scene["next_cursor"], Value::Null);
    assert_eq!(sources, [binding]);

    // A long scene comes in pages that end after a paragraph and join up exactly.
    let whole = {
        let chapter = project.chapter(2).unwrap();
        let range = chapter.revision().scenes[0].byte_range;
        range.slice(chapter.source()).unwrap().to_owned()
    };
    let mut cursor = Some(0);
    let mut joined = String::new();
    while let Some(at) = cursor {
        let (page, _) = call(
            &project,
            "read_scene",
            json!({"chapter": 2, "scene": 1, "cursor": at}),
        );
        let text = page["text"].as_str().unwrap();
        assert!(page["next_cursor"].is_null() || text.ends_with("\n\n"));
        joined.push_str(text);
        cursor = page["next_cursor"].as_u64().map(|next| next as usize);
    }
    assert_eq!(joined, whole);
}

#[test]
fn a_cut_scene_says_that_it_goes_on_and_most_scenes_come_whole() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let read = |cursor: usize, room: usize| -> Value {
        let result = ToolProfile::Book.call(
            &project,
            &ResearchPlan::new(10, 10, 100_000, &[]).unwrap(),
            &ToolCall {
                id: "c".into(),
                name: "read_scene".into(),
                arguments: json!({"chapter": 2, "scene": 1, "cursor": cursor}).to_string(),
            },
            room,
        );
        assert!(result.text.len() <= room);
        serde_json::from_str(&result.text).unwrap()
    };
    let page = read(0, MAX_RESULT_BYTES);
    let next = page["next_cursor"].as_u64().unwrap();
    let warning = page["not_shown"].as_str().unwrap();
    assert!(
        warning.contains(&format!("Read on with cursor {next} ")),
        "{warning}"
    );
    // With the allowance of a run that starts, the same scene needs no second call.
    let whole = read(0, 24_000);
    assert_eq!(whole["next_cursor"], Value::Null);
    assert!(whole.get("not_shown").is_none());
}

#[test]
fn a_phrase_nobody_wrote_leads_to_the_paragraphs_with_its_words() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let (found, sources) = call(
        &project,
        "search_manuscript",
        json!({"query": "les porteurs traversaient un quai"}),
    );
    assert_eq!(found["occurrences"], 0);
    assert_eq!(found["hits"], json!([]));
    assert_eq!(
        found["near"],
        json!([{"chapter": 1, "scene": 2, "paragraph": 1, "text": "Le porteur traverse le quai."}])
    );
    assert!(found["note"].as_str().unwrap().contains("nowhere"));
    assert_eq!(sources.len(), 1);
    let (nothing, sources) = call(
        &project,
        "search_manuscript",
        json!({"query": "montgolfière"}),
    );
    assert!(nothing.get("near").is_none() && nothing.get("note").is_none());
    assert!(sources.is_empty());
}

#[test]
fn a_passage_reads_one_paragraph_and_its_neighbours() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let (passage, sources) = call(
        &project,
        "read_passage",
        json!({"chapter": 2, "scene": 1, "paragraph": 10}),
    );
    let paragraphs = passage["paragraphs"].as_array().unwrap();
    assert_eq!(
        paragraphs
            .iter()
            .map(|p| p["paragraph"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [9, 10, 11]
    );
    // The heading is the first block, so paragraph 10 is the ninth line.
    assert!(
        paragraphs[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("Ligne 8 ")
    );
    assert_eq!(passage["scene_paragraphs"], 401);
    assert_eq!(sources.len(), 1);
    let (alone, _) = call(
        &project,
        "read_passage",
        json!({"chapter": 1, "scene": 2, "paragraph": 1, "radius": 0}),
    );
    assert_eq!(
        alone["paragraphs"][0]["text"],
        "Le porteur traverse le quai."
    );
    let (outside, _) = call(
        &project,
        "read_passage",
        json!({"chapter": 1, "scene": 2, "paragraph": 9}),
    );
    assert_eq!(outside["error"], "Scene 1.2 has 1 paragraphs.");
}

#[test]
fn mentions_match_whole_words_and_catalog_aliases_and_keep_homonyms_apart() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("book");
    let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let chapter = scratch.path().join("one.md");
    fs::write(
        &chapter,
        "# Quai\n\nMAELLE attend. La garde sourit à Maëllette.\n\n***\n\nPlus tard, maëlle part.\n",
    )
    .unwrap();
    project.import(&chapter).unwrap();

    // Without a catalog entry only the name itself counts, never a longer word.
    let (literal, sources) = call(&project, "find_mentions", json!({"name": "Maëlle"}));
    assert_eq!(literal["occurrences"], 2);
    assert_eq!(literal["by_chapter"], json!([{"chapter": 1, "count": 2}]));
    assert_eq!(literal["mentions"][1]["scene"], 2);
    assert_eq!(literal["mentions"][1]["paragraph"], 1);
    assert_eq!(
        literal["mentions"][0]["excerpt"],
        "MAELLE attend. La garde sourit à Maëllette."
    );
    assert_eq!(sources.len(), 1);

    let entity = |name: &str, file: &str| {
        let path = scratch.path().join(file);
        fs::write(&path, format!("+++\nschema_version = 1\nkind = \"character\"\nname = \"{name}\"\naliases = [\"La garde\"]\n+++\n\nNote.\n")).unwrap();
        let candidate = project.propose_entity(&path, None).unwrap();
        project
            .approve_entity_candidate(candidate.id, &candidate.revision)
            .unwrap();
    };
    entity("Maëlle", "maelle.md");
    let (known, _) = call(
        &project,
        "find_mentions",
        json!({"name": "maëlle", "limit": 1}),
    );
    assert_eq!(known["entity"]["name"], "Maëlle");
    assert_eq!(known["matched_names"], json!(["Maëlle", "La garde"]));
    assert_eq!(known["occurrences"], 3);
    assert_eq!(known["mentions"].as_array().unwrap().len(), 1);

    // Two entities sharing the alias stay listed, and only the words asked count.
    entity("Odile", "odile.md");
    let (ambiguous, _) = call(&project, "find_mentions", json!({"name": "La garde"}));
    assert_eq!(ambiguous["ambiguous"].as_array().unwrap().len(), 2);
    assert_eq!(ambiguous["matched_names"], json!(["La garde"]));
    assert_eq!(ambiguous["occurrences"], 1);
}

#[test]
fn the_story_bible_returns_approved_entries_by_their_words() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let source = revision.source_ref(chapter.chapter().document_id, &revision.scenes[0].blocks[0]);
    let event = |title: &str, approve| {
        let file = scratch.path().join("canon.json");
        fs::write(&file, json!({
            "schema_version": 1, "entry": {"kind": "event", "state": "occurred", "title": title},
            "authority": "manuscript", "story_time": {"kind": "exact", "tick": 1},
            "visibility": {"kind": "author_only"}, "evidence": [source],
        }).to_string()).unwrap();
        let candidate = project.propose_canon(&file, None, "Author").unwrap();
        if approve {
            project
                .review_canon(candidate.id, &candidate.revision, "Author", true)
                .unwrap();
        }
    };
    let offered = |project: &Project| {
        narrative_editor::research::available_tools(project)
            .iter()
            .any(|tool| tool.name == "search_story_bible")
    };
    // A bible without approved entries is not offered.
    event("Le guichet brûle", false);
    assert!(!offered(&project));
    event("Le guichet ferme avant l’aube", true);
    assert!(offered(&project));

    let (found, _) = call(
        &project,
        "search_story_bible",
        json!({"query": "guichet aube"}),
    );
    // What the entry says and where the text tells it, without identifiers or source spans.
    assert_eq!(
        found["entries"],
        json!([{"kind": "event", "title": "Le guichet ferme avant l’aube",
            "story_time": {"kind": "exact", "tick": 1},
            "chapter": 1, "scene": 1, "paragraph": 1}])
    );
    // A word nobody wrote does not hide the entry the others lead to, nor does another ending.
    let (found, _) = call(
        &project,
        "search_story_bible",
        json!({"query": "fermeture guichets"}),
    );
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    assert!(found["note"].is_string());
    let (found, _) = call(&project, "search_story_bible", json!({"query": "brûle"}));
    assert_eq!(found["entries"], json!([]));
}

#[test]
fn bad_calls_answer_the_model_instead_of_failing_the_run() {
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    for (name, arguments) in [
        ("delete_chapter", "{}"),
        ("read_scene", "{not json"),
        ("read_scene", r#"{"chapter": 9, "scene": 1}"#),
        ("read_scene", r#"{"chapter": 1, "scene": 3}"#),
        (
            "read_scene",
            r#"{"chapter": 1, "scene": 1, "cursor": 99999}"#,
        ),
        ("search_manuscript", r#"{"query": ""}"#),
        ("search_manuscript", r#"{"query": "quai", "limit": 50}"#),
        ("search_story_bible", r#"{"query": "quai", "extra": true}"#),
    ] {
        let result = call_research_tool(
            &project,
            &ToolCall {
                id: "call".into(),
                name: name.into(),
                arguments: arguments.into(),
            },
        );
        let value: Value = serde_json::from_str(&result.text).unwrap();
        assert!(value["error"].is_string(), "{name} {arguments}: {value}");
        assert!(result.sources.is_empty());
    }
}

#[tokio::test]
async fn reviews_and_questions_record_what_they_consulted() {
    use narrative_editor::{Editor, PassageConnection};
    let scratch = tempfile::tempdir().unwrap();
    book(scratch.path());
    let editor = Editor::open(scratch.path()).unwrap();
    let chapter = editor
        .chapter(editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    let connection = PassageConnection::Simulation;
    let evaluate = |research: bool| -> narrative_editor::EditorialTurn {
        serde_json::from_value(json!({"kind": "evaluate", "binding": chapter.binding,
            "scope": {"kind": "chapter"}, "focus": null, "refresh": true, "research": research}))
        .unwrap()
    };
    let plain = serde_json::to_value(
        editor
            .preview_editorial_review(&evaluate(false), &connection)
            .unwrap(),
    )
    .unwrap();
    assert!(plain.get("research").is_none());
    let turn = evaluate(true);
    let plan =
        serde_json::to_value(editor.preview_editorial_review(&turn, &connection).unwrap()).unwrap();
    assert_eq!(plan["research"]["rounds"], 6);
    assert_ne!(plan["approval"], plain["approval"]);
    let review = run(&editor, turn, &plan).await;
    let research = &review["review"]["execution"]["receipt"]["research"];
    assert_eq!(research["requests"], 2);
    assert_eq!(research["calls"][0]["tool"], "list_chapters");
    assert_eq!(research["sources"].as_array().unwrap().len(), 2);

    let ask: narrative_editor::EditorialTurn = serde_json::from_value(json!({"kind": "ask",
        "binding": chapter.binding, "scope": {"kind": "chapter"},
        "question": "Qui est Maëlle ?", "research": true}))
    .unwrap();
    let plan =
        serde_json::to_value(editor.preview_editorial_review(&ask, &connection).unwrap()).unwrap();
    let answer = run(&editor, ask, &plan).await;
    assert_eq!(
        answer["execution"]["receipt"]["research"]["calls"][0]["tool"],
        "list_chapters"
    );

    // A question about the whole book needs research and says so to the model.
    let book = |research: bool| -> narrative_editor::EditorialTurn {
        serde_json::from_value(json!({"kind": "ask", "binding": chapter.binding,
            "scope": {"kind": "chapter"}, "question": "Combien de fois le quai ?",
            "book": true, "research": research}))
        .unwrap()
    };
    assert!(
        editor
            .preview_editorial_review(&book(false), &connection)
            .is_err()
    );
    let plan = serde_json::to_value(
        editor
            .preview_editorial_review(&book(true), &connection)
            .unwrap(),
    )
    .unwrap();
    assert!(plan["context"].to_string().contains("whole book"));
}

async fn run(
    editor: &narrative_editor::Editor,
    turn: narrative_editor::EditorialTurn,
    plan: &Value,
) -> Value {
    editor
        .run_editorial_review(
            &turn,
            &narrative_editor::PassageConnection::Simulation,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap()
}

/// A loopback server that answers each request in turn and returns the
/// request bodies it received.
fn script(responses: Vec<(&'static str, Value)>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for (status, reply) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse::<usize>().unwrap());
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            bodies.push(serde_json::from_slice(&body).unwrap());
            let reply = reply.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
        bodies
    });
    (origin, handle)
}

fn calls(calls: &[(&str, Value)]) -> Value {
    let calls = calls
        .iter()
        .enumerate()
        .map(|(index, (name, arguments))| {
            json!({"id": format!("c{index}"), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}})
        })
        .collect::<Vec<_>>();
    json!({"choices": [{"finish_reason": "tool_calls",
        "message": {"role": "assistant", "content": null, "tool_calls": calls}}]})
}

fn answer(text: &str) -> Value {
    json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": format!("```json\n{}\n```", json!({"answer": text, "quotes": []}))}}]})
}

async fn ask_locally(responses: Vec<(&'static str, Value)>) -> (Result<Value, String>, Vec<Value>) {
    ask_locally_with(json!({}), 32_768, false, responses).await
}

async fn ask_locally_with(
    extra: Value,
    context_window: usize,
    summarize: bool,
    responses: Vec<(&'static str, Value)>,
) -> (Result<Value, String>, Vec<Value>) {
    ask_locally_after(|_, _| {}, extra, context_window, summarize, responses).await
}

/// Asks about a book that `prepare` may change first.
async fn ask_locally_after(
    prepare: impl FnOnce(&Project, &std::path::Path),
    extra: Value,
    context_window: usize,
    summarize: bool,
    responses: Vec<(&'static str, Value)>,
) -> (Result<Value, String>, Vec<Value>) {
    use narrative_editor::{Editor, LocalPlan, PassageConnection};
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    prepare(&project, scratch.path());
    let editor = Editor::open(scratch.path()).unwrap();
    if summarize {
        let simulation = PassageConnection::Simulation;
        // One chapter asked for alone is summarized alone, then read back.
        let one = editor
            .preview_chapter_summaries(&simulation, None, Some(2))
            .unwrap();
        assert_eq!(one.chapters, [2]);
        assert!(one.summary.is_none());
        let run = editor
            .run_chapter_summaries(&simulation, None, Some(2), one.run_id, &one.approval)
            .await
            .unwrap();
        assert_eq!(run.summaries[0].text, "Simulated summary of chapter 2.");
        let kept = editor
            .preview_chapter_summaries(&simulation, None, Some(2))
            .unwrap();
        assert!(kept.chapters.is_empty());
        assert_eq!(
            kept.summary.unwrap().text,
            "Simulated summary of chapter 2."
        );
        assert!(
            editor
                .preview_chapter_summaries(&simulation, None, Some(3))
                .is_err()
        );
        let preview = editor
            .preview_chapter_summaries(&simulation, None, None)
            .unwrap();
        assert_eq!(preview.chapters, [1]);
        let run = editor
            .run_chapter_summaries(&simulation, None, None, preview.run_id, &preview.approval)
            .await
            .unwrap();
        assert_eq!(run.chapters, [1]);
        // Every chapter now has a summary of its current text.
        let again = editor
            .preview_chapter_summaries(&simulation, None, None)
            .unwrap();
        assert!(again.chapters.is_empty());
        assert_eq!(again.current, 2);
    }
    let chapter = editor
        .chapter(editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    let (endpoint, server) = script(responses);
    let connection = PassageConnection::Local(LocalPlan {
        endpoint,
        model: "fixture".into(),
        context_window,
        max_output_tokens: 1_024,
        effort: None,
        api_key: None,
    });
    let mut turn = json!({"kind": "ask",
        "binding": chapter.binding, "scope": {"kind": "chapter"},
        "question": "Où va le porteur ?", "research": true});
    turn.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let turn: narrative_editor::EditorialTurn = serde_json::from_value(turn).unwrap();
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
        .map_err(|error| error.to_string());
    (result, server.join().unwrap())
}

#[tokio::test]
async fn repeated_calls_end_the_research_and_the_model_must_answer() {
    let search = ("search_manuscript", json!({"query": "porteur"}));
    let (result, bodies) = ask_locally(vec![
        (
            "200 OK",
            calls(&[
                search.clone(),
                ("read_scene", json!({"chapter": 1, "scene": 2})),
            ]),
        ),
        ("200 OK", calls(&[search])),
        ("200 OK", answer("Il traverse le quai.")),
    ])
    .await;
    let result = result.unwrap();
    assert_eq!(result["answer"], "Il traverse le quai.");
    let research = &result["execution"]["receipt"]["research"];
    assert_eq!(research["requests"], 3);
    assert_eq!(research["calls"][2]["repeated"], true);
    assert_eq!(bodies[0]["tool_choice"], "auto");
    assert_eq!(bodies[1]["tool_choice"], "auto");
    // Every call is answered, then the last request asks for the answer
    // with the same tool choice, so a local server keeps its cached prefix.
    assert_eq!(bodies[2]["tool_choice"], "auto");
    let replayed = bodies[2]["messages"].as_array().unwrap();
    assert_eq!(
        replayed.last().unwrap()["content"],
        narrative_providers::RESEARCH_ENDED
    );
    assert_eq!(
        replayed
            .iter()
            .filter(|message| message["role"] == "tool")
            .count(),
        3
    );
    assert!(
        replayed
            .iter()
            .find(|message| message["role"] == "tool")
            .unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("Le porteur traverse le quai.")
    );
    assert!(
        bodies[0]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Read-only tools")
    );
}

/// A chapter whose file was deleted outside Plume stays in the manifest but
/// is no longer part of the book that research and summaries read.
#[tokio::test]
async fn a_chapter_file_deleted_on_disk_is_left_out_of_the_book() {
    let delete_copy = |project: &Project, root: &std::path::Path| {
        let copy = root.join("manuscript").join("three - Copie.md");
        fs::write(root.join("three - Copie.md"), "# Copie\n\nUn double.\n").unwrap();
        project.import(&root.join("three - Copie.md")).unwrap();
        fs::remove_file(&copy).unwrap();
        assert_eq!(project.manifest().unwrap().chapters.len(), 3);
        let (listed, _) = call(project, "list_chapters", json!({}));
        assert_eq!(listed["chapters"].as_array().unwrap().len(), 2);
        let (found, _) = call(project, "search_manuscript", json!({"query": "porteur"}));
        assert!(found.get("error").is_none(), "{found}");
    };
    let (result, bodies) = ask_locally_after(
        delete_copy,
        json!({}),
        32_768,
        true,
        vec![("200 OK", answer("Vers le quai."))],
    )
    .await;
    let result = result.unwrap();
    assert_eq!(
        result["execution"]["receipt"]["research"]["plan"]["manuscript"],
        2
    );
    let messages = bodies[0]["messages"].as_array().unwrap();
    let book: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(book["evidence"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_book_that_fits_comes_first_whole_and_the_question_last() {
    let (result, bodies) = ask_locally(vec![("200 OK", answer("Vers le quai."))]).await;
    let result = result.unwrap();
    assert_eq!(
        result["execution"]["receipt"]["research"]["plan"]["manuscript"],
        2
    );
    let messages = bodies[0]["messages"].as_array().unwrap();
    // Instruction, the book, then the task: Strata pins its cache after the book.
    assert_eq!(bodies[0]["strata_prefix"], json!({"messages": 2}));
    let book: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    let chapters = book["evidence"].as_array().unwrap();
    assert_eq!(chapters.len(), 2);
    assert!(
        chapters
            .iter()
            .all(|chapter| chapter["role"] == "manuscript")
    );
    // The chapter recorded first comes first.
    assert!(
        chapters[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Chapter 1\n\n")
    );
    assert!(
        chapters[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("Chapter 2\n\n")
    );
    let task: Value = serde_json::from_str(messages[2]["content"].as_str().unwrap()).unwrap();
    let task = task["evidence"].as_array().unwrap();
    assert_eq!(task.last().unwrap()["text"], "Où va le porteur ?");
    assert!(task.iter().all(|item| item["role"] != "manuscript"));
    // The open chapter is in the book already: the passage refers to it.
    let passage = task
        .iter()
        .find(|item| item["role"] == "selection")
        .unwrap();
    assert_eq!(
        passage["text"],
        "The passage is chapter 1 in full, as supplied in the first message."
    );
    assert!(task.iter().any(|item| {
        item["text"]
            .as_str()
            .unwrap()
            .contains("whole book is supplied")
    }));

    // Without the book, the same question goes last after the passage.
    let (result, bodies) = ask_locally_with(
        json!({"tools_only": true}),
        32_768,
        false,
        vec![("200 OK", answer("Vers le quai."))],
    )
    .await;
    let result = result.unwrap();
    assert!(
        result["execution"]["receipt"]["research"]["plan"]
            .get("manuscript")
            .is_none()
    );
    assert!(bodies[0].get("strata_prefix").is_none());
    let messages = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(messages[1]["role"], "user");
    let task: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        task["evidence"].as_array().unwrap().last().unwrap()["text"],
        "Où va le porteur ?"
    );
    // Without the book, the passage is sent in full.
    assert!(task["evidence"].as_array().unwrap().iter().any(|item| {
        item["role"] == "selection"
            && item["text"]
                .as_str()
                .unwrap()
                .contains("Le porteur traverse le quai.")
    }));
}

#[tokio::test]
async fn the_chapters_left_out_come_as_their_summaries() {
    let (result, bodies) = ask_locally_with(
        json!({}),
        9_216,
        true,
        vec![("200 OK", answer("Vers le quai."))],
    )
    .await;
    let plan = &result.unwrap()["execution"]["receipt"]["research"]["plan"];
    assert_eq!(plan["supplied"], json!([1]));
    assert_eq!(plan["summarized"], json!([2]));
    let messages = bodies[0]["messages"].as_array().unwrap();
    let book: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    let texts = book["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(texts.len(), 2);
    assert!(texts[0].starts_with("Chapter 1\n\n"));
    assert_eq!(
        texts[1],
        "Summary of chapter 2\n\nSimulated summary of chapter 2."
    );
    let task = messages[2]["content"].as_str().unwrap();
    assert!(task.contains("Summaries follow for chapter 2."));

    // A question that leaves them out gets the chapter alone.
    let (result, _) = ask_locally_with(
        json!({"without_summaries": true}),
        9_216,
        true,
        vec![("200 OK", answer("Vers le quai."))],
    )
    .await;
    let plan = &result.unwrap()["execution"]["receipt"]["research"]["plan"];
    assert!(plan.get("summarized").is_none());
}

#[tokio::test]
async fn a_book_too_long_supplies_the_chapters_that_fit_and_says_which() {
    // The second chapter alone takes more than half this window.
    let (result, bodies) = ask_locally_with(
        json!({}),
        9_216,
        false,
        vec![("200 OK", answer("Vers le quai."))],
    )
    .await;
    let result = result.unwrap();
    assert_eq!(
        result["execution"]["receipt"]["research"]["plan"]["manuscript"],
        1
    );
    let messages = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(bodies[0]["strata_prefix"], json!({"messages": 2}));
    let book: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    let chapters = book["evidence"].as_array().unwrap();
    assert_eq!(chapters.len(), 1);
    assert!(
        chapters[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Chapter 1\n\n")
    );
    let task = messages[2]["content"].as_str().unwrap();
    assert!(task.contains("Chapter 1 of the book's 2 is supplied whole"));
    assert!(task.contains("The passage is chapter 1 in full"));
    assert!(!task.contains("Le porteur traverse le quai."));
    assert!(task.contains("use the tools for the other chapters"));
}

#[tokio::test]
async fn calls_after_the_research_ends_fail_and_a_connection_without_tools_is_asked_once_plainly() {
    let search = ("search_manuscript", json!({"query": "porteur"}));
    // A call written as the answer's text after the research ended is a
    // call: it is told the research is over, and the answer is asked again.
    let written = json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": "<tool_call>\n<function=read_scene>\n<parameter=chapter>\n1\n</parameter>\n</function>\n</tool_call>"}}]});
    let (result, bodies) = ask_locally(vec![
        ("200 OK", calls(std::slice::from_ref(&search))),
        ("200 OK", calls(std::slice::from_ref(&search))),
        ("200 OK", written),
        ("200 OK", answer("Vers le quai.")),
    ])
    .await;
    let result = result.unwrap();
    assert_eq!(result["answer"], "Vers le quai.");
    let research = &result["execution"]["receipt"]["research"];
    assert_eq!(research["late_calls"], 1);
    assert!(research.get("reformatted").is_none());
    let last = bodies[3]["messages"].as_array().unwrap();
    assert_eq!(last[last.len() - 2]["role"], "tool");
    assert_eq!(
        last[last.len() - 2]["content"],
        narrative_providers::RESEARCH_ENDED
    );

    let (result, _) = ask_locally(vec![
        ("200 OK", calls(std::slice::from_ref(&search))),
        ("200 OK", calls(std::slice::from_ref(&search))),
        ("200 OK", calls(std::slice::from_ref(&search))),
        ("200 OK", calls(&[search])),
    ])
    .await;
    assert!(
        result
            .unwrap_err()
            .contains("kept asking to consult the book")
    );

    let (result, bodies) = ask_locally(vec![
        (
            "400 Bad Request",
            json!({"error": "tools are not supported"}),
        ),
        ("200 OK", answer("Vers le quai.")),
    ])
    .await;
    let result = result.unwrap();
    assert_eq!(
        result["execution"]["receipt"]["research"]["without_tools"],
        true
    );
    assert!(bodies[0].get("tools").is_some());
    assert!(bodies[1].get("tools").is_none());
    assert!(
        !bodies[1]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Read-only tools")
    );
}

#[tokio::test]
async fn an_answer_cut_in_its_quotes_is_kept_and_one_cut_before_its_end_is_not() {
    let cut = |content: &str| {
        json!({"choices": [{"finish_reason": "length",
            "message": {"role": "assistant", "content": content}}],
            "usage": {"prompt_tokens": 321, "completion_tokens": 1024}})
    };
    let search = calls(&[("search_manuscript", json!({"query": "quai"}))]);
    let (result, bodies) = ask_locally(vec![
        ("200 OK", search.clone()),
        (
            "200 OK",
            cut(r#"{"answer":"Vers le quai, « sans bruit ».","quotes":["Le porteur traverse le quai.","Le por"#),
        ),
    ])
    .await;
    let result = result.unwrap();
    assert_eq!(result["answer"], "Vers le quai, « sans bruit ».");
    // The receipt keeps what the author is told: the reply did not end.
    assert_eq!(result["execution"]["receipt"]["outcome"], "incomplete");
    assert_eq!(bodies.len(), 2);

    let (result, _) = ask_locally(vec![
        ("200 OK", search),
        ("200 OK", cut(r#"{"quotes":[],"answer":"Vers le"#)),
    ])
    .await;
    assert!(result.unwrap_err().contains("output limit"));
}

#[tokio::test]
async fn a_plain_text_answer_is_asked_for_once_more_in_the_required_format() {
    let plain = json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": "Le porteur va vers le quai."}}],
        "usage": {"prompt_tokens": 321, "completion_tokens": 12}});
    let (result, bodies) = ask_locally(vec![
        (
            "200 OK",
            calls(&[
                ("list_chapters", json!({})),
                ("search_manuscript", json!({"query": "licorne"})),
            ]),
        ),
        ("200 OK", plain),
        ("200 OK", answer("Le porteur va vers le quai.")),
    ])
    .await;
    let result = result.unwrap();
    assert_eq!(result["answer"], "Le porteur va vers le quai.");
    let research = &result["execution"]["receipt"]["research"];
    assert_eq!(research["reformatted"], true);
    assert_eq!(research["requests"], 3);
    // The format request has no tools and carries only the draft answer.
    assert!(bodies[2].get("tools").is_none());
    let sent = bodies[2]["messages"].to_string();
    assert!(sent.contains("Le porteur va vers le quai."));
    assert!(!sent.contains("Read-only tools"));

    // Each request is measured part by part.
    let measures = research["measures"].as_array().unwrap();
    let stages = measures
        .iter()
        .map(|m| m["stage"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(stages, ["research", "research", "reformat"]);
    assert_eq!(measures[0]["history_bytes"], 0);
    assert!(measures[1]["history_bytes"].as_u64().unwrap() > 0);
    assert!(measures[0]["tool_bytes"].as_u64().unwrap() > 0);
    assert_eq!(measures[2]["tool_bytes"], 0);
    assert!(measures[0]["evidence_bytes"]["selection"].as_u64().unwrap() > 0);
    assert_eq!(measures[0]["calls"], 2);
    // A search that finds nothing is marked, a listing is not.
    assert!(research["calls"][0].get("empty").is_none());
    assert_eq!(research["calls"][1]["empty"], true);
    assert_eq!(measures[1]["input_tokens"], 321);
    assert_eq!(measures[1]["output_tokens"], 12);
    assert!(measures[0]["input_tokens"].is_null());
}

#[test]
fn file_tools_list_grep_and_read_chapter_files_by_line() {
    use narrative_editor::research::{ToolProfile, file_tools};
    let scratch = tempfile::tempdir().unwrap();
    let project = book(scratch.path());
    let names = file_tools()
        .iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["list_files", "grep", "read_file"]);
    let files = |name: &str, arguments: Value| {
        let result = ToolProfile::Files.call(
            &project,
            &ResearchPlan::new(10, 10, 100_000, &[]).unwrap(),
            &ToolCall {
                id: "c".into(),
                name: name.into(),
                arguments: arguments.to_string(),
            },
            MAX_RESULT_BYTES,
        );
        assert!(result.text.len() <= MAX_RESULT_BYTES);
        (
            serde_json::from_str::<Value>(&result.text).unwrap(),
            result.sources,
        )
    };
    let (listed, sources) = files("list_files", json!({}));
    assert_eq!(
        listed["files"],
        json!([{"file": "one.md", "lines": 7}, {"file": "two.md", "lines": 801}])
    );
    assert_eq!(sources.len(), 2);

    let (found, sources) = files(
        "grep",
        json!({"pattern": "ligne 39", "ignore_case": true, "limit": 2}),
    );
    assert_eq!(found["matching_lines"], 11);
    assert_eq!(
        found["matches"][0],
        json!({"file": "two.md", "line": 81, "text": "Ligne 39 du long couloir sous la pluie."})
    );
    assert_eq!(found["matches"].as_array().unwrap().len(), 2);
    assert_eq!(sources.len(), 1);
    let (exact, _) = files("grep", json!({"pattern": "ligne 39"}));
    assert_eq!(exact["matching_lines"], 0);

    let (read, _) = files(
        "read_file",
        json!({"file": "one.md", "offset": 3, "limit": 1}),
    );
    assert_eq!(read["text"], "    3\t🦊 Maëlle ferme le guichet.\n");
    assert_eq!(read["next_offset"], 4);
    let (page, _) = files("read_file", json!({"file": "two.md"}));
    assert_eq!(page["total_lines"], 801);
    assert_eq!(page["next_offset"], 201);
    let (missing, _) = files("read_file", json!({"file": "three.md"}));
    assert_eq!(missing["error"], "There is no file named three.md.");
    // The book tools are not file tools.
    let (other, _) = files("list_chapters", json!({}));
    assert_eq!(other["error"], "There is no tool named list_chapters.");
}

#[tokio::test]
async fn a_question_may_use_the_file_tools_as_a_baseline_and_says_so_in_its_plan() {
    use narrative_editor::{Editor, PassageConnection};
    let scratch = tempfile::tempdir().unwrap();
    book(scratch.path());
    let editor = Editor::open(scratch.path()).unwrap();
    let chapter = editor
        .chapter(editor.workspace().unwrap().chapters[0].document_id)
        .unwrap();
    let ask = |tools: &str| -> narrative_editor::EditorialTurn {
        serde_json::from_value(json!({"kind": "ask", "binding": chapter.binding,
            "scope": {"kind": "chapter"}, "question": "Où est le quai ?", "book": true,
            "research": true, "tools": tools}))
        .unwrap()
    };
    let connection = PassageConnection::Simulation;
    let preview = |tools: &str| {
        serde_json::to_value(
            editor
                .preview_editorial_review(&ask(tools), &connection)
                .unwrap(),
        )
        .unwrap()
    };
    let (book_plan, files_plan) = (preview("book"), preview("files"));
    assert!(book_plan["research"].get("tools").is_none());
    assert_eq!(files_plan["research"]["tools"], "files");
    assert_ne!(book_plan["approval"], files_plan["approval"]);
    let answer = run(&editor, ask("files"), &files_plan).await;
    let research = &answer["execution"]["receipt"]["research"];
    assert_eq!(research["calls"][0]["tool"], "list_files");
    assert_eq!(research["calls"][0]["error"], Value::Null);
    assert_eq!(research["measures"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_answer_with_too_many_quotes_keeps_its_first_quotes() {
    let quotes = [
        "Le",
        "porteur",
        "traverse",
        "le quai",
        "Maëlle",
        "ferme",
        "le guichet",
        "Gare",
        "quai",
        "guichet",
    ];
    let reply = json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant",
        "content": json!({"answer": "Au quai.", "quotes": quotes}).to_string()}}]});
    let (result, _) = ask_locally(vec![("200 OK", reply)]).await;
    let result = result.unwrap();
    assert_eq!(result["answer"], "Au quai.");
    let references = result["references"].as_array().unwrap();
    assert!(!references.is_empty() && references.len() <= 8);
    assert!(
        references
            .iter()
            .all(|reference| quotes[..8].contains(&reference["quote"].as_str().unwrap()))
    );
}

/// Another book where Odile Vasseur, called the guard, waves a lantern.
fn other_book(root: &std::path::Path) -> Project {
    fs::create_dir(root).unwrap();
    let project = Project::init(root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    for (name, text) in [
        ("one.md", "# Avant\n\nLe quai est vide.\n"),
        (
            "two.md",
            "# La nuit\n\nOdile agite une lanterne.\n\n***\n\nLa garde quitte le quai.\n",
        ),
    ] {
        let path = root.join(name);
        fs::write(&path, text).unwrap();
        project.import(&path).unwrap();
        fs::remove_file(&path).unwrap();
    }
    person(&project, "Odile Vasseur", &["Odile", "la garde"]);
    project
}

fn person(project: &Project, name: &str, aliases: &[&str]) -> uuid::Uuid {
    let candidate = project
        .propose_wiki_page(name.into(), "character".into(), "", None)
        .unwrap();
    let entity = project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    for alias in aliases {
        project.add_entity_alias(entity.id, alias).unwrap();
    }
    entity.id
}

#[tokio::test]
async fn a_question_names_the_other_books_it_may_read_in_its_plan() {
    use narrative_project::merge::{MergeSource, PageAnswers};
    let first = tempfile::tempdir().unwrap();
    let root = first.path().join("One");
    other_book(&root);
    let (result, bodies) = ask_locally_after(
        |project, _| {
            let other = MergeSource::read(&root).unwrap();
            let answers = PageAnswers::new();
            project.import_books(&[other], &answers, "Two").unwrap();
        },
        json!({"book": true}),
        32_768,
        false,
        vec![
            (
                "200 OK",
                calls(&[("read_scene", json!({"chapter": 2, "scene": 1, "book": 2}))]),
            ),
            ("200 OK", answer("Odile agite une lanterne.")),
        ],
    )
    .await;
    let result = result.unwrap();
    let research = &result["execution"]["receipt"]["research"];
    let books = &research["plan"]["books"];
    assert_eq!(
        (&books[0]["title"], &books[0]["open"]),
        (&json!("Two"), &json!(true))
    );
    assert_eq!(books[1]["title"], "One");
    assert_eq!(research["calls"][0]["detail"], "One · 2.1");
    // What the answer read elsewhere is kept apart from what it read in the open book.
    assert_eq!(research["sources"], json!([]));
    assert_eq!(research["other_sources"][0]["book"], books[1]["id"]);
    let sent = |body: &Value| body["messages"].to_string();
    assert!(sent(&bodies[0]).contains("In reading order: 1 “Two”; 2 “One”."));
    // Nothing of the other book leaves before the model asks for it.
    assert!(!sent(&bodies[0]).contains("lanterne"));
    assert!(sent(&bodies[1]).contains("Odile agite une lanterne."));
}

#[tokio::test]
async fn a_scene_written_without_its_json_is_kept_as_written() {
    use narrative_editor::{Editor, LocalPlan, PassageConnection, PassageTurn};
    let scratch = tempfile::tempdir().unwrap();
    book(scratch.path());
    let editor = Editor::open(scratch.path()).unwrap();
    let document = editor.workspace().unwrap().chapters[0].document_id;
    let chapter = editor.chapter(document).unwrap();
    let local = |replies: Vec<Value>| {
        let replies = replies.into_iter().map(|reply| ("200 OK", reply)).collect();
        let (endpoint, server) = script(replies);
        let connection = PassageConnection::Local(LocalPlan {
            endpoint,
            model: "fixture".into(),
            context_window: 32_768,
            max_output_tokens: 1_024,
            effort: None,
            api_key: None,
        });
        (connection, server)
    };
    let plain = |text: &str| {
        json!({"choices": [{"finish_reason": "stop",
            "message": {"role": "assistant", "content": text}}]})
    };
    let search = || calls(&[("list_chapters", json!({}))]);
    let scene = "Il pleut encore.\n\n— Tu viens ? demande-t-elle.";
    let draft = async |replies: Vec<Value>| {
        let (connection, server) = local(replies);
        let grant = editor
            .assistant(
                serde_json::from_value(json!({
                    "operation": "reserve_creation", "binding": chapter.binding,
                    "target": { "kind": "scene", "after_scene_id": chapter.scenes[0].id },
                }))
                .unwrap(),
            )
            .unwrap();
        let turn = serde_json::from_value(json!({
            "kind": "draft_creation", "binding": chapter.binding, "research": true,
            "grant": grant["grant_sha256"], "instruction": "Écris la suite.",
        }))
        .unwrap();
        let plan = editor.preview_editorial_review(&turn, &connection).unwrap();
        let plan = serde_json::to_value(plan).unwrap();
        let reply = editor
            .run_editorial_review(
                &turn,
                &connection,
                serde_json::from_value(plan["run_id"].clone()).unwrap(),
                &serde_json::from_value(plan["approval"].clone()).unwrap(),
            )
            .await
            .unwrap();
        let text = reply["creation"]["inserted_text"].as_str().unwrap();
        (text.to_owned(), server.join().unwrap().len())
    };
    // The words of the model are the draft. Nothing asks it to write them again.
    let (text, requests) = draft(vec![search(), plain(scene)]).await;
    assert!(text.contains(scene), "{text}");
    assert_eq!(requests, 2);
    // Broken JSON is no scene, so the model is asked for it once more.
    let json = json!({ "markdown": scene }).to_string();
    let (text, requests) = draft(vec![
        search(),
        plain(r#"{"markdown": "Il pl"#),
        plain(&json),
    ])
    .await;
    assert!(text.contains(scene) && !text.contains('{'), "{text}");
    assert_eq!(requests, 3);

    let (connection, server) = local(vec![search(), plain("Le porteur court vers le quai.")]);
    // As the screen counts: without the mark at the start and with one character per line end.
    let shown = chapter.text.trim_start_matches('\u{feff}');
    let shown = shown.replace("\r\n", "\n");
    let words = shown.find("Le porteur").unwrap();
    let start = shown[..words].encode_utf16().count();
    let line = shown[words..].lines().next().unwrap();
    let range = start..start + line.encode_utf16().count();
    let buffer = serde_json::from_value(json!({
        "saved": { "document_id": document, "revision_id": chapter.binding.revision_id,
            "sha256": chapter.binding.revision_sha256 },
        "scene_id": null, "text": chapter.text,
    }))
    .unwrap();
    let pinned = editor.pin_range(&buffer, range.into()).unwrap();
    let instruction = "Plus vif".to_owned();
    let session = editor
        .start_passage_revision(pinned.scope_sha256, instruction.clone(), &connection)
        .unwrap();
    let turn = PassageTurn {
        id: session.session.id,
        instruction,
        refine: false,
        research: true,
        notes: Vec::new(),
        context: Default::default(),
    };
    let plan = editor.preview_passage_revision(&turn, &connection).unwrap();
    let plan = serde_json::to_value(plan).unwrap();
    let view = editor
        .generate_passage_revision(
            &turn,
            &connection,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap();
    let hunks = serde_json::to_string(&view.candidates[0].diff.hunks).unwrap();
    assert!(hunks.contains("court"), "{hunks}");
    assert_eq!(server.join().unwrap().len(), 2);
}

#[tokio::test]
async fn a_scene_rewrite_gets_the_book_and_a_wrong_length_is_asked_for_once_more() {
    use narrative_editor::{Editor, LocalPlan, PassageConnection, RewriteTurn};
    let scratch = tempfile::tempdir().unwrap();
    let project = Project::init(scratch.path(), "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let scene = "Jules monte sur le pont du ferry et regarde longuement le quai mouillé qui s'éloigne dans la brume. Il pense encore à la lettre de sa sœur.";
    for (name, text) in [
        (
            "one.md",
            format!("# Le quai\n\n{scene}\n\n***\n\nLa pluie tombe.\n"),
        ),
        (
            "two.md",
            "# La mer\n\nLe ferry brûle au large de Kerval.\n".into(),
        ),
    ] {
        let path = scratch.path().join(name);
        fs::write(&path, text).unwrap();
        project.import(&path).unwrap();
    }
    let editor = Editor::open(scratch.path()).unwrap();
    let document = editor.workspace().unwrap().chapters[0].document_id;
    let chapter = editor.chapter(document).unwrap();
    let plain = |text: &str| {
        json!({"choices": [{"finish_reason": "stop",
            "message": {"role": "assistant", "content": text}}]})
    };
    let reply = |text: &str| {
        let edit = json!({ "first": 2, "last": 2, "text": text });
        plain(&json!({ "message": "", "changes": [{ "edits": [edit] }] }).to_string())
    };
    let rewrite = async |instruction: &str, research: bool, replies: Vec<Value>| {
        let replies = replies.into_iter().map(|reply| ("200 OK", reply)).collect();
        let (endpoint, server) = script(replies);
        let connection = PassageConnection::Local(LocalPlan {
            endpoint,
            model: "fixture".into(),
            context_window: 32_768,
            max_output_tokens: 1_024,
            effort: None,
            api_key: None,
        });
        let turn: RewriteTurn = serde_json::from_value(json!({
            "target": { "binding": chapter.binding, "scene_id": chapter.scenes[0].id },
            "instruction": instruction, "previous": null, "research": research,
        }))
        .unwrap();
        let plan = serde_json::to_value(editor.preview_rewrite(&turn, &connection).unwrap());
        let plan = plan.unwrap();
        assert_eq!(plan["research"].is_object(), research);
        let run = serde_json::from_value(plan["run_id"].clone()).unwrap();
        let approval = serde_json::from_value(plan["approval"].clone()).unwrap();
        let review = editor.generate_rewrite(&turn, &connection, run, &approval);
        let review = serde_json::to_value(review.await.unwrap()).unwrap();
        let after = review["changes"][0][0]["after"].as_str().unwrap();
        (after.to_owned(), server.join().unwrap())
    };
    let short =
        "Du pont du ferry, Jules regarde le quai s'éloigner dans la brume. Il pense à la lettre.";
    let hardly = scene.replace("longuement ", "");

    // The other chapter comes with the scene, and the tools can read more.
    let look = calls(&[("list_chapters", json!({}))]);
    let (text, requests) = rewrite("Plus vif", true, vec![look, reply(&hardly)]).await;
    assert_eq!((text.as_str(), requests.len()), (hardly.as_str(), 2));
    assert!(requests[0].to_string().contains("Le ferry brûle au large"));
    assert!(requests[0]["tools"].is_array());
    let (_, requests) = rewrite("Plus vif", false, vec![reply(&hardly)]).await;
    assert!(!requests[0].to_string().contains("Le ferry brûle"));

    // An edit without the list around it is still a change.
    let edit = json!({ "first": 2, "last": 2, "text": short });
    let bare = plain(&json!({ "message": "", "changes": [edit] }).to_string());
    let (text, requests) = rewrite("Plus vif", true, vec![bare]).await;
    assert_eq!((text.as_str(), requests.len()), (short, 1));

    // A text hardly shorter is asked for once more, with its count, and the closer one is kept.
    let third = "Resserre cette scène d'un tiers";
    let (text, requests) = rewrite(third, true, vec![reply(&hardly), reply(short)]).await;
    assert_eq!((text.as_str(), requests.len()), (short, 2));
    assert!(
        requests[0]
            .to_string()
            .contains("The author asks for about")
    );
    let again = requests[1].to_string();
    assert!(
        again.contains("Your earlier reply gives a text of"),
        "{again}"
    );
    // What came first stays first, for the cache of the server.
    assert_eq!(requests[0]["messages"][0], requests[1]["messages"][0]);
    assert_eq!(requests[0]["messages"][1], requests[1]["messages"][1]);
    let (text, _) = rewrite(third, true, vec![reply(&hardly), plain("Désolé.")]).await;
    assert_eq!(text, hardly);
    let (text, requests) = rewrite(third, true, vec![reply(short)]).await;
    assert_eq!((text.as_str(), requests.len()), (short, 1));

    // A scene written without its JSON is asked for in the format, with the numbered blocks.
    let (text, requests) = rewrite("Plus vif", true, vec![plain(short), reply(short)]).await;
    assert_eq!(text, short);
    assert!(
        requests[1].to_string().contains(r#"\\\"number\\\":2"#),
        "{}",
        requests[1]
    );
    // That request has no book to share, so the task is its system message again.
    let start = |at: usize| requests[at]["messages"][0]["content"].as_str().unwrap();
    assert!(start(0).starts_with("You help an author with their manuscript."));
    assert!(start(1).starts_with("You are helping an author rewrite their manuscript."));
    // It says how far to go for an open request and for a precise one, and never to invent.
    for rule in [
        "change only that",
        "never changes the narration around it",
        "write the new part as a moment of the scene",
        "all of the supplied prose may change",
        "invent no fact",
    ] {
        assert!(start(1).contains(rule), "{rule}");
    }
}
