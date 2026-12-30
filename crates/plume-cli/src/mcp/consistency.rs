//! `check_consistency`: local deterministic checks on the granted scene.
//!
//! The checks never call a model. They disclose only what the grant already
//! discloses: the names of the entities granted for the scene, and a
//! spoiler-safe signal that approved canon conflicts are grounded in the
//! chapter revision, without the records involved.

use super::{
    canon::CanonGrant,
    evidence::{Access, Error, bounded, fits},
};
use narrative_core::SourceRef;
use narrative_project::{RevisionBinding, folded_words};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const MAX_VARIANTS: usize = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Args {
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

pub(super) fn schema(cap: &Value) -> Value {
    json!({"type": "object", "additionalProperties": false, "properties": {
        "cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned variant cursor."},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_VARIANTS},
        "max_bytes": cap,
    }})
}

/// A granted entity's name or alias written in the scene in another form.
#[derive(Clone, Serialize)]
struct Variant {
    entity_id: Uuid,
    /// The approved form this occurrence matches without case or accents.
    expected: String,
    found: String,
    source_ref: SourceRef,
}

struct Form {
    entity_id: Uuid,
    text: String,
    folded: Vec<String>,
}

/// Equal, or equal but for the case of the first letter, which a sentence
/// start may change.
fn same_form(found: &str, form: &str) -> bool {
    let capitalized = |text: &str| {
        let mut chars = text.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect::<String>())
            .unwrap_or_default()
    };
    found == form || capitalized(found) == capitalized(form)
}

pub(super) fn check(access: &Access<'_>, args: Args) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let limit = args.limit.unwrap_or(20);
    if !(1..=MAX_VARIANTS).contains(&limit) {
        return Err(Error::Arguments);
    }
    let (frozen, index) = access.open_scene()?;
    let project = access.open_project()?;
    let mut forms = Vec::new();
    let mut entities = 0;
    for grant in &access.grants.canon {
        let CanonGrant::Entity(reference) = grant else {
            continue;
        };
        let entity = project
            .catalog_entity(reference.id, None)
            .map_err(|_| Error::StaleCanon)?;
        if !reference.matches(entity.revision.id, &entity.revision.sha256) {
            return Err(Error::StaleCanon);
        }
        entities += 1;
        for text in std::iter::once(&entity.metadata.name).chain(&entity.metadata.aliases) {
            let folded: Vec<_> = folded_words(text)
                .into_iter()
                .map(|word| word.key)
                .collect();
            if !folded.is_empty() {
                forms.push(Form {
                    entity_id: entity.id,
                    text: text.clone(),
                    folded,
                });
            }
        }
    }
    // Longer forms first, so "Maëlle Tanguy" is read before "Maëlle".
    forms.sort_by_key(|form| std::cmp::Reverse(form.folded.len()));

    let revision = frozen.revision();
    let scene = &revision.scenes[index];
    let mut exact = 0;
    let mut variants = Vec::new();
    for block in &scene.blocks {
        let text = block
            .byte_range
            .slice(frozen.source())
            .ok_or(Error::Evidence)?;
        let words = folded_words(text);
        let mut taken: Vec<std::ops::Range<usize>> = Vec::new();
        for form in &forms {
            for window in words.windows(form.folded.len()) {
                if !window
                    .iter()
                    .zip(&form.folded)
                    .all(|(word, key)| word.key == *key)
                {
                    continue;
                }
                let range = window[0].range.start..window[window.len() - 1].range.end;
                if taken
                    .iter()
                    .any(|other| other.start < range.end && range.start < other.end)
                {
                    continue;
                }
                taken.push(range.clone());
                let found = &text[range.clone()];
                // Another declared form written exactly is no variant.
                let declared = forms
                    .iter()
                    .filter(|other| other.entity_id == form.entity_id)
                    .any(|other| same_form(found, &other.text));
                if declared {
                    exact += 1;
                    continue;
                }
                let mut source_ref = revision.source_ref(access.binding().document_id, block);
                source_ref.byte_range = (block.byte_range.start + range.start
                    ..block.byte_range.start + range.end)
                    .into();
                variants.push(Variant {
                    entity_id: form.entity_id,
                    expected: form.text.clone(),
                    found: found.to_owned(),
                    source_ref,
                });
            }
        }
    }
    variants.sort_by_key(|variant| variant.source_ref.byte_range.start);
    if args.cursor > variants.len() {
        return Err(Error::Arguments);
    }

    let binding = access.binding();
    let review_required = project
        .canon_blocks_translation(&RevisionBinding {
            document_id: binding.document_id,
            revision_id: binding.revision_id,
            sha256: binding.revision_sha256.clone(),
        })
        .map_err(|_| Error::Evidence)?;
    let page = |items: &[Variant], next_cursor: Option<usize>| {
        json!({
            "scope": binding,
            "continuity": {
                "scope": "chapter_revision",
                "review_required": review_required,
                "note": review_required.then_some("Approved canon has a confirmed conflict grounded in this chapter revision. The records stay private; the author reviews them in Plume."),
            },
            "names": {
                "granted_entities": entities,
                "exact_occurrences": exact,
                "variant_count": variants.len(),
                "variants": items,
                "next_cursor": next_cursor,
            },
            "not_checked": ["entities_not_granted", "semantic_consistency", "temporal_constraints"],
        })
    };
    let mut items = Vec::new();
    let mut next_cursor = None;
    for (position, variant) in variants.iter().enumerate().skip(args.cursor) {
        if items.len() == limit {
            next_cursor = Some(position);
            break;
        }
        items.push(variant.clone());
        if !fits(&page(&items, Some(variants.len().max(1000))), cap)? {
            items.pop();
            if items.is_empty() {
                return Err(Error::Budget);
            }
            next_cursor = Some(position);
            break;
        }
    }
    bounded(page(&items, next_cursor), cap)
}
