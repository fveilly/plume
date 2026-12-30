use super::evidence::{Error, Tool, bounded, decode, fits};
use narrative_core::ContentHash;
use narrative_project::{Project, authoring::ArtifactRef};
use narrative_workflows::{authoring, generation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cell::RefCell, str::FromStr};
use uuid::Uuid;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Range,
    Generation,
}

#[derive(Clone, Serialize)]
pub(crate) struct Grant {
    kind: Kind,
    session_id: Uuid,
    approval_sha256: ContentHash,
}

impl FromStr for Grant {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        const FORMAT: &str = "use range:SESSION@SHA256 or generation:SESSION@SHA256";
        let (kind, target) = value.split_once(':').ok_or(FORMAT)?;
        let (session, approval) = target.split_once('@').ok_or(FORMAT)?;
        let kind = match kind {
            "range" => Kind::Range,
            "generation" => Kind::Generation,
            _ => return Err(FORMAT),
        };
        Ok(Self {
            kind,
            session_id: session.parse().map_err(|_| FORMAT)?,
            approval_sha256: approval.parse().map_err(|_| FORMAT)?,
        })
    }
}

pub(super) struct Access<'a> {
    project: &'a Project,
    grant: Grant,
    turn: authoring::Turn,
    budget: usize,
    allow_submit: bool,
    submitted: RefCell<Option<(ContentHash, Receipt)>>,
}

enum Preview {
    Range(Box<authoring::Preview>),
    Generation(Box<generation::Preview>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    session_id: Uuid,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitArgs {
    session_id: Uuid,
    approval_sha256: ContentHash,
    markdown: String,
    max_bytes: Option<usize>,
}

#[derive(Serialize)]
struct Receipt {
    status: &'static str,
    session_id: Uuid,
    proposal: ArtifactRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    result_sha256: Option<ContentHash>,
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        grant: Grant,
        turn: authoring::Turn,
        budget: usize,
        allow_submit: bool,
    ) -> Result<Self, Error> {
        if matches!(grant.kind, Kind::Generation)
            && (turn.mode != authoring::Mode::Draft || turn.instruction.is_some())
        {
            return Err(Error::Arguments);
        }
        let access = Self {
            project,
            grant,
            turn,
            budget,
            allow_submit,
            submitted: RefCell::new(None),
        };
        access.preview()?;
        Ok(access)
    }

    pub(super) fn binding(&self) -> Value {
        json!({
            "project_id": self.project.config().project_id,
            "authoring": self.grant,
            "allow_submit": self.allow_submit,
        })
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        matches!(tool, Tool::PrepareAuthoring | Tool::AuthoringSession)
            || (matches!(tool, Tool::SubmitDraft) && self.allow_submit)
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let id = json!({"type": "string", "format": "uuid"});
        let cap = json!({"type": "integer", "minimum": 1, "maximum": self.budget});
        let read = json!({
            "type": "object", "required": ["session_id"], "additionalProperties": false,
            "properties": {"session_id": id, "max_bytes": cap}
        });
        let mut tools = vec![
            json!({"name": Tool::PrepareAuthoring.name(),
                "description": "Read the bounded request and evidence from the exact author-approved preview.",
                "inputSchema": read, "annotations": {"readOnlyHint": true, "openWorldHint": false}}),
            json!({"name": Tool::AuthoringSession.name(),
                "description": "Read the granted target, effective instructions and authorized draft reference.",
                "inputSchema": read, "annotations": {"readOnlyHint": true, "openWorldHint": false}}),
        ];
        if self.allow_submit {
            tools.push(json!({"name": Tool::SubmitDraft.name(),
                "description": "Submit Markdown for the approved preview as a local candidate for author review.",
                "inputSchema": {"type": "object", "required": ["session_id", "approval_sha256", "markdown"], "additionalProperties": false,
                    "properties": {"session_id": id, "approval_sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
                        "markdown": {"type": "string", "description": "Replacement or new prose for the granted target, within the output byte limit."}, "max_bytes": cap}},
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}));
        }
        tools
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        match tool {
            Tool::PrepareAuthoring | Tool::AuthoringSession => {
                let args: ReadArgs = decode(arguments)?;
                let cap = self.cap(args.session_id, args.max_bytes)?;
                let preview = self.preview()?;
                let packet = match tool {
                    Tool::PrepareAuthoring => preview.packet(),
                    _ => preview.summary(),
                };
                bounded(json!({"grant": self.grant, "authoring": packet}), cap)
            }
            Tool::SubmitDraft if self.allow_submit => self.submit(decode(arguments)?),
            _ => Err(Error::Arguments),
        }
    }

    fn open_project(&self) -> Result<Project, Error> {
        let project = self.project.reopen().map_err(|_| Error::StaleAuthoring)?;
        if project.config().project_id != self.project.config().project_id {
            return Err(Error::StaleAuthoring);
        }
        Ok(project)
    }

    fn cap(&self, id: Uuid, requested: Option<usize>) -> Result<usize, Error> {
        let cap = requested.unwrap_or(self.budget);
        if id != self.grant.session_id || !(1..=self.budget).contains(&cap) {
            return Err(Error::Arguments);
        }
        Ok(cap)
    }

    fn preview(&self) -> Result<Preview, Error> {
        let project = self.open_project()?;
        let id = self.grant.session_id;
        let (preview, approval) = match self.grant.kind {
            Kind::Range => {
                let preview = authoring::preview(&project, id, &self.turn)
                    .map_err(|_| Error::StaleAuthoring)?;
                if !matches!(
                    &preview.context.edit_scope.target,
                    narrative_project::authoring::EditTarget::Ranges { .. }
                ) {
                    return Err(Error::StaleAuthoring);
                }
                let approval = preview.approval_sha256.clone();
                (Preview::Range(Box::new(preview)), approval)
            }
            Kind::Generation => {
                let preview =
                    generation::preview_saved(&project, id).map_err(|_| Error::StaleAuthoring)?;
                let approval = preview.approval_sha256.clone();
                (Preview::Generation(Box::new(preview)), approval)
            }
        };
        if approval != self.grant.approval_sha256 {
            return Err(Error::StaleAuthoring);
        }
        Ok(preview)
    }

    fn submit(&self, args: SubmitArgs) -> Result<Value, Error> {
        let cap = self.cap(args.session_id, args.max_bytes)?;
        if args.approval_sha256 != self.grant.approval_sha256 {
            return Err(Error::Arguments);
        }
        let project = self.open_project()?;
        let payload = ContentHash::of(args.markdown.as_bytes());
        if let Some((hash, receipt)) = &*self.submitted.borrow() {
            return if payload == *hash {
                bounded(receipt, cap)
            } else {
                Err(Error::StaleAuthoring)
            };
        }
        let mut receipt = Receipt {
            status: "recorded",
            session_id: args.session_id,
            proposal: ArtifactRef {
                id: Uuid::nil(),
                sha256: ContentHash::of(b""),
            },
            result_sha256: matches!(self.grant.kind, Kind::Range).then(|| ContentHash::of(b"")),
        };
        if !fits(&receipt, cap)? {
            return Err(Error::Budget);
        }
        match self.grant.kind {
            Kind::Range => {
                let result = authoring::submit_external(
                    &project,
                    args.session_id,
                    &self.turn,
                    &args.approval_sha256,
                    args.markdown,
                )
                .map_err(range_error)?;
                receipt.proposal = result.proposal;
                receipt.result_sha256 = Some(result.result_sha256);
            }
            Kind::Generation => {
                receipt.proposal = generation::submit_external(
                    &project,
                    args.session_id,
                    &args.approval_sha256,
                    &args.markdown,
                )
                .map_err(generation_error)?;
            }
        }
        let data = bounded(&receipt, cap)?;
        *self.submitted.borrow_mut() = Some((payload, receipt));
        Ok(data)
    }
}

impl Preview {
    fn summary(&self) -> Value {
        match self {
            Self::Range(preview) => json!({
                "target": preview.context.edit_scope, "profile": preview.context.request.profile,
                "instruction": preview.context.request.author_instruction,
                "constraints": preview.context.request.effective_constraints,
                "base_proposal": preview.base,
            }),
            Self::Generation(preview) => json!({
                "target": preview.context.edit_scope, "profile": preview.context.request.profile,
                "instruction": preview.context.request.author_instruction,
                "stage": preview.stage, "stage_target": preview.target, "checkpoint": preview.checkpoint,
            }),
        }
    }

    fn packet(&self) -> Value {
        match self {
            Self::Range(preview) => json!({
                "session": self.summary(),
                "request": preview.context.request, "references": preview.references,
                "evidence": preview.context.evidence, "omitted_for_budget": preview.context.omitted_for_budget,
                "estimated_input_bytes": preview.input_units, "max_output_bytes": preview.context.output_reserve,
            }),
            Self::Generation(preview) => json!({
                "session": self.summary(),
                "request": preview.context.request, "inherited_rules": preview.inherited_rules,
                "evidence": preview.context.evidence, "omitted_for_budget": preview.context.omitted_for_budget,
                "preceding_draft_excerpt": preview.preceding_draft_excerpt,
                "incomplete_draft_excerpt": preview.incomplete_draft_excerpt,
                "estimated_input_bytes": preview.input_units, "max_output_bytes": preview.max_new_output_units,
            }),
        }
    }
}

fn range_error(error: authoring::Error) -> Error {
    match error {
        authoring::Error::ApprovalRequired
        | authoring::Error::Changed
        | authoring::Error::Closed
        | authoring::Error::Context(_)
        | authoring::Error::ReferenceUnavailable(_) => Error::StaleAuthoring,
        authoring::Error::OutputBudget => Error::Budget,
        _ => Error::Candidate,
    }
}

fn generation_error(error: generation::Error) -> Error {
    match error {
        generation::Error::ApprovalRequired
        | generation::Error::Changed
        | generation::Error::Complete
        | generation::Error::StaleInputs
        | generation::Error::Context(_) => Error::StaleAuthoring,
        generation::Error::InvalidChunk | generation::Error::Exhausted => Error::Budget,
        _ => Error::Candidate,
    }
}
