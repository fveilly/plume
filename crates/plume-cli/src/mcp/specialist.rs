use super::evidence::{Error, Tool, bounded, decode, fits};
use crate::specialist::ScopeArgs;
use narrative_context::specialist::Spec;
use narrative_core::ContentHash;
use narrative_project::{
    Project,
    specialist::{Grants, Permissions, Specialist},
};
use narrative_workflows::specialist::{PreparedReview, prepare_review};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) struct Access<'a> {
    project: &'a Project,
    role: String,
    spec: Spec,
    host: Permissions,
    author: Permissions,
    request: ContentHash,
    budget: usize,
    allow_submit: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submit {
    request_sha256: ContentHash,
    reply: Value,
    max_bytes: Option<usize>,
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        scope: ScopeArgs,
        request: ContentHash,
        budget: usize,
        allow_submit: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let spec = scope.read_spec(project)?;
        let (host, author) = scope.permissions();
        let access = Self {
            project,
            role: scope.role,
            spec,
            host,
            author,
            request,
            budget,
            allow_submit,
        };
        access.prepare()?;
        Ok(access)
    }

    pub(super) fn binding(&self) -> Value {
        json!({"project_id": self.spec.project_id, "scene": self.spec.scene, "role": self.role,
            "request_sha256": self.request, "allow_submit": self.allow_submit})
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        matches!(tool, Tool::ListSpecialists | Tool::PrepareSpecialistReview)
            || (self.allow_submit && matches!(tool, Tool::SubmitEditorialFindings))
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let cap = json!({"type": "integer", "minimum": 1, "maximum": self.budget});
        let mut definitions: Vec<_> = [
            (Tool::ListSpecialists, "List the specialist role granted to this session."),
            (Tool::PrepareSpecialistReview, "Read the authorized role packet for the exact saved scene or range."),
        ]
        .into_iter()
        .map(|(tool, description)| json!({
            "name": tool.name(), "description": description,
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {"max_bytes": cap}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        }))
        .collect();
        if self.allow_submit {
            definitions.push(json!({
                "name": Tool::SubmitEditorialFindings.name(),
                "description": "Submit exact quotes and editorial comments for local author review.",
                "inputSchema": {"type": "object", "additionalProperties": false, "required": ["request_sha256", "reply"],
                    "properties": {"max_bytes": cap, "request_sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
                        "reply": {"type": "object", "additionalProperties": false, "required": ["schema_version", "findings"],
                            "properties": {"schema_version": {"const": 1}, "message": {"type": "string"},
                                "findings": {"type": "array", "maxItems": 32, "items": {"type": "object",
                                    "additionalProperties": false, "required": ["quote", "comment"],
                                    "properties": {"quote": {"type": "string"}, "comment": {"type": "string"},
                                        "severity": {"enum": ["advisory", "important", "blocking"]},
                                        "whole_text": {"type": "boolean"},
                                        "characters": {"type": "array", "items": {"type": "string"}}}}}}}}},
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false},
            }));
        }
        definitions
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        match tool {
            Tool::ListSpecialists | Tool::PrepareSpecialistReview => {
                let args: Read = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let (role, prepared) = self.prepare()?;
                if matches!(tool, Tool::ListSpecialists) {
                    bounded(
                        json!({"roles": [{"binding": role.binding(), "name": role.definition().name,
                            "task": self.spec.task}]}),
                        cap,
                    )
                } else {
                    bounded(prepared.packet(), cap)
                }
            }
            Tool::SubmitEditorialFindings if self.allow_submit => {
                let args: Submit = decode(arguments)?;
                if args.request_sha256 != self.request {
                    return Err(Error::Arguments);
                }
                let cap = self.cap(args.max_bytes)?;
                let (_, prepared) = self.prepare()?;
                let reply = serde_json::to_string(&args.reply).map_err(|_| Error::Arguments)?;
                let mut receipt = json!({"run_id": Uuid::nil(), "request_sha256": self.request,
                    "usage": null, "billing_mode": "external_unknown"});
                // Run IDs have a fixed serialized length. Check the cap before saving.
                if !fits(&receipt, cap)? || reply.len() > prepared.packet().request.max_output_units
                {
                    return Err(Error::Budget);
                }
                let review = prepared
                    .submit_external(self.project, &reply)
                    .map_err(|_| Error::Candidate)?;
                receipt["run_id"] = json!(review.run_id);
                Ok(receipt)
            }
            _ => Err(Error::Arguments),
        }
    }

    fn prepare(&self) -> Result<(Specialist, PreparedReview), Error> {
        let role = self
            .project
            .load_specialist(&self.role)
            .map_err(|_| Error::StaleSpecialist)?;
        let grants = Grants {
            host: &self.host,
            project: &self.host,
            author: &self.author,
        };
        let review = prepare_review(self.project, &role, self.spec.clone(), grants)
            .map_err(|_| Error::StaleSpecialist)?;
        if review.packet().request_sha256 != self.request {
            return Err(Error::StaleSpecialist);
        }
        Ok((role, review))
    }

    fn cap(&self, requested: Option<usize>) -> Result<usize, Error> {
        let cap = requested.unwrap_or(self.budget);
        if cap == 0 || cap > self.budget {
            return Err(Error::Arguments);
        }
        Ok(cap)
    }
}
