//! A provider of this computer that follows fixed rules in place of a model, so that a paired
//! benchmark can be tried without one. It finds sentences by shared words, corrects a few known
//! mistakes, and counts a token for four bytes and a cache by common prefix. What it measures is
//! the shape of the requests: never the quality of a text.

use crate::{
    passages_to_correct::correct,
    research_bench::fold,
    worlds::{MEN, WOMEN},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
};

/// Starts it and returns its origin.
pub(crate) fn start() -> io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let origin = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        let mut seen = Vec::new();
        for client in listener.incoming().flatten() {
            // A client that goes away only loses its own answer.
            let _ = serve(client, &mut seen);
        }
    });
    Ok(origin)
}

fn serve(mut client: TcpStream, seen: &mut Vec<String>) -> io::Result<()> {
    let (mut head, mut byte) = (Vec::new(), [0]);
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    client.read_exact(&mut body)?;
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let prompt = format!("{}{}", request["tools"], request["messages"]);
    let common = |other: &String| {
        let pairs = other.bytes().zip(prompt.bytes());
        pairs.take_while(|(left, right)| left == right).count()
    };
    let cached = seen.iter().map(common).max().unwrap_or(0) / 4;
    let delta = reply(&request);
    let finish = match delta.get("tool_calls") {
        Some(_) => "tool_calls",
        None => "stop",
    };
    let usage = json!({
        "prompt_tokens": prompt.len().div_ceil(4),
        "completion_tokens": delta.to_string().len().div_ceil(4),
        "total_tokens": null,
        "prompt_tokens_details": {"cached_tokens": cached},
    });
    seen.push(prompt);
    let event = |value: Value| format!("data: {value}\n\n");
    let body = [
        event(
            json!({"id": "stub", "choices": [{"index": 0, "delta": delta, "finish_reason": null}]}),
        ),
        event(
            json!({"id": "stub", "choices": [{"index": 0, "delta": {}, "finish_reason": finish}]}),
        ),
        event(json!({"id": "stub", "choices": [], "usage": usage})),
        "data: [DONE]\n\n".into(),
    ]
    .concat();
    write!(
        client,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// The words that tell one sentence from another, each cut to the beginning its forms share.
fn telling(text: &str) -> Vec<String> {
    let mut words: Vec<_> = fold(text)
        .split(' ')
        .filter(|word| word.chars().count() > 3)
        .map(|word| word.chars().take(6).collect::<String>())
        .collect();
    words.sort();
    words.dedup();
    words
}

fn reply(request: &Value) -> Value {
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let mut texts = Vec::new();
    let (mut passage, mut rules) = (String::new(), String::new());
    let mut instructions = Vec::new();
    let mut looked = false;
    // What the author adds: paragraphs of notes, and quotations of documents.
    let (mut notes, mut quotations) = (Vec::new(), Vec::new());
    for message in &messages {
        let content = message["content"].as_str().unwrap_or_default();
        match message["role"].as_str() {
            Some("system") => rules.push_str(content),
            Some("tool") => {
                looked = true;
                let value: Value = serde_json::from_str(content).unwrap_or_default();
                if value["hits"][0]["document"].is_number() {
                    quotations.extend(quoted(&value["hits"]));
                } else {
                    strings(&value, &mut texts);
                }
            }
            Some("user") => {
                let value: Value = serde_json::from_str(content).unwrap_or_default();
                for item in value["evidence"].as_array().into_iter().flatten() {
                    let text = item["text"].as_str().unwrap_or_default();
                    match item["role"].as_str().unwrap_or_default() {
                        "task" => rules.push_str(text),
                        "editorial_rules" => {}
                        // Plume adds its own after the brief of a scene, and before a question.
                        "author_instruction" => instructions.push(text.to_owned()),
                        "selection" => passage = text.to_owned(),
                        "author_notes" => {
                            strings(&serde_json::from_str(text).unwrap_or_default(), &mut notes);
                        }
                        "reference" => {
                            let value: Value = serde_json::from_str(text).unwrap_or_default();
                            quotations.extend(quoted(&value["excerpts"]));
                        }
                        _ => texts.push(text.to_owned()),
                    }
                }
            }
            _ => {}
        }
    }
    let is_scene = rules.contains("one field, markdown");
    let brief = |text: &&String| is_scene && text.starts_with("Écris");
    let asked = instructions.iter().find(brief).or(instructions.last());
    let asked = asked.cloned().unwrap_or_default();
    if rules.contains("field named replacement") {
        let is_known = |name: &str| texts.iter().any(|text| text.contains(name));
        let fixed = correct(&passage, &MEN, &WOMEN, is_known).unwrap_or(passage);
        // A correction changes only that; any other request gets one more sentence.
        let text = if asked.starts_with("Corrige") {
            fixed
        } else {
            format!("{fixed} Ses épaules pesaient.")
        };
        return json!({"role": "assistant", "content": json!({"replacement": text}).to_string()});
    }
    texts.push(passage);
    if rules.contains("Summarize the supplied chapter") {
        let text: Vec<_> = texts.iter().flat_map(|text| text.split("\n\n")).collect();
        let text = text
            .iter()
            .step_by(3)
            .take(12)
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        return json!({"role": "assistant", "content": json!({"summary": text}).to_string()});
    }
    let wanted = telling(&asked);
    let sentences: Vec<&str> = texts
        .iter()
        .flat_map(|text| text.split_inclusive(['.', '!', '?', '\n']))
        .map(str::trim)
        .filter(|text| text.len() > 12)
        .collect();
    let mut found: BTreeMap<&str, f64> = wanted.iter().map(|word| (word.as_str(), 0.0)).collect();
    let has: Vec<_> = sentences.iter().map(|text| telling(text)).collect();
    for words in &has {
        for word in words {
            if let Some(count) = found.get_mut(word.as_str()) {
                *count += 1.0;
            }
        }
    }
    let score = |words: &Vec<String>| -> f64 {
        let known = words.iter().filter_map(|word| found.get(word.as_str()));
        known.map(|count| 1.0 / (1.0 + count)).sum()
    };
    let mut ranked: Vec<_> = (0..sentences.len())
        .map(|index| (score(&has[index]), index))
        .collect();
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0).then(left.1.cmp(&right.1)));
    let shared = ranked.first().map_or(0, |(_, index)| {
        has[*index]
            .iter()
            .filter(|word| wanted.contains(word))
            .count()
    });
    if !looked && request["tools"].is_array() && shared * 2 < wanted.len() {
        let mut words: Vec<_> = asked
            .split(|letter: char| !letter.is_alphanumeric() && letter != '-')
            .filter(|word| word.chars().count() > 3)
            .collect();
        words.sort_by_key(|word| std::cmp::Reverse(word.chars().count()));
        words.dedup();
        words.truncate(4);
        let arguments = json!({"query": words.join(" "), "limit": 5}).to_string();
        return json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "stub", "type": "function",
            "function": {"name": "search_manuscript", "arguments": arguments}}]});
    }
    let mut best: Vec<_> = ranked
        .iter()
        .take(3)
        .filter(|(score, _)| *score > 0.0)
        .collect();
    best.sort_by_key(|(_, index)| *index);
    let text = best
        .iter()
        .map(|(_, index)| sentences[*index])
        .collect::<Vec<_>>()
        .join(" ");
    let text = if text.is_empty() {
        "Rien ne le dit.".to_owned()
    } else {
        text
    };
    let shared = |text: &str| {
        let words = telling(text);
        words.iter().filter(|word| wanted.contains(word)).count()
    };
    // The paragraph of a note on the subject, and all that is quoted under the nearest heading.
    let note = notes
        .iter()
        .flat_map(|text| text.split("\n\n"))
        .filter(|text| shared(text) > 0)
        .min_by_key(|text| std::cmp::Reverse(shared(text)));
    let quotation = quotations
        .iter()
        .filter(|(heading, _)| shared(heading) > 0)
        .min_by_key(|(heading, _)| std::cmp::Reverse(shared(heading)))
        .map(|(nearest, _)| {
            let under = quotations.iter().filter(|(heading, _)| heading == nearest);
            under
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        });
    let text = match (quotation, note) {
        (Some(quotation), _) => quotation,
        (None, Some(note)) => format!("{text} {note}"),
        (None, None) => text,
    };
    let content = if is_scene {
        json!({"markdown": text.replace(['#', '*'], "").trim()})
    } else {
        json!({"answer": text.chars().take(4_000).collect::<String>(), "quotes": []})
    };
    json!({"role": "assistant", "content": content.to_string()})
}

/// The excerpts of documents, each with its last heading.
fn quoted(excerpts: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let of = |it: &Value| {
        let heading = it["headings"].as_array().and_then(|all| all.last());
        (heading.map(text).unwrap_or_default(), text(&it["text"]))
    };
    let excerpts = excerpts.as_array();
    excerpts.into_iter().flatten().map(of).collect()
}

fn strings(value: &Value, texts: &mut Vec<String>) {
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings(item, texts)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, texts)),
        _ => {}
    }
}
