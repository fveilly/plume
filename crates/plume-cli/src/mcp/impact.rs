//! `analyze_change_impact`: one saved change impact report the author
//! granted, read in bounded pages.
//!
//! The report is the local deterministic preview the CLI or desktop froze
//! for exact candidate revisions. Every call checks it again against the
//! project, so a client sees when its base or candidates changed. The
//! report is restricted: serving it needs the host's explicit private
//! grant, and nothing here calls a model or writes to the project.

use super::evidence::{Error, Tool, bounded, decode, page};
use narrative_core::ContentHash;
use narrative_project::{
    Project,
    change_impact::{Report, Review},
    chronology::Conflict,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_ITEMS: usize = 50;
const SECTIONS: [&str; 9] = [
    "overlay",
    "labels",
    "dependency_records",
    "dependency_edges",
    "mentions",
    "continuity_links",
    "audiences",
    "chronology_conflicts",
    "fact_uses",
];

pub(super) struct Access<'a> {
    project: &'a Project,
    report: ContentHash,
    budget: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    section: Option<String>,
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        report: ContentHash,
        budget: usize,
    ) -> Result<Self, Error> {
        let access = Self {
            project,
            report,
            budget,
        };
        access.review()?;
        Ok(access)
    }

    pub(super) fn binding(&self) -> Value {
        json!({"project_id": self.project.config().project_id, "change_sha256": self.report})
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        matches!(tool, Tool::AnalyzeChangeImpact)
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let cap = json!({"type": "integer", "minimum": 1, "maximum": self.budget, "description": "Optional lower byte budget for this result."});
        vec![json!({
            "name": Tool::AnalyzeChangeImpact.name(),
            "description": "Read the granted change impact preview: without a section, its status, candidates, counts and coverage; with a section, one page of its items. The status is checked against the project on every call.",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                "section": {"type": "string", "enum": SECTIONS},
                "cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned item cursor."},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_ITEMS},
                "max_bytes": cap,
            }},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        })]
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        if !self.permits(tool) {
            return Err(Error::Arguments);
        }
        let args: Args = decode(arguments)?;
        let cap = self.cap(args.max_bytes)?;
        let limit = args.limit.unwrap_or(20);
        if !(1..=MAX_ITEMS).contains(&limit) {
            return Err(Error::Arguments);
        }
        let review = self.review()?;
        let status = serde_json::to_value(&review.status).map_err(|_| Error::Evidence)?;
        let report = &review.report;
        let Some(section) = args.section else {
            if args.cursor != 0 || args.limit.is_some() {
                return Err(Error::Arguments);
            }
            return bounded(
                json!({
                    "scope": self.binding(),
                    "status": status,
                    "source_locale": report.source_locale,
                    "indexed_manifest_sha256": report.base.indexed_manifest_sha256,
                    "chapters": report.base.chapters.len(),
                    "candidates": report.request.candidates,
                    "scan_documents": report.request.scan_documents,
                    "limits": report.request.limits,
                    "counts": {
                        "overlay": report.overlay.len(),
                        "labels": report.labels.len(),
                        "dependency_records": report.dependencies.records.len(),
                        "dependency_edges": report.dependencies.edges.len(),
                        "mentions": report.mentions.len(),
                        "continuity_links": report.continuity.as_ref().map_or(0, |item| item.links.len()),
                        "audiences": report.continuity.as_ref().map_or(0, |item| item.audiences.len()),
                        "chronology_conflicts": introduced(report).len(),
                        "fact_uses": report.facts.as_ref().map_or(0, |item| item.uses.len()),
                    },
                    "coverage": report.coverage,
                    "fact_coverage": report.facts.as_ref().map(|item| &item.coverage),
                    "continuity_limits": report.continuity.as_ref().map(|item| json!({
                        "audience_limit_reached": item.audience_limit_reached,
                        "link_limit_reached": item.link_limit_reached,
                        "chronology_complete": item.chronology.as_ref().map(|shift| shift.complete),
                    })),
                }),
                cap,
            );
        };
        let items = section_items(&review, &section)?;
        page(
            json!({"scope": self.binding(), "status": status, "section": section}),
            &items,
            args.cursor,
            limit,
            cap,
        )
    }

    fn cap(&self, requested: Option<usize>) -> Result<usize, Error> {
        let cap = requested.unwrap_or(self.budget);
        if !(1..=self.budget).contains(&cap) {
            return Err(Error::Arguments);
        }
        Ok(cap)
    }

    fn review(&self) -> Result<Review, Error> {
        let project = self
            .project
            .reopen()
            .map_err(|_| Error::ImpactUnavailable)?;
        if project.config().project_id != self.project.config().project_id {
            return Err(Error::ImpactUnavailable);
        }
        project
            .review_change_impact(&self.report)
            .map_err(|_| Error::ImpactUnavailable)
    }
}

/// Contradictions between dates and delays that the change would create.
fn introduced(report: &Report) -> &[Conflict] {
    report
        .continuity
        .as_ref()
        .and_then(|item| item.chronology.as_ref())
        .map_or(&[], |shift| &shift.introduced)
}

fn section_items(review: &Review, section: &str) -> Result<Vec<Value>, Error> {
    let report = &review.report;
    match section {
        "overlay" => values(&report.overlay),
        "labels" => values(&report.labels),
        "dependency_records" => values(&report.dependencies.records),
        "dependency_edges" => values(&report.dependencies.edges),
        "mentions" => values(&report.mentions),
        "continuity_links" => report
            .continuity
            .as_ref()
            .map_or(Ok(Vec::new()), |item| values(&item.links)),
        "audiences" => report
            .continuity
            .as_ref()
            .map_or(Ok(Vec::new()), |item| values(&item.audiences)),
        "chronology_conflicts" => values(introduced(report)),
        "fact_uses" => report
            .facts
            .as_ref()
            .map_or(Ok(Vec::new()), |item| values(&item.uses)),
        _ => Err(Error::Arguments),
    }
}

fn values<T: Serialize>(items: &[T]) -> Result<Vec<Value>, Error> {
    items
        .iter()
        .map(|item| serde_json::to_value(item).map_err(|_| Error::Evidence))
        .collect()
}
