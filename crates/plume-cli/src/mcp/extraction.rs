use super::evidence::{Error, Tool, bounded, decode, fits};
use narrative_context::extraction::{Packet, bootstrap::external};
use narrative_core::ContentHash;
use narrative_project::Project;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) struct Access<'a> {
    project: &'a Project,
    run: Uuid,
    scene: Uuid,
    request: ContentHash,
    budget: usize,
    allow_submit: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    #[serde(default)]
    cursor: usize,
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
        run: Uuid,
        scene: Uuid,
        request: ContentHash,
        budget: usize,
        allow_submit: bool,
    ) -> Result<Self, Error> {
        let access = Self {
            project,
            run,
            scene,
            request,
            budget,
            allow_submit,
        };
        access.packet()?;
        Ok(access)
    }

    pub(super) fn binding(&self) -> Value {
        json!({"project_id":self.project.config().project_id, "run_id":self.run,
            "scene_id":self.scene, "request_sha256":self.request, "allow_submit":self.allow_submit})
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        matches!(tool, Tool::PrepareExtraction | Tool::ExtractionCoverage)
            || (self.allow_submit && matches!(tool, Tool::SubmitExtraction))
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let cap = json!({"type":"integer","minimum":1,"maximum":self.budget});
        let page = json!({"type":"object","additionalProperties":false,
            "properties":{"cursor":{"type":"integer","minimum":0},"max_bytes":cap}});
        let mut tools = vec![
            json!({"name":Tool::PrepareExtraction.name(),
                "description":"Read a bounded page of numbered source blocks from the exact granted extraction scene.",
                "inputSchema":page,"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
            json!({"name":Tool::ExtractionCoverage.name(),
                "description":"Read one granted scene's checkpoint status and a page of its source block references.",
                "inputSchema":page,"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        ];
        if self.allow_submit {
            tools.push(json!({"name":Tool::SubmitExtraction.name(),
                "description":"Stage one version 1 extraction reply with numbered block quotes for author review.",
                "inputSchema":{"type":"object","required":["request_sha256","reply"],"additionalProperties":false,
                    "properties":{"request_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
                        "reply":{"type":"object","additionalProperties":false,"required":["schema_version","candidates"],
                            "properties":{"schema_version":{"const":1},"candidates":{"type":"array","items":{"type":"object"}}}},
                        "max_bytes":cap}},
                "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}}));
        }
        tools
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        match tool {
            Tool::PrepareExtraction | Tool::ExtractionCoverage => {
                let args: Read = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let (packet, status) = self.packet()?;
                page(
                    &packet,
                    status,
                    args.cursor,
                    cap,
                    matches!(tool, Tool::PrepareExtraction),
                )
            }
            Tool::SubmitExtraction if self.allow_submit => {
                let args: Submit = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                if args.request_sha256 != self.request {
                    return Err(Error::Arguments);
                }
                let (packet, _) = self.packet()?;
                let reply = serde_json::to_string(&args.reply).map_err(|_| Error::Arguments)?;
                if reply.len() > packet.output_cap {
                    return Err(Error::Budget);
                }
                let preview =
                    external::preview_receipt(&packet, &reply).map_err(|_| Error::Candidate)?;
                bounded(preview, cap)?;
                let receipt =
                    external::submit(self.project, self.run, self.scene, &self.request, &reply)
                        .map_err(|_| Error::Candidate)?;
                bounded(receipt, cap)
            }
            _ => Err(Error::Arguments),
        }
    }

    fn packet(&self) -> Result<(Packet, external::CheckpointStatus), Error> {
        external::packet(self.project, self.run, self.scene, &self.request)
            .map_err(|_| Error::StaleExtraction)
    }

    fn cap(&self, cap: Option<usize>) -> Result<usize, Error> {
        let cap = cap.unwrap_or(self.budget);
        (1..=self.budget)
            .contains(&cap)
            .then_some(cap)
            .ok_or(Error::Arguments)
    }
}

fn page(
    packet: &Packet,
    status: external::CheckpointStatus,
    cursor: usize,
    cap: usize,
    include_text: bool,
) -> Result<Value, Error> {
    let blocks = &packet.request.blocks;
    if cursor > blocks.len() {
        return Err(Error::Arguments);
    }
    let mut response = json!({
        "scene":packet.scene, "request_sha256":packet.request_sha256,
        "status":status,
        "next_cursor":null, "blocks":[]
    });
    if include_text {
        response["instruction"] = json!(packet.request.instruction);
        response["source_locale"] = json!(packet.request.source_locale);
        response["output_cap"] = json!(packet.output_cap);
    }
    let mut rows = Vec::new();
    for (index, block) in blocks.iter().enumerate().skip(cursor) {
        let row = if include_text {
            json!(block)
        } else {
            json!({"number":block.number,"source":block.source})
        };
        rows.push(row);
        response["blocks"] = json!(rows);
        response["next_cursor"] = json!((index + 1 < blocks.len()).then_some(index + 1));
        if !fits(&response, cap)? {
            rows.pop();
            if rows.is_empty() {
                return Err(Error::Budget);
            }
            response["blocks"] = json!(rows);
            response["next_cursor"] = json!(index);
            break;
        }
    }
    bounded(response, cap)
}
