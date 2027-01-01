use super::visibility::{ScenePositions, require_entity};
use super::{
    Assertion, Authority, CanonError, CanonRevision, Definition, Dependency, Endpoint, Entry,
    ExtractionReviewPin, Relation, Visibility, audit,
};
use crate::{
    DecisionStatus, MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, ReferenceState, Result, at,
    check_version, copies::Copies, evidence::Evidence, storage, utf8, write_json,
};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const ROOT: &str = "bible/canon";
const RECORDS: &str = "bible/canon/records";

mod memory;
mod repairs;
pub(crate) use memory::CanonMemory;
pub use repairs::CanonRepairBinding;
pub(crate) use repairs::{CanonRepairEdit, RepairCanonHistory};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonStatus {
    Proposed,
    Approved,
    Rejected,
    Superseded,
    /// The author took the approval back. The record counts for nothing and keeps its history.
    Withdrawn,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CanonRecord {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub base: Option<CanonRevision>,
    pub status: CanonStatus,
    pub submitted_by: String,
    pub reviewed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extraction_reviews: Vec<ExtractionReviewPin>,
    pub definition: Definition,
    pub json: String,
    /// Earlier approved versions that a move on the timeline only gave other links.
    #[serde(skip)]
    same_until: Vec<CanonRevision>,
    /// Those before a correction of the words or the people of an event as well.
    #[serde(skip)]
    same_event: Vec<CanonRevision>,
    /// Who approved the record as it reads. Moving it on the timeline changes only links.
    #[serde(skip)]
    pub(crate) worded_by: Option<String>,
}

impl CanonRecord {
    /// Whether a link to this revision still means the record as it stands. A new version that
    /// only changes links does not break the links that others hold to it. An event the author
    /// corrected still happens when it did, so the order it holds stays too.
    pub(crate) fn answers(&self, relation: Relation, revision: &CanonRevision) -> bool {
        self.revision == *revision
            || self.same_until.contains(revision)
            || (relation.is_order() && self.same_event.contains(revision))
    }
}

#[derive(Debug, Serialize)]
pub struct CanonSummary {
    pub id: Uuid,
    pub active: Option<CanonRevision>,
    pub latest: CanonRevision,
    pub status: CanonStatus,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct History {
    schema_version: u32,
    project_id: Uuid,
    id: Uuid,
    versions: Vec<Version>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Version {
    revision: CanonRevision,
    base: Option<CanonRevision>,
    submitted_by: String,
    review: Option<Review>,
    definition_json: String,
    #[serde(default, skip_serializing_if = "crate::canon::store::is_false")]
    superseded: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extraction_reviews: Vec<ExtractionReviewPin>,
    /// Who took back the approval of this version, the last one approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawn_by: Option<String>,
    /// Written by a move on the timeline, which changes nothing but links. Links to the version
    /// before stay current. A version the author submits never carries this.
    #[serde(default, skip_serializing_if = "crate::canon::store::is_false")]
    links_only: bool,
    /// Written when the author corrects the title or the people of an event, and nothing else.
    /// The order that others hold with the version before stays.
    #[serde(default, skip_serializing_if = "crate::canon::store::is_false")]
    reworded: bool,
}

/// What a version the host writes leaves as it was.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Kept {
    Nothing,
    AllButLinks,
    AllButWords,
}

impl Kept {
    fn holds(self, base: &Definition, definition: &Definition) -> bool {
        match self {
            Self::Nothing => true,
            Self::AllButLinks => base.same_but_links(definition),
            Self::AllButWords => base.same_but_words(definition),
        }
    }
}

impl Version {
    fn kept(&self) -> Kept {
        match (self.links_only, self.reworded) {
            (true, _) => Kept::AllButLinks,
            (_, true) => Kept::AllButWords,
            _ => Kept::Nothing,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    accepted: bool,
    actor: String,
}

impl History {
    /// The last approved version. Taking it back never revives an earlier one.
    fn active(&self) -> Option<&Version> {
        self.last_approved()
            .filter(|version| version.withdrawn_by.is_none())
    }

    fn last_approved(&self) -> Option<&Version> {
        self.versions.iter().rev().find(|version| {
            version
                .review
                .as_ref()
                .is_some_and(|review| review.accepted)
        })
    }

    fn record(&self, version: &Version) -> Result<CanonRecord> {
        let status = match version.review.as_ref().map(|review| review.accepted) {
            None if version.superseded => CanonStatus::Superseded,
            None => CanonStatus::Proposed,
            Some(false) => CanonStatus::Rejected,
            Some(true) if version.withdrawn_by.is_some() => CanonStatus::Withdrawn,
            Some(true)
                if self
                    .active()
                    .is_some_and(|active| active.revision == version.revision) =>
            {
                CanonStatus::Approved
            }
            Some(true) => CanonStatus::Superseded,
        };
        let definition = parse_definition(&version.definition_json)?;
        let mut same_until = Vec::new();
        let mut same_event = Vec::new();
        let mut worded = None;
        let mut current = version;
        if status == CanonStatus::Approved {
            while current.kept() != Kept::Nothing
                && let Some(base) = current
                    .base
                    .as_ref()
                    .and_then(|base| self.versions.iter().find(|item| item.revision == *base))
            {
                if current.reworded && worded.is_none() {
                    worded = Some(current);
                }
                match worded {
                    None => same_until.push(base.revision.clone()),
                    Some(_) => same_event.push(base.revision.clone()),
                }
                current = base;
            }
        }
        let worded = worded.unwrap_or(current);
        Ok(CanonRecord {
            id: self.id,
            revision: version.revision.clone(),
            base: version.base.clone(),
            status,
            submitted_by: version.submitted_by.clone(),
            reviewed_by: version.review.as_ref().map(|review| review.actor.clone()),
            extraction_reviews: version.extraction_reviews.clone(),
            definition,
            json: version.definition_json.clone(),
            same_until,
            same_event,
            worded_by: worded.review.as_ref().map(|review| review.actor.clone()),
        })
    }
}

/// Records approved records one after the other, from one reading of those before them. Reading
/// every record again for each new one makes a long book take hours.
pub struct CanonWriter<'a> {
    project: &'a Project,
    /// The approved records in the order of their ids.
    active: Vec<CanonRecord>,
    evidence: Evidence<'a>,
    positions: ScenePositions<'a>,
    _lock: fs::File,
}

impl CanonWriter<'_> {
    /// Records a new approved record. One that contradicts the others is kept as rejected.
    pub fn record(&mut self, definition: &Definition, actor: &str) -> Result<CanonRecord> {
        let json = serde_json::to_string_pretty(definition)?;
        let definition = parse_definition(&json)?;
        require_text(actor, "author label")?;
        let id = Uuid::new_v4();
        validate_references(
            self.project,
            id,
            &definition,
            None,
            &self.active,
            &mut self.evidence,
            &mut self.positions,
        )?;
        let mut history = History {
            schema_version: SCHEMA_VERSION,
            project_id: self.project.config().project_id,
            id,
            versions: vec![Version {
                revision: CanonRevision {
                    id: Uuid::new_v4(),
                    sha256: ContentHash::of(json.as_bytes()),
                },
                base: None,
                submitted_by: actor.trim().into(),
                review: None,
                definition_json: json,
                superseded: false,
                extraction_reviews: Vec::new(),
                withdrawn_by: None,
                links_only: false,
                reworded: false,
            }],
        };
        let candidate = history.record(&history.versions[0])?;
        let mut findings = audit::findings(&candidate, &self.active, &mut self.evidence)?;
        audit::chronology_findings(&candidate, &self.active, &mut self.evidence, &mut findings)?;
        let accepted = !findings.iter().any(|finding| finding.blocking());
        history.versions[0].review = Some(Review {
            accepted,
            actor: actor.trim().into(),
        });
        self.project.write_canon_history(&history)?;
        if !accepted {
            return Err(CanonError::Conflict.into());
        }
        let record = history.record(&history.versions[0])?;
        let place = self.active.partition_point(|known| known.id < id);
        self.active.insert(place, record.clone());
        Ok(record)
    }

    pub(crate) fn active(&self) -> &[CanonRecord] {
        &self.active
    }

    /// Approves a version of a record whose links say nothing that the records do not say
    /// already. It cannot contradict them, so dates and delays are not checked again.
    pub(crate) fn relink(
        &mut self,
        id: Uuid,
        base: &CanonRevision,
        definition: &Definition,
        actor: &str,
    ) -> Result<()> {
        let json = serde_json::to_string_pretty(definition)?;
        let definition = parse_definition(&json)?;
        require_text(actor, "author label")?;
        let known = self
            .active
            .iter()
            .position(|record| record.id == id && record.revision == *base)
            .ok_or(CanonError::StaleReview)?;
        let approved = &self.active[known].definition;
        if !Kept::AllButLinks.holds(approved, &definition) {
            return Err(CanonError::InvalidDependency.into());
        }
        validate_references(
            self.project,
            id,
            &definition,
            Some(approved),
            &self.active,
            &mut self.evidence,
            &mut self.positions,
        )?;
        let mut history = self.project.read_canon_history(id)?;
        if history
            .versions
            .last()
            .is_some_and(|version| version.review.is_none())
        {
            return Err(CanonError::Pending.into());
        }
        history.versions.push(Version {
            revision: CanonRevision {
                id: Uuid::new_v4(),
                sha256: ContentHash::of(json.as_bytes()),
            },
            base: Some(base.clone()),
            submitted_by: actor.trim().into(),
            review: Some(Review {
                accepted: true,
                actor: actor.trim().into(),
            }),
            definition_json: json,
            superseded: false,
            extraction_reviews: Vec::new(),
            withdrawn_by: None,
            links_only: true,
            reworded: false,
        });
        self.project.write_canon_history(&history)?;
        self.active[known] = history.record(history.versions.last().expect("version was added"))?;
        Ok(())
    }

    pub(crate) fn withdraw(
        &mut self,
        id: Uuid,
        revision: &CanonRevision,
        actor: &str,
    ) -> Result<()> {
        self.project.withdraw_locked(id, revision, actor)?;
        self.active.retain(|record| record.id != id);
        Ok(())
    }
}

impl Project {
    pub fn propose_canon(
        &self,
        path: &Path,
        update: Option<(Uuid, CanonRevision)>,
        actor: &str,
    ) -> Result<CanonRecord> {
        let bytes = storage::read(path, MAX_SOURCE_BYTES)?;
        let json = utf8(path, &bytes)?;
        self.propose_canon_json(json, update, actor, Vec::new(), Kept::Nothing, || Ok(()))
    }

    /// Starts recording new approved records. The write lock is held until the writer goes away.
    pub fn canon_writer(&self) -> Result<CanonWriter<'_>> {
        let lock = self.lock()?;
        Ok(CanonWriter {
            project: self,
            active: self.active_canon()?,
            evidence: Evidence::new(self)?,
            positions: ScenePositions::new(self)?,
            _lock: lock,
        })
    }

    /// Approves a version that changes nothing but the links of a record.
    pub(crate) fn relink_canon(
        &self,
        id: Uuid,
        base: &CanonRevision,
        definition: &Definition,
        actor: &str,
    ) -> Result<CanonRecord> {
        self.rewrite_canon(id, base, definition, actor, Kept::AllButLinks)
    }

    /// Approves a version that changes nothing but the title and the people of an event.
    pub(crate) fn reword_canon(
        &self,
        id: Uuid,
        base: &CanonRevision,
        definition: &Definition,
        actor: &str,
    ) -> Result<CanonRecord> {
        self.rewrite_canon(id, base, definition, actor, Kept::AllButWords)
    }

    fn rewrite_canon(
        &self,
        id: Uuid,
        base: &CanonRevision,
        definition: &Definition,
        actor: &str,
        kept: Kept,
    ) -> Result<CanonRecord> {
        let json = serde_json::to_string_pretty(definition)?;
        let update = Some((id, base.clone()));
        let proposed =
            self.propose_canon_json(&json, update, actor, Vec::new(), kept, || Ok(()))?;
        self.accept_or_reject(&proposed, actor)
    }

    /// Approves a proposal of the host. One that cannot be approved is not left pending.
    pub(crate) fn accept_or_reject(
        &self,
        proposed: &CanonRecord,
        actor: &str,
    ) -> Result<CanonRecord> {
        match self.review_canon(proposed.id, &proposed.revision, actor, true) {
            Err(error) => {
                self.review_canon(proposed.id, &proposed.revision, actor, false)?;
                Err(error)
            }
            approved => approved,
        }
    }

    /// Takes back the approval of a record. Links that name it then lead nowhere.
    pub fn withdraw_canon(
        &self,
        id: Uuid,
        revision: &CanonRevision,
        actor: &str,
    ) -> Result<CanonRecord> {
        let _lock = self.lock()?;
        self.withdraw_locked(id, revision, actor)
    }

    /// The caller holds the write lock.
    fn withdraw_locked(
        &self,
        id: Uuid,
        revision: &CanonRevision,
        actor: &str,
    ) -> Result<CanonRecord> {
        require_text(actor, "author label")?;
        let mut history = self.read_canon_history(id)?;
        if history
            .versions
            .last()
            .is_some_and(|version| version.review.is_none())
        {
            return Err(CanonError::Pending.into());
        }
        let index = history
            .versions
            .iter()
            .position(|version| version.revision == *revision)
            .filter(|index| {
                history
                    .last_approved()
                    .is_some_and(|last| last.revision == history.versions[*index].revision)
            })
            .ok_or(CanonError::StaleReview)?;
        if history.versions[index].withdrawn_by.is_none() {
            history.versions[index].withdrawn_by = Some(actor.trim().into());
            self.write_canon_history(&history)?;
        }
        history.record(&history.versions[index])
    }

    /// Submit an explicit successor and validate the reviewed evidence under the write lock.
    pub fn propose_extraction_refactor(
        &self,
        definition: &Definition,
        update: (Uuid, CanonRevision),
        actor: &str,
        reviews: Vec<ExtractionReviewPin>,
        check_evidence: impl FnOnce() -> Result<()>,
    ) -> Result<CanonRecord> {
        if reviews.is_empty() {
            return Err(CanonError::MissingField("extraction reviews").into());
        }
        let json = serde_json::to_string_pretty(definition)?;
        self.propose_canon_json(
            &json,
            Some(update),
            actor,
            reviews,
            Kept::Nothing,
            check_evidence,
        )
    }

    fn propose_canon_json(
        &self,
        json: &str,
        update: Option<(Uuid, CanonRevision)>,
        actor: &str,
        extraction_reviews: Vec<ExtractionReviewPin>,
        kept: Kept,
        check_evidence: impl FnOnce() -> Result<()>,
    ) -> Result<CanonRecord> {
        let definition = parse_definition(json)?;
        require_text(actor, "author label")?;
        let _lock = self.lock()?;
        let mut history = if let Some((id, base)) = update {
            let history = self.read_canon_history(id)?;
            if history.active().map(|version| &version.revision) != Some(&base) {
                return Err(CanonError::StaleReview.into());
            }
            if history
                .versions
                .last()
                .is_some_and(|version| version.review.is_none())
            {
                return Err(CanonError::Pending.into());
            }
            history
        } else {
            History {
                schema_version: SCHEMA_VERSION,
                project_id: self.config().project_id,
                id: Uuid::new_v4(),
                versions: Vec::new(),
            }
        };
        check_evidence()?;
        let active = self.active_canon()?;
        let mut evidence = Evidence::new(self)?;
        let mut positions = ScenePositions::new(self)?;
        let base = active
            .iter()
            .find(|record| kept != Kept::Nothing && record.id == history.id)
            .map(|record| &record.definition);
        if kept != Kept::Nothing && !base.is_some_and(|base| kept.holds(base, &definition)) {
            return Err(CanonError::InvalidDependency.into());
        }
        validate_references(
            self,
            history.id,
            &definition,
            base,
            &active,
            &mut evidence,
            &mut positions,
        )?;
        history.versions.push(Version {
            revision: CanonRevision {
                id: Uuid::new_v4(),
                sha256: ContentHash::of(json.as_bytes()),
            },
            base: history.active().map(|version| version.revision.clone()),
            submitted_by: actor.trim().into(),
            review: None,
            definition_json: json.to_owned(),
            superseded: false,
            extraction_reviews,
            withdrawn_by: None,
            links_only: kept == Kept::AllButLinks,
            reworded: kept == Kept::AllButWords,
        });
        let candidate = history.record(history.versions.last().expect("candidate was added"))?;
        if !candidate.extraction_reviews.is_empty() {
            let base = history.record(history.active().ok_or(CanonError::StaleReview)?)?;
            if crate::change_impact::canon_changes(&base, &candidate).is_empty() {
                return Err(crate::change_impact::ChangeError::Unsupported(candidate.id).into());
            }
        }
        self.write_canon_history(&history)?;
        Ok(candidate)
    }

    pub fn canon_record(&self, id: Uuid, revision: Option<Uuid>) -> Result<CanonRecord> {
        self.require_no_repair_transaction()?;
        let record = self.canon_record_for_repair(id, revision)?;
        self.require_no_repair_transaction()?;
        Ok(record)
    }

    pub(crate) fn canon_record_for_repair(
        &self,
        id: Uuid,
        revision: Option<Uuid>,
    ) -> Result<CanonRecord> {
        let history = self.read_canon_history(id)?;
        let version = match revision {
            Some(revision) => history
                .versions
                .iter()
                .find(|version| version.revision.id == revision)
                .ok_or(CanonError::Unknown(revision))?,
            None => history.versions.last().ok_or(CanonError::Unknown(id))?,
        };
        history.record(version)
    }

    pub fn review_canon(
        &self,
        id: Uuid,
        revision: &CanonRevision,
        actor: &str,
        accept: bool,
    ) -> Result<CanonRecord> {
        require_text(actor, "author label")?;
        let _lock = self.lock()?;
        let mut history = self.read_canon_history(id)?;
        let current = history.versions.len() - 1;
        let index = history
            .versions
            .iter()
            .position(|version| version.revision == *revision)
            .ok_or(CanonError::StaleReview)?;
        let version = &history.versions[index];
        if version
            .review
            .as_ref()
            .is_some_and(|review| review.accepted == accept)
        {
            return history.record(version);
        }
        if index != current
            || version.review.is_some()
            || version.superseded
            || version.base.as_ref() != history.active().map(|head| &head.revision)
        {
            return Err(CanonError::StaleReview.into());
        }
        if accept {
            if !version.extraction_reviews.is_empty() {
                return Err(CanonError::RefactoringRequired.into());
            }
            let record = history.record(version)?;
            let active = self.active_canon()?;
            let mut evidence = Evidence::new(self)?;
            let mut positions = ScenePositions::new(self)?;
            let base = active
                .iter()
                .find(|item| version.kept() != Kept::Nothing && item.id == id);
            validate_references(
                self,
                id,
                &record.definition,
                base.map(|item| &item.definition),
                &active,
                &mut evidence,
                &mut positions,
            )?;
            let mut findings = audit::findings(&record, &active, &mut evidence)?;
            audit::chronology_findings(&record, &active, &mut evidence, &mut findings)?;
            if findings.iter().any(|finding| finding.blocking()) {
                return Err(CanonError::Conflict.into());
            }
        }
        history.versions[index].review = Some(Review {
            accepted: accept,
            actor: actor.trim().into(),
        });
        self.write_canon_history(&history)?;
        history.record(&history.versions[index])
    }

    pub fn canon_records(&self) -> Result<Vec<CanonSummary>> {
        self.require_no_repair_transaction()?;
        let records = self
            .canon_histories()?
            .iter()
            .map(|known| {
                let history = &known.history;
                let latest =
                    history.record(history.versions.last().expect("validated canon history"))?;
                Ok(CanonSummary {
                    id: history.id,
                    active: history.active().map(|version| version.revision.clone()),
                    latest: latest.revision,
                    status: latest.status,
                })
            })
            .collect::<Result<_>>()?;
        self.require_no_repair_transaction()?;
        Ok(records)
    }

    pub(crate) fn canon_successors(&self) -> Result<Vec<(CanonRecord, CanonRecord)>> {
        let mut successors = Vec::new();
        for known in self.canon_histories()? {
            let history = &known.history;
            if let Some(active) = history.active()
                && let Some(candidate) = history
                    .versions
                    .last()
                    .filter(|version| version.review.is_none())
                && candidate.base.as_ref() == Some(&active.revision)
            {
                successors.push((history.record(active)?, history.record(candidate)?));
            }
        }
        Ok(successors)
    }

    pub(crate) fn canon_ids(&self) -> Result<Vec<Uuid>> {
        let directory = self.path(RECORDS)?;
        if storage::metadata(&directory)?.is_none() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in at(&directory, fs::read_dir(&directory))? {
            if let Some(id) = at(&directory, entry)?
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| name.parse::<Uuid>().ok())
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    fn read_canon_history(&self, id: Uuid) -> Result<History> {
        let path = self.canon_history_path(id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(CanonError::Unknown(id).into());
        }
        self.decode_canon_history(id, &storage::read(&path, MAX_METADATA_BYTES)?)
    }

    /// The same for a list of them, which may come from the copies.
    fn read_canon_copy(&self, id: Uuid, copies: &mut Copies) -> Result<History> {
        let name = format!("{RECORDS}/{id}.json");
        self.decode_canon_history(id, &copies.read(&name, MAX_METADATA_BYTES)?)
    }

    fn decode_canon_history(&self, id: Uuid, bytes: &[u8]) -> Result<History> {
        let history: History = serde_json::from_slice(bytes)?;
        check_version("canon history", history.schema_version)?;
        if history.project_id != self.config().project_id
            || history.id != id
            || history.versions.is_empty()
        {
            return Err(CanonError::Corrupt(id).into());
        }
        let mut active = None;
        let mut seen = HashSet::new();
        for (index, version) in history.versions.iter().enumerate() {
            if !seen.insert(version.revision.id)
                || version.base.as_ref() != active
                || version.revision.sha256 != ContentHash::of(version.definition_json.as_bytes())
                || (version.superseded && version.review.is_some())
                || (version.review.is_none()
                    && !version.superseded
                    && index + 1 != history.versions.len())
                || (version.superseded && index + 1 == history.versions.len())
            {
                return Err(CanonError::Corrupt(id).into());
            }
            if version.links_only && version.reworded {
                return Err(CanonError::Corrupt(id).into());
            }
            if version.kept() != Kept::Nothing {
                let base = history
                    .versions
                    .iter()
                    .find(|item| Some(&item.revision) == active)
                    .ok_or(CanonError::Corrupt(id))?;
                if !version.kept().holds(
                    &parse_definition(&base.definition_json)?,
                    &parse_definition(&version.definition_json)?,
                ) {
                    return Err(CanonError::Corrupt(id).into());
                }
            }
            if version
                .review
                .as_ref()
                .is_some_and(|review| review.accepted)
            {
                active = Some(&version.revision);
            }
        }
        let last = history.last_approved().map(|version| version.revision.id);
        if history
            .versions
            .iter()
            .any(|version| version.withdrawn_by.is_some() && last != Some(version.revision.id))
        {
            return Err(CanonError::Corrupt(id).into());
        }
        Ok(history)
    }

    fn write_canon_history(&self, history: &History) -> Result<()> {
        for directory in ["bible", ROOT, RECORDS] {
            storage::mkdir(&self.path(directory)?)?;
        }
        let path = self.canon_history_path(history.id)?;
        write_json(&path, history, true)?;
        storage::sync_parent(&path)
    }

    pub(crate) fn canon_history_path(&self, id: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&format!("{RECORDS}/{id}.json"))
    }
}

fn parse_definition(json: &str) -> Result<Definition> {
    let definition: Definition =
        serde_json::from_str(json.strip_prefix('\u{feff}').unwrap_or(json))?;
    check_version("canon definition", definition.schema_version)?;
    if definition
        .story_time
        .bounds()
        .is_some_and(|(start, end)| start > end)
    {
        return Err(CanonError::InvalidTime.into());
    }
    if definition.dependencies.iter().any(|edge| {
        edge.gap
            .is_some_and(|gap| !edge.relation.is_order() || !gap.valid())
    }) {
        return Err(CanonError::InvalidGap.into());
    }
    if definition.evidence.is_empty() {
        return Err(CanonError::MissingField("source evidence").into());
    }
    match &definition.entry {
        Entry::Claim {
            predicate, value, ..
        } => {
            require_text(predicate, "claim predicate")?;
            require_text(value, "claim value")?;
        }
        Entry::Event { title, .. } => require_text(title, "event title")?,
    }
    Ok(definition)
}

fn require_text(text: &str, label: &'static str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(CanonError::MissingField(label).into());
    }
    Ok(())
}

pub(super) fn validate_references(
    project: &Project,
    id: Uuid,
    definition: &Definition,
    base: Option<&Definition>,
    active: &[CanonRecord],
    evidence: &mut Evidence<'_>,
    positions: &mut ScenePositions<'_>,
) -> Result<()> {
    // The author already approved all of this, and only the links or the words change. The
    // passage still has to read the same, and what stays keeps the state it had.
    if let Some(base) = base {
        let mut seen = HashSet::new();
        for participant in definition.participants() {
            if !seen.insert(participant.entity_id) {
                return Err(CanonError::InvalidDependency.into());
            }
            if !base.participants().contains(participant) {
                super::visibility::require_entity(project, participant)?;
            }
        }
        for source in &definition.evidence {
            if evidence.carried(source)?.is_none() {
                return Err(CanonError::StaleReference.into());
            }
        }
        return validate_links(
            &AuthorityLookup {
                project,
                pins: None,
            },
            id,
            definition,
            &base.dependencies,
            active,
            evidence,
        );
    }
    validate_references_with_authorities(
        &AuthorityLookup {
            project,
            pins: None,
        },
        id,
        definition,
        active,
        evidence,
        positions,
    )
}

struct AuthorityLookup<'a> {
    project: &'a Project,
    pins: Option<&'a crate::change_impact::repairs::AuthorityPins>,
}

impl AuthorityLookup<'_> {
    fn entity(&self, reference: &super::EntityRef) -> Result<()> {
        let node = crate::change_impact::Node::Entity(reference.entity_id);
        if let Some(pins) = self.pins.filter(|pins| pins.contains(node)) {
            return if pins.verifies(
                node,
                &crate::change_impact::entity_revision(&reference.revision),
            ) {
                Ok(())
            } else {
                Err(CanonError::StaleReference.into())
            };
        }
        require_entity(self.project, reference)
    }

    fn decision(&self, id: Uuid, revision: &CanonRevision) -> Result<()> {
        let node = crate::change_impact::Node::Decision(id);
        if let Some(pins) = self.pins.filter(|pins| pins.contains(node)) {
            return if pins.verifies(node, revision) {
                Ok(())
            } else {
                Err(CanonError::StaleReference.into())
            };
        }
        match self.project.decision(id, None) {
            Ok(decision)
                if decision.version.revision == *revision
                    && decision.status == DecisionStatus::Approved =>
            {
                Ok(())
            }
            Ok(_) | Err(crate::Error::Decision(crate::DecisionError::Unknown(_))) => {
                Err(CanonError::StaleReference.into())
            }
            Err(error) => Err(error),
        }
    }
}

fn validate_references_with_authorities(
    authorities: &AuthorityLookup<'_>,
    id: Uuid,
    definition: &Definition,
    active: &[CanonRecord],
    evidence: &mut Evidence<'_>,
    positions: &mut ScenePositions<'_>,
) -> Result<()> {
    match &definition.entry {
        Entry::Claim {
            subject, assertion, ..
        } => {
            authorities.entity(subject)?;
            if let Assertion::Statement { speaker } | Assertion::Belief { holder: speaker } =
                assertion
            {
                authorities.entity(speaker)?;
            }
        }
        Entry::Event {
            participants,
            location,
            ..
        } => {
            let mut seen = HashSet::new();
            for participant in participants {
                if !seen.insert(participant.entity_id) {
                    return Err(CanonError::InvalidDependency.into());
                }
                authorities.entity(participant)?;
            }
            if let Some(location) = location {
                authorities.entity(location)?;
            }
        }
    }
    if let Visibility::Disclosed {
        reader_from,
        narrator_from,
        characters,
    } = &definition.visibility
    {
        for anchor in reader_from.iter().chain(narrator_from) {
            positions.require(anchor)?;
        }
        let mut seen = HashSet::new();
        for disclosure in characters {
            if !seen.insert(disclosure.character.entity_id) {
                return Err(CanonError::InvalidDependency.into());
            }
            authorities.entity(&disclosure.character)?;
            positions.require(&disclosure.from)?;
        }
    }
    for source in &definition.evidence {
        require_current(evidence, source)?;
    }
    validate_links(authorities, id, definition, &[], active, evidence)
}

fn require_current(evidence: &mut Evidence<'_>, source: &SourceRef) -> Result<()> {
    match evidence.state(source)? {
        ReferenceState::Current => Ok(()),
        ReferenceState::Stale => Err(CanonError::StaleReference.into()),
        ReferenceState::Unresolved => Err(CanonError::InvalidEvidence.into()),
    }
}

fn validate_links(
    authorities: &AuthorityLookup<'_>,
    id: Uuid,
    definition: &Definition,
    kept: &[Dependency],
    active: &[CanonRecord],
    evidence: &mut Evidence<'_>,
) -> Result<()> {
    let mut edges = HashSet::new();
    let mut has_decision = false;
    for edge in &definition.dependencies {
        if !edges.insert((edge.relation, edge.target.key())) {
            return Err(CanonError::InvalidDependency.into());
        }
        if kept.contains(edge) {
            has_decision |= matches!(edge.target, Endpoint::Decision { .. });
            continue;
        }
        require_current(evidence, &edge.evidence)?;
        match &edge.target {
            Endpoint::Entity {
                entity_id,
                revision,
            } if edge.relation == Relation::DependsOn => {
                authorities.entity(&super::EntityRef {
                    entity_id: *entity_id,
                    revision: revision.clone(),
                })?;
            }
            Endpoint::Decision {
                decision_id,
                revision,
            } if edge.relation == Relation::DependsOn => {
                authorities.decision(*decision_id, revision)?;
                has_decision = true;
            }
            Endpoint::Record {
                record_id,
                revision,
            } if *record_id != id => {
                let target = active
                    .iter()
                    .find(|record| {
                        record.id == *record_id && record.answers(edge.relation, revision)
                    })
                    .ok_or(CanonError::StaleReference)?;
                for source in &target.definition.evidence {
                    if evidence.carried(source)?.is_none() {
                        return Err(CanonError::StaleReference.into());
                    }
                }
                if edge.relation.is_order()
                    && (!matches!(definition.entry, Entry::Event { .. })
                        || !matches!(target.definition.entry, Entry::Event { .. }))
                {
                    return Err(CanonError::InvalidDependency.into());
                }
            }
            _ => return Err(CanonError::InvalidDependency.into()),
        }
    }
    if definition.authority == Authority::Decision && !has_decision {
        return Err(CanonError::MissingField("approved decision dependency").into());
    }
    Ok(())
}

impl Project {
    /// Takes the canon of several books, with the pages it names now.
    pub(crate) fn absorb_canon(
        &self,
        sources: &[crate::merge::MergeSource],
        relabel: &mut crate::merge::Relabel,
    ) -> Result<()> {
        let mut histories = Vec::new();
        for source in sources {
            for id in source.project.canon_ids()? {
                histories.push(source.project.read_canon_history(id)?);
            }
        }
        let texts: Vec<_> = histories
            .iter()
            .flat_map(|history| &history.versions)
            .map(|version| {
                let revision = &version.revision;
                let json = version.definition_json.clone();
                (revision.id, json, revision.sha256.clone())
            })
            .collect();
        relabel.rehash(&texts)?;
        for history in histories {
            let mut history: History = relabel.item(&history)?;
            // The extractions stay with the book, and so does a change that waits for one.
            while history.versions.last().is_some_and(|version| {
                version.superseded
                    || (version.review.is_none() && !version.extraction_reviews.is_empty())
            }) {
                history.versions.pop();
            }
            for version in &mut history.versions {
                version.extraction_reviews.clear();
            }
            self.write_canon_history(&history)?;
        }
        Ok(())
    }
}
