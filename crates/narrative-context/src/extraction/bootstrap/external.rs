use super::{Checkpoint, Error, Head, Plan, load};
use crate::extraction::{Packet, ReplyKind, prepare, reply_fingerprint, stage_reply};
use narrative_core::ContentHash;
use narrative_project::{Error as ProjectError, Project, canon::SceneRef};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub scene: SceneRef,
    pub request_sha256: ContentHash,
    pub dependency_fingerprint: ContentHash,
    pub status: &'static str,
    pub billing_mode: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointStatus {
    Unscanned,
    Completed,
    Partial,
}

pub fn packet(
    project: &Project,
    run: Uuid,
    scene: Uuid,
    request: &ContentHash,
) -> Result<(Packet, CheckpointStatus), Error> {
    let project = project.reopen()?;
    let (plan, head, _) = load(&project, run)?;
    prepare_grant(&project, &plan, &head, scene, request)
}

pub fn preview_receipt(packet: &Packet, reply: &str) -> Result<Receipt, Error> {
    receipt(
        packet,
        &ContentHash::of(reply.as_bytes()),
        ReplyKind::External,
    )
}

fn receipt(packet: &Packet, reply_sha256: &ContentHash, kind: ReplyKind) -> Result<Receipt, Error> {
    Ok(Receipt {
        scene: packet.scene.clone(),
        request_sha256: packet.request_sha256.clone(),
        dependency_fingerprint: reply_fingerprint(&packet.request_sha256, reply_sha256, kind)?,
        status: "pending_author_review",
        billing_mode: if matches!(kind, ReplyKind::External) {
            "external_unknown"
        } else {
            "offline_fixture"
        },
    })
}

pub fn submit(
    project: &Project,
    run: Uuid,
    scene: Uuid,
    request: &ContentHash,
    reply: &str,
) -> Result<Receipt, Error> {
    submit_reply(project, run, scene, request, reply, ReplyKind::External)
}

pub(super) fn submit_reply(
    project: &Project,
    run: Uuid,
    scene: Uuid,
    request: &ContentHash,
    reply: &str,
    kind: ReplyKind,
) -> Result<Receipt, Error> {
    let project = project.reopen()?;
    let storage = project.extraction_bootstrap_storage();
    let _execution = storage.lock_execution(run)?;
    let (plan, mut head, previous) = load(&project, run)?;
    let (packet, status) = prepare_grant(&project, &plan, &head, scene, request)?;
    let reply_sha256 = ContentHash::of(reply.as_bytes());
    let receipt = receipt(&packet, &reply_sha256, kind)?;
    if !matches!(status, CheckpointStatus::Unscanned) {
        let current = &head.progress.completed[&scene];
        if current.fingerprint == receipt.dependency_fingerprint {
            return Ok(receipt);
        }
        return Err(Error::SceneAlreadyCompleted);
    }
    let result = stage_reply(&project, &packet.scene, plan.limits, request, reply, kind)?;
    if result.artifact.result.dependency_fingerprint != receipt.dependency_fingerprint {
        return Err(Error::InvalidCheckpoint);
    }
    let old = head.progress.completed.insert(
        scene,
        Checkpoint {
            request_sha256: request.clone(),
            reply_sha256,
            fingerprint: receipt.dependency_fingerprint.clone(),
            external: matches!(kind, ReplyKind::External),
            addressed_mock: matches!(kind, ReplyKind::AddressedMock),
        },
    );
    if let Some(old) = old {
        head.progress.archived.entry(scene).or_default().push(old);
    }
    head.progress.failed.remove(&scene);
    let saved = storage.replace_checked(run, &previous, &serde_json::to_vec(&head)?, || {
        let current =
            project.scene_extraction_status(&packet.scene, &receipt.dependency_fingerprint)?;
        if current.evidence_pending {
            return Err(ProjectError::StaleExtraction);
        }
        Ok(())
    })?;
    if !saved {
        return Err(Error::InvalidCheckpoint);
    }
    Ok(receipt)
}

fn prepare_grant(
    project: &Project,
    plan: &Plan,
    head: &Head,
    scene: Uuid,
    request: &ContentHash,
) -> Result<(Packet, CheckpointStatus), Error> {
    let unit = plan
        .units
        .iter()
        .find(|unit| unit.scene.scene_id == scene && unit.blocked.is_none())
        .ok_or(Error::InvalidRunScope)?;
    let packet = prepare(project, &unit.scene, plan.limits)?;
    if unit.request_sha256.as_ref() != Some(request) || &packet.request_sha256 != request {
        return Err(Error::ChangedPlan);
    }
    let checkpoint = head
        .progress
        .completed
        .get(&scene)
        .filter(|done| &done.request_sha256 == request);
    let status = match checkpoint {
        None => CheckpointStatus::Unscanned,
        Some(checkpoint) if super::load_artifact(project, scene, checkpoint)?.is_partial() => {
            CheckpointStatus::Partial
        }
        Some(_) => CheckpointStatus::Completed,
    };
    Ok((packet, status))
}
