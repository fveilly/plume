//! `plume council`: plan an editorial council on an exact scene, approve
//! and run it, and read where it stands. Planning sends nothing; running
//! sends only the approved requests, within the plan's shared budget.

use clap::{Args, Subcommand};
use narrative_core::ContentHash;
use narrative_editor::{
    Editor, LocalPlan, PassageConnection,
    council::{CouncilDecision, CouncilDecisionProposal, CouncilRequest, PRESETS},
};
use std::{error::Error, path::Path, path::PathBuf};

#[derive(Subcommand)]
pub(super) enum CouncilCommand {
    /// List the built-in council presets and their roles.
    Presets,
    /// Compile every role's request and save the plan to approve. Nothing
    /// is sent.
    Plan {
        /// The scene, roles or preset, instruction and parallelism as JSON.
        request: PathBuf,
        #[command(flatten)]
        connection: ConnectionArgs,
    },
    /// Run, or resume, an approved plan on the connection it was planned
    /// for.
    Run {
        plan: ContentHash,
        /// The plan fingerprint shown by `council plan`.
        #[arg(long)]
        approve: ContentHash,
        #[command(flatten)]
        connection: ConnectionArgs,
    },
    /// Show each stage, its findings and the budget, without sending.
    Status { plan: ContentHash },
    /// Plan a recheck of the roles whose findings an edit affected, on the
    /// chapter's latest saved text. Nothing is sent.
    Recheck {
        plan: ContentHash,
        #[command(flatten)]
        connection: ConnectionArgs,
    },
    /// Record a decision on one finding: accept, intentional, dismiss or
    /// defer.
    Decide {
        plan: ContentHash,
        #[arg(long)]
        stage: uuid::Uuid,
        #[arg(long)]
        finding: uuid::Uuid,
        #[arg(long)]
        disposition: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Propose a decision drafted from a finding to the decision registry,
    /// with the finding's cited passages as evidence. The decision stays
    /// proposed until reviewed in the registry.
    ProposeDecision {
        plan: ContentHash,
        #[arg(long)]
        stage: uuid::Uuid,
        #[arg(long)]
        finding: uuid::Uuid,
        /// The decision, in the author's words.
        #[arg(long)]
        decision: String,
        /// Why; the finding's rationale when omitted.
        #[arg(long)]
        rationale: Option<String>,
        /// An approved decision to revise instead.
        #[arg(long)]
        revises: Option<uuid::Uuid>,
    },
}

#[derive(Args)]
pub(super) struct ConnectionArgs {
    /// Use the offline simulation instead of a model.
    #[arg(long, conflicts_with = "endpoint")]
    simulation: bool,
    /// An OpenAI-compatible local endpoint.
    #[arg(long, requires_all = ["model", "context_window"])]
    endpoint: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    context_window: Option<usize>,
    #[arg(long, default_value_t = 4096)]
    max_output_tokens: usize,
    #[arg(long)]
    effort: Option<String>,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
}

impl ConnectionArgs {
    fn connection(self) -> Result<PassageConnection, Box<dyn Error>> {
        if self.simulation {
            return Ok(PassageConnection::Simulation);
        }
        let (Some(endpoint), Some(model), Some(context_window)) =
            (self.endpoint, self.model, self.context_window)
        else {
            return Err(
                "choose --simulation or a local --endpoint with --model and --context-window"
                    .into(),
            );
        };
        let api_key = match &self.api_key_env {
            Some(name) => {
                let key = std::env::var(name).map_err(|_| format!("{name} is not set"))?;
                Some(narrative_providers::ApiKey::new(&key)?)
            }
            None => None,
        };
        Ok(PassageConnection::Local(LocalPlan {
            endpoint,
            model,
            context_window,
            max_output_tokens: self.max_output_tokens,
            effort: self.effort,
            api_key,
        }))
    }
}

pub(super) fn run(root: &Path, command: CouncilCommand) -> Result<(), Box<dyn Error>> {
    match command {
        CouncilCommand::Presets => crate::print_json(
            &PRESETS.map(|(name, roles)| serde_json::json!({"name": name, "roles": roles})),
        ),
        CouncilCommand::Plan {
            request,
            connection,
        } => {
            let editor = Editor::open(root)?;
            let text = std::fs::read_to_string(&request)?;
            let request: CouncilRequest =
                serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
            crate::print_json(&editor.plan_council(&request, &connection.connection()?)?)
        }
        CouncilCommand::Recheck { plan, connection } => crate::print_json(
            &Editor::open(root)?.plan_council_recheck(&plan, &connection.connection()?)?,
        ),
        CouncilCommand::Run {
            plan,
            approve,
            connection,
        } => {
            let editor = Editor::open(root)?;
            let connection = connection.connection()?;
            let report = crate::remote::runtime()?.block_on(editor.run_council(
                &plan,
                &approve,
                &connection,
            ))?;
            crate::print_json(&report)
        }
        CouncilCommand::Decide {
            plan,
            stage,
            finding,
            disposition,
            reason,
        } => {
            let decision = CouncilDecision {
                stage_id: stage,
                finding_id: finding,
                disposition: serde_json::from_value(serde_json::Value::String(disposition))
                    .map_err(|_| "the disposition is accept, intentional, dismiss or defer")?,
                reason,
            };
            crate::print_json(&Editor::open(root)?.decide_council(&plan, decision)?)
        }
        CouncilCommand::ProposeDecision {
            plan,
            stage,
            finding,
            decision,
            rationale,
            revises,
        } => crate::print_json(&Editor::open(root)?.propose_council_decision(
            &plan,
            CouncilDecisionProposal {
                stage_id: stage,
                finding_id: finding,
                decision,
                rationale,
                revises,
            },
        )?),
        CouncilCommand::Status { plan } => {
            crate::print_json(&Editor::open(root)?.council_status(&plan)?)
        }
    }
}
