//! Measures of the runs that consulted the book, read from the project's
//! own receipts, and a benchmark that asks fixed questions about a
//! synthetic book to compare tool profiles. Reports carry counts, bytes,
//! tokens and timings only: never manuscript text, tool arguments or
//! answers.

use clap::Subcommand;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

#[derive(Subcommand)]
pub(super) enum ResearchCommand {
    /// Summarize recent runs that consulted the book: requests, tokens,
    /// tool results and where each request's input went.
    Report {
        /// Only runs recorded in the last this many hours.
        #[arg(long, default_value_t = 24.0)]
        hours: f64,
        #[arg(long)]
        json: bool,
    },
    /// Ask the bundled questions about the synthetic book and score the
    /// answers, once per tool profile.
    Bench(Box<crate::research_bench::BenchArgs>),
    /// Have a local model summarize every chapter whose current text has
    /// no summary. Without `--approve` it only shows what would be sent.
    Summarize(Box<SummarizeArgs>),
    /// Make the edits of a file in copies of an analyzed project, and compare
    /// reading only the changed paragraphs with reading each scene again.
    Updates(Box<crate::update_bench::UpdateBenchArgs>),
    /// Draft scenes of a synthetic book that tempt the model to contradict it,
    /// with and without the story bible, and count the contradictions.
    Drafts(Box<crate::draft_bench::DraftBenchArgs>),
    /// Check scenes with known contradictions against the story bible of the
    /// synthetic book, and count what the check misses and invents.
    Check(Box<crate::check_bench::CheckBenchArgs>),
    /// Rewrite passages and scenes of the synthetic book in a plain chat and with Plume, on the
    /// same model, and score the texts. With `--record` it also writes a page to choose blind.
    Rewrites(Box<crate::rewrite_bench::RewriteBenchArgs>),
}

#[derive(clap::Args)]
pub(super) struct SummarizeArgs {
    /// An OpenAI-compatible local endpoint.
    #[arg(long)]
    endpoint: String,
    #[arg(long)]
    model: String,
    #[arg(long)]
    context_window: usize,
    /// The output limit of each request. A reasoning model thinks before
    /// it writes, so this is larger than the summary needs.
    #[arg(long, default_value_t = 8192)]
    max_output_tokens: usize,
    /// The reasoning effort to request: a summary needs little, and a long
    /// chain of thought can outrun the output limit.
    #[arg(long, default_value = "low")]
    effort: String,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
    /// Send the requests shown by the preview.
    #[arg(long)]
    approve: bool,
    #[arg(long)]
    json: bool,
}

pub(super) fn summarize(
    root: &Path,
    book: Option<usize>,
    args: SummarizeArgs,
) -> Result<(), Box<dyn Error>> {
    use narrative_editor::{Editor, LocalPlan, PassageConnection};
    let api_key = match &args.api_key_env {
        Some(name) => {
            let key = std::env::var(name).map_err(|_| format!("{name} is not set"))?;
            Some(narrative_providers::ApiKey::new(&key)?)
        }
        None => None,
    };
    let connection = PassageConnection::Local(LocalPlan {
        endpoint: args.endpoint,
        model: args.model,
        context_window: args.context_window,
        max_output_tokens: args.max_output_tokens,
        effort: Some(args.effort),
        api_key,
    });
    let book = crate::open_project(root, book)?
        .current_book()
        .map(|book| book.id);
    let editor = Editor::open(root)?;
    let preview = editor.preview_chapter_summaries(&connection, book, None)?;
    if !args.approve {
        if args.json {
            return crate::print_json(&preview);
        }
        println!(
            "{} chapter(s) to summarize with {} ({} already current): {} input units, up to {} output tokens each. Run again with --approve to send them.",
            preview.chapters.len(),
            preview.model,
            preview.current,
            preview.input_units,
            preview.output_limit
        );
        return Ok(());
    }
    let run = crate::remote::runtime()?.block_on(editor.run_chapter_summaries(
        &connection,
        book,
        None,
        preview.run_id,
        &preview.approval,
    ))?;
    if args.json {
        return crate::print_json(&run);
    }
    println!(
        "Summarized {} chapter(s), {} failed: {} input tokens ({} cached), {} output tokens.",
        run.chapters.len(),
        run.failed.len(),
        run.input_tokens,
        run.cached_input_tokens,
        run.output_tokens
    );
    Ok(())
}

pub(super) fn report(root: &Path, hours: f64, json: bool) -> Result<(), Box<dyn Error>> {
    let since = SystemTime::now()
        .checked_sub(Duration::from_secs_f64(hours.max(0.0) * 3600.0))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let state = root.join(".narrative");
    if !root.join("narrative.toml").is_file() || !state.is_dir() {
        return Err(format!("{} is not a Plume project", root.display()).into());
    }
    let runs = collect(&state, since)?;
    if json {
        return crate::print_json(&runs);
    }
    if runs.is_empty() {
        println!("No run consulted the book in the last {hours} hours.");
    }
    for run in &runs {
        print!("{}", render(run));
    }
    Ok(())
}

/// One run that may have consulted the book.
#[derive(Debug, Default, Serialize)]
pub(crate) struct RunReport {
    pub run_id: String,
    /// The record folder: assistant, editorial-reviews, authoring…
    pub kind: String,
    pub recorded: u64,
    pub requests: u64,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub latency_ms: u64,
    /// Requests whose provider reported no usage.
    pub unmeasured_requests: u64,
    pub tools: BTreeMap<String, ToolTotals>,
    /// Bytes of every request together, by part.
    pub input_bytes: BTreeMap<String, u64>,
    pub without_tools: bool,
    pub reformatted: bool,
    /// Chapters supplied whole in the request.
    pub manuscript: u64,
    /// Their numbers, in book order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub supplied: Vec<u64>,
    /// The chapters supplied as their summary, in book order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub summarized: Vec<u64>,
    /// Calls the model asked for after its research ended.
    pub late_calls: u64,
    pub stages: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct ToolTotals {
    pub calls: u64,
    pub result_bytes: u64,
    pub repeated: u64,
    pub errors: u64,
    /// Searches that found nothing.
    pub empty: u64,
}

/// Every run recorded under `state` since `since`, oldest first.
pub(crate) fn collect(state: &Path, since: SystemTime) -> Result<Vec<RunReport>, Box<dyn Error>> {
    let mut runs = BTreeMap::new();
    let mut folders = vec![state.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                if path.file_name().is_some_and(|name| name != "snapshots") {
                    folders.push(path);
                }
                continue;
            }
            let modified = metadata.modified()?;
            if path.extension().is_none_or(|extension| extension != "json") || modified < since {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&fs::read(&path)?) else {
                continue;
            };
            let kind = path
                .strip_prefix(state)
                .ok()
                .and_then(|relative| relative.components().next())
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .unwrap_or_default();
            let recorded = modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs());
            let mut found = Vec::new();
            executions(&value, &mut found);
            for execution in found {
                let Some(run) = read_execution(execution, &kind, recorded) else {
                    continue;
                };
                runs.entry(run.run_id.clone()).or_insert(run);
            }
        }
    }
    let mut runs = runs.into_values().collect::<Vec<_>>();
    runs.sort_by_key(|run| run.recorded);
    Ok(runs)
}

/// Every execution in `value` whose receipt records research.
fn executions<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(object) => {
            if object.contains_key("run_id") && object["receipt"]["research"].is_object() {
                found.push(value);
            }
            for child in object.values() {
                executions(child, found);
            }
        }
        Value::Array(items) => {
            for child in items {
                executions(child, found);
            }
        }
        _ => {}
    }
}

/// The measures of one execution whose receipt records research.
pub(crate) fn read_execution(execution: &Value, kind: &str, recorded: u64) -> Option<RunReport> {
    let research = &execution["receipt"]["research"];
    let mut run = RunReport {
        run_id: execution["run_id"].as_str()?.to_owned(),
        kind: kind.to_owned(),
        recorded,
        requests: research["requests"].as_u64().unwrap_or(0),
        without_tools: research["without_tools"].as_bool().unwrap_or(false),
        reformatted: research["reformatted"].as_bool().unwrap_or(false),
        manuscript: research["plan"]["manuscript"].as_u64().unwrap_or(0),
        supplied: research["plan"]["supplied"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect(),
        summarized: research["plan"]["summarized"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect(),
        late_calls: research["late_calls"].as_u64().unwrap_or(0),
        ..RunReport::default()
    };
    for call in research["calls"].as_array().into_iter().flatten() {
        let totals = run
            .tools
            .entry(call["tool"].as_str().unwrap_or("?").to_owned())
            .or_default();
        totals.calls += 1;
        totals.result_bytes += call["result_bytes"].as_u64().unwrap_or(0);
        totals.repeated += u64::from(call["repeated"].as_bool().unwrap_or(false));
        totals.errors += u64::from(call["error"].as_bool().unwrap_or(false));
        totals.empty += u64::from(call["empty"].as_bool().unwrap_or(false));
    }
    let measures = research["measures"].as_array().cloned().unwrap_or_default();
    for measure in &measures {
        let tokens = |key: &str| measure[key].as_u64();
        match tokens("input_tokens") {
            Some(input) => run.input_tokens += input,
            None => run.unmeasured_requests += 1,
        }
        run.cached_input_tokens += tokens("cached_input_tokens").unwrap_or(0);
        run.output_tokens += tokens("output_tokens").unwrap_or(0);
        run.latency_ms += tokens("latency_ms").unwrap_or(0);
        run.stages
            .push(measure["stage"].as_str().unwrap_or("?").to_owned());
        let mut add = |part: String, bytes: u64| *run.input_bytes.entry(part).or_default() += bytes;
        add(
            "instruction".into(),
            tokens("instruction_bytes").unwrap_or(0),
        );
        add(
            "tool_declarations".into(),
            tokens("tool_bytes").unwrap_or(0),
        );
        add("tool_history".into(), tokens("history_bytes").unwrap_or(0));
        for (role, bytes) in measure["evidence_bytes"].as_object().into_iter().flatten() {
            add(format!("evidence:{role}"), bytes.as_u64().unwrap_or(0));
        }
    }
    if measures.is_empty() {
        // Runs recorded before measures: the count of requests only.
        run.unmeasured_requests = run.requests;
    }
    Some(run)
}

/// The measures of a run from its per-request usage receipts, for a run
/// that failed before its final receipt recorded research. Tool results
/// are not in these receipts, so only call counts are known.
pub(crate) fn read_usage(state: &Path, run_id: &str) -> Option<RunReport> {
    let mut attempts = Vec::new();
    for entry in fs::read_dir(state.join("usage")).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(number) = name
            .strip_prefix(run_id)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|number| number.parse::<u64>().ok())
        else {
            continue;
        };
        let value: Value = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
        attempts.push((number, value));
    }
    if attempts.is_empty() {
        return None;
    }
    attempts.sort_by_key(|(number, _)| *number);
    let mut run = RunReport {
        run_id: run_id.to_owned(),
        kind: "usage".into(),
        requests: attempts.len() as u64,
        ..RunReport::default()
    };
    for (_, attempt) in &attempts {
        let result = &attempt["result"];
        let usage = &result["usage"];
        match usage["input_tokens"].as_u64() {
            Some(input) => run.input_tokens += input,
            None => run.unmeasured_requests += 1,
        }
        run.cached_input_tokens += usage["cached_input_tokens"].as_u64().unwrap_or(0);
        run.output_tokens += usage["output_tokens"].as_u64().unwrap_or(0);
        run.latency_ms += result["latency_ms"].as_u64().unwrap_or(0);
        run.stages
            .push(result["outcome"].as_str().unwrap_or("?").to_owned());
        for call in result["tool_calls"].as_array().into_iter().flatten() {
            let tool = call["name"].as_str().unwrap_or("?").to_owned();
            run.tools.entry(tool).or_default().calls += 1;
        }
    }
    Some(run)
}

fn render(run: &RunReport) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    let short = run.run_id.get(..8).unwrap_or(&run.run_id);
    let _ = writeln!(
        text,
        "run {short} ({}) · {} request(s) · input {} tokens ({} cached) · output {} · {:.1} s",
        run.kind,
        run.requests,
        run.input_tokens,
        run.cached_input_tokens,
        run.output_tokens,
        run.latency_ms as f64 / 1000.0
    );
    if run.unmeasured_requests > 0 {
        let _ = writeln!(
            text,
            "  {} request(s) without usage",
            run.unmeasured_requests
        );
    }
    if !run.stages.is_empty() {
        let _ = writeln!(text, "  stages: {}", run.stages.join(" → "));
    }
    let total = run.input_bytes.values().sum::<u64>().max(1);
    for (part, bytes) in &run.input_bytes {
        if *bytes > 0 {
            let _ = writeln!(
                text,
                "  input {part:<28} {bytes:>9} B {:>5.1} %",
                *bytes as f64 * 100.0 / total as f64
            );
        }
    }
    for (tool, totals) in &run.tools {
        let _ = writeln!(
            text,
            "  tool  {tool:<28} {:>3} call(s) {:>9} B{}{}{}",
            totals.calls,
            totals.result_bytes,
            if totals.repeated > 0 {
                format!(" · {} repeated", totals.repeated)
            } else {
                String::new()
            },
            if totals.errors > 0 {
                format!(" · {} error(s)", totals.errors)
            } else {
                String::new()
            },
            if totals.empty > 0 {
                format!(" · {} found nothing", totals.empty)
            } else {
                String::new()
            },
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_report_reads_measures_from_any_record_once_per_run() {
        let scratch = tempfile::tempdir().unwrap();
        let state = scratch.path().join(".narrative");
        let execution = json!({"run_id": "1234567890", "receipt": {"research": {
        "requests": 2, "reformatted": true,
        "calls": [
            {"round": 1, "tool": "find_mentions", "detail": "Odile", "result_bytes": 900},
            {"round": 1, "tool": "find_mentions", "detail": "Odile", "result_bytes": 900, "repeated": true},
            {"round": 2, "tool": "search_manuscript", "detail": "Odile", "result_bytes": 80, "empty": true},
        ],
        "measures": [
            {"stage": "research", "instruction_bytes": 100, "tool_bytes": 50, "history_bytes": 0,
             "evidence_bytes": {"selection": 3000}, "input_tokens": 1200, "cached_input_tokens": 1000,
             "output_tokens": 40, "latency_ms": 1500},
            {"stage": "reformat", "instruction_bytes": 120, "tool_bytes": 0, "history_bytes": 0,
             "evidence_bytes": {"supporting_excerpt": 200}, "input_tokens": null,
             "output_tokens": 30, "latency_ms": 500},
        ]}}});
        for folder in ["assistant", "editorial-reviews"] {
            fs::create_dir_all(state.join(folder)).unwrap();
            // The same run seen twice, as a turn and as a stored review.
            fs::write(
                state.join(folder).join("record.json"),
                json!({"turns": [{"reply": {"execution": execution}}]}).to_string(),
            )
            .unwrap();
        }
        let runs = collect(&state, SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!(
            (run.requests, run.input_tokens, run.cached_input_tokens),
            (2, 1200, 1000)
        );
        assert_eq!(
            (run.output_tokens, run.latency_ms, run.unmeasured_requests),
            (70, 2000, 1)
        );
        assert_eq!(run.stages, ["research", "reformat"]);
        assert_eq!(run.input_bytes["evidence:selection"], 3000);
        assert_eq!(run.input_bytes["instruction"], 220);
        let mentions = &run.tools["find_mentions"];
        assert_eq!(
            (mentions.calls, mentions.result_bytes, mentions.repeated),
            (2, 1800, 1)
        );
        assert_eq!(run.tools["search_manuscript"].empty, 1);
        let text = render(run);
        assert!(text.contains("run 12345678"));
        assert!(
            !text.contains("Odile"),
            "reports never show what a call asked for"
        );
        assert!(
            collect(&state, SystemTime::now() + Duration::from_secs(60))
                .unwrap()
                .is_empty()
        );
    }
}
