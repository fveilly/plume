use narrative_context::TaskSelection;
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::{
    Project,
    dispatch_budget::{AttemptId, DispatchBudget, Estimate, Observed, ReceiptLink},
};
use narrative_providers::{
    Attempt, AttemptMetadata, BillingMode, Route, TokenEstimate, Transport, run_attempts,
};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Serialize)]
pub struct Run<'a> {
    schema_version: u32,
    pub id: Uuid,
    #[serde(flatten)]
    route: Route,
    requested_model: &'a str,
    task: &'a str,
    #[serde(flatten)]
    purpose: Purpose<'a>,
    selection: &'a TaskSelection,
    pub request_sha256: ContentHash,
    input_estimate: TokenEstimate,
    max_output_tokens: usize,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Purpose<'a> {
    Editorial {
        approval_sha256: &'a ContentHash,
    },
    Benchmark {
        baseline: &'a str,
    },
    Workflow {
        workflow_id: Uuid,
        execution_id: Uuid,
        approval_sha256: &'a ContentHash,
    },
}

#[derive(Serialize)]
struct Receipt<'a> {
    #[serde(flatten)]
    run: &'a Run<'a>,
    attempt: u8,
    started_unix_ms: u64,
    state: &'static str,
    result: Option<&'a AttemptMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dispatch_budget: Option<ReceiptLink>,
}

impl<'a> Run<'a> {
    pub fn new(
        model: &'a str,
        max_output_tokens: usize,
        selection: &'a TaskSelection,
        request_sha256: ContentHash,
        input_estimate: TokenEstimate,
        task: &'a str,
        purpose: Purpose<'a>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: Uuid::new_v4(),
            route: Transport::OpenAiResponses.route("OPENAI_API_KEY"),
            requested_model: model,
            task,
            purpose,
            selection,
            request_sha256,
            input_estimate,
            max_output_tokens,
        }
    }

    pub fn on_route(mut self, route: Route) -> Self {
        self.route = route;
        self
    }

    pub async fn execute<F: std::future::Future<Output = Attempt>>(
        &self,
        project: &Project,
        send: impl FnMut() -> F,
        stop: impl std::future::Future<Output = ()>,
    ) -> narrative_project::Result<Attempt> {
        self.execute_recorded(project, send, stop, |_, _| Ok(None))
            .await
    }

    /// Execute an authorized run against a ceiling shared by all stages of its plan.
    /// The caller supplies conservative and observed costs in the plan's accounting currency.
    pub async fn execute_with_dispatch_budget<F: std::future::Future<Output = Attempt>>(
        &self,
        budget: &DispatchBudget<'_>,
        estimated_cost_micros: Option<u64>,
        mut observed_cost_micros: impl FnMut(&AttemptMetadata) -> Option<u64>,
        send: impl FnMut() -> F,
        stop: impl std::future::Future<Output = ()>,
    ) -> narrative_project::Result<Attempt> {
        let local = self.route.billing_mode == BillingMode::Local;
        let estimate = Estimate {
            input_tokens: self.input_estimate.input_tokens as u64,
            output_tokens: self.max_output_tokens as u64,
            cost_micros: if local {
                Some(0)
            } else {
                estimated_cost_micros
            },
        };
        self.execute_recorded(budget.project(), send, stop, |number, result| {
            if let Some(result) = result {
                let observed = Observed {
                    input_tokens: result.usage.as_ref().and_then(|usage| usage.input_tokens),
                    output_tokens: result.usage.as_ref().and_then(|usage| usage.output_tokens),
                    cost_micros: if local {
                        Some(0)
                    } else {
                        observed_cost_micros(result)
                    },
                };
                return Ok(Some(ReceiptLink {
                    budget_id: budget.id(),
                    observed,
                }));
            }
            let id = AttemptId {
                run_id: self.id,
                number,
            };
            budget.hold(id, &self.request_sha256, estimate)?;
            if let Err(error) = budget.start(id, &self.request_sha256) {
                let _ = budget.release_unstarted(id, &self.request_sha256);
                return Err(error);
            }
            Ok(None)
        })
        .await
    }

    async fn execute_recorded<F: std::future::Future<Output = Attempt>>(
        &self,
        project: &Project,
        send: impl FnMut() -> F,
        stop: impl std::future::Future<Output = ()>,
        mut dispatch_budget: impl FnMut(
            u8,
            Option<&AttemptMetadata>,
        ) -> narrative_project::Result<Option<ReceiptLink>>,
    ) -> narrative_project::Result<Attempt> {
        let mut started_unix_ms = 0;
        run_attempts(send, stop, |attempt, result| {
            let link = dispatch_budget(attempt, result)?;
            let state = if result.is_none() {
                started_unix_ms = u64::try_from(
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis(),
                )
                .unwrap_or(u64::MAX);
                "started"
            } else {
                "finished"
            };
            let receipt = Receipt {
                run: self,
                attempt,
                started_unix_ms,
                state,
                result,
                dispatch_budget: link,
            };
            project.record_provider_attempt(self.id, attempt, &receipt, result.is_some())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_project::{
        Error,
        dispatch_budget::{BudgetError, Limits},
    };
    use narrative_providers::Outcome;
    use std::{
        cell::Cell,
        future::{Future, pending, ready},
        pin::pin,
        task::{Context, Poll, Waker},
    };

    #[test]
    fn interrupted_budgeted_run_blocks_another_stage_before_its_transport_is_called() {
        let directory = tempfile::tempdir().unwrap();
        let project =
            Project::init(directory.path(), "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let budget_id = Uuid::new_v4();
        let plan = ContentHash::of(b"synthetic plan");
        let limits = Limits {
            calls: 2,
            input_tokens: 100,
            output_tokens: 50,
            cost_micros: Some(100),
        };
        let budget = project
            .open_dispatch_budget(budget_id, plan.clone(), limits)
            .unwrap();
        let selection = TaskSelection {
            document_id: Uuid::new_v4(),
            revision_id: Uuid::new_v4(),
            revision_sha256: ContentHash::of(b"synthetic manuscript"),
            scene_id: Uuid::new_v4(),
            scene_byte_range: (0..20).into(),
            block_ids: Vec::new(),
        };
        let make_run = || {
            Run::new(
                "synthetic",
                30,
                &selection,
                ContentHash::of(b"encoded request"),
                TokenEstimate {
                    input_tokens: 60,
                    method: "test",
                },
                "review",
                Purpose::Benchmark {
                    baseline: "synthetic",
                },
            )
        };
        let mut cx = Context::from_waker(Waker::noop());
        let first = make_run();
        let called = Cell::new(false);
        {
            let mut generation = pin!(first.execute_with_dispatch_budget(
                &budget,
                Some(60),
                |_| None,
                || {
                    called.set(true);
                    pending::<Attempt>()
                },
                pending()
            ));
            assert!(generation.as_mut().poll(&mut cx).is_pending());
            assert!(called.get());
        }
        let reopened = Project::open(directory.path()).unwrap();
        let budget = reopened
            .open_dispatch_budget(budget_id, plan, limits)
            .unwrap();
        assert_eq!(
            budget.status().unwrap().unresolved,
            vec![AttemptId {
                run_id: first.id,
                number: 1
            }]
        );
        let second = make_run();
        let mut competing = pin!(second.execute_with_dispatch_budget(
            &budget,
            Some(60),
            |_| None,
            || -> std::future::Ready<Attempt> { panic!("exhausted budget reached the transport") },
            pending()
        ));
        assert!(matches!(
            competing.as_mut().poll(&mut cx),
            Poll::Ready(Err(Error::DispatchBudget(BudgetError::Exhausted)))
        ));
        assert!(reopened.provider_attempt(second.id, 1).unwrap().is_none());
    }

    #[test]
    fn observed_usage_reclaims_only_the_unused_reservation() {
        let directory = tempfile::tempdir().unwrap();
        let project =
            Project::init(directory.path(), "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let limits = Limits {
            calls: 2,
            input_tokens: 100,
            output_tokens: 50,
            cost_micros: Some(100),
        };
        let budget = project
            .open_dispatch_budget(Uuid::new_v4(), ContentHash::of(b"plan"), limits)
            .unwrap();
        let selection = TaskSelection {
            document_id: Uuid::new_v4(),
            revision_id: Uuid::new_v4(),
            revision_sha256: ContentHash::of(b"synthetic manuscript"),
            scene_id: Uuid::new_v4(),
            scene_byte_range: (0..20).into(),
            block_ids: Vec::new(),
        };
        let run = Run::new(
            "synthetic",
            30,
            &selection,
            ContentHash::of(b"encoded request"),
            TokenEstimate {
                input_tokens: 60,
                method: "test",
            },
            "review",
            Purpose::Benchmark {
                baseline: "synthetic",
            },
        );
        let mut completed = pin!(run.execute_with_dispatch_budget(
            &budget,
            Some(60),
            |_| Some(10),
            || {
                let mut attempt = Attempt::new(Outcome::Completed);
                attempt.metadata.usage = Some(narrative_providers::Usage {
                    input_tokens: Some(17),
                    output_tokens: Some(4),
                    ..Default::default()
                });
                ready(attempt)
            },
            pending()
        ));
        assert!(matches!(
            completed
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(_))
        ));
        let status = budget.status().unwrap();
        assert_eq!(
            (
                status.calls,
                status.input_tokens,
                status.output_tokens,
                status.cost_micros
            ),
            (1, 17, 4, 10)
        );
        assert!(status.unresolved.is_empty());
    }
}
