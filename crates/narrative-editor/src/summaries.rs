//! Chapter summaries: derived, disposable records a model writes for each
//! chapter, bound to the exact chapter text they summarize. A request that
//! cannot carry the whole book carries the summaries of the chapters it
//! leaves out, and ranks chapters by their words as well as the chapter's.
//!
//! Writing them is a provider run of its own, previewed and approved like
//! any other: Plume never summarizes in the background. A changed chapter
//! has a new text and so no summary until the author runs this again.

use crate::{
    Editor, Error, PassageConnection, Result,
    editorial_review::{Dispatch, Ledger, completed},
};
use narrative_core::ContentHash;
use narrative_project::{Project, SummaryRecord, dispatch_budget::Limits};
use narrative_providers::{
    Attempt, EditorialRequest, EvidenceRole, Outcome, RequestEvidence, Route,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// The version of the instructions below; a summary asked for with other
/// instructions is written again.
pub const SUMMARY_VERSION: u32 = 1;

/// The output limit a summary request gets at least: a reasoning model
/// thinks before it writes, and a 2,048-token limit cut replies short.
pub const SUMMARY_OUTPUT_TOKENS: usize = 8192;

/// The connection a summary run uses: the one the author chose, asking for
/// low reasoning effort where the connection takes an effort, and room to
/// think before writing. A local server takes the effort whatever its
/// model; OpenAI and plan connections only when one is already set, since
/// a model without reasoning refuses it.
pub fn summary_connection(connection: PassageConnection) -> PassageConnection {
    low_effort_connection(connection, SUMMARY_OUTPUT_TOKENS)
}

/// The same for any reading task, with at least `output_tokens` of room.
pub(crate) fn low_effort_connection(
    mut connection: PassageConnection,
    output_tokens: usize,
) -> PassageConnection {
    let (window, output) = connection.limits();
    let output = output_tokens.min(window / 2).max(output);
    let low = || Some("low".to_owned());
    match &mut connection {
        PassageConnection::Simulation => {}
        PassageConnection::Local(plan) => {
            plan.effort = low();
            plan.max_output_tokens = output;
        }
        PassageConnection::OpenAi(plan) => {
            plan.effort = plan.effort.as_ref().and_then(|_| low());
            plan.max_output_tokens = output;
        }
        PassageConnection::Subscription(plan) => {
            plan.effort = plan.effort.as_ref().and_then(|_| low());
            plan.max_output_tokens = output;
        }
    }
    connection
}

/// The most chapters one run summarizes; a longer book needs more runs.
const MAX_CHAPTERS_PER_RUN: usize = 200;

const INSTRUCTIONS: &str = "Summarize the supplied chapter for a reader who must answer questions about the book without the chapter at hand. In at most 250 words, in the chapter's language, give in order the events, who takes part and where, the objects, letters, lists and titles that matter, and what is revealed or left open. Keep names, titles, numbers and quoted words exactly as written. Add nothing the chapter does not say. Reply with JSON only: {\"summary\": \"...\"}.";

/// What summarizing the chapters that have no summary would send.
#[derive(Debug, Serialize)]
pub struct SummaryPreview {
    pub run_id: Uuid,
    pub approval: ContentHash,
    pub route: Route,
    pub model: String,
    /// The chapters to summarize, by number.
    pub chapters: Vec<usize>,
    /// Chapters that already have a summary of their current text.
    pub current: usize,
    /// Input units of every request together.
    pub input_units: usize,
    pub output_limit: usize,
    /// For one chapter asked for by number, its summary when the current
    /// text already has one: nothing needs sending.
    pub summary: Option<ChapterSummary>,
}

/// A chapter's summary and the model that wrote it.
#[derive(Debug, Serialize)]
pub struct ChapterSummary {
    pub chapter: usize,
    pub text: String,
    pub model: String,
}

/// What a summary run wrote.
#[derive(Debug, Serialize)]
pub struct SummaryRun {
    pub run_id: Uuid,
    /// The chapters summarized, by number.
    pub chapters: Vec<usize>,
    /// Chapters whose request ended without a summary, such as a reply
    /// cut at the output limit; another run asks for them again.
    pub failed: Vec<usize>,
    /// The summaries written, in chapter order.
    pub summaries: Vec<ChapterSummary>,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
}

struct Pending {
    ordinal: usize,
    chapter_sha256: ContentHash,
    wire: Vec<u8>,
    input_units: usize,
}

struct Prepared {
    preview: SummaryPreview,
    pending: Vec<Pending>,
}

/// The summary kept for a chapter's current text, if it was asked for
/// with the current instructions.
pub(crate) fn current_summary(project: &Project, ordinal: usize) -> Result<Option<String>> {
    Ok(current_record(project, ordinal)?.map(|summary| summary.text))
}

fn current_record(project: &Project, ordinal: usize) -> Result<Option<SummaryRecord>> {
    let chapter = project.chapter(ordinal)?;
    Ok(project
        .summary(&chapter.revision().sha256)?
        .filter(|summary| summary.prompt_version == SUMMARY_VERSION))
}

fn request(project: &Project, ordinal: usize, text: &str) -> EditorialRequest {
    EditorialRequest {
        instruction: INSTRUCTIONS.into(),
        source_locale: project.config().source_locale.to_string(),
        evidence: vec![RequestEvidence {
            role: EvidenceRole::Selection,
            text: format!("Chapter {ordinal}\n\n{text}"),
        }],
    }
}

/// Prepares the summaries of every chapter, or of `only` that one.
fn prepare(
    project: &Project,
    connection: &PassageConnection,
    run_id: Uuid,
    only: Option<usize>,
) -> Result<Prepared> {
    let present = crate::research::present_chapters(project)?;
    let ordinals = match only {
        Some(ordinal) if present.contains(&ordinal) => vec![ordinal],
        Some(_) => return Err(Error::InvalidTask("The book has no such chapter.")),
        None => present,
    };
    let mut pending = Vec::new();
    let mut current = 0;
    let mut summary = None;
    let mut route_model = None;
    for ordinal in ordinals {
        if let Some(record) = current_record(project, ordinal)? {
            current += 1;
            if only.is_some() {
                summary = Some(ChapterSummary {
                    chapter: ordinal,
                    text: record.text,
                    model: record.model,
                });
            }
            continue;
        }
        if pending.len() == MAX_CHAPTERS_PER_RUN {
            break;
        }
        let chapter = project.chapter(ordinal)?;
        if chapter.source().trim().is_empty() {
            continue;
        }
        let encoded = connection.encode(&request(project, ordinal, chapter.source()))?;
        route_model.get_or_insert((encoded.route, encoded.model));
        pending.push(Pending {
            ordinal,
            chapter_sha256: chapter.revision().sha256.clone(),
            wire: encoded.wire,
            input_units: encoded.input_units,
        });
    }
    let (route, model) = match route_model {
        Some(pair) => pair,
        None => {
            let encoded = connection.encode(&request(project, 0, ""))?;
            (encoded.route, encoded.model)
        }
    };
    let (_, output_limit) = connection.limits();
    let approval = ContentHash::of(&serde_json::to_vec(&json!({
        "kind": "chapter_summaries",
        "project": project.config().project_id,
        "book": project.current_book().map(|book| book.id),
        "only": only,
        "run_id": run_id,
        "route": route,
        "model": model,
        "output_limit": output_limit,
        "version": SUMMARY_VERSION,
        "requests": pending
            .iter()
            .map(|item| json!([item.ordinal, item.chapter_sha256, ContentHash::of(&item.wire)]))
            .collect::<Vec<_>>(),
    }))?);
    Ok(Prepared {
        preview: SummaryPreview {
            run_id,
            approval,
            route,
            model,
            chapters: pending.iter().map(|item| item.ordinal).collect(),
            current,
            input_units: pending.iter().map(|item| item.input_units).sum(),
            output_limit,
            summary,
        },
        pending,
    })
}

#[derive(Deserialize)]
struct Reply {
    summary: String,
}

/// The summary in a reply: JSON as asked, or the text itself from a model
/// that answered in prose.
fn summary_of(reply: &str) -> Option<String> {
    let text = serde_json::from_str::<Reply>(reply.trim())
        .map(|reply| reply.summary)
        .unwrap_or_else(|_| reply.trim().to_owned());
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn simulate(ordinal: usize) -> Result<Attempt> {
    let mut attempt = Attempt::new(Outcome::Completed);
    attempt.output = Some(serde_json::to_string(&json!({
        "summary": format!("Simulated summary of chapter {ordinal}.")
    }))?);
    Ok(attempt)
}

impl Editor {
    /// Previews summarizing every chapter whose current text has no
    /// summary: the chapters, the route and the input to approve.
    /// `book` names the book of a saga, whose chapters are numbered apart.
    /// With `chapter`, only that chapter, whose current summary the
    /// preview carries when it has one.
    pub fn preview_chapter_summaries(
        &self,
        connection: &PassageConnection,
        book: Option<Uuid>,
        chapter: Option<usize>,
    ) -> Result<SummaryPreview> {
        let project = self.view(book)?;
        Ok(prepare(&project, connection, Uuid::new_v4(), chapter)?.preview)
    }

    /// Summarizes the chapters of an approved preview, one request each,
    /// keeping every summary as soon as it arrives. A changed chapter
    /// invalidates the approval.
    pub async fn run_chapter_summaries(
        &self,
        connection: &PassageConnection,
        book: Option<Uuid>,
        chapter: Option<usize>,
        run_id: Uuid,
        approval: &ContentHash,
    ) -> Result<SummaryRun> {
        let project = self.view(book)?;
        let mut run = self.composer_runs.begin(run_id)?;
        let prepared = prepare(&project, connection, run_id, chapter)?;
        let preview = &prepared.preview;
        if run_id.is_nil() || &preview.approval != approval {
            return Err(Error::InvalidTask(
                "The chapters changed before the summaries were approved.",
            ));
        }
        let mut done = SummaryRun {
            run_id,
            chapters: Vec::new(),
            failed: Vec::new(),
            summaries: Vec::new(),
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
        };
        let Some(first) = prepared.pending.first() else {
            return Ok(done);
        };
        let prompt_sha256 = ContentHash::of(INSTRUCTIONS.as_bytes());
        let dispatch = Dispatch {
            whole_part: None,
            again: None,
            run_id,
            approval,
            wire: &first.wire,
            route: &preview.route,
            model: &preview.model,
            input_units: preview.input_units,
            output_limit: preview.output_limit,
            prompt_sha256: &prompt_sha256,
        };
        let requests = prepared.pending.len() as u64;
        let ledger = Ledger::open(
            &project,
            &dispatch,
            Limits {
                calls: requests,
                input_tokens: preview.input_units as u64,
                output_tokens: requests * preview.output_limit as u64,
                cost_micros: None,
            },
        )?;
        for (index, item) in prepared.pending.iter().enumerate() {
            if run.stopped() {
                return Err(Error::ComposerRunStopped);
            }
            let number = u8::try_from(index + 1).unwrap_or(u8::MAX);
            let (attempt, _) = ledger
                .send(
                    &mut run,
                    connection,
                    number,
                    &item.wire,
                    item.input_units,
                    || simulate(item.ordinal),
                )
                .await?;
            if let Some(usage) = &attempt.metadata.usage {
                done.input_tokens += usage.input_tokens.unwrap_or(0);
                done.cached_input_tokens += usage.cached_input_tokens.unwrap_or(0);
                done.output_tokens += usage.output_tokens.unwrap_or(0);
            }
            // A stopped run or a paused connection ends the run; any other
            // failure loses only this chapter's summary.
            let ended = attempt.metadata.outcome == Outcome::Cancelled
                || attempt.metadata.pause_reason.is_some();
            let text = match completed(attempt) {
                Ok((reply, _)) => summary_of(&reply),
                Err(error) if ended => return Err(error),
                Err(_) => None,
            };
            let Some(text) = text else {
                done.failed.push(item.ordinal);
                continue;
            };
            project.record_summary(&SummaryRecord {
                schema_version: 1,
                chapter_sha256: item.chapter_sha256.clone(),
                prompt_version: SUMMARY_VERSION,
                model: preview.model.clone(),
                run_id,
                text: text.clone(),
            })?;
            done.chapters.push(item.ordinal);
            done.summaries.push(ChapterSummary {
                chapter: item.ordinal,
                text,
                model: preview.model.clone(),
            });
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_is_read_from_json_or_prose() {
        assert_eq!(
            summary_of(r#"{"summary": " Maëlle perd le billet. "}"#).as_deref(),
            Some("Maëlle perd le billet.")
        );
        assert_eq!(summary_of("Odile écrit.").as_deref(), Some("Odile écrit."));
        assert_eq!(summary_of(r#"{"summary": ""}"#), None);
    }
}
