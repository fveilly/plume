use narrative_core::ContentHash;
use narrative_project::{
    Error, Project,
    dispatch_budget::{AttemptId, BudgetError, Estimate, Limits, Observed, ReceiptLink},
};
use serde_json::json;
use std::{sync::Barrier, thread};
use uuid::Uuid;

const LIMITS: Limits = Limits {
    calls: 4,
    input_tokens: 100,
    output_tokens: 50,
    cost_micros: Some(100),
};
const ESTIMATE: Estimate = Estimate {
    input_tokens: 60,
    output_tokens: 30,
    cost_micros: Some(60),
};

fn project() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::init(dir.path(), "fr-FR".parse().unwrap(), "***".into()).unwrap();
    (dir, project)
}

fn attempt() -> AttemptId {
    AttemptId {
        run_id: Uuid::new_v4(),
        number: 1,
    }
}

fn receipt(
    project: &Project,
    budget_id: Uuid,
    id: AttemptId,
    request: &ContentHash,
    observed: Option<Observed>,
) {
    project
        .record_provider_attempt(
            id.run_id,
            id.number,
            &json!({
                "id": id.run_id,
                "attempt": id.number,
                "request_sha256": request,
                "state": if observed.is_some() { "finished" } else { "started" },
                "dispatch_budget": observed.map(|observed| ReceiptLink { budget_id, observed }),
            }),
            observed.is_some(),
        )
        .unwrap();
}

#[test]
fn interrupted_dispatch_blocks_a_competing_attempt_until_matching_usage_arrives() {
    let (dir, project) = project();
    let id = Uuid::new_v4();
    let plan = ContentHash::of(b"approved synthetic plan");
    let request = ContentHash::of(b"synthetic request");
    let first = attempt();
    let second = attempt();
    {
        let budget = project
            .open_dispatch_budget(id, plan.clone(), LIMITS)
            .unwrap();
        budget.hold(first, &request, ESTIMATE).unwrap();
        budget.start(first, &request).unwrap();
        receipt(&project, id, first, &request, None);
    }

    let reopened = Project::open(dir.path()).unwrap();
    let budget = reopened
        .open_dispatch_budget(id, plan.clone(), LIMITS)
        .unwrap();
    let pending = budget.status().unwrap();
    assert_eq!(
        (
            pending.calls,
            pending.input_tokens,
            pending.output_tokens,
            pending.cost_micros
        ),
        (1, 60, 30, 60)
    );
    assert_eq!(pending.unresolved, vec![first]);
    assert!(matches!(
        budget.hold(second, &request, ESTIMATE),
        Err(Error::DispatchBudget(BudgetError::Exhausted))
    ));
    assert!(budget.release_unstarted(first, &request).is_err());
    assert!(budget.start(first, &request).is_err());
    assert!(
        reopened
            .open_dispatch_budget(
                id,
                plan.clone(),
                Limits {
                    calls: 10,
                    ..LIMITS
                }
            )
            .is_err()
    );

    let partial = Observed {
        input_tokens: Some(20),
        output_tokens: Some(5),
        cost_micros: None,
    };
    receipt(&reopened, id, first, &request, Some(partial));
    let resumed = Project::open(dir.path()).unwrap();
    let budget = resumed.open_dispatch_budget(id, plan, LIMITS).unwrap();
    let partial_status = budget.status().unwrap();
    assert_eq!(
        (
            partial_status.input_tokens,
            partial_status.output_tokens,
            partial_status.cost_micros
        ),
        (20, 5, 60)
    );
    assert_eq!(partial_status.unresolved, vec![first]);
    assert!(matches!(
        budget.hold(second, &request, ESTIMATE),
        Err(Error::DispatchBudget(BudgetError::Exhausted))
    ));

    receipt(
        &resumed,
        id,
        first,
        &request,
        Some(Observed {
            cost_micros: Some(0),
            ..partial
        }),
    );
    budget.hold(second, &request, ESTIMATE).unwrap();
    let status = budget.status().unwrap();
    assert_eq!(
        (
            status.calls,
            status.input_tokens,
            status.output_tokens,
            status.cost_micros
        ),
        (2, 80, 35, 60)
    );
    assert_eq!(status.unstarted, vec![second]);
    assert!(status.unresolved.is_empty());
    assert_eq!(budget.status().unwrap(), status);
}

#[test]
fn competing_writers_cannot_claim_the_same_capacity_and_only_unstarted_holds_can_release() {
    let (dir, project) = project();
    let id = Uuid::new_v4();
    let plan = ContentHash::of(b"plan");
    let request = ContentHash::of(b"request");
    let contenders = [attempt(), attempt()];
    let barrier = Barrier::new(contenders.len());
    let outcomes = thread::scope(|scope| {
        let handles = contenders.map(|attempt| {
            let (dir, barrier, plan, request) = (&dir, &barrier, &plan, &request);
            scope.spawn(move || {
                let project = Project::open(dir.path()).unwrap();
                let budget = project
                    .open_dispatch_budget(id, plan.clone(), LIMITS)
                    .unwrap();
                barrier.wait();
                (attempt, budget.hold(attempt, request, ESTIMATE))
            })
        });
        handles.map(|handle| handle.join().unwrap())
    });
    let mut admitted = Vec::new();
    for (attempt, result) in outcomes {
        match result {
            Ok(()) => admitted.push(attempt),
            Err(error) => assert!(matches!(
                error,
                Error::DispatchBudget(BudgetError::Exhausted)
            )),
        }
    }
    assert_eq!(admitted.len(), 1);
    let budget = project.open_dispatch_budget(id, plan, LIMITS).unwrap();
    assert_eq!(budget.status().unwrap().unstarted, admitted);
    assert!(
        budget
            .release_unstarted(admitted[0], &ContentHash::of(b"wrong request"))
            .is_err()
    );
    budget.release_unstarted(admitted[0], &request).unwrap();
    assert_eq!(budget.status().unwrap().calls, 0);
    assert!(budget.start(admitted[0], &request).is_err());
    assert!(matches!(
        budget.hold(
            attempt(),
            &request,
            Estimate {
                cost_micros: None,
                ..ESTIMATE
            }
        ),
        Err(Error::DispatchBudget(BudgetError::MissingCost))
    ));
    budget.hold(attempt(), &request, ESTIMATE).unwrap();
}

#[test]
fn a_larger_observed_charge_blocks_dispatch_of_an_already_held_attempt() {
    let (_dir, project) = project();
    let id = Uuid::new_v4();
    let request = ContentHash::of(b"request");
    let budget = project
        .open_dispatch_budget(id, ContentHash::of(b"plan"), LIMITS)
        .unwrap();
    let (first, second) = (attempt(), attempt());
    for item in [first, second] {
        budget
            .hold(
                item,
                &request,
                Estimate {
                    input_tokens: 30,
                    output_tokens: 10,
                    cost_micros: Some(30),
                },
            )
            .unwrap();
    }
    budget.start(first, &request).unwrap();
    receipt(
        &project,
        id,
        first,
        &request,
        Some(Observed {
            input_tokens: Some(30),
            output_tokens: Some(10),
            cost_micros: Some(81),
        }),
    );
    assert!(matches!(
        budget.start(second, &request),
        Err(Error::DispatchBudget(BudgetError::Exhausted))
    ));
    assert_eq!(budget.status().unwrap().cost_micros, 111);
    budget.release_unstarted(second, &request).unwrap();
    assert_eq!(budget.status().unwrap().cost_micros, 81);
}

#[test]
fn a_finished_receipt_for_another_budget_cannot_release_capacity() {
    let (_dir, project) = project();
    let id = Uuid::new_v4();
    let request = ContentHash::of(b"request");
    let budget = project
        .open_dispatch_budget(id, ContentHash::of(b"plan"), LIMITS)
        .unwrap();
    let first = attempt();
    budget.hold(first, &request, ESTIMATE).unwrap();
    budget.start(first, &request).unwrap();
    assert_eq!(budget.status().unwrap().unresolved, vec![first]);
    receipt(
        &project,
        Uuid::new_v4(),
        first,
        &request,
        Some(Observed {
            input_tokens: Some(0),
            output_tokens: Some(0),
            cost_micros: Some(0),
        }),
    );
    assert!(matches!(budget.hold(attempt(), &request, ESTIMATE),
        Err(Error::DispatchBudget(BudgetError::Receipt(attempt))) if attempt == first));
}
