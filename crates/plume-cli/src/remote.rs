use crate::{ContextScope, print_json};
use clap::Args;
use narrative_context::{TaskProfile, build_task_packet};
use narrative_core::ContentHash;
use narrative_project::Project;
use narrative_providers::{ModelProvider, OpenAiConfig, OpenAiProvider, Outcome};
pub(crate) use narrative_workflows::{Purpose, Run};
use std::{env, error::Error};

#[derive(Args)]
pub(crate) struct ModelArgs {
    /// OpenAI Responses model ID. Use a dated model ID for repeatable comparisons where available.
    #[arg(long)]
    pub(crate) model: String,
    /// Context window of the configured model in tokens.
    #[arg(long)]
    pub(crate) context_window: usize,
    /// Reserve this many tokens for visible output and reasoning combined.
    #[arg(long, default_value_t = 1024)]
    pub(crate) max_output_tokens: usize,
}

impl ModelArgs {
    pub(crate) fn config(self) -> Result<OpenAiConfig, narrative_providers::OpenAiError> {
        OpenAiConfig::new(self.model, self.context_window, self.max_output_tokens)
    }
}

pub(super) fn run_context(
    project: &Project,
    task: TaskProfile,
    scope: &ContextScope,
    model: ModelArgs,
    approved: Option<ContentHash>,
) -> Result<(), Box<dyn Error>> {
    let config = model.config()?;
    let spec = scope.spec(task, scope.budget.min(config.input_cap()));
    let packet = build_task_packet(project, spec, &config)?;
    let body = config.encode(&packet.request)?;
    let request_sha256 = ContentHash::of(&body);
    let approval_sha256 = ContentHash::of(&serde_json::to_vec(&(&request_sha256, &packet))?);
    match approved {
        None => {
            return print_json(&serde_json::json!({
                "provider": "openai_responses",
                "route": config.route(),
                "request_sha256": request_sha256,
                "approve_request": approval_sha256,
                "max_output_tokens": config.max_output_tokens(),
                "packet": packet,
            }));
        }
        Some(approved) if approved != approval_sha256 => {
            return Err("the request or its evidence changed since preview; review a fresh preview before approving".into());
        }
        Some(_) => {}
    }
    let provider = provider_from_env()?;
    let runtime = runtime()?;
    let task_name = task.to_string();
    let run = Run::new(
        config.model_id(),
        config.max_output_tokens(),
        &packet.selection,
        request_sha256,
        packet.estimate,
        &task_name,
        Purpose::Editorial {
            approval_sha256: &approval_sha256,
        },
    );
    let attempt = runtime.block_on(run.execute(project, || provider.send(&body), cancelled()))?;
    if attempt.metadata.outcome != Outcome::Completed {
        return Err(format!(
            "provider run {} ended with {}{}; see the usage ledger",
            run.id,
            serde_json::to_value(attempt.metadata.outcome)?
                .as_str()
                .unwrap_or("unknown"),
            attempt
                .metadata
                .http_status
                .map(|status| format!(" (HTTP {status})"))
                .unwrap_or_default()
        )
        .into());
    }
    let current = project.chapter(scope.chapter);
    if !current.is_ok_and(|chapter| {
        chapter.chapter().document_id == packet.selection.document_id
            && chapter.revision().id == packet.selection.revision_id
            && chapter.revision().sha256 == packet.selection.revision_sha256
    }) {
        return Err(format!(
            "provider run {} finished after the source changed; its result is stale",
            run.id
        )
        .into());
    }
    print_json(&serde_json::json!({
        "run_id": run.id,
        "route": config.route(),
        "request_sha256": run.request_sha256,
        "approval_sha256": approval_sha256,
        "selection": packet.selection,
        "metadata": attempt.metadata,
        "output": attempt.output,
    }))
}

pub(crate) fn provider_from_env() -> Result<OpenAiProvider, Box<dyn Error>> {
    let key =
        env::var("OPENAI_API_KEY").map_err(|_| "set OPENAI_API_KEY to run OpenAI requests")?;
    Ok(OpenAiProvider::new(&key)?)
}

pub(crate) fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

pub(crate) async fn cancelled() {
    // Signal registration failure also stops dispatch instead of silently disabling cancellation.
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_context::TaskSelection;
    use narrative_providers::TokenEstimate;
    use std::{cell::Cell, fs, future::poll_fn, task::Poll};
    use uuid::Uuid;

    #[tokio::test]
    async fn cancellation_finalizes_the_pre_dispatch_receipt_without_saving_payloads() {
        let directory = tempfile::tempdir().unwrap();
        let project =
            Project::init(directory.path(), "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let config = OpenAiConfig::new("fixture-model".into(), 8000, 1000).unwrap();
        let selection = TaskSelection {
            document_id: Uuid::new_v4(),
            revision_id: Uuid::new_v4(),
            revision_sha256: ContentHash::of(b"Synthetic."),
            scene_id: Uuid::new_v4(),
            scene_byte_range: (0..10).into(),
            block_ids: vec![],
        };
        let run = Run::new(
            config.model_id(),
            config.max_output_tokens(),
            &selection,
            ContentHash::of(b"wire body"),
            TokenEstimate {
                input_tokens: 100,
                method: "fixture",
            },
            "proofread",
            Purpose::Benchmark { baseline: "B2" },
        );
        let path = directory
            .path()
            .join(format!(".narrative/usage/{}-1.json", run.id));
        let entered = Cell::new(false);
        let send = || {
            poll_fn(|cx| {
                let receipt: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                assert_eq!(receipt["state"], "started");
                assert!(receipt["result"].is_null());
                entered.set(true);
                cx.waker().wake_by_ref();
                Poll::Pending
            })
        };
        let stop = poll_fn(|_| {
            if entered.get() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        let result = run.execute(&project, send, stop).await.unwrap();
        assert_eq!(result.metadata.outcome, Outcome::Cancelled);
        let receipt = fs::read_to_string(path).unwrap();
        assert!(!receipt.contains("wire body"));
        assert!(!receipt.contains("Synthetic."));
        let receipt: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        assert_eq!(receipt["state"], "finished");
        assert_eq!(
            receipt["selection"]["revision_id"],
            selection.revision_id.to_string()
        );
        assert_eq!(receipt["result"]["outcome"], "cancelled");
        assert!(receipt["result"]["usage"].is_null());
        assert_eq!(
            fs::read_dir(directory.path().join(".narrative/usage"))
                .unwrap()
                .count(),
            1
        );
    }
}
