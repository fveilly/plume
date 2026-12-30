//! `get_council_report`: one saved editorial council report, read in bounded
//! pages.
//!
//! Every call reopens the project and checks the stored run against the
//! exact revision the council reviewed, so a client sees when the text has
//! changed since. By default the server is reader-facing: it returns only
//! findings marked visible to readers at the council's own scope, and no
//! role, stage, budget or decision metadata. The host's explicit private
//! grant serves the author's full report instead. Nothing here calls a
//! model or writes to the project.

use super::evidence::{Error, Tool, bounded, decode, page};
use narrative_core::ContentHash;
use narrative_editor::council::council_report;
use narrative_project::{
    Project,
    council::{Outcome, Run, Target},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_ITEMS: usize = 50;
const AUTHOR_SECTIONS: [&str; 4] = ["findings", "groups", "stages", "decisions"];
const READER_SECTIONS: [&str; 1] = ["findings"];

pub(super) struct Access<'a> {
    project: &'a Project,
    plan: ContentHash,
    private: bool,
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

/// What one call reads: a summary and the items of each section.
struct View {
    summary: Value,
    sections: Vec<(&'static str, Vec<Value>)>,
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        plan: ContentHash,
        private: bool,
        budget: usize,
    ) -> Result<Self, Error> {
        let access = Self {
            project,
            plan,
            private,
            budget,
        };
        access.view()?;
        Ok(access)
    }

    pub(super) fn binding(&self) -> Value {
        json!({
            "project_id": self.project.config().project_id,
            "plan_sha256": self.plan,
            "audience": if self.private { "author" } else { "reader" },
        })
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        matches!(tool, Tool::GetCouncilReport)
    }

    fn sections(&self) -> &'static [&'static str] {
        if self.private {
            &AUTHOR_SECTIONS
        } else {
            &READER_SECTIONS
        }
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let cap = json!({"type": "integer", "minimum": 1, "maximum": self.budget, "description": "Optional lower byte budget for this result."});
        let description = if self.private {
            "Read the granted editorial council report as its author: without a section, whether it reviewed the current text, its coverage, counts and budget; with a section, one page of its findings, passages grouped across roles, role stages or author decisions."
        } else {
            "Read the reader-visible findings of the granted editorial council: without a section, whether it reviewed the current text and how many findings readers may see; with the findings section, one page of them."
        };
        vec![json!({
            "name": Tool::GetCouncilReport.name(),
            "description": description,
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                "section": {"type": "string", "enum": self.sections()},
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
        let cap = args.max_bytes.unwrap_or(self.budget);
        let limit = args.limit.unwrap_or(20);
        if !(1..=self.budget).contains(&cap) || !(1..=MAX_ITEMS).contains(&limit) {
            return Err(Error::Arguments);
        }
        let view = self.view()?;
        let Some(section) = args.section else {
            if args.cursor != 0 || args.limit.is_some() {
                return Err(Error::Arguments);
            }
            let mut summary = view.summary;
            summary["scope"] = self.binding();
            return bounded(summary, cap);
        };
        let (name, items) = view
            .sections
            .into_iter()
            .find(|(name, _)| *name == section)
            .ok_or(Error::Arguments)?;
        let current = view.summary["current"].clone();
        page(
            json!({"scope": self.binding(), "current": current, "section": name}),
            &items,
            args.cursor,
            limit,
            cap,
        )
    }

    fn view(&self) -> Result<View, Error> {
        let project = self
            .project
            .reopen()
            .ok()
            .filter(|project| project.config().project_id == self.project.config().project_id)
            .ok_or(Error::CouncilUnavailable)?;
        if self.private {
            author_view(&project, &self.plan)
        } else {
            reader_view(&project, &self.plan)
        }
    }
}

fn author_view(project: &Project, plan: &ContentHash) -> Result<View, Error> {
    let report = council_report(project, plan).map_err(|_| Error::CouncilUnavailable)?;
    let findings = report
        .stages
        .iter()
        .flat_map(|stage| {
            stage.findings.iter().map(|finding| {
                json!({"stage_id": stage.stage_id, "role": stage.role, "finding": finding})
            })
        })
        .collect::<Vec<_>>();
    let stages = report
        .stages
        .iter()
        .map(|stage| {
            json!({
                "stage_id": stage.stage_id, "role": stage.role, "status": stage.status,
                "attempts": stage.attempts, "last_attempt": stage.last_attempt,
                "findings": stage.findings.len(), "review": stage.review,
            })
        })
        .collect::<Vec<_>>();
    let groups = values(&report.groups)?;
    let decisions = values(&report.decisions)?;
    let summary = json!({
        "current": report.current,
        "complete": report.complete,
        "coverage": report.coverage,
        "budget": report.budget,
        "counts": {
            "findings": findings.len(), "groups": groups.len(),
            "stages": stages.len(), "decisions": decisions.len(),
        },
    });
    Ok(View {
        summary,
        sections: vec![
            ("findings", findings),
            ("groups", groups),
            ("stages", stages),
            ("decisions", decisions),
        ],
    })
}

fn reader_view(project: &Project, plan: &ContentHash) -> Result<View, Error> {
    let saved = project
        .council_plan(plan)
        .map_err(|_| Error::CouncilUnavailable)?;
    let plan = &saved.plan;
    let run = match project
        .council_run(plan)
        .map_err(|_| Error::CouncilUnavailable)?
    {
        Some(run) => run,
        None => Run::pending(plan).map_err(|_| Error::CouncilUnavailable)?,
    };
    let checked = run
        .validate(plan, project)
        .map_err(|_| Error::CouncilUnavailable)?;
    let findings = checked
        .reader_findings(project.config().project_id, &plan.scope)
        .map(|finding| {
            let mut finding = serde_json::to_value(finding).map_err(|_| Error::Evidence)?;
            // What a role compared is the author's to see.
            if let Some(finding) = finding.as_object_mut() {
                finding.remove("relies_on");
            }
            Ok(finding)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let complete = run
        .stages
        .iter()
        .all(|stage| matches!(stage.outcome, Outcome::Completed { .. }));
    let summary = json!({
        "current": plan.require_current(project).is_ok(),
        "complete": complete,
        "target": match plan.scope.target {
            Target::Chapter => "chapter",
            Target::Scene { .. } => "scene",
            Target::Selection { .. } => "selection",
        },
        "source": plan.scope.source,
        "counts": {"findings": findings.len()},
    });
    Ok(View {
        summary,
        sections: vec![("findings", findings)],
    })
}

fn values<T: Serialize>(items: &[T]) -> Result<Vec<Value>, Error> {
    items
        .iter()
        .map(|item| serde_json::to_value(item).map_err(|_| Error::Evidence))
        .collect()
}
