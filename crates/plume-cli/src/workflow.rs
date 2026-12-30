use crate::{ContextScope, print_json, remote};
use clap::{Args, Subcommand};
use narrative_context::TaskProfile;
use narrative_core::ContentHash;
use narrative_project::Project;
use narrative_providers::{
    ApiKey, LocalConfig, MockProvider, ModelProvider, OpenAiConfig, PauseReason,
    SubscriptionPreview,
};
use narrative_workflows::{Begin, Completion, Execution, Model, Status};
use std::{error::Error, pin::pin, time::Duration};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum WorkflowCommand {
    /// Freeze an editorial context packet and create a pending workflow.
    Prepare {
        /// Editorial skill (literary_review, proofread, or rewrite_scene).
        #[arg(long, default_value = "literary_review")]
        task: TaskProfile,
        #[command(flatten)]
        scope: ContextScope,
        #[command(flatten)]
        model: ModelOptions,
    },
    /// Execute a pending workflow or resume an interrupted one.
    Run {
        id: Uuid,
        /// Exact plan digest from the persisted preview for an inference workflow.
        #[arg(long)]
        approve_plan: Option<ContentHash>,
    },
    /// Preview a new metered plan for a paused subscription workflow without dispatching.
    PrepareMeteredRecovery {
        id: Uuid,
        #[command(flatten)]
        model: remote::ModelArgs,
    },
    /// Read the stored plan, stage state, and any findings or proposed patch.
    Inspect {
        id: Uuid,
        #[arg(long)]
        context: bool,
    },
    /// Cancel a pending or running workflow.
    Cancel { id: Uuid },
}

#[derive(Args)]
pub(super) struct ModelOptions {
    /// Use the selected inference model. The default is the local mock.
    #[arg(long, requires = "context_window")]
    model: Option<String>,
    #[arg(long, requires = "model")]
    context_window: Option<usize>,
    #[arg(long, requires = "model")]
    max_output_tokens: Option<usize>,
    /// Use a loopback llama.cpp HTTP origin instead of OpenAI Responses.
    #[arg(long, requires = "model")]
    local_endpoint: Option<String>,
}

/// Reads the optional local server key from `PLUME_LOCAL_API_KEY`.
fn local_api_key() -> Result<Option<ApiKey>, Box<dyn Error>> {
    Ok(std::env::var("PLUME_LOCAL_API_KEY")
        .ok()
        .filter(|key| !key.trim().is_empty())
        .map(|key| ApiKey::new(&key))
        .transpose()?)
}

pub(super) fn run(project: &Project, command: WorkflowCommand) -> Result<(), Box<dyn Error>> {
    match command {
        WorkflowCommand::Prepare { task, scope, model } => {
            let ModelOptions {
                model,
                context_window,
                max_output_tokens,
                local_endpoint,
            } = model;
            let planned = if let (Some(model), Some(context_window)) = (model, context_window) {
                let max_output_tokens = max_output_tokens.unwrap_or(1024);
                if let Some(endpoint) = local_endpoint {
                    let config = LocalConfig::new(
                        &endpoint,
                        model.clone(),
                        context_window,
                        max_output_tokens,
                    )?;
                    narrative_workflows::prepare_editorial(
                        project,
                        scope.spec(task, scope.budget.min(config.input_cap())),
                        Model::LlamaCpp {
                            endpoint: config.route().connection,
                            model,
                            context_window,
                            max_output_tokens,
                        },
                        &config,
                    )?
                } else {
                    let config =
                        OpenAiConfig::new(model.clone(), context_window, max_output_tokens)?;
                    narrative_workflows::prepare_editorial(
                        project,
                        scope.spec(task, scope.budget.min(config.input_cap())),
                        Model::OpenAiResponses {
                            model,
                            context_window,
                            max_output_tokens,
                        },
                        &config,
                    )?
                }
            } else {
                narrative_workflows::prepare_editorial(
                    project,
                    scope.spec(task, scope.budget),
                    Model::Mock,
                    &MockProvider,
                )?
            };
            print_json(&planned)
        }
        WorkflowCommand::Inspect { id, context } => {
            print_json(&narrative_workflows::inspect(project, id, context)?)
        }
        WorkflowCommand::Cancel { id } => print_json(&narrative_workflows::cancel(project, id)?),
        WorkflowCommand::Run { id, approve_plan } => run_saved(project, id, approve_plan.as_ref()),
        WorkflowCommand::PrepareMeteredRecovery { id, model } => {
            let config = model.config()?;
            print_json(&narrative_workflows::prepare_metered_recovery(
                project, id, &config,
            )?)
        }
    }
}

fn run_saved(
    project: &Project,
    id: Uuid,
    approval: Option<&ContentHash>,
) -> Result<(), Box<dyn Error>> {
    let inspection = narrative_workflows::inspect(project, id, false)?;
    let record = match inspection.plan.model {
        Model::Mock => match narrative_workflows::begin(project, id, &MockProvider, approval)? {
            Begin::Started(execution) => {
                let response = execution.mock_response()?;
                execution.finish(
                    project,
                    &MockProvider,
                    Completion::Response(&response),
                    None,
                )?
            }
            Begin::Finished(record) => record,
        },
        Model::OpenAiResponses {
            model,
            context_window,
            max_output_tokens,
        } => {
            let config = OpenAiConfig::new(model, context_window, max_output_tokens)?;
            match narrative_workflows::begin(project, id, &config, approval)? {
                Begin::Started(execution) => run_remote(project, *execution, &config)?,
                Begin::Finished(record) => record,
            }
        }
        Model::LlamaCpp {
            endpoint,
            model,
            context_window,
            max_output_tokens,
        } => {
            let config = LocalConfig::new(&endpoint, model, context_window, max_output_tokens)?
                .with_api_key(local_api_key()?);
            match narrative_workflows::begin(project, id, &config, approval)? {
                Begin::Started(execution) => {
                    let provider = config.connect()?;
                    let runtime = remote::runtime()?;
                    let (run_id, attempt) = runtime.block_on(execution.dispatch(
                        project,
                        |body| provider.send(body),
                        stop(project, &execution),
                    ))?;
                    execution.finish(project, &config, Completion::from(&attempt), Some(run_id))?
                }
                Begin::Finished(record) => record,
            }
        }
        Model::Subscription {
            connection_id,
            model,
        } => {
            let config = SubscriptionPreview {
                model: &model,
                connection: &connection_id.to_string(),
            };
            match narrative_workflows::begin(project, id, &config, approval)? {
                Begin::Finished(record) => record,
                Begin::Started(_) => return Err("direct subscription inference is gated".into()),
            }
        }
    };
    print_json(&narrative_workflows::inspect(project, record.id, false)?)?;
    if matches!(
        record.status,
        Status::Failed | Status::Paused | Status::Stale
    ) {
        return Err(format!("workflow {} ended in state {:?}", record.id, record.status).into());
    }
    Ok(())
}

fn run_remote(
    project: &Project,
    execution: Execution,
    config: &OpenAiConfig,
) -> Result<narrative_workflows::Record, Box<dyn Error>> {
    let provider = match remote::provider_from_env() {
        Ok(provider) => provider,
        Err(error) => {
            execution.finish(
                project,
                config,
                Completion::Paused(PauseReason::AuthorizationRequired),
                None,
            )?;
            return Err(error);
        }
    };
    let runtime = remote::runtime()?;
    let (run_id, attempt) = runtime.block_on(execution.dispatch(
        project,
        |body| provider.send(body),
        stop(project, &execution),
    ))?;
    Ok(execution.finish(project, config, Completion::from(&attempt), Some(run_id))?)
}

async fn stop(project: &Project, execution: &Execution) {
    let mut signal = pin!(remote::cancelled());
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            biased;
            () = &mut signal => return,
            _ = poll.tick() => {
                if !execution.is_active(project).unwrap_or(false) {
                    return;
                }
            }
        }
    }
}
