//! Blind comparisons of one frozen request run on several models or
//! reasoning efforts, so the author can choose the settings that serve them
//! best. A trial copies its request when it is created, so later edits to the
//! manuscript do not change what each model receives. It records reviews or
//! candidate texts; it never changes the manuscript.
use crate::editorial_review::{EvaluationConfiguration, Grounding, ReviewScope};
use narrative_core::ContentHash;
use narrative_project::{Project, authoring::FormatVersion};
use narrative_providers::EditorialRequest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

pub const MIN_CONFIGURATIONS: usize = 2;
/// The most configurations one run of the dialog adds.
pub const MAX_CONFIGURATIONS: usize = 4;
/// The most results one comparison holds, labelled A to H.
pub const MAX_VARIANTS: usize = 8;
const MAX_NOTES_CHARS: usize = 2_000;
const MAX_NAME_CHARS: usize = 100;
const MAX_TEXT_BYTES: usize = 128 * 1024;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Review(#[from] crate::editorial_review::Error),
    #[error("The comparison record is unreadable: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(&'static str),
}

type Result<T> = std::result::Result<T, Error>;

/// The kind of connection a variant runs on. Comparisons recorded before
/// connections were compared have none and matched the author's connection.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Local,
    #[serde(rename = "openai")]
    OpenAi,
    Subscription,
}

impl Connection {
    /// The connection kind a review's recorded route used.
    fn of(route: &serde_json::Value) -> Option<Self> {
        match route.get("provider")?.as_str()? {
            "llama_cpp" => Some(Self::Local),
            "openai_responses" => Some(Self::OpenAi),
            "subscription" => Some(Self::Subscription),
            _ => None,
        }
    }
}

/// The settings one variant runs with.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<Connection>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl Configuration {
    fn normalized(self) -> Result<Self> {
        let model = self.model.trim();
        if model.is_empty()
            || model.chars().count() > 200
            || model.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Error::Invalid(
                "Enter a model identifier of 1–200 characters without spaces.",
            ));
        }
        let effort = self.effort.filter(|effort| !effort.is_empty());
        if effort.as_deref().is_some_and(|effort| {
            effort.len() > 16 || !effort.bytes().all(|byte| byte.is_ascii_lowercase())
        }) {
            return Err(Error::Invalid("Choose a listed reasoning effort."));
        }
        Ok(Self {
            connection: self.connection,
            model: model.to_owned(),
            effort,
        })
    }

    /// The settings a run used, from its recorded route, model and effort.
    pub fn ran(route: &serde_json::Value, model: &str, effort: Option<&str>) -> Self {
        Self {
            connection: Connection::of(route),
            model: model.to_owned(),
            effort: effort.map(str::to_owned),
        }
    }

    /// Whether a run used these settings. A variant without a recorded
    /// connection accepts any.
    pub fn admits(&self, review: &Self) -> bool {
        self.model == review.model
            && self.effort == review.effort
            && (self.connection.is_none() || self.connection == review.connection)
    }
}

/// What the compared models are asked to do. Comparisons recorded before
/// writing tasks were added are reviews.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    #[default]
    Review,
    /// Rewrite the selected passage.
    Replace,
    /// Write what follows the end of the selected scene.
    Continue,
    /// Draft text at an exact manuscript cursor.
    Insert,
}

/// The request as it was when the comparison was created. Every run sends
/// exactly this request, whatever has happened to the manuscript since.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Frozen {
    pub request: EditorialRequest,
    /// The chapter's title when the comparison was created.
    pub title: String,
    /// The text shown beside writing results: the selected passage or the
    /// end of the scene to continue. A review keeps its text in `review`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The author's instruction for a writing task.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instruction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<FrozenReview>,
}

/// What a review needs besides the request to record its result.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenReview {
    pub grounding: Grounding,
    /// The settings at creation. Each run replaces the model, route, effort
    /// and output limit with its own.
    pub configuration: EvaluationConfiguration,
    pub dependency_scope: serde_json::Value,
}

/// What one run produced.
pub enum Outcome {
    Review(Uuid),
    Text(String),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub configuration: Configuration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Uuid>,
    /// The candidate text of a writing task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The provider receipt of a writing run: route, latency and usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_unix_ms: Option<u64>,
    /// Set when the author ran settings already in the comparison again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeat: bool,
}

impl Variant {
    pub fn finished(&self) -> bool {
        self.review.is_some() || self.text.is_some()
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// The index of the preferred variant in presentation order.
    pub chosen: usize,
    pub notes: String,
    pub decided_at_unix_ms: u64,
    /// Earlier choices, oldest first. The author may change the favourite,
    /// for example once other models have run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<Choice>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub chosen: usize,
    pub decided_at_unix_ms: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelTrial {
    pub schema_version: FormatVersion<1>,
    pub id: Uuid,
    pub project_id: Uuid,
    pub created_at_unix_ms: u64,
    #[serde(default)]
    pub task: Task,
    /// The author's name for the comparison, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub scope: ReviewScope,
    /// Every result must come from exactly this request.
    pub prompt_sha256: ContentHash,
    /// Missing in comparisons recorded before requests were frozen; those
    /// accept no new runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Frozen>,
    /// Presentation order. Each added set is shuffled and appended.
    pub variants: Vec<Variant>,
    pub verdict: Option<Verdict>,
    /// Set when the author removes the comparison. The record stays as a
    /// tombstone with its notes cleared; the linked reviews are unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Fisher–Yates with random bits from a version 4 UUID per step.
fn shuffle<T>(items: &mut [T]) {
    for index in (1..items.len()).rev() {
        let draw = Uuid::new_v4().as_u128() % (index as u128 + 1);
        items.swap(index, draw as usize);
    }
}

/// Validates one set of configurations: one to four, distinct, normalized.
fn batch(configurations: Vec<Configuration>) -> Result<Vec<Configuration>> {
    if !(1..=MAX_CONFIGURATIONS).contains(&configurations.len()) {
        return Err(Error::Invalid("Add one to four configurations."));
    }
    let configurations = configurations
        .into_iter()
        .map(Configuration::normalized)
        .collect::<Result<Vec<_>>>()?;
    if configurations.iter().collect::<BTreeSet<_>>().len() != configurations.len() {
        return Err(Error::Invalid(
            "Each configuration needs a different connection, model or effort.",
        ));
    }
    Ok(configurations)
}

fn variants(
    mut configurations: Vec<Configuration>,
    repeat: &dyn Fn(&Configuration) -> bool,
) -> Vec<Variant> {
    shuffle(&mut configurations);
    configurations
        .into_iter()
        .map(|configuration| Variant {
            repeat: repeat(&configuration),
            configuration,
            review: None,
            text: None,
            receipt: None,
            finished_at_unix_ms: None,
        })
        .collect()
}

impl ModelTrial {
    /// The hash every result's request must match.
    pub fn prompt_of(request: &EditorialRequest) -> Result<ContentHash> {
        Ok(ContentHash::of(&serde_json::to_vec(request)?))
    }

    /// Records a comparison of the frozen request. Settings may come with it
    /// or be added later; two results are needed before choosing.
    pub fn create(
        project: &Project,
        task: Task,
        name: &str,
        scope: ReviewScope,
        frozen: Frozen,
        configurations: Vec<Configuration>,
    ) -> Result<Self> {
        let configurations = if configurations.is_empty() {
            configurations
        } else {
            batch(configurations)?
        };
        let name = name.trim();
        if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "Keep the name under 100 characters on one line.",
            ));
        }
        if (task == Task::Review) != frozen.review.is_some() {
            return Err(Error::Invalid(
                "The frozen request does not match the task.",
            ));
        }
        let trial = Self {
            schema_version: FormatVersion,
            id: Uuid::new_v4(),
            project_id: project.config().project_id,
            created_at_unix_ms: now_ms(),
            task,
            name: name.to_owned(),
            scope,
            prompt_sha256: Self::prompt_of(&frozen.request)?,
            frozen: Some(frozen),
            variants: variants(configurations, &|_| false),
            verdict: None,
            deleted: false,
        };
        let storage = project.model_trial_storage();
        if !storage.create_checked(trial.id, &serde_json::to_vec(&trial)?, || Ok(()))? {
            return Err(Error::Invalid("The comparison already exists."));
        }
        Ok(trial)
    }

    pub fn read(project: &Project, id: Uuid) -> Result<Self> {
        let trial: Self = serde_json::from_slice(&project.model_trial_storage().read(id)?)?;
        if trial.project_id != project.config().project_id || trial.id != id {
            return Err(Error::Invalid("The comparison belongs to another project."));
        }
        Ok(trial)
    }

    /// The comparisons that are not deleted, newest first, limited to those
    /// whose source is `document` when one is given.
    pub fn list(project: &Project, document: Option<Uuid>) -> Result<Vec<Self>> {
        let mut trials = Vec::new();
        for id in project.model_trial_storage().ids()? {
            let trial = Self::read(project, id)?;
            if document.is_none_or(|document| trial.scope.source.document_id == document)
                && !trial.deleted
            {
                trials.push(trial);
            }
        }
        trials.sort_by_key(|item| std::cmp::Reverse((item.created_at_unix_ms, item.id)));
        Ok(trials)
    }

    /// Results recorded so far.
    pub fn completed(&self) -> usize {
        self.variants
            .iter()
            .filter(|variant| variant.finished())
            .count()
    }

    /// Whether the settings are shown: once the author has chosen, and
    /// until a result arrives after that choice.
    pub fn revealed(&self) -> bool {
        self.verdict.as_ref().is_some_and(|verdict| {
            self.variants.iter().all(|variant| {
                variant
                    .finished_at_unix_ms
                    .is_none_or(|finished| finished <= verdict.decided_at_unix_ms)
            })
        })
    }

    /// The frozen request, if this comparison accepts runs.
    pub fn runnable(&self) -> Result<&Frozen> {
        self.require_present()?;
        self.frozen.as_ref().ok_or(Error::Invalid(
            "This comparison was recorded before requests were kept with it. Start a new comparison to run other models.",
        ))
    }

    /// Adds settings to run on the same frozen request. Settings already in
    /// the comparison run again only when `repeat` says so.
    pub fn add(
        project: &Project,
        id: Uuid,
        configurations: Vec<Configuration>,
        repeat: bool,
    ) -> Result<Self> {
        let configurations = batch(configurations)?;
        Self::update(project, id, |trial| {
            trial.runnable()?;
            if trial.variants.len() + configurations.len() > MAX_VARIANTS {
                return Err(Error::Invalid("A comparison holds at most eight results."));
            }
            let known = trial
                .variants
                .iter()
                .map(|variant| variant.configuration.clone())
                .collect::<BTreeSet<_>>();
            if !repeat && configurations.iter().any(|item| known.contains(item)) {
                return Err(Error::Invalid(
                    "These settings are already in the comparison. Run them again only to compare repeated results.",
                ));
            }
            let mut added = variants(configurations.clone(), &|item| known.contains(item));
            trial.variants.append(&mut added);
            Ok(())
        })
    }

    /// Records what the run for `index` produced with `settings`.
    pub fn record(
        project: &Project,
        id: Uuid,
        index: usize,
        settings: &Configuration,
        outcome: Outcome,
        receipt: Option<serde_json::Value>,
    ) -> Result<Self> {
        Self::update(project, id, |trial| {
            let task = trial.task;
            trial.runnable()?;
            let variant = trial.variants.get_mut(index).ok_or(Error::Invalid(
                "This configuration is not in the comparison.",
            ))?;
            if variant.finished() {
                return Err(Error::Invalid("This configuration already has a result."));
            }
            if !variant.configuration.admits(settings) {
                return Err(Error::Invalid(
                    "The run used settings outside this comparison.",
                ));
            }
            match (task, outcome) {
                (Task::Review, Outcome::Review(review)) => variant.review = Some(review),
                (Task::Replace | Task::Continue | Task::Insert, Outcome::Text(text)) => {
                    if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
                        return Err(Error::Invalid("The proposal is empty or too long."));
                    }
                    variant.text = Some(text);
                    variant.receipt = receipt;
                }
                _ => return Err(Error::Invalid("The result does not match the task.")),
            }
            variant.finished_at_unix_ms = Some(now_ms());
            Ok(())
        })
    }

    /// Records or changes the author's choice. Each change keeps the earlier
    /// one with its time.
    pub fn decide(project: &Project, id: Uuid, chosen: usize, notes: &str) -> Result<Self> {
        let notes = notes.trim();
        if notes.chars().count() > MAX_NOTES_CHARS {
            return Err(Error::Invalid("Keep the notes under 2,000 characters."));
        }
        Self::update(project, id, |trial| {
            trial.require_present()?;
            if trial.completed() < MIN_CONFIGURATIONS {
                return Err(Error::Invalid(
                    "At least two results must finish before choosing.",
                ));
            }
            if !trial.variants.get(chosen).is_some_and(Variant::finished) {
                return Err(Error::Invalid("Choose one of the finished results."));
            }
            let mut earlier = Vec::new();
            if let Some(previous) = trial.verdict.take() {
                earlier = previous.earlier;
                earlier.push(Choice {
                    chosen: previous.chosen,
                    decided_at_unix_ms: previous.decided_at_unix_ms,
                });
            }
            trial.verdict = Some(Verdict {
                chosen,
                notes: notes.to_owned(),
                // Strictly later than every result, even within one millisecond.
                decided_at_unix_ms: trial
                    .variants
                    .iter()
                    .filter_map(|variant| variant.finished_at_unix_ms)
                    .max()
                    .map_or(now_ms(), |last| now_ms().max(last)),
                earlier,
            });
            Ok(())
        })
    }

    /// Removes the comparison from the list. Its reviews stay in the review
    /// history, and removing it again changes nothing. The frozen request and
    /// candidate texts are cleared with the notes.
    pub fn delete(project: &Project, id: Uuid) -> Result<()> {
        Self::update(project, id, |trial| {
            trial.deleted = true;
            trial.frozen = None;
            for variant in &mut trial.variants {
                variant.text = None;
            }
            if let Some(verdict) = trial.verdict.as_mut() {
                verdict.notes.clear();
            }
            Ok(())
        })
        .map(|_| ())
    }

    pub fn require_present(&self) -> Result<()> {
        if self.deleted {
            return Err(Error::Invalid("This comparison was deleted."));
        }
        Ok(())
    }

    fn update(
        project: &Project,
        id: Uuid,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Self> {
        let storage = project.model_trial_storage();
        let _lock = storage.lock_execution(id)?;
        let bytes = storage.read(id)?;
        let mut trial = Self::read(project, id)?;
        change(&mut trial)?;
        if !storage.replace(id, &ContentHash::of(&bytes), &serde_json::to_vec(&trial)?)? {
            return Err(Error::Invalid("The comparison changed while saving."));
        }
        Ok(trial)
    }
}
