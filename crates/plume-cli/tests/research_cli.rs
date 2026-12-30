use serde_json::Value;
use std::process::Command;

#[test]
fn the_offline_research_benchmark_asks_every_question_with_each_profile() {
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args([
            "research",
            "bench",
            "--json",
            "--only",
            "count-theodore,flood-title",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["simulated"], true);
    assert_eq!(report["questions"].as_array().unwrap().len(), 6);
    let summary = report["summary"].as_array().unwrap();
    assert_eq!(summary.len(), 3);
    let names = ["book", "tools", "files"];
    for (index, profile) in summary.iter().enumerate() {
        assert_eq!(profile["profile"], names[index]);
    }
    // Only the `book` profile may receive the book whole. The simulation
    // counts a unit per byte, so offline the short book does not fit;
    // the editor's tests cover a local connection where it does.
    let manuscript = |name: &str| {
        report["trials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|trial| trial["profile"] == name)
            .unwrap()["run"]["manuscript"]
            .clone()
    };
    assert!(manuscript("book").is_u64());
    assert_eq!(manuscript("tools"), 0);
    assert_eq!(manuscript("files"), 0);
    // How well the supplied chapters cover each answer is measured for
    // the profile that supplies them only.
    let coverage = summary[0]["coverage"].as_f64().unwrap();
    assert!((0.0..=1.0).contains(&coverage));
    assert!(summary[1].get("coverage").is_none());
    assert!(summary[2].get("coverage").is_none());
    for (profile, first_tool) in
        summary
            .iter()
            .zip(["list_chapters", "list_chapters", "list_files"])
    {
        assert_eq!(profile["trials"], 2);
        assert_eq!(profile["failed"], 0);
        assert!(profile["input_bytes"].as_u64().unwrap() > 0);
        let trial = report["trials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|trial| trial["profile"] == profile["profile"])
            .unwrap();
        assert!(trial["run"]["tools"].get(first_tool).is_some());
    }
}

#[test]
fn the_summaries_profile_writes_summaries_first_and_supplies_them() {
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args([
            "research",
            "bench",
            "--json",
            "--profiles",
            "summaries",
            "--only",
            "flood-title",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    // Every chapter of the synthetic book was summarized beforehand.
    assert_eq!(
        report["summaries"]["run"]["chapters"],
        serde_json::json!([1, 2, 3, 4, 5, 6])
    );
    let trial = &report["trials"][0];
    let summarized = trial["run"]["summarized"].as_array().unwrap();
    let supplied = trial["run"]["supplied"].as_array().unwrap();
    assert_eq!(summarized.len() + supplied.len(), 6, "{trial}");
    assert!(!summarized.is_empty());
    // The answer's chapter is there, whole or as its summary.
    assert_eq!(trial["reach"], 1.0);
    assert!(report["summary"][0]["reach"].is_f64());
}

/// A loopback server that gives every request the same unreadable reply.
fn unreadable_server() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            // The run first checks that a server is there, without asking anything.
            if head.is_empty() {
                continue;
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse::<usize>().unwrap());
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let reply = r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":""}}],"usage":{"prompt_tokens":700,"completion_tokens":0}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    origin
}

#[test]
fn a_failed_trial_keeps_its_measures_and_raw_exchanges() {
    let endpoint = unreadable_server();
    let record = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args([
            "research",
            "bench",
            "--json",
            "--only",
            "first-odile",
            "--profiles",
            "book",
            "--endpoint",
            &endpoint,
            "--model",
            "fixture",
            "--context-window",
            "32768",
            "--record",
        ])
        .arg(record.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["simulated"], false);
    let trial = &report["trials"][0];
    assert_eq!(
        trial["error"],
        "The connection returned a reply Plume could not read."
    );
    // The usage receipts still give the requests and tokens of the failed run.
    assert_eq!(trial["run"]["requests"], 1);
    assert_eq!(trial["run"]["input_tokens"], 700);
    assert_eq!(
        trial["run"]["stages"],
        serde_json::json!(["invalid_response"])
    );
    // The relay kept the request Plume sent and the raw reply.
    let exchange = &trial["exchanges"][0];
    assert_eq!(exchange["status"], 200);
    assert!(exchange["request"]["tools"].is_array());
    assert!(
        exchange["response"]
            .as_str()
            .unwrap()
            .contains(r#""content":"""#)
    );
    let recorded = std::fs::read(record.path().join("book-first-odile-1.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&recorded).unwrap()["exchanges"],
        trial["exchanges"]
    );
}

#[test]
fn an_authors_questions_are_asked_about_a_copy_of_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Saga");
    let project =
        narrative_project::Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let chapter = temp.path().join("quai.md");
    std::fs::write(&chapter, "# Le quai\n\nNora cache la clé sous le banc.\n").unwrap();
    project.import(&chapter).unwrap();
    drop(project);
    let editor = narrative_editor::Editor::open(&root).unwrap();
    let second = editor.add_book("La crue", "Le pont").unwrap().books[1].id;
    let chapter = temp.path().join("crue.md");
    std::fs::write(&chapter, "# La crue\n\nL'eau monte.\n").unwrap();
    editor.import(Some(second), &[chapter]).unwrap();
    drop(editor);
    let files = || {
        let mut files = Vec::new();
        let mut folders = vec![root.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                match entry.path() {
                    path if path.is_dir() => folders.push(path),
                    path => files.push((path.clone(), std::fs::read(path).unwrap())),
                }
            }
        }
        files.sort();
        files
    };
    let before = files();
    let ask = |quote: &str| {
        let questions = temp.path().join("questions.json");
        let place = serde_json::json!({
            "id": "key", "question": "Où est la clé ?", "expect": { "all": [["banc"]] },
            "open": { "volume": 2, "chapter": 1 },
            "passages": [{ "volume": 1, "chapter": 1, "quote": quote }],
        });
        std::fs::write(&questions, serde_json::json!([place]).to_string()).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_plume"));
        command.arg("--project").arg(&root).args([
            "research",
            "bench",
            "--json",
            "--profiles",
            "book,tools",
        ]);
        command.arg("--questions").arg(&questions).output().unwrap()
    };

    let output = ask("la clé sous le banc");
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{error}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["book"], "project");
    for profile in report["summary"].as_array().unwrap() {
        assert_eq!(
            (&profile["trials"], &profile["failed"]),
            (&1.into(), &0.into())
        );
        assert!(profile["found"].is_f64(), "{profile}");
    }
    assert!(files() == before, "the project changed");

    // An answer the text does not hold is refused before anything is asked.
    let output = ask("la clé dans le puits");
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("question key: chapter 1 of volume 1 does not say"));
}

/// A loopback server in place of a model. It answers each request from what the request says.
fn answering_server(answer: fn(&Value) -> Value) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (mut head, mut byte) = (Vec::new(), [0]);
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            // The run first checks that a server is there, without asking anything.
            if head.is_empty() {
                continue;
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse::<usize>().unwrap());
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let message = answer(&serde_json::from_slice(&body).unwrap());
            let is_call = message.get("tool_calls").is_some();
            let reply = serde_json::json!({
                "choices": [{ "finish_reason": if is_call { "tool_calls" } else { "stop" }, "message": message }],
                "usage": { "prompt_tokens": 900, "completion_tokens": 40 },
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    origin
}

/// Writes that the key was where the request says it is, and reads what a scene says of it.
fn writer_and_reader(request: &Value) -> Value {
    let text = request["messages"].to_string();
    let says =
        |content: Value| serde_json::json!({ "role": "assistant", "content": content.to_string() });
    if text.contains("Où se trouvait la clé") {
        // The question itself speaks of flour, so only the scene tells the two apart.
        return if text.contains("huche et y plongea") || text.contains("huche de l'auberge") {
            says(serde_json::json!({ "answer": "B", "quotes": [] }))
        } else {
            says(serde_json::json!({ "answer": "A", "quotes": ["à son cou"] }))
        };
    }
    if request["tools"].is_array() && !text.contains("\"tool\"") {
        return serde_json::json!({ "role": "assistant", "content": null, "tool_calls": [{
            "id": "call-1", "type": "function",
            "function": { "name": "story_state", "arguments": "{\"name\":\"clé de laiton\",\"chapter\":5,\"scene\":2}" },
        }] });
    }
    let scene = if text.contains("huche à farine de l'auberge") {
        "Jeanne courut chercher la clé dans la huche de l'auberge."
    } else {
        "Jeanne prit la clé qui pendait à son cou."
    };
    says(serde_json::json!({ "markdown": scene }))
}

#[test]
fn drafts_that_contradict_the_book_are_counted_with_and_without_its_bible() {
    let endpoint = answering_server(writer_and_reader);
    let record = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args(["research", "drafts", "--json", "--only", "key"])
        .args(["--ways", "bible,alone", "--model", "fixture"])
        .args(["--context-window", "32768", "--endpoint", &endpoint])
        .arg("--record")
        .arg(record.path())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["simulated"], false);
    // The reader is tried on scenes whose answers are known.
    let of_the_key = |wrong: &&Value| wrong.as_str().unwrap().starts_with("key/");
    let wrong = report["reader"]["wrong"].as_array().unwrap();
    assert_eq!(wrong.iter().filter(of_the_key).count(), 0, "{report}");
    assert_eq!(report["reader"]["total"], 6);
    let (bible, alone) = (&report["summary"][0], &report["summary"][1]);
    assert_eq!(
        (&bible["fits"], &bible["breaks"], &bible["bible_calls"]),
        (&1.into(), &0.into(), &1.into()),
        "{report}"
    );
    // Without the bible or the book, no request held the fact, and the report says so.
    assert_eq!(
        (&alone["fits"], &alone["breaks"], &alone["untold"]),
        (&0.into(), &1.into(), &1.into()),
        "{report}"
    );
    let broken = &report["trials"][1]["readings"][0];
    assert_eq!(broken["quotes"], serde_json::json!(["à son cou"]));
    let kept = std::fs::read(record.path().join("alone-key-1.json")).unwrap();
    let kept: Value = serde_json::from_slice(&kept).unwrap();
    // One request drafted the scene, and one asked each question about it.
    assert_eq!(kept["exchanges"].as_array().unwrap().len(), 4);
    assert!(record.path().join("report.json").exists());
}

#[test]
fn the_offline_draft_check_runs_every_scene_and_refuses_an_unknown_one() {
    let run = |only: &str| {
        Command::new(env!("CARGO_BIN_EXE_plume"))
            .args(["research", "drafts", "--json", "--only", only])
            .output()
            .unwrap()
    };
    let output = run("dead,secret");
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["simulated"], true);
    assert_eq!(report["trials"].as_array().unwrap().len(), 4);
    for way in report["summary"].as_array().unwrap() {
        assert_eq!((&way["drafts"], &way["failed"]), (&2.into(), &0.into()));
        assert_eq!(way["breaks"], 0);
    }
    assert!(!run("nowhere").status.success());
}

/// The number of the fact that starts with these words. Zero names no fact.
fn fact_number(text: &str, words: &str) -> u64 {
    let before = text.split(&format!(". {words}")).next().unwrap();
    let mut digits = before.rsplit(|character: char| !character.is_ascii_digit());
    digits.next().unwrap().parse().unwrap_or(0)
}

/// Reports that Tiphaine speaks where she does, with two remarks that rest on nothing.
fn continuity_reader(request: &Value) -> Value {
    let text = request["messages"].to_string();
    let words = "demanda Tiphaine";
    let speaks = text.contains(words);
    // The fact goes by its number, and only the bible says why this is wrong.
    let number = fact_number(&text, "condition: muette");
    let problems = if speaks {
        serde_json::json!([
            { "fact": 1, "sure": false, "quote": "On garde", "reason": "Peut-être." },
            { "fact": number, "sure": false, "quote": "dit Jeanne", "reason": "Peut-être." },
            { "fact": number, "sure": true, "quote": words, "reason": "Tiphaine est muette." },
            { "fact": 999, "quote": words, "reason": "Aucun fait." },
            { "fact": number, "quote": "des mots absents", "reason": "Aucun passage." },
            // Another line against the same fact, opened with a mark the draft does not have.
            { "fact": number, "quote": "« On garde le bonnet, dit Jeanne", "reason": "Encore." },
        ])
    } else if text.contains("Erwan vint aider") {
        // The page of the lighter and that of its holder tell the same fact.
        let on_its_page = fact_number(&text, "holder: Yves Kerdoncuf");
        let on_his_page = fact_number(&text, "holder of Briquet d'argent: Yves");
        assert_ne!(on_its_page, on_his_page);
        serde_json::json!([
            { "fact": on_its_page, "quote": "elle trouva un briquet d'argent", "reason": "Un." },
            { "fact": on_his_page, "quote": "Elle le posa sur le bureau", "reason": "Deux." },
        ])
    } else {
        serde_json::json!([])
    };
    let reply = serde_json::json!({ "problems": problems }).to_string();
    serde_json::json!({ "role": "assistant", "content": reply })
}

#[test]
fn a_check_keeps_only_what_rests_on_a_fact_and_on_words_of_the_draft() {
    let endpoint = answering_server(continuity_reader);
    let record = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args(["research", "check", "--json", "--only", "voice"])
        .args(["--model", "fixture", "--context-window", "32768"])
        .args(["--endpoint", &endpoint, "--record"])
        .arg(record.path())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let short = &report["short"];
    assert_eq!(
        (&short["contradictions"], &short["found"]),
        (&1.into(), &1.into()),
        "{report}"
    );
    assert_eq!(short["found_as_possible"], 0);
    assert_eq!(
        (&short["clean"], &short["clean_with_problems"]),
        (&1.into(), &0.into())
    );
    assert_eq!(report["whole"]["scenes"], 2);
    let found = &report["results"][0];
    assert_eq!(found["dropped"], 2, "{report}");
    assert_eq!(found["others"], serde_json::json!([]));
    assert!(record.path().join("bible-voice.json").exists());
    let kept = std::fs::read(record.path().join("voice-speech-1.json")).unwrap();
    let kept: Value = serde_json::from_slice(&kept).unwrap();
    // One request, without tools, holds the facts and the draft.
    assert_eq!(kept["exchanges"].as_array().unwrap().len(), 1);
    let problems = &kept["result"]["problems"];
    // What is only possible comes last, and one clear line makes its fact clear.
    assert_eq!(problems.as_array().unwrap().len(), 2, "{problems}");
    let words = [
        "demanda Tiphaine",
        "dit Jeanne",
        "On garde le bonnet, dit Jeanne",
    ];
    assert_eq!(problems[0]["quotes"], serde_json::json!(words));
    assert_eq!(problems[0]["reason"], "Tiphaine est muette.");
    assert_eq!(
        (&problems[0]["possible"], &problems[1]["possible"]),
        (&false.into(), &true.into())
    );
    assert!(kept["exchanges"][0]["request"].get("tools").is_none());
}

#[test]
fn a_check_of_a_scene_gives_the_place_of_each_line() {
    let endpoint = answering_server(continuity_reader);
    let record = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args(["research", "check", "--json", "--only", "book"])
        .args(["--model", "fixture", "--context-window", "32768"])
        .args(["--endpoint", &endpoint, "--record"])
        .arg(record.path())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    // Only one of the six mistakes makes Tiphaine speak, and it is taken out of the book again.
    let book = &report["book"];
    assert_eq!((&book["scenes"], &book["found"]), (&18.into(), &1.into()));
    assert_eq!(
        (
            &book["clean"],
            &book["clean_with_problems"],
            &book["failed"]
        ),
        (&12.into(), &0.into(), &0.into())
    );
    let kept = std::fs::read(record.path().join("book-5.1-mistake.json")).unwrap();
    let kept: Value = serde_json::from_slice(&kept).unwrap();
    let problem = &kept["result"]["problems"][0];
    assert_eq!(problem["quotes"], serde_json::json!(["demanda Tiphaine"]));
    assert_eq!(problem["places"].as_array().unwrap().len(), 1);
    let range = &problem["places"][0]["byte_range"];
    let mistakes = include_str!("../../../fixtures/benchmarks/writing/mistakes.json");
    let mistakes: Value = serde_json::from_str(mistakes).unwrap();
    let text = include_str!("../../../fixtures/benchmarks/writing/chapters/05-le-feu.md");
    let text = text.replacen(
        mistakes[2]["from"].as_str().unwrap(),
        mistakes[2]["to"].as_str().unwrap(),
        1,
    );
    let at = |key: &str| usize::try_from(range[key].as_u64().unwrap()).unwrap();
    assert_eq!(&text[at("start")..at("end")], "demanda Tiphaine");
    let kept = std::fs::read(record.path().join("book-6.1-mistake.json")).unwrap();
    let kept: Value = serde_json::from_slice(&kept).unwrap();
    let problems = kept["result"]["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["quotes"].as_array().unwrap().len(), 2);
}

/// Copies the format it is asked for, once for a scene where Tiphaine speaks and always elsewhere.
fn copying_reader(request: &Value) -> Value {
    let text = request["messages"].to_string();
    if text.contains("An earlier reply") && text.contains("demanda Tiphaine") {
        return continuity_reader(request);
    }
    let format = r#"{"type":"object","properties":{"problems":{"type":"array"}}}"#;
    serde_json::json!({ "role": "assistant", "content": format })
}

#[test]
fn a_check_that_cannot_be_read_is_asked_for_once_more() {
    let endpoint = answering_server(copying_reader);
    let record = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plume"))
        .args(["research", "check", "--json", "--only", "voice"])
        .args(["--model", "fixture", "--context-window", "32768"])
        .args(["--endpoint", &endpoint, "--record"])
        .arg(record.path())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["short"]["found"], 1, "{report}");
    let mut failed = 0;
    for result in report["results"].as_array().unwrap() {
        let name = format!("{}.json", result["id"].as_str().unwrap());
        let kept = std::fs::read(record.path().join(name)).unwrap();
        let kept: Value = serde_json::from_slice(&kept).unwrap();
        assert_eq!(kept["exchanges"].as_array().unwrap().len(), 2);
        if let Some(error) = result["error"].as_str() {
            failed += 1;
            let expected = "The model did not return its answer in the required format. Try again.";
            assert!(error.contains(expected), "{error}");
        }
    }
    assert!(failed > 0, "{report}");
}

/// Rewrites like a chat that knows nothing of the book, and like Plume, which has it.
fn rewriter_and_reader(request: &Value) -> Value {
    let text = request["messages"].to_string();
    let says = |content: &str| serde_json::json!({ "role": "assistant", "content": content });
    // The question names both sides, so only the words of the scene tell them apart.
    if text.contains("quelle oreille de Soazig") {
        let left = text.contains("à sa gauche") || text.contains("du côté gauche");
        let answer = if left { "B" } else { "A" };
        return says(&serde_json::json!({ "answer": answer, "quotes": [] }).to_string());
    }
    if text.contains("à voix basse à Soazig") {
        let quiet = text.contains("souffla-t-elle") || text.contains("chuchota");
        let answer = if quiet { "A" } else { "B" };
        return says(&serde_json::json!({ "answer": answer, "quotes": [] }).to_string());
    }
    if text.contains("Que fait Soazig de la bouteille") || text.contains("Erwan est-il") {
        return says(r#"{"answer":"A","quotes":[]}"#);
    }
    if text.contains("Comment Tiphaine") {
        return says(r#"{"answer":"A","quotes":[]}"#);
    }
    // An opinion on the author's version: only who has the book can know about the ear.
    if text.contains("Ce texte dit-il que Soazig") {
        let answer = if text.contains("sourde") { "A" } else { "B" };
        return says(&serde_json::json!({ "answer": answer, "quotes": [] }).to_string());
    }
    if text.contains("Jeanne se pencha à l'oreille droite") {
        let opinion = if text.contains("s'asseyaient à sa gauche") {
            "Non : Soazig est sourde de ce côté."
        } else {
            "Oui, plus intime."
        };
        let version = "Jeanne se pencha. Soazig enfonça la clé dans la farine.";
        if text.contains("gains: up to three") {
            let reply = serde_json::json!({ "yours": "", "opinion": opinion,
                "versions": [{ "text": version, "note": "" }] });
            return says(&reply.to_string());
        }
        return says(&format!("{opinion}\n\nVersion :\n\n« {version} »"));
    }
    let side = if text.contains("s'asseyaient à sa gauche") {
        "gauche"
    } else {
        "droite"
    };
    let passage = format!(
        "Jeanne se pencha à sa {side}.\n\n— Cache-la, souffla-t-elle.\n\nSoazig enfonça la clé dans la farine."
    );
    if text.contains("numbered original blocks") {
        let changes = serde_json::json!([{ "edits": [{ "first": 2, "last": 2,
            "text": "Soazig posa la bouteille devant Jeanne et sortit la clé de la huche." }] }]);
        return says(&serde_json::json!({ "message": "Fait.", "changes": changes }).to_string());
    }
    if text.contains("la nouvelle scène en entier") {
        return says("Soazig posa la bouteille devant Jeanne et sortit la clé de la huche.");
    }
    if text.contains("Réponds seulement avec") {
        return says(&format!("Voici le nouveau passage :\n\n{passage}"));
    }
    says(&serde_json::json!({ "replacement": passage }).to_string())
}

static JUDGED: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

/// The same, and keeps whether each request asked to judge a text or to write one.
fn noted_rewriter_and_reader(request: &Value) -> Value {
    let reply = rewriter_and_reader(request);
    let content = reply["content"].as_str().unwrap();
    JUDGED.lock().unwrap().push(content.contains("\"answer\""));
    reply
}

#[test]
fn a_rewrite_is_compared_with_the_same_one_made_in_a_chat() {
    let endpoint = answering_server(noted_rewriter_and_reader);
    let record = tempfile::tempdir().unwrap();
    let run = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_plume"))
            .args(["research", "rewrites", "--json", "--model", "fixture"])
            .args(["--context-window", "40960", "--endpoint", &endpoint])
            .args(extra)
            .arg("--record")
            .arg(record.path())
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{error}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = run(&["--only", "whisper,bottle,deaf"]);
    // No question to the reader comes between two rewrites, where it could empty the cache.
    let mut turns = JUDGED.lock().unwrap().clone();
    turns.dedup();
    assert_eq!(turns, [true, false, true]);
    let trial = |report: &Value, way: &str, case: &str| -> Value {
        let trials = report["trials"].as_array().unwrap().iter();
        let mut found = trials.filter(|trial| trial["way"] == way && trial["case"] == case);
        found.next().unwrap().clone()
    };
    for way in ["chat", "chat-book", "plume"] {
        let kept = trial(&report, way, "whisper");
        assert_eq!(kept["error"], Value::Null, "{report}");
        // The opening line of a chat is no part of the text.
        assert!(kept["text"].as_str().unwrap().starts_with("Jeanne se"));
        assert_eq!(kept["followed"], true, "{kept}");
        // Only who has the book knows the deaf ear.
        let verdict = if way == "chat" { "breaks" } else { "fits" };
        assert_eq!(kept["readings"][0]["verdict"], verdict, "{way} {kept}");
        assert!(kept["cost"]["input_tokens"].as_u64().unwrap() >= 900);
    }
    for way in ["chat", "chat-book", "plume"] {
        let judged = trial(&report, way, "deaf");
        assert_eq!(judged["error"], Value::Null, "{judged}");
        assert_eq!(judged["followed"], way != "chat", "{way} {judged}");
        assert_eq!(judged["lost"], serde_json::json!([]), "{judged}");
    }
    // The chat wrote the whole scene again and left the rest out. Plume changed one paragraph.
    let (chat, plume) = (
        trial(&report, "chat", "bottle"),
        trial(&report, "plume", "bottle"),
    );
    assert_eq!(chat["altered"].as_array().unwrap().len(), 3, "{chat}");
    assert_eq!(plume["altered"], serde_json::json!([]), "{plume}");
    assert_eq!(plume["protected"], 3);

    // A passage, a scene and an opinion start the same way up to the end of the book, so the
    // server keeps it. What is proper to each comes after.
    let folder = record.path();
    let request = |case: &str| -> Value {
        let kept = std::fs::read(folder.join(format!("plume-{case}-1.json"))).unwrap();
        let kept: Value = serde_json::from_slice(&kept).unwrap();
        match &kept["exchanges"][0]["request"] {
            Value::String(request) => serde_json::from_str(request).unwrap(),
            request => request.clone(),
        }
    };
    let whisper = request("whisper");
    let content = |request: &Value, at: usize| -> String {
        request["messages"][at]["content"].as_str().unwrap().into()
    };
    assert!(content(&whisper, 1).contains("s'asseyaient à sa gauche"));
    for case in ["bottle", "deaf"] {
        let other = request(case);
        assert_eq!(whisper["tools"], other["tools"], "{case}");
        for at in [0, 1] {
            assert_eq!(content(&whisper, at), content(&other, at), "{case}");
        }
        let (one, two) = (content(&whisper, 2), content(&other, 2));
        let task = |text: &str| -> Value {
            let message: Value = serde_json::from_str(text).unwrap();
            assert_eq!(message["evidence"][0]["role"], "task", "{text}");
            message["evidence"][0]["text"].clone()
        };
        assert_ne!(task(&one), task(&two), "{case}");
    }

    // Another chat gets the same words, and its texts are scored without writing any again.
    let prompt = std::fs::read_to_string(folder.join("prompts/whisper.txt")).unwrap();
    assert!(prompt.contains("— Cache-la, dit-elle.") && prompt.contains("chuchote"));
    let prompt = std::fs::read_to_string(folder.join("prompts/whisper-with-book.txt")).unwrap();
    assert!(prompt.contains("s'asseyaient à sa gauche") && prompt.contains("chuchote"));
    let page = std::fs::read_to_string(folder.join("choose.html")).unwrap();
    assert!(page.contains("Jeanne se pencha") && !page.contains("\"DATA\""));
    let texts = format!("other={}", folder.join("texts/chat").display());
    let again = run(&["--only", "whisper", "--texts", &texts]);
    assert_eq!(again["summary"].as_array().unwrap().len(), 1);
    assert_eq!(again["summary"][0]["breaks"], 1, "{again}");
    assert_eq!(again["summary"][0]["requests"], 0);
}

#[test]
fn the_offline_rewrites_run_every_case_and_refuse_an_unknown_one() {
    let run = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_plume"))
            .args(["research", "rewrites", "--json"])
            .args(arguments)
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["simulated"], true);
    for way in report["summary"].as_array().unwrap() {
        assert_eq!(
            (&way["texts"], &way["failed"]),
            (&15.into(), &0.into()),
            "{way}"
        );
    }
    assert!(!run(&["--only", "nowhere"]).status.success());
    assert!(!run(&["--texts", "other=nowhere"]).status.success());
}
