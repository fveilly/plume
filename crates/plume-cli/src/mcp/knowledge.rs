use super::{
    canon::CanonRef,
    evidence::{Error, Tool, bounded, decode, fits},
};
use narrative_core::SourceRef;
use narrative_index::knowledge::{self, ReaderGrant, Target};
use narrative_project::{
    Project,
    canon::{CanonRevision, CanonStatus, Entry, SceneRef},
    knowledge::{
        AssertionRef, Chronology, EventPair, NarrativeScope, SceneBoundary, StateQuery, StateView,
        TimelineQuery,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) struct Access<'a> {
    project: &'a Project,
    project_id: Uuid,
    at: SceneRef,
    approvals: Vec<Uuid>,
    events: Vec<CanonRevision>,
    budget: usize,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Query {
    Property { id: Uuid },
    Assertion { assertion: AssertionRef },
    Passage { source: SourceRef },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct References {
    target: Query,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Coverage {
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    character_id: Uuid,
    boundary: SceneBoundary,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Events {
    character_id: Option<Uuid>,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Constraints {
    between: Option<EventPair>,
    max_bytes: Option<usize>,
}

#[derive(Serialize)]
struct Checked {
    #[serde(flatten)]
    chronology: Chronology,
    /// Details were left out to fit the byte cap.
    truncated: bool,
    not_checked: [&'static str; 4],
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        at: SceneRef,
        approvals: Vec<Uuid>,
        events: Vec<CanonRef>,
        budget: usize,
    ) -> Result<Self, Error> {
        if (approvals.is_empty() && events.is_empty())
            || approvals.len() > narrative_index::MAX_LIMIT
            || approvals.iter().any(Uuid::is_nil)
            || approvals.iter().collect::<HashSet<_>>().len() != approvals.len()
        {
            return Err(Error::KnowledgeUnavailable);
        }
        if events.len() > narrative_index::MAX_LIMIT
            || events
                .iter()
                .map(|event| event.id)
                .collect::<HashSet<_>>()
                .len()
                != events.len()
        {
            return Err(Error::KnowledgeUnavailable);
        }
        let events = events
            .into_iter()
            .map(|event| {
                let record = project
                    .canon_record(event.id, Some(event.revision))
                    .map_err(|_| Error::KnowledgeUnavailable)?;
                if record.revision.sha256 != event.sha256
                    || record.status != CanonStatus::Approved
                    || !matches!(record.definition.entry, Entry::Event { .. })
                {
                    return Err(Error::KnowledgeUnavailable);
                }
                Ok(record.revision)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let access = Self {
            project,
            project_id: project.config().project_id,
            at,
            approvals,
            events,
            budget,
        };
        access.open()?;
        Ok(access)
    }

    fn open(&self) -> Result<Project, Error> {
        let project = self
            .project
            .reopen()
            .map_err(|_| Error::KnowledgeUnavailable)?;
        if project.config().project_id != self.project_id {
            return Err(Error::KnowledgeUnavailable);
        }
        let mut bindings = narrative_project::knowledge::KnowledgeBindings::new(&project)
            .map_err(|_| Error::KnowledgeUnavailable)?;
        if bindings
            .scene_position(&self.at)
            .map_err(|_| Error::KnowledgeUnavailable)?
            .is_none()
        {
            return Err(Error::KnowledgeUnavailable);
        }
        Ok(project)
    }

    pub(super) fn binding(&self) -> Value {
        json!({"project_id": self.project_id, "scene": self.at})
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        match tool {
            Tool::FactReferences | Tool::KnowledgeCoverage | Tool::CharacterState => {
                !self.approvals.is_empty()
            }
            Tool::StoryEvents | Tool::TemporalConstraints => !self.events.is_empty(),
            _ => false,
        }
    }

    pub(super) fn definitions(&self) -> Vec<Value> {
        let cap = json!({"type": "integer", "minimum": 1, "maximum": self.budget});
        let limit = json!({"type": "integer", "minimum": 1, "maximum": narrative_index::MAX_LIMIT});
        let character = json!({"type": "string", "format": "uuid"});
        let mut tools = Vec::new();
        if self.permits(Tool::FactReferences) {
            tools.extend([
            json!({"name": Tool::FactReferences.name(),
                "description": "Read exact evidence and known usages disclosed by the scene and approval grant.",
                "inputSchema": {"type": "object", "additionalProperties": false, "required": ["target"],
                    "properties": {"max_bytes": cap, "limit": {"type": "integer", "minimum": 1, "maximum": narrative_index::MAX_LIMIT},
                        "target": {"type": "object", "oneOf": [
                            {"required": ["kind", "id"], "additionalProperties": false, "properties": {"kind": {"const": "property"}, "id": {"type": "string", "format": "uuid"}}},
                            {"required": ["kind", "assertion"], "additionalProperties": false, "properties": {"kind": {"const": "assertion"}, "assertion": {"type": "object"}}},
                            {"required": ["kind", "source"], "additionalProperties": false, "properties": {"kind": {"const": "passage"}, "source": {"type": "object"}}}
                        ]}}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}),
            json!({"name": Tool::KnowledgeCoverage.name(),
                "description": "Count exact approved references visible to this grant and report semantic coverage status.",
                "inputSchema": {"type": "object", "additionalProperties": false, "properties": {"max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}),
            json!({"name": Tool::CharacterState.name(),
                "description": "Read what approved, disclosed records say about a character at the granted scene boundary or a granted event in that scene: recorded changes carried forward in story order, beliefs apart from facts, and the observations behind them. A value left open by the order of events is ambiguous, and disagreeing records are conflicting.",
                "inputSchema": {"type": "object", "additionalProperties": false, "required": ["character_id", "boundary"],
                    "properties": {"character_id": character, "max_bytes": cap, "limit": limit,
                        "boundary": {"type": "object", "oneOf": [
                            {"required": ["kind"], "additionalProperties": false, "properties": {"kind": {"enum": ["start", "end"]}}},
                            {"required": ["kind", "event_id"], "additionalProperties": false, "properties": {"kind": {"const": "event"}, "event_id": character}}
                        ]}}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}),
            ]);
        }
        if self.permits(Tool::StoryEvents) {
            tools.push(json!({"name": Tool::StoryEvents.name(),
                "description": "List reviewed events disclosed by this scene and event grant, with authored times and direct precedence links.",
                "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                    "character_id": character, "limit": limit, "max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
            tools.push(json!({"name": Tool::TemporalConstraints.name(),
                "description": "Check that the recorded dates, order and delays of the granted events disclosed by this scene can all hold. Returns the exact statements behind a contradiction, or how two events are placed. Manuscript order is not story order, and an estimate gives only a possible contradiction.",
                "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                    "max_bytes": cap,
                    "between": {"type": "object", "additionalProperties": false, "required": ["first", "second"],
                        "properties": {"first": character, "second": character}}}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
        }
        tools
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        let project = self.open()?;
        let grant = ReaderGrant {
            project_id: self.project_id,
            at: &self.at,
            approval_ids: &self.approvals,
        };
        let scope = NarrativeScope::Reader {
            assertion_receipts: &self.approvals,
            event_revisions: &self.events,
        };
        match tool {
            Tool::FactReferences => {
                let args: References = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let target = match &args.target {
                    Query::Property { id } => Target::Property(*id),
                    Query::Assertion { assertion } => Target::Assertion(assertion),
                    Query::Passage { source } => Target::Passage(source),
                };
                let limit = result_limit(args.limit)?;
                let mut result = knowledge::approved_references(&project, target, grant, limit)
                    .map_err(|_| Error::KnowledgeUnavailable)?;
                while !fits(&result, cap)? {
                    if result.hits.len() <= 1 {
                        return Err(Error::Budget);
                    }
                    result.hits.pop();
                    result.has_more = true;
                }
                bounded(result, cap)
            }
            Tool::KnowledgeCoverage => {
                let args: Coverage = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let coverage = knowledge::approved_coverage(&project, grant)
                    .map_err(|_| Error::KnowledgeUnavailable)?;
                bounded(coverage, cap)
            }
            Tool::CharacterState if self.permits(tool) => {
                let args: State = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let mut result = project
                    .character_state_at(
                        StateQuery {
                            at: self.at.clone(),
                            character_id: args.character_id,
                            boundary: args.boundary,
                            history: false,
                            later_passages: false,
                            view: StateView::Approved,
                            limit: result_limit(args.limit)?,
                        },
                        scope,
                    )
                    .map_err(|_| Error::KnowledgeUnavailable)?;
                while !fits(&result, cap)? {
                    if result.observations.len() > 1 {
                        result.observations.pop();
                    } else if result.beliefs.pop().is_some() {
                    } else if result.properties.len() > 1 {
                        result.properties.pop();
                    } else {
                        return Err(Error::Budget);
                    }
                    result.truncated = true;
                }
                bounded(result, cap)
            }
            Tool::StoryEvents if self.permits(tool) => {
                let args: Events = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let mut result = project
                    .story_events(
                        TimelineQuery {
                            at: Some(self.at.clone()),
                            character_id: args.character_id,
                            limit: result_limit(args.limit)?,
                        },
                        scope,
                    )
                    .map_err(|_| Error::KnowledgeUnavailable)?;
                while !fits(&result, cap)? {
                    if result.events.len() <= 1 {
                        return Err(Error::Budget);
                    }
                    let removed = result.events.pop().expect("nonempty event list");
                    for event in &mut result.events {
                        event.before.retain(|link| link.event_id != removed.id);
                    }
                    result.truncated = true;
                }
                bounded(result, cap)
            }
            Tool::TemporalConstraints if self.permits(tool) => {
                let args: Constraints = decode(arguments)?;
                let cap = self.cap(args.max_bytes)?;
                let mut result = Checked {
                    chronology: project
                        .check_chronology(Some(self.at.clone()), args.between, scope)
                        .map_err(|_| Error::KnowledgeUnavailable)?,
                    truncated: false,
                    not_checked: [
                        "events_not_granted",
                        "unrecorded_dates",
                        "ages",
                        "calendar_units",
                    ],
                };
                while !fits(&result, cap)? {
                    if !result.chronology.shorten() {
                        return Err(Error::Budget);
                    }
                    result.truncated = true;
                }
                bounded(result, cap)
            }
            _ => Err(Error::Arguments),
        }
    }

    fn cap(&self, requested: Option<usize>) -> Result<usize, Error> {
        let cap = requested.unwrap_or(self.budget);
        if !(1..=self.budget).contains(&cap) {
            return Err(Error::Arguments);
        }
        Ok(cap)
    }
}

fn result_limit(requested: Option<usize>) -> Result<usize, Error> {
    let limit = requested.unwrap_or(narrative_index::DEFAULT_LIMIT);
    if !(1..=narrative_index::MAX_LIMIT).contains(&limit) {
        return Err(Error::Arguments);
    }
    Ok(limit)
}
