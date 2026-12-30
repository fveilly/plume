mod authoring;
mod candidates;
mod canon;
mod consistency;
mod council;
mod evidence;
mod extraction;
mod impact;
mod knowledge;
mod specialist;
mod translation;

use clap::{Args, Subcommand};
use evidence::{Access, Tool};
use narrative_core::{ContentHash, Locale};
use narrative_project::{Project, RevisionBinding, TrackName};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    error::Error,
    io::{self, BufRead, Read, Write},
};
use uuid::Uuid;

const PROTOCOL_VERSION: &str = "2025-11-25";
const MAX_FRAME_BYTES: u64 = 64 * 1024;
const MAX_BUDGET: usize = 32 * 1024;

#[derive(Subcommand)]
pub(super) enum McpCommand {
    /// Serve one exact scene and any explicitly enabled tools through stdio.
    Serve {
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        revision: Uuid,
        #[arg(long)]
        sha256: ContentHash,
        #[arg(long)]
        scene: Uuid,
        /// Cap on compact JSON evidence bytes returned per tool call.
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
        #[command(flatten)]
        grants: Grants,
    },
    /// Serve only the tools authorized by one saved authoring preview.
    ServeAuthoring {
        #[arg(long, value_name = "KIND:SESSION@SHA256")]
        grant: authoring::Grant,
        /// Allow one validated draft submission for this preview.
        #[arg(long)]
        allow_submit: bool,
        /// Cap on compact JSON evidence bytes returned per tool call.
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
        #[command(flatten)]
        turn: crate::authoring::TurnArgs,
    },
    /// Serve one exact extraction checkpoint through stdio.
    ServeExtraction {
        #[arg(long)]
        run: Uuid,
        #[arg(long)]
        scene: Uuid,
        #[arg(long)]
        request: ContentHash,
        #[arg(long)]
        allow_submit: bool,
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
    },
    /// Serve one exact specialist preview through stdio.
    ServeSpecialist {
        #[command(flatten)]
        scope: crate::specialist::ScopeArgs,
        /// Digest returned by the local specialist dry run.
        #[arg(long)]
        approve_request: ContentHash,
        /// Permit evidence-validated candidate findings for the author to review.
        #[arg(long)]
        allow_submit: bool,
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
    },
    /// Serve approved knowledge references for one exact reader-visible scene.
    ServeKnowledge {
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        revision: Uuid,
        #[arg(long)]
        sha256: ContentHash,
        #[arg(long)]
        scene: Uuid,
        /// Explicit approval receipt IDs. Repeat to authorize additional records.
        #[arg(long = "allow-review", required_unless_present = "events")]
        approvals: Vec<Uuid>,
        /// Explicit approved event revisions. Repeat to authorize additional events.
        #[arg(long = "allow-event", value_name = "ID@REVISION@SHA256")]
        events: Vec<canon::CanonRef>,
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
    },
    /// Serve one saved, restricted change impact preview through stdio.
    ServeChangeImpact {
        /// Checksum of the report saved by `change-impact preview`.
        #[arg(long)]
        report: ContentHash,
        /// Confirm that the client may read restricted canon in this report.
        #[arg(long, required = true)]
        allow_private: bool,
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
    },
    /// Serve one saved editorial council report through stdio. Without
    /// `--allow-private`, only findings visible to readers at the council's
    /// scope are served.
    ServeCouncilReport {
        /// Checksum of the plan saved by `council plan`.
        #[arg(long)]
        plan: ContentHash,
        /// Serve the author's full report: every finding, the roles, the
        /// budget and the author's decisions.
        #[arg(long)]
        allow_private: bool,
        #[arg(long, default_value_t = 8192, value_parser = evidence_budget)]
        budget: usize,
    },
    /// Review scene-scoped issue candidates as the project author.
    Issues {
        #[command(subcommand)]
        command: IssueCommand,
    },
}

#[derive(Args)]
pub(super) struct Grants {
    /// Disclose an exact approved entity revision for this scene. Repeat for more entities.
    #[arg(long = "allow-entity", value_name = "ID@REVISION@SHA256")]
    entities: Vec<canon::CanonRef>,
    /// Disclose an exact approved reader-visible decision revision for this scene. Repeat for more decisions.
    #[arg(long = "allow-decision", value_name = "ID@REVISION@SHA256")]
    decisions: Vec<canon::CanonRef>,
    /// Permit validated patch candidates for the selected scene.
    #[arg(long)]
    allow_patch: bool,
    /// Permit issue candidates anchored to the selected scene.
    #[arg(long)]
    allow_issue: bool,
    /// Permit local deterministic consistency checks on the selected scene.
    #[arg(long)]
    allow_consistency: bool,
    /// Disclose translation status and a frozen intake projection for the granted scene and target locale.
    #[arg(long)]
    allow_translation: Option<Locale>,
    /// Select an independent edition for the translation grant.
    #[arg(long, requires = "allow_translation")]
    translation_edition: Option<TrackName>,
}

#[derive(Subcommand)]
pub(super) enum IssueCommand {
    List,
    Inspect { id: ContentHash },
    Accept { id: ContentHash },
    Reject { id: ContentHash },
}

pub(super) fn run(project: &Project, command: McpCommand) -> Result<(), Box<dyn Error>> {
    match command {
        McpCommand::Serve {
            document,
            revision,
            sha256,
            scene,
            budget,
            grants,
        } => {
            let access = Access::new(
                project,
                RevisionBinding {
                    document_id: document,
                    revision_id: revision,
                    sha256,
                },
                scene,
                budget,
                grants,
            )?;
            serve(
                Server::Scene(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeAuthoring {
            grant,
            budget,
            allow_submit,
            turn,
        } => {
            let access = authoring::Access::new(project, grant, turn.into(), budget, allow_submit)?;
            serve(
                Server::Authoring(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeExtraction {
            run,
            scene,
            request,
            allow_submit,
            budget,
        } => {
            let access =
                extraction::Access::new(project, run, scene, request, budget, allow_submit)?;
            serve(
                Server::Extraction(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeSpecialist {
            scope,
            approve_request,
            allow_submit,
            budget,
        } => {
            let access =
                specialist::Access::new(project, scope, approve_request, budget, allow_submit)?;
            serve(
                Server::Specialist(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeKnowledge {
            document,
            revision,
            sha256,
            scene,
            approvals,
            events,
            budget,
        } => {
            let at = narrative_project::canon::SceneRef {
                source: RevisionBinding {
                    document_id: document,
                    revision_id: revision,
                    sha256,
                },
                scene_id: scene,
            };
            let access = knowledge::Access::new(project, at, approvals, events, budget)?;
            serve(
                Server::Knowledge(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeChangeImpact {
            report,
            allow_private: _,
            budget,
        } => {
            let access = impact::Access::new(project, report, budget)?;
            serve(
                Server::ChangeImpact(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::ServeCouncilReport {
            plan,
            allow_private,
            budget,
        } => {
            let access = council::Access::new(project, plan, allow_private, budget)?;
            serve(
                Server::Council(Box::new(access)),
                io::stdin().lock(),
                io::stdout().lock(),
                io::stderr().lock(),
            )?;
        }
        McpCommand::Issues { command } => match command {
            IssueCommand::List => crate::print_json(&project.issues()?)?,
            IssueCommand::Inspect { id } => crate::print_json(&project.issue(&id)?)?,
            IssueCommand::Accept { id } => crate::print_json(&project.review_issue(&id, true)?)?,
            IssueCommand::Reject { id } => crate::print_json(&project.review_issue(&id, false)?)?,
        },
    }
    Ok(())
}

enum Server<'a> {
    Scene(Box<Access<'a>>),
    Authoring(Box<authoring::Access<'a>>),
    Extraction(Box<extraction::Access<'a>>),
    Specialist(Box<specialist::Access<'a>>),
    Knowledge(Box<knowledge::Access<'a>>),
    ChangeImpact(Box<impact::Access<'a>>),
    Council(Box<council::Access<'a>>),
}

impl Server<'_> {
    fn binding(&self) -> Value {
        match self {
            Self::Scene(access) => json!(access.binding()),
            Self::Authoring(access) => access.binding(),
            Self::Extraction(access) => access.binding(),
            Self::Specialist(access) => access.binding(),
            Self::Knowledge(access) => access.binding(),
            Self::ChangeImpact(access) => access.binding(),
            Self::Council(access) => access.binding(),
        }
    }

    fn definitions(&self) -> Vec<Value> {
        match self {
            Self::Scene(access) => Tool::definitions(access),
            Self::Authoring(access) => access.definitions(),
            Self::Extraction(access) => access.definitions(),
            Self::Specialist(access) => access.definitions(),
            Self::Knowledge(access) => access.definitions(),
            Self::ChangeImpact(access) => access.definitions(),
            Self::Council(access) => access.definitions(),
        }
    }

    fn permits(&self, tool: Tool) -> bool {
        match self {
            Self::Scene(access) => access.permits(tool),
            Self::Authoring(access) => access.permits(tool),
            Self::Extraction(access) => access.permits(tool),
            Self::Specialist(access) => access.permits(tool),
            Self::Knowledge(access) => access.permits(tool),
            Self::ChangeImpact(access) => access.permits(tool),
            Self::Council(access) => access.permits(tool),
        }
    }

    fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, evidence::Error> {
        match self {
            Self::Scene(access) => access.invoke(tool, arguments),
            Self::Authoring(access) => access.invoke(tool, arguments),
            Self::Extraction(access) => access.invoke(tool, arguments),
            Self::Specialist(access) => access.invoke(tool, arguments),
            Self::Knowledge(access) => access.invoke(tool, arguments),
            Self::ChangeImpact(access) => access.invoke(tool, arguments),
            Self::Council(access) => access.invoke(tool, arguments),
        }
    }

    fn instructions(&self) -> &'static str {
        match self {
            Self::Scene(_) => {
                "Tools work within the exact scene and permissions granted when the server started. Optional submissions are candidates for the author's review. External inference usage is unknown to Plume."
            }
            Self::Authoring(_) => {
                "This server grants one exact authoring preview. The host can separately allow Markdown candidate submission. Acceptance happens in Plume. External inference usage is unknown to Plume."
            }
            Self::Extraction(_) => {
                "This server grants one exact extraction scene from a saved plan. The host can separately allow a candidate reply. Author review happens in Plume. External inference usage is unknown to Plume."
            }
            Self::Specialist(_) => {
                "This server grants one exact specialist review packet. The host may also allow candidate findings. The author reviews and decides on them locally. External inference usage is unknown to Plume."
            }
            Self::Knowledge(_) => {
                "This server reads exact knowledge references authorized for one scene and explicit approval receipts."
            }
            Self::ChangeImpact(_) => {
                "This server reads one restricted change impact preview the author granted, in bounded pages. Its status is checked against the project on every call. Nothing here calls a model or changes the project."
            }
            Self::Council(_) => {
                "This server reads one editorial council report the author granted, in bounded pages. Its evidence and currency are checked against the project on every call. Nothing here calls a model or changes the project."
            }
        }
    }
}

fn evidence_budget(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .ok()
        .filter(|value| (1..=MAX_BUDGET).contains(value))
        .ok_or_else(|| format!("budget must be between 1 and {MAX_BUDGET} bytes"))
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Fresh,
    Initializing,
    Ready,
}

#[derive(Clone, Copy)]
struct RpcError(i32, &'static str);

const INVALID_REQUEST: RpcError = RpcError(-32600, "Invalid request");
const INVALID_PARAMS: RpcError = RpcError(-32602, "Invalid params");
const METHOD_NOT_FOUND: RpcError = RpcError(-32601, "Method not found");
const NOT_READY: RpcError = RpcError(-32000, "Initialize the MCP session first");

fn serve(
    access: Server<'_>,
    mut input: impl BufRead,
    mut output: impl Write,
    mut audit: impl Write,
) -> io::Result<()> {
    let mut phase = Phase::Fresh;
    let mut frame = Vec::new();
    loop {
        frame.clear();
        let length = (&mut input)
            .take(MAX_FRAME_BYTES + 1)
            .read_until(b'\n', &mut frame)?;
        if length == 0 {
            return Ok(());
        }
        if length as u64 > MAX_FRAME_BYTES {
            write_json_line(
                &mut output,
                &reply(
                    Value::Null,
                    Err(RpcError(-32700, "MCP frame exceeds the input limit")),
                ),
            )?;
            return Ok(());
        }
        let response = match serde_json::from_slice::<Value>(&frame) {
            Ok(message) => handle(&access, &mut phase, message, &mut audit)?,
            Err(_) => Some(reply(Value::Null, Err(RpcError(-32700, "Parse error")))),
        };
        if let Some(response) = response {
            write_json_line(&mut output, &response)?;
        }
    }
}

fn handle(
    access: &Server<'_>,
    phase: &mut Phase,
    message: Value,
    audit: &mut impl Write,
) -> io::Result<Option<Value>> {
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Ok(Some(reply(Value::Null, Err(INVALID_REQUEST))));
    };
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Ok(Some(reply(Value::Null, Err(INVALID_REQUEST))));
    }
    let Some(id) = message.get("id") else {
        if method == "notifications/initialized" && *phase == Phase::Initializing {
            *phase = Phase::Ready;
        }
        return Ok(None);
    };
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Ok(Some(reply(Value::Null, Err(INVALID_REQUEST))));
    }
    let params = message.get("params");
    let result = match method {
        "initialize" => initialize(phase, params, access.instructions()),
        "ping" => Ok(json!({})),
        "tools/list" | "tools/call" if *phase != Phase::Ready => Err(NOT_READY),
        "tools/list" => Ok(json!({ "tools": access.definitions() })),
        "tools/call" => call(access, params, audit)?,
        _ => Err(METHOD_NOT_FOUND),
    };
    Ok(Some(reply(id.clone(), result)))
}

fn initialize(
    phase: &mut Phase,
    params: Option<&Value>,
    instructions: &str,
) -> Result<Value, RpcError> {
    if *phase != Phase::Fresh {
        return Err(INVALID_REQUEST);
    }
    let params = params.ok_or(INVALID_PARAMS)?;
    if params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .is_none()
        || !params.get("capabilities").is_some_and(Value::is_object)
        || params
            .pointer("/clientInfo/name")
            .and_then(Value::as_str)
            .is_none()
        || params
            .pointer("/clientInfo/version")
            .and_then(Value::as_str)
            .is_none()
    {
        return Err(INVALID_PARAMS);
    }
    *phase = Phase::Initializing;
    Ok(json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "plume", "version": env!("CARGO_PKG_VERSION")},
        "instructions": instructions
    }))
}

#[derive(Deserialize)]
struct Call {
    name: String,
    arguments: Option<Value>,
}

fn call(
    access: &Server<'_>,
    params: Option<&Value>,
    audit: &mut impl Write,
) -> io::Result<Result<Value, RpcError>> {
    let Some(params) = params else {
        return Ok(Err(INVALID_PARAMS));
    };
    let Ok(Call { name, arguments }) = Call::deserialize(params) else {
        return Ok(Err(INVALID_PARAMS));
    };
    let Some(tool) = Tool::from_name(&name).filter(|tool| access.permits(*tool)) else {
        write_json_line(
            audit,
            &json!({
                "event": "mcp_tool", "tool": null, "scope": access.binding(), "outcome": "unknown_tool",
                "billing_mode": "external_unknown"
            }),
        )?;
        return Ok(Err(RpcError(-32602, "Unknown tool")));
    };
    let arguments = arguments.unwrap_or_else(|| json!({}));
    match access.invoke(tool, arguments) {
        Ok(data) => {
            let text = serde_json::to_string(&data)?;
            write_json_line(
                audit,
                &json!({
                    "event": "mcp_tool", "tool": tool.name(), "scope": access.binding(), "outcome": "returned",
                    "result_sha256": ContentHash::of(text.as_bytes()), "result_bytes": text.len(), "billing_mode": "external_unknown"
                }),
            )?;
            Ok(Ok(
                json!({ "content": [{"type": "text", "text": text}], "structuredContent": data }),
            ))
        }
        Err(error) => {
            write_json_line(
                audit,
                &json!({
                    "event": "mcp_tool", "tool": tool.name(), "scope": access.binding(), "outcome": "rejected",
                    "billing_mode": "external_unknown"
                }),
            )?;
            Ok(Ok(
                json!({ "content": [{"type": "text", "text": error.to_string()}], "isError": true }),
            ))
        }
    }
}

fn reply(id: Value, result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(RpcError(code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    }
}

fn write_json_line(output: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    output.write_all(b"\n")?;
    output.flush()
}
