//! What a model found in one scene: derived, disposable suggestions bound to
//! the exact text of that scene. They approve nothing. A changed scene has a
//! new hash, and so no analysis yet. The author's own answers are kept apart, in the bible.

use crate::{
    Error, MAX_METADATA_BYTES, Project, Result,
    articles::AuthorPart,
    artifact::FormatVersion,
    canon::{CanonRevision, Entry, EventState},
    evidence::Evidence,
    knowledge::StoreError,
    storage, write_json,
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use uuid::Uuid;

const ANALYSIS: &str = ".narrative/analysis";
const NAMES: &str = ".narrative/analysis/names.json";
const PLACES: &str = ".narrative/analysis/places.json";
const TRAITS: &str = ".narrative/analysis/traits.json";
const REVIEW: &str = "bible/analysis-review.json";

/// The instructions that first asked a scene for its traits. An earlier reading has none.
pub const FIRST_VERSION_WITH_TRAITS: u32 = 6;

/// The actor of records the analysis adds on its own. The author has not read them yet.
pub const ANALYSIS_ACTOR: &str = "analysis";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneAnalysis {
    pub schema_version: FormatVersion<1>,
    /// The scene text analyzed. Every range below counts from its start.
    pub scene_sha256: ContentHash,
    /// The version of the instructions that asked for it.
    pub prompt_version: u32,
    pub model: String,
    /// Written by the simulation, not by a model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simulated: bool,
    pub run_id: Uuid,
    /// How the text places this scene after or before the scene told just before it.
    pub time: Option<SceneTime>,
    pub names: Vec<FoundName>,
    pub events: Vec<FoundEvent>,
    /// What the scene says someone or something is, whatever happens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traits: Vec<FoundTrait>,
    /// Suggestions left out because the scene does not support them as written.
    pub dropped: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameKind {
    Character,
    Location,
    Institution,
    Object,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundName {
    pub name: String,
    pub kind: NameKind,
    /// Where the scene first writes the name. A known name can be absent from the text.
    pub evidence: Option<ByteRange>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneRelation {
    Later,
    Earlier,
    Same,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeUnit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneTime {
    pub relation: SceneRelation,
    /// The length the text gives, if it gives one.
    pub delay: Option<Delay>,
    pub evidence: ByteRange,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Delay {
    pub amount: u32,
    pub unit: TimeUnit,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundEvent {
    pub title: String,
    pub state: EventState,
    pub who: Vec<String>,
    /// Positions in the scene's event list of the events that come before it in the story.
    pub after: Vec<usize>,
    /// The scene only looks back on it: a memory, a summary or a report.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recalled: bool,
    /// The calendar date the text gives for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<FoundDate>,
    pub changes: Vec<FoundChange>,
    pub evidence: ByteRange,
}

/// A date as a story gives it, often without its year.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundDate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    pub month: u8,
    pub day: u8,
}

/// The few things a story bible follows, so that one thing always has one name.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// Where the subject is.
    Place,
    /// Who has the object.
    Holder,
    /// Health, damage, open or closed, alive or dead.
    Condition,
    Relationship,
    /// What the subject has learned.
    Knowledge,
    /// Office, trade, rank or identity.
    Role,
}

/// What an event makes true of a character or an object until something else changes it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundChange {
    pub subject: String,
    pub kind: ChangeKind,
    /// Without a value, the earlier one no longer holds.
    pub value: Option<String>,
    /// The character who believes it, when the story does not present it as true.
    pub believed_by: Option<String>,
}

/// What stays true of a person, a place or a thing whatever happens.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TraitKind {
    /// What a place, a group or a thing is.
    Nature,
    Age,
    /// Where or when someone was born, or who made a thing.
    Origin,
    Family,
    /// What someone does or did for a living, and their title.
    Trade,
    Looks,
    /// Character, habits and skills.
    Temper,
}

impl TraitKind {
    /// In the order a reader looks for them.
    pub const ALL: [Self; 7] = [
        Self::Nature,
        Self::Age,
        Self::Origin,
        Self::Family,
        Self::Trade,
        Self::Looks,
        Self::Temper,
    ];

    /// The name the facts of the bible give it.
    pub fn predicate(self) -> &'static str {
        match self {
            Self::Nature => "nature",
            Self::Age => "age",
            Self::Origin => "origin",
            Self::Family => "family",
            Self::Trade => "trade",
            Self::Looks => "looks",
            Self::Temper => "temper",
        }
    }

    pub fn from_predicate(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.predicate() == name)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundTrait {
    pub subject: String,
    pub kind: TraitKind,
    pub value: String,
    pub evidence: ByteRange,
}

/// A trait the author corrected or removed.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TraitRefusal {
    pub page: Uuid,
    pub kind: TraitKind,
    pub value: String,
}

/// A trait in the words of one scene.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TraitWords {
    pub kind: TraitKind,
    pub value: String,
}

/// One line that stands for several traits of the scenes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TraitGroup {
    pub kind: TraitKind,
    pub value: String,
    pub from: Vec<TraitWords>,
}

/// How the model grouped the traits of one page.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TraitDigest {
    /// The key of the name the page had, or would get.
    pub name: String,
    pub groups: Vec<TraitGroup>,
    /// What only tells one moment.
    pub left_out: Vec<TraitWords>,
    pub model: String,
}

/// What the model said about two names that look alike.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NameVerdict {
    /// The two names as compared, in alphabetical order.
    pub names: (String, String),
    /// None when the passages do not tell.
    pub same: Option<bool>,
    pub model: String,
}

/// What a place is to another one whose name it contains.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceRelation {
    Same,
    /// Someone at the first is also at the second.
    Part,
    Other,
}

/// What the model said about a place and one that its name contains.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceVerdict {
    /// The longer name, then the one it contains.
    pub names: (String, String),
    /// None when the passages do not tell.
    pub relation: Option<PlaceRelation>,
    pub model: String,
}

/// The author's answer about two places.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceLink {
    /// The place, then the one it is the same as, a part of or apart from.
    pub names: (String, String),
    pub relation: PlaceRelation,
}

/// One answer of the model, kept in a file with the others of its kind.
trait Verdict: serde::de::DeserializeOwned + Serialize {
    const FILE: &str;
    /// Whether a new answer takes the place of this one.
    fn is_about(&self, other: &Self) -> bool;
    /// Whether the answer of another book adds nothing to this one.
    fn repeats(&self, other: &Self) -> bool {
        self.is_about(other)
    }
}

impl Verdict for TraitDigest {
    const FILE: &str = TRAITS;
    fn is_about(&self, other: &Self) -> bool {
        self.name == other.name
    }
    // Each book has its own words about the same person.
    fn repeats(&self, other: &Self) -> bool {
        self == other
    }
}

impl Verdict for NameVerdict {
    const FILE: &str = NAMES;
    fn is_about(&self, other: &Self) -> bool {
        self.names == other.names
    }
}

impl Verdict for PlaceVerdict {
    const FILE: &str = PLACES;
    fn is_about(&self, other: &Self) -> bool {
        self.names == other.names
    }
}

/// Derived and disposable like the analyses of the scenes.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Verdicts<T> {
    schema_version: FormatVersion<1>,
    prompt_version: u32,
    verdicts: Vec<T>,
}

/// What the author decided about suggestions, apart from the records an acceptance creates.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisReview {
    pub schema_version: FormatVersion<1>,
    pub project_id: Uuid,
    /// Suggestions left out. A later analysis of the scene does not bring them back.
    #[serde(default)]
    pub refused: Vec<Refusal>,
    /// Names that need no page.
    #[serde(default)]
    pub ignored_names: BTreeSet<String>,
    /// Where the author placed a scene in the story.
    #[serde(default)]
    pub places: BTreeMap<Uuid, ScenePlace>,
    /// Events the analysis added and the author has confirmed since.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub confirmed: BTreeSet<Uuid>,
    /// Names that look alike and belong to different people.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub distinct: BTreeSet<(String, String)>,
    /// What the author says places are to each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place_links: Vec<PlaceLink>,
    /// Traits the analysis does not bring back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub refused_traits: BTreeSet<TraitRefusal>,
    /// The parts of the pages that the author wrote in place of the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<AuthorPart>,
}

impl AnalysisReview {
    /// Keeps the author's answer about two places, or forgets it. Returns the one before.
    pub fn link_place(
        &mut self,
        names: (String, String),
        relation: Option<PlaceRelation>,
    ) -> Option<PlaceRelation> {
        let known = self.place_links.iter().position(|link| link.names == names);
        let before = known.map(|index| self.place_links.remove(index).relation);
        if let Some(relation) = relation {
            self.place_links.push(PlaceLink { names, relation });
        }
        before
    }

    /// Whether an author stands behind a record, and not only the analysis.
    pub(crate) fn is_confirmed(&self, id: Uuid, worded_by: Option<&str>) -> bool {
        worded_by != Some(ANALYSIS_ACTOR) || self.confirmed.contains(&id)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    pub scene_id: Uuid,
    pub title: String,
    pub quote: String,
    /// One change of the event. Without it, the whole event is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<FoundChange>,
}

/// When a scene happens, next to the scenes told before it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenePlace {
    /// After the scene told just before it.
    After,
    /// Before that scene, as with a memory.
    Before,
    /// At the same time as that scene.
    Same,
    /// After the scene that an earlier step back in time interrupted.
    Resume,
    Unknown,
}

/// An approved event with the scene its passage stands in.
#[derive(Clone, Debug)]
pub struct RecordedEvent {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub title: String,
    pub state: EventState,
    pub scene_id: Option<Uuid>,
    /// The current passage, unless its paragraph was rewritten.
    pub source: Option<SourceRef>,
    /// False while only the analysis stands behind it.
    pub confirmed: bool,
}

impl Project {
    pub fn analysis_review(&self) -> Result<AnalysisReview> {
        let path = self.checked_file_path(REVIEW)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(AnalysisReview {
                schema_version: Default::default(),
                project_id: self.config().project_id,
                refused: Vec::new(),
                ignored_names: BTreeSet::new(),
                places: BTreeMap::new(),
                confirmed: BTreeSet::new(),
                distinct: BTreeSet::new(),
                place_links: Vec::new(),
                refused_traits: BTreeSet::new(),
                texts: Vec::new(),
            });
        }
        let review: AnalysisReview =
            serde_json::from_slice(&storage::read(&path, MAX_METADATA_BYTES)?)?;
        if review.project_id != self.config().project_id {
            return Err(StoreError::ForeignProject.into());
        }
        Ok(review)
    }

    pub fn update_analysis_review(&self, change: impl FnOnce(&mut AnalysisReview)) -> Result<()> {
        let _lock = self.lock()?;
        let mut review = self.analysis_review()?;
        change(&mut review);
        storage::mkdir(&self.path("bible")?)?;
        let path = self.checked_file_path(REVIEW)?;
        write_json(&path, &review, storage::metadata(&path)?.is_some())?;
        storage::sync_parent(&path)
    }

    /// The approved events, with the scene that tells each one now or told it last.
    pub fn recorded_events(&self) -> Result<Vec<RecordedEvent>> {
        let manifest = self.manifest()?;
        let scene_of = |source: &SourceRef| {
            manifest
                .chapters
                .iter()
                .find(|chapter| chapter.document_id == source.document_id)?
                .revision(source.revision_id)?
                .scenes
                .iter()
                .find(|scene| scene.blocks.iter().any(|block| block.id == source.block_id))
                .map(|scene| scene.id)
        };
        let mut evidence = Evidence::at_manifest(self, manifest.clone());
        let review = self.analysis_review()?;
        let mut events = Vec::new();
        for record in self.active_canon()? {
            let Entry::Event { title, state, .. } = record.definition.entry else {
                continue;
            };
            let mut current = None;
            for source in &record.definition.evidence {
                if current.is_none() {
                    current = evidence.carried(source)?;
                }
            }
            events.push(RecordedEvent {
                confirmed: review.is_confirmed(record.id, record.worded_by.as_deref()),
                id: record.id,
                revision: record.revision,
                title,
                state,
                scene_id: current
                    .as_ref()
                    .or(record.definition.evidence.first())
                    .and_then(scene_of),
                source: current,
            });
        }
        Ok(events)
    }

    /// The comparisons of names answered under one version of their instructions.
    pub fn name_verdicts(&self, prompt_version: u32) -> Result<Vec<NameVerdict>> {
        self.verdicts(prompt_version)
    }

    /// The comparisons of places answered under one version of their instructions.
    pub fn place_verdicts(&self, prompt_version: u32) -> Result<Vec<PlaceVerdict>> {
        self.verdicts(prompt_version)
    }

    /// The traits grouped under one version of their instructions.
    pub fn trait_digests(&self, prompt_version: u32) -> Result<Vec<TraitDigest>> {
        self.verdicts(prompt_version)
    }

    /// Keeps the groups of one page in place of the earlier ones.
    pub fn record_trait_digest(&self, prompt_version: u32, digest: TraitDigest) -> Result<()> {
        self.record_verdicts(prompt_version, vec![digest])
    }

    fn verdicts<T: Verdict>(&self, prompt_version: u32) -> Result<Vec<T>> {
        let path = self.checked_file_path(T::FILE)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        // Like an analysis, an unreadable one can be asked for again.
        let known: Option<Verdicts<T>> = match storage::read(&path, MAX_METADATA_BYTES) {
            Err(Error::TooLarge { .. }) => return Ok(Vec::new()),
            read => serde_json::from_slice(&read?).ok(),
        };
        Ok(known
            .filter(|known| known.prompt_version == prompt_version)
            .map_or_else(Vec::new, |known| known.verdicts))
    }

    /// Adds answers to the comparisons kept, replacing earlier ones about the same names.
    pub fn record_name_verdicts(
        &self,
        prompt_version: u32,
        answers: Vec<NameVerdict>,
    ) -> Result<()> {
        self.record_verdicts(prompt_version, answers)
    }

    /// Adds answers about places, replacing earlier ones about the same names.
    pub fn record_place_verdicts(
        &self,
        prompt_version: u32,
        answers: Vec<PlaceVerdict>,
    ) -> Result<()> {
        self.record_verdicts(prompt_version, answers)
    }

    fn record_verdicts<T: Verdict>(&self, prompt_version: u32, answers: Vec<T>) -> Result<()> {
        let _lock = self.lock()?;
        let mut verdicts = self.verdicts::<T>(prompt_version)?;
        verdicts.retain(|known| !answers.iter().any(|answer| answer.is_about(known)));
        verdicts.extend(answers);
        storage::mkdir(&self.path(ANALYSIS)?)?;
        let path = self.path(T::FILE)?;
        let kept = Verdicts {
            schema_version: Default::default(),
            prompt_version,
            verdicts,
        };
        write_json(&path, &kept, true)?;
        storage::sync_parent(&path)
    }

    /// Keeps the analysis of one scene text, replacing an earlier one of the same text.
    pub fn record_scene_analysis(&self, analysis: &SceneAnalysis) -> Result<()> {
        storage::mkdir(&self.path(ANALYSIS)?)?;
        let path = self.path(&format!("{ANALYSIS}/{}.json", analysis.scene_sha256))?;
        write_json(&path, analysis, true)?;
        storage::sync_parent(&path)
    }

    /// The scene texts that have an analysis.
    pub fn analyzed_texts(&self) -> Result<HashSet<ContentHash>> {
        let directory = self.path(ANALYSIS)?;
        if storage::metadata(&directory)?.is_none() {
            return Ok(HashSet::new());
        }
        let mut texts = HashSet::new();
        for entry in storage::at(&directory, std::fs::read_dir(&directory))? {
            let name = storage::at(&directory, entry)?.file_name();
            let text = name.to_str().and_then(|name| name.strip_suffix(".json"));
            texts.extend(text.and_then(|text| text.parse().ok()));
        }
        Ok(texts)
    }

    /// The analysis kept for a scene text. An unreadable one counts as missing, since it
    /// can be asked for again.
    pub fn scene_analysis(&self, scene_sha256: &ContentHash) -> Result<Option<SceneAnalysis>> {
        let path = self.checked_file_path(&format!("{ANALYSIS}/{scene_sha256}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = match storage::read(&path, MAX_METADATA_BYTES) {
            Err(Error::TooLarge { .. }) => return Ok(None),
            read => read?,
        };
        Ok(serde_json::from_slice::<SceneAnalysis>(&bytes)
            .ok()
            .filter(|analysis| analysis.scene_sha256 == *scene_sha256))
    }
}

impl Project {
    /// Takes the author's answers and the compared names of several books.
    pub(crate) fn absorb_analyses(
        &self,
        sources: &[crate::merge::MergeSource],
        names: &std::collections::HashSet<&String>,
        relabel: &crate::merge::Relabel,
    ) -> Result<()> {
        let mut review = self.analysis_review()?;
        let mut is_answered = false;
        for source in sources {
            let project = &source.project;
            is_answered |= storage::metadata(&project.checked_file_path(REVIEW)?)?.is_some();
            review = crate::merge::join_reviews(review, project.analysis_review()?, |name| {
                names.contains(&&crate::name_key(name))
            });
        }
        if is_answered {
            storage::mkdir(&self.path("bible")?)?;
            // What the author said of a page follows it when it joins another one.
            let review: AnalysisReview = relabel.item(&review)?;
            write_json(&self.checked_file_path(REVIEW)?, &review, false)?;
        }
        self.absorb_verdicts::<NameVerdict>(sources)?;
        self.absorb_verdicts::<PlaceVerdict>(sources)?;
        self.absorb_verdicts::<TraitDigest>(sources)?;
        self.absorb_articles(sources, relabel)
    }

    /// Takes the comparisons of several books, those of the latest instructions.
    fn absorb_verdicts<T: Verdict>(&self, sources: &[crate::merge::MergeSource]) -> Result<()> {
        let mut verdicts: Option<Verdicts<T>> = None;
        for source in sources {
            let path = source.project.checked_file_path(T::FILE)?;
            if storage::metadata(&path)?.is_none() {
                continue;
            }
            let Ok(found) =
                serde_json::from_slice::<Verdicts<T>>(&storage::read(&path, MAX_METADATA_BYTES)?)
            else {
                continue;
            };
            verdicts = Some(match verdicts {
                Some(mut known) if known.prompt_version == found.prompt_version => {
                    for verdict in found.verdicts {
                        let is_new = |item: &T| !item.repeats(&verdict);
                        if known.verdicts.iter().all(is_new) {
                            known.verdicts.push(verdict);
                        }
                    }
                    known
                }
                Some(known) if known.prompt_version > found.prompt_version => known,
                _ => found,
            });
        }
        if let Some(verdicts) = verdicts {
            storage::mkdir(&self.path(ANALYSIS)?)?;
            write_json(&self.path(T::FILE)?, &verdicts, false)?;
        }
        Ok(())
    }
}
