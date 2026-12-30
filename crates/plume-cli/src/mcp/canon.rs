use super::evidence::{Access, Error, bounded, fits};
use narrative_core::ContentHash;
use narrative_project::{DecisionStatus, DecisionVisibility, Project, term_words};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, str::FromStr};
use uuid::Uuid;

const MAX_GRANTS: usize = 32;
const MAX_HITS: usize = 20;
const MAX_QUERY_BYTES: usize = 1024;

pub(super) enum CanonGrant {
    Entity(CanonRef),
    Decision(CanonRef),
}

#[derive(Clone)]
pub(crate) struct CanonRef {
    pub(super) id: Uuid,
    pub(super) revision: Uuid,
    pub(super) sha256: ContentHash,
}

impl FromStr for CanonRef {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        const FORMAT: &str = "expected ID@REVISION@SHA256 for an exact canon revision";
        let (id, rest) = value.split_once('@').ok_or(FORMAT)?;
        let (revision, sha256) = rest.split_once('@').ok_or(FORMAT)?;
        Ok(Self {
            id: id.parse().map_err(|_| FORMAT)?,
            revision: revision.parse().map_err(|_| FORMAT)?,
            sha256: sha256.parse().map_err(|_| FORMAT)?,
        })
    }
}

impl CanonRef {
    pub(super) fn matches(&self, revision: Uuid, sha256: &ContentHash) -> bool {
        self.revision == revision && self.sha256 == *sha256
    }
}

pub(super) fn pin(
    project: &Project,
    entities: Vec<CanonRef>,
    decisions: Vec<CanonRef>,
) -> Result<Vec<CanonGrant>, Error> {
    if entities.len().saturating_add(decisions.len()) > MAX_GRANTS
        || entities
            .iter()
            .map(|reference| reference.id)
            .collect::<HashSet<_>>()
            .len()
            != entities.len()
        || decisions
            .iter()
            .map(|reference| reference.id)
            .collect::<HashSet<_>>()
            .len()
            != decisions.len()
    {
        return Err(Error::CanonGrant);
    }
    let mut grants = Vec::new();
    for reference in entities {
        let entity = project
            .catalog_entity(reference.id, None)
            .map_err(|_| Error::CanonGrant)?;
        if !reference.matches(entity.revision.id, &entity.revision.sha256) {
            return Err(Error::CanonGrant);
        }
        grants.push(CanonGrant::Entity(reference));
    }
    for reference in decisions {
        let decision = project
            .decision(reference.id, None)
            .map_err(|_| Error::CanonGrant)?;
        if decision.status != DecisionStatus::Approved
            || decision.definition.visibility != DecisionVisibility::ReaderVisible
            || !reference.matches(
                decision.version.revision.id,
                &decision.version.revision.sha256,
            )
        {
            return Err(Error::CanonGrant);
        }
        grants.push(CanonGrant::Decision(reference));
    }
    Ok(grants)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    query: Option<String>,
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

pub(super) fn schema(cap: &Value) -> Value {
    json!({"type": "object", "additionalProperties": false, "properties": {
        "query": {"type": "string", "minLength": 1, "maxLength": MAX_QUERY_BYTES},
        "cursor": {"type": "integer", "minimum": 0},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_HITS},
        "max_bytes": cap,
    }})
}

pub(super) fn query(access: &Access<'_>, args: Query) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let limit = args.limit.unwrap_or(5);
    let grants = &access.grants.canon;
    if args.cursor > grants.len() || !(1..=MAX_HITS).contains(&limit) {
        return Err(Error::Arguments);
    }
    let words = if let Some(query) = args.query {
        if query.len() > MAX_QUERY_BYTES {
            return Err(Error::Arguments);
        }
        let words = term_words(&query);
        if words.is_empty() {
            return Err(Error::Arguments);
        }
        words
    } else {
        Vec::new()
    };

    access.open_scene()?;
    let matches = |text: &str| {
        words.is_empty()
            || term_words(text).windows(words.len()).any(|window| {
                window
                    .iter()
                    .zip(&words)
                    .all(|(item, key)| item.key == key.key)
            })
    };
    let project = access.open_project()?;
    let mut entries = Vec::new();
    let mut next_cursor = None;
    for (index, grant) in grants.iter().enumerate() {
        // Check the whole grant on every page, even when the changed item would not match the query.
        let result = match grant {
            CanonGrant::Entity(reference) => {
                let entity = project
                    .catalog_entity(reference.id, None)
                    .map_err(|_| Error::StaleCanon)?;
                if !reference.matches(entity.revision.id, &entity.revision.sha256) {
                    return Err(Error::StaleCanon);
                }
                let meta = entity.metadata;
                let matched = matches(&meta.name)
                    || meta
                        .aliases
                        .iter()
                        .chain(meta.locale_forms.values().flatten())
                        .any(|name| matches(name));
                matched.then(|| {
                    json!({"type": "entity", "id": entity.id, "revision": entity.revision,
                    "kind": meta.kind, "name": meta.name, "aliases": meta.aliases,
                    "locale_forms": meta.locale_forms, "properties": meta.properties})
                })
            }
            CanonGrant::Decision(reference) => {
                let decision = project
                    .decision(reference.id, None)
                    .map_err(|_| Error::StaleCanon)?;
                if !reference.matches(
                    decision.version.revision.id,
                    &decision.version.revision.sha256,
                ) || decision.status != DecisionStatus::Approved
                    || decision.definition.visibility != DecisionVisibility::ReaderVisible
                {
                    return Err(Error::StaleCanon);
                }
                matches(&decision.definition.decision).then(|| {
                    json!({"type": "decision", "id": decision.summary.id,
                    "revision": decision.version.revision, "decision": decision.definition.decision})
                })
            }
        };
        let Some(result) = result.filter(|_| index >= args.cursor && next_cursor.is_none()) else {
            continue;
        };
        if entries.len() == limit {
            next_cursor = Some(index);
            continue;
        }
        entries.push(result);
        if !fits(&page(access, &entries, Some(grants.len().max(1000))), cap)? {
            entries.pop();
            next_cursor = Some(index);
        }
    }
    if entries.is_empty() && next_cursor.is_some() {
        return Err(Error::Budget);
    }
    bounded(page(access, &entries, next_cursor), cap)
}

fn page(access: &Access<'_>, entries: &[Value], next_cursor: Option<usize>) -> Value {
    json!({"scope": access.binding(), "entries": entries, "next_cursor": next_cursor})
}
