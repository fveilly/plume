use narrative_editor::{Editor, LocalPlan, PassageConnection};
use narrative_project::Project;
use serde_json::{Value, json};
use std::fs;

const ONE: &str = "# Le quai\n\nCamille attend le bac.\n\n***\n\nLe lendemain, Nora arrive.\n";

#[tokio::test]
async fn only_new_and_changed_scenes_are_analyzed_and_nothing_is_approved() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let project = Project::open(&root).unwrap();
    let input = temp.path().join("quai.md");
    fs::write(&input, ONE).unwrap();
    project.import(&input).unwrap();
    let simulation = PassageConnection::Simulation;

    let empty = editor.story_analysis().unwrap();
    assert_eq!((empty.scenes.len(), empty.pending), (2, 2));
    let plan = editor.preview_story_analysis(&simulation, None).unwrap();
    assert_eq!((plan.scenes, plan.remaining, plan.too_long), (2, 0, 0));
    let run = editor
        .run_story_analysis(&simulation, None, plan.run_id, &plan.approval)
        .await
        .unwrap();
    assert_eq!((run.analyzed, run.failed), (2, 0));

    let view = editor.story_analysis().unwrap();
    assert_eq!(view.pending, 0);
    let event = &view.scenes[1].events[0];
    assert!(view.scenes[1].simulated);
    assert_eq!(event.quote, "Le lendemain, Nora arrive.");
    assert_eq!(
        event.source.byte_range.slice(ONE),
        Some(event.quote.as_str())
    );
    assert!(project.catalog_entities(None).unwrap().is_empty());
    assert!(project.load_knowledge().unwrap().is_none());

    // An edit to the first scene leaves the second one's analysis in place, moved with its text.
    let chapter = root.join("manuscript/quai.md");
    let edited = fs::read_to_string(&chapter)
        .unwrap()
        .replace("attend le bac", "attend longtemps le dernier bac");
    let save = |text: &str| {
        let base = project.chapter(1).unwrap().revision().id;
        project.save_chapter(1, base, text).unwrap();
    };
    save(&edited);
    let view = editor.story_analysis().unwrap();
    assert_eq!(view.pending, 1);
    assert!(!view.scenes[0].analyzed);
    let event = &view.scenes[1].events[0];
    assert_eq!(
        event.source.byte_range.slice(&edited),
        Some(event.quote.as_str())
    );

    // An approval counts for exactly the scenes shown.
    let plan = editor.preview_story_analysis(&simulation, None).unwrap();
    assert_eq!(plan.scenes, 1);
    save(&edited.replace("dernier", "premier"));
    assert!(
        editor
            .run_story_analysis(&simulation, None, plan.run_id, &plan.approval)
            .await
            .is_err()
    );

    // One scene can be read again on request.
    let again = editor
        .preview_story_analysis(&simulation, Some(view.scenes[1].scene_id))
        .unwrap();
    assert_eq!(again.scenes, 1);
}

/// Answers each request with the next reply, as a local server does.
fn script(replies: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let (mut head, mut byte) = (Vec::new(), [0]);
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
            bodies.push(String::from_utf8(body).unwrap());
            let reply = json!({"choices": [{"finish_reason": "stop",
                "message": {"role": "assistant", "content": reply.to_string()}}]})
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
        bodies
    });
    (origin, handle)
}

#[tokio::test]
async fn a_model_reads_simulated_scenes_and_one_bad_reply_loses_only_its_scene() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Book");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let input = temp.path().join("quai.md");
    fs::write(&input, ONE).unwrap();
    Project::open(&root).unwrap().import(&input).unwrap();
    let simulation = PassageConnection::Simulation;
    let plan = editor.preview_story_analysis(&simulation, None).unwrap();
    editor
        .run_story_analysis(&simulation, None, plan.run_id, &plan.approval)
        .await
        .unwrap();

    let good = json!({
        "names": [{ "name": "Nora", "kind": "character" }],
        "time": { "relation": "later", "amount": 1, "unit": "day", "paragraph": 1, "quote": "Le lendemain" },
        "events": [{ "title": "Nora arrive", "state": "occurred", "who": ["Nora"], "after": [],
            "changes": [{ "subject": "Nora", "kind": "place", "value": "le quai", "believed_by": null }],
            "paragraph": 1, "quote": "Nora arrive" }],
    });
    let (endpoint, server) = script(vec![json!("Je ne sais pas."), good]);
    let connection = PassageConnection::Local(LocalPlan {
        endpoint,
        model: "fixture".into(),
        context_window: 32_768,
        max_output_tokens: 1_024,
        effort: None,
        api_key: None,
    });
    let plan = editor.preview_story_analysis(&connection, None).unwrap();
    assert_eq!(plan.scenes, 2, "a simulated result gives way to a model");
    let run = editor
        .run_story_analysis(&connection, None, plan.run_id, &plan.approval)
        .await
        .unwrap();
    assert_eq!((run.analyzed, run.failed), (1, 1));
    let bodies = server.join().unwrap();
    assert!(bodies[0].contains("Camille attend le bac") && !bodies[0].contains("Nora"));
    assert!(bodies[1].contains("[1] Le lendemain, Nora arrive."));

    let view = serde_json::to_value(editor.story_analysis().unwrap()).unwrap();
    assert_eq!(view["scenes"][1]["simulated"], false);
    assert_eq!(view["scenes"][1]["time"]["delay"]["unit"], "day");
    let event = &view["scenes"][1]["events"][0];
    assert_eq!(event["changes"][0]["value"], "le quai");
    assert_eq!(event["quote"], "Nora arrive");
    assert_eq!(view["names"][0]["name"], "Nora");
    assert_eq!(view["names"][0]["pages"], json!([]));

    // Only the scene that failed is asked for again, now with the name found.
    let next = editor.preview_story_analysis(&connection, None).unwrap();
    assert_eq!(next.scenes, 1);
}
