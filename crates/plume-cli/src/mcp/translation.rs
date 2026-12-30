use super::evidence::{Access, Error, ScopeBinding, bounded, fits};
use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    FrozenChapter, Project, RevisionBinding, TermRevision, TermStatus, TrackName,
    TranslationReference, TranslationTrack, normalize_catalog_name,
};
use narrative_translation::{
    Blocker, PacketSource, Recognition, Segment, TermOccurrence, build_intake, pilot, workbench,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

const MAX_ITEMS: usize = 50;
const MAX_SOURCE_FORM_BYTES: usize = 1024;

pub(super) struct Grant {
    track: TranslationTrack,
    packet: Packet,
    packet_sha256: ContentHash,
    inputs_sha256: ContentHash,
}

#[derive(Serialize)]
struct Packet {
    metadata: Metadata,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Metadata {
    schema_version: u32,
    pass: &'static str,
    scene_id: Uuid,
    scene_byte_range: ByteRange,
    source: PacketSource,
    target_locale: Locale,
    edition: Option<TrackName>,
    policy_revision: Option<ContentHash>,
    require_native_review: Option<bool>,
    allow_provisional_terms: Option<bool>,
    scene_blockers: usize,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    Block {
        segment: Segment,
    },
    TermOccurrence {
        occurrence: TermOccurrence,
    },
    Term {
        entry_id: Uuid,
        revision: TermRevision,
        status: TermStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        approved_target_forms: Option<Vec<String>>,
    },
    Blocker {
        blocker: ScopedBlocker,
    },
}

#[derive(Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
enum ScopedBlocker {
    UnknownSourceApproval,
    MissingTrackReference {
        kind: TranslationReference,
    },
    EmptyTrackReference {
        kind: TranslationReference,
    },
    InvalidTrackRules,
    InvalidGlossary,
    UnstructuredNamingDecisions,
    BlockingTermUnapproved {
        entry_id: Uuid,
    },
    AmbiguousTerm {
        source_ref: SourceRef,
        entry_ids: Vec<Uuid>,
    },
}

impl Grant {
    pub(super) fn pin(
        project: &Project,
        frozen: &FrozenChapter,
        scene: usize,
        track: TranslationTrack,
    ) -> Result<Self, Error> {
        let (packet, inputs_sha256) = compile(project, &track, frozen, scene)?;
        let packet_sha256 = digest(&(project.config().project_id, &packet))?;
        Ok(Self {
            track,
            packet,
            packet_sha256,
            inputs_sha256,
        })
    }
}

fn compile(
    project: &Project,
    track: &TranslationTrack,
    frozen: &FrozenChapter,
    scene: usize,
) -> Result<(Packet, ContentHash), Error> {
    let packet = build_intake(project, track, frozen).map_err(|_| Error::TranslationUnavailable)?;
    let inputs_sha256 = digest(&packet.sources_consulted)?;
    let selected = packet
        .scenes
        .into_iter()
        .nth(scene)
        .ok_or(Error::StaleScope)?;
    let block_ids: HashSet<_> = selected
        .blocks
        .iter()
        .map(|block| block.source_ref.block_id)
        .collect();
    let mut matched = HashSet::new();
    let mut unique = HashSet::new();
    let mut items: Vec<_> = selected
        .blocks
        .into_iter()
        .map(|segment| Item::Block { segment })
        .collect();
    for occurrence in packet
        .term_inventory
        .occurrences
        .into_iter()
        .filter(|occurrence| occurrence.scene_id == selected.scene_id)
    {
        if let Recognition::Glossary { entry_ids } = &occurrence.recognition {
            matched.extend(entry_ids.iter().copied());
            if let [id] = entry_ids.as_slice() {
                unique.insert(*id);
            }
        }
        items.push(Item::TermOccurrence { occurrence });
    }
    items.extend(
        packet
            .term_inventory
            .entries
            .into_iter()
            .filter_map(|term| {
                let entry_id = term.definition.entry_id;
                matched.contains(&entry_id).then(|| Item::Term {
                    entry_id,
                    revision: term.revision,
                    status: term.status,
                    approved_target_forms: (unique.contains(&entry_id)
                        && term.status == TermStatus::Approved)
                        .then_some(term.definition.target_forms),
                })
            }),
    );
    let first_blocker = items.len();
    items.extend(
        packet
            .blockers
            .into_iter()
            .filter_map(|blocker| scoped_blocker(blocker, &block_ids, &matched))
            .map(|blocker| Item::Blocker { blocker }),
    );
    Ok((
        Packet {
            metadata: Metadata {
                schema_version: SCHEMA_VERSION,
                pass: packet.pass,
                scene_id: selected.scene_id,
                scene_byte_range: selected.byte_range,
                source: packet.source,
                target_locale: packet.target_locale,
                edition: packet.track_name,
                policy_revision: packet.policy_revision,
                require_native_review: packet
                    .track_rules
                    .as_ref()
                    .map(|rules| rules.require_native_review),
                allow_provisional_terms: packet
                    .track_rules
                    .map(|rules| rules.allow_provisional_terms),
                scene_blockers: items.len() - first_blocker,
            },
            items,
        },
        inputs_sha256,
    ))
}

fn scoped_blocker(
    blocker: Blocker,
    blocks: &HashSet<Uuid>,
    terms: &HashSet<Uuid>,
) -> Option<ScopedBlocker> {
    Some(match blocker {
        Blocker::UnknownSourceApproval => ScopedBlocker::UnknownSourceApproval,
        Blocker::MissingTrackReference { kind, .. } => {
            ScopedBlocker::MissingTrackReference { kind }
        }
        Blocker::EmptyTrackReference { kind, .. } => ScopedBlocker::EmptyTrackReference { kind },
        Blocker::InvalidTrackRules { .. } => ScopedBlocker::InvalidTrackRules,
        Blocker::InvalidGlossary { .. } => ScopedBlocker::InvalidGlossary,
        Blocker::UnstructuredNamingDecisions { .. } => ScopedBlocker::UnstructuredNamingDecisions,
        Blocker::BlockingTermUnapproved { entry_id } => {
            return terms
                .contains(&entry_id)
                .then_some(ScopedBlocker::BlockingTermUnapproved { entry_id });
        }
        Blocker::AmbiguousTerm {
            source_ref,
            entry_ids,
        } => {
            return blocks
                .contains(&source_ref.block_id)
                .then_some(ScopedBlocker::AmbiguousTerm {
                    source_ref,
                    entry_ids,
                });
        }
    })
}

fn digest(value: &impl Serialize) -> Result<ContentHash, Error> {
    serde_json::to_vec(value)
        .map(|bytes| ContentHash::of(&bytes))
        .map_err(|_| Error::TranslationUnavailable)
}

fn verified<'a>(access: &'a Access<'_>) -> Result<(&'a Grant, Project), Error> {
    let grant = access.grants.translation.as_ref().ok_or(Error::Arguments)?;
    let (frozen, scene) = access.open_scene()?;
    let project = access.open_project()?;
    let (packet, inputs_sha256) = compile(&project, &grant.track, &frozen, scene)?;
    if inputs_sha256 != grant.inputs_sha256
        || digest(&(project.config().project_id, &packet))? != grant.packet_sha256
    {
        return Err(Error::StaleTranslation);
    }
    Ok((grant, project))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusArgs {
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrepareArgs {
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TermArgs {
    entry_id: Option<Uuid>,
    source_form: Option<String>,
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

pub(super) fn schema(cap: &Value) -> Value {
    json!({"type": "object", "additionalProperties": false, "properties": {
        "cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned intake item cursor."},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_ITEMS}, "max_bytes": cap,
    }})
}

pub(super) fn term_schema(cap: &Value) -> Value {
    json!({"type": "object", "additionalProperties": false,
    "oneOf": [{"required": ["entry_id"]}, {"required": ["source_form"]}],
    "properties": {
        "entry_id": {"type": "string", "format": "uuid", "description": "Entry ID from the scoped intake."},
        "source_form": {"type": "string", "minLength": 1, "maxLength": MAX_SOURCE_FORM_BYTES,
            "description": "Complete source form occurring in the granted scene."},
        "cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned occurrence cursor."},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_ITEMS},
        "max_bytes": cap,
    }})
}

pub(super) fn status(access: &Access<'_>, args: StatusArgs) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let (grant, project) = verified(access)?;
    let binding = access.binding();
    let view = workbench::inspect(&project, &grant.track, binding.document_id, None)
        .map_err(|_| Error::TranslationUnavailable)?;
    let current_source = view.source_current
        && view.source
            == RevisionBinding {
                document_id: binding.document_id,
                revision_id: binding.revision_id,
                sha256: binding.revision_sha256.clone(),
            };
    let alignments: Vec<_> = view.alignments.iter().filter(|item| item.current).collect();
    let stage = match (&view.target, current_source, alignments.as_slice()) {
        (None, _, _) => json!("no_draft"),
        (Some(_), false, _) => json!("stale"),
        (Some(_), true, []) => json!("draft"),
        (Some(_), true, [alignment]) => json!(
            pilot::review_progress(&project, &grant.track, &alignment.sha256)
                .map_err(|_| Error::TranslationUnavailable)?
                .stage
        ),
        (Some(_), true, _) => json!("alignment_choice_required"),
    };
    bounded(
        json!({"scope": binding, "packet_sha256": grant.packet_sha256,
            "intake": grant.packet.metadata, "chapter_stage": stage,
            "current_target": view.target.filter(|_| current_source),
            "current_alignment_count": if current_source { alignments.len() } else { 0 },
        }),
        cap,
    )
}

#[derive(Serialize)]
struct Page<'a> {
    scope: &'a ScopeBinding,
    packet_sha256: &'a ContentHash,
    intake: &'a Metadata,
    items: &'a [Item],
    next_cursor: Option<usize>,
}

pub(super) fn prepare(access: &Access<'_>, args: PrepareArgs) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let (grant, _) = verified(access)?;
    let items = &grant.packet.items;
    bounded_page(items.len(), args.cursor, args.limit, cap, |end| Page {
        scope: access.binding(),
        packet_sha256: &grant.packet_sha256,
        intake: &grant.packet.metadata,
        items: &items[args.cursor..end],
        next_cursor: (end < items.len()).then_some(end),
    })
}

#[derive(Serialize)]
struct TermPage<'a> {
    scope: &'a ScopeBinding,
    packet_sha256: &'a ContentHash,
    target_locale: &'a Locale,
    edition: Option<&'a TrackName>,
    entry_id: Uuid,
    revision: &'a TermRevision,
    approved_target_forms: &'a [String],
    occurrences: &'a [&'a TermOccurrence],
    next_cursor: Option<usize>,
}

pub(super) fn get_term(access: &Access<'_>, args: TermArgs) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let form = match (args.entry_id, args.source_form.as_deref()) {
        (Some(_), None) => None,
        (None, Some(form)) if form.len() <= MAX_SOURCE_FORM_BYTES && !form.trim().is_empty() => {
            Some(normalize_catalog_name(form))
        }
        _ => return Err(Error::Arguments),
    };
    let (grant, _) = verified(access)?;
    let occurrences: Vec<_> = grant
        .packet
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TermOccurrence { occurrence }
                if form
                    .as_ref()
                    .is_none_or(|form| normalize_catalog_name(&occurrence.text) == *form) =>
            {
                match &occurrence.recognition {
                    Recognition::Glossary { entry_ids } => Some((occurrence, entry_ids.as_slice())),
                    Recognition::PossibleName => None,
                }
            }
            _ => None,
        })
        .collect();
    let entry_id = match args.entry_id {
        Some(entry_id) => entry_id,
        None => {
            let mut ids = occurrences.iter().flat_map(|(_, ids)| ids.iter().copied());
            let first = ids.next().ok_or(Error::TermUnavailable)?;
            if ids.any(|id| id != first) {
                return Err(Error::TermUnavailable);
            }
            first
        }
    };
    let (revision, approved_target_forms) = grant
        .packet
        .items
        .iter()
        .find_map(|item| match item {
            Item::Term {
                entry_id: id,
                revision,
                approved_target_forms: Some(forms),
                ..
            } if *id == entry_id => Some((revision, forms.as_slice())),
            _ => None,
        })
        .ok_or(Error::TermUnavailable)?;
    let occurrences: Vec<_> = occurrences
        .into_iter()
        .filter_map(|(occurrence, ids)| (ids == [entry_id]).then_some(occurrence))
        .collect();
    if occurrences.is_empty() {
        return Err(Error::TermUnavailable);
    }
    bounded_page(occurrences.len(), args.cursor, args.limit, cap, |end| {
        TermPage {
            scope: access.binding(),
            packet_sha256: &grant.packet_sha256,
            target_locale: &grant.track.target,
            edition: grant.track.name.as_ref(),
            entry_id,
            revision,
            approved_target_forms,
            occurrences: &occurrences[args.cursor..end],
            next_cursor: (end < occurrences.len()).then_some(end),
        }
    })
}

fn bounded_page<T: Serialize>(
    total: usize,
    cursor: usize,
    limit: Option<usize>,
    cap: usize,
    page: impl Fn(usize) -> T,
) -> Result<Value, Error> {
    let limit = limit.unwrap_or(20);
    if !(1..=MAX_ITEMS).contains(&limit) || cursor > total {
        return Err(Error::Arguments);
    }
    if cursor == total {
        return bounded(page(cursor), cap);
    }
    let upper = cursor.saturating_add(limit).min(total);
    let mut end = cursor;
    for candidate in cursor + 1..=upper {
        if !fits(&page(candidate), cap)? {
            break;
        }
        end = candidate;
    }
    if end == cursor {
        return Err(Error::Budget);
    }
    bounded(page(end), cap)
}
