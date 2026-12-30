use super::*;
use narrative_providers::OpenAiConfig;

/// Replace a paused subscription plan with a metered preview for the same stage.
/// The returned plan must be approved separately before it can dispatch.
pub fn prepare_metered_recovery(
    project: &Project,
    id: Uuid,
    config: &OpenAiConfig,
) -> Result<Inspection> {
    let store = project.workflow_storage();
    let _guard = store.lock_execution(id)?;
    let (mut record, expected) = load(project, id)?;
    let mut plan = load_plan(project, &record)?;
    let Model::Subscription {
        connection_id,
        model: subscription_model,
    } = &plan.model
    else {
        return Err(invalid_transition(&record));
    };
    if record.status != Status::Paused || record.pause_reason.is_none() {
        return Err(invalid_transition(&record));
    }
    let source = SubscriptionPreview {
        model: subscription_model,
        connection: &connection_id.to_string(),
    };
    verify_plan_route(&plan, &source)?;
    store.artifact(&plan.context_sha256)?;
    if revalidate(project, &plan, &source)?.is_none() {
        return Err(Error::SelectionChanged);
    }

    let target = Model::OpenAiResponses {
        model: config.model_id().to_owned(),
        context_window: config.context_window(),
        max_output_tokens: config.max_output_tokens(),
    };
    let input_cap = plan.options.input_cap.min(config.input_cap());
    let packet =
        rebuild_packet(project, &plan, config, input_cap)?.ok_or(Error::RecoveryContext)?;
    if packet.selection != plan.selection || revalidate(project, &plan, &source)?.is_none() {
        return Err(Error::SelectionChanged);
    }

    plan.resumed_from = Some(store.put_artifact(&serde_json::to_vec(&record)?)?);
    plan.capability_revision = target.route().capability_revision;
    plan.model = target;
    plan.options.input_cap = input_cap;
    plan.context_sha256 = store.put_artifact(&serde_json::to_vec(&packet)?)?;
    plan.request_sha256 = ContentHash::of(&config.encode_editorial_request(&packet.request)?);
    record.plan_sha256 = store.put_artifact(&serde_json::to_vec(&plan)?)?;
    record.status = Status::Pending;
    record.execution_id = None;
    record.provider_run_id = None;
    record.issue = None;
    record.pause_reason = None;
    record.review_failure = None;
    if !store.replace(id, &expected, &serde_json::to_vec(&record)?)? {
        return Err(invalid_transition(&load(project, id)?.0));
    }
    inspection(project, record, plan, true)
}

pub(super) fn previous_checkpoint(project: &Project, plan: &Plan) -> Result<Option<Record>> {
    let Some(hash) = &plan.resumed_from else {
        return Ok(None);
    };
    let checkpoint: Record = serde_json::from_slice(&project.workflow_storage().artifact(hash)?)?;
    if checkpoint.id != plan.workflow_id
        || checkpoint.schema_version != SCHEMA_VERSION
        || checkpoint.status != Status::Paused
        || checkpoint.pause_reason.is_none()
    {
        return Err(Error::InvalidWorkflow(plan.workflow_id));
    }
    Ok(Some(checkpoint))
}

fn invalid_transition(record: &Record) -> Error {
    Error::InvalidTransition {
        id: record.id,
        operation: "replanned for metered recovery",
        status: record.status,
    }
}
