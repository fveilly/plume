//! What a character is known to have lived through, for a text that keeps to their point of view.
//!
//! Only positive evidence counts: the passages of approved events that happened with the character
//! taking part. A scene that names them proves nothing, since it may say that they are away. What
//! nothing proves is left out, and the request says so.

use super::Reach;
use crate::{Error, Result};
use narrative_project::{Project, articles::carried, canon::EventState};
use narrative_providers::{EvidenceRole, RequestEvidence};
use uuid::Uuid;

const MOST_BYTES: usize = 12_000;

pub(super) fn evidence(
    book: &Project,
    character: Uuid,
    reach: Reach,
) -> Result<Vec<RequestEvidence>> {
    let unknown = Error::InvalidTask("The story bible has no such character.");
    let name = book
        .catalog_entity(character, None)
        .ok()
        .filter(|entity| entity.metadata.kind == "character")
        .ok_or(unknown)?
        .metadata
        .name;
    // The passages are looked for in the open book: what another book tells is not placed
    // against the scene, so it is left out.
    let manifest = book.manifest()?;
    let mut passages = Vec::new();
    for event in book.storyline()?.events {
        if event.state != EventState::Occurred || !event.participants.contains(&character) {
            continue;
        }
        for source in &event.evidence {
            let Some(source) = carried(&manifest, source) else {
                continue;
            };
            let place = manifest
                .chapters
                .iter()
                .position(|chapter| chapter.document_id == source.document_id);
            let Some(ordinal) = place.map(|index| index + 1) else {
                continue;
            };
            let chapter = book.chapter(ordinal)?;
            let start = source.byte_range.start;
            let scene =
                chapter.revision().scenes.iter().position(|scene| {
                    scene.byte_range.start <= start && start < scene.byte_range.end
                });
            let Some(scene) = scene.map(|index| index + 1) else {
                continue;
            };
            if (ordinal, scene) > (reach.chapter, reach.scene) {
                continue;
            }
            if let Some(text) = source.byte_range.slice(chapter.source()) {
                passages.push((ordinal, scene, start, text.trim().to_owned()));
            }
        }
    }
    passages.sort();
    passages.dedup();
    let total = passages.len();
    // The latest ones matter most; whole passages only.
    let mut size = 0;
    let kept = passages
        .iter()
        .rev()
        .take_while(|(.., text)| {
            size += text.len();
            size <= MOST_BYTES
        })
        .count();
    let lines: Vec<_> = passages[total - kept..]
        .iter()
        .map(|(chapter, scene, _, text)| format!("[{chapter}.{scene}] {text}"))
        .collect();
    let rule = format!(
        "This request keeps to what {name} knows at this point. The passages below are the only proof of it in the book: {name} took part in each one. {} Whatever else a text tells, do not suppose that {name} knows it, and say what you cannot tell instead of guessing.",
        match kept {
            0 => "There is none yet.".to_owned(),
            _ if kept < total => format!("The {kept} latest of {total} are given."),
            _ => "None is left out.".to_owned(),
        }
    );
    let mut evidence = vec![RequestEvidence {
        role: EvidenceRole::EditorialRules,
        text: rule,
    }];
    if !lines.is_empty() {
        evidence.push(RequestEvidence {
            role: EvidenceRole::SupportingExcerpt,
            text: lines.join("\n\n"),
        });
    }
    Ok(evidence)
}
