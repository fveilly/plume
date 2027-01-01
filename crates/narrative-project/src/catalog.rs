use crate::{
    MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, ReferenceState, Result, check_version,
    copies::Copies,
    evidence::Evidence,
    merge::{MergeSource, Relabel},
    storage, utf8, write_json,
};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

mod repairs;
mod retirement;
pub use repairs::{EntityRepairBinding, ReviewedEntityCandidate};
pub(crate) use repairs::{EntityRepairEdit, EntityRepairSource, RepairCatalog};
use retirement::Retired;
pub use retirement::{RetiredPage, RetiredPages};

const BIBLE: &str = "bible";
const CATALOG: &str = "bible/catalog.json";
const ENTITIES: &str = "bible/entities";
const CANDIDATES: &str = "bible/candidates";

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("entity Markdown needs TOML front matter delimited by lines containing +++")]
    MissingFrontMatter,
    #[error("invalid entity front matter: {0}")]
    FrontMatter(#[from] toml::de::Error),
    #[error("could not write entity front matter: {0}")]
    SerializeMetadata(toml::ser::Error),
    #[error("{0} must be a nonempty, trimmed, single-line label")]
    InvalidLabel(&'static str),
    #[error("name or alias {0:?} occurs more than once in the same locale")]
    DuplicateName(String),
    #[error("locale forms for {0:?} require a canonical language tag and at least one name")]
    InvalidLocale(String),
    #[error("catalog entry {0} does not exist")]
    UnknownEntity(Uuid),
    #[error("catalog entry {entity} has no revision {revision}")]
    UnknownRevision { entity: Uuid, revision: Uuid },
    #[error("unknown catalog candidate {0}")]
    UnknownCandidate(Uuid),
    #[error("candidate {0} changed since review; inspect its current revision and checksum")]
    StaleCandidate(Uuid),
    #[error(
        "entity {0} changed since this proposal; prepare a new candidate against its current revision"
    )]
    StaleEntity(Uuid),
    #[error("candidate {0} has already been resolved")]
    ResolvedCandidate(Uuid),
    #[error("the proposed entity Markdown already matches the approved revision")]
    UnchangedEntity,
    #[error("catalog Markdown does not match the stored checksum for revision {0}")]
    CorruptRecord(Uuid),
    #[error("catalog history for {0} is inconsistent")]
    InvalidHistory(Uuid),
    #[error(
        "evidence block {0} must refer to an exact UTF-8 byte range in the current recorded revision"
    )]
    StaleEvidence(Uuid),
    #[error("choose a PNG, JPEG, GIF or WebP image of at most 4 MB")]
    InvalidImage,
    #[error("this image is no longer on the page; open the page again")]
    UnknownImage,
    #[error("a page can show at most 60 images")]
    TooManyImages,
    #[error("bring back the page it was joined to first")]
    RetiredTarget,
    #[error("duplicate evidence for block {0}")]
    DuplicateEvidence(Uuid),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogRevision {
    pub id: Uuid,
    pub sha256: ContentHash,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EntityMetadata {
    pub schema_version: u32,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub locale_forms: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    #[serde(default)]
    pub evidence: Vec<SourceRef>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Entity {
    pub id: Uuid,
    pub revision: CatalogRevision,
    pub history: Vec<CatalogRevision>,
    pub metadata: EntityMetadata,
    pub markdown: String,
}

impl Entity {
    pub fn body(&self) -> Result<&str> {
        entity_body(&self.markdown)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    Pending,
    Deferred,
    Rejected,
    Approved,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub status: CandidateStatus,
    pub base: Option<CatalogRevision>,
    pub revision: CatalogRevision,
    pub current_revision: CatalogRevision,
    pub history: Vec<CatalogRevision>,
    pub approved_revision: Option<CatalogRevision>,
    pub metadata: EntityMetadata,
    pub markdown: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum NameResolution {
    Missing,
    Unique { entity_id: Uuid },
    Ambiguous { entity_ids: Vec<Uuid> },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    schema_version: u32,
    entities: BTreeMap<Uuid, EntityHead>,
    candidates: BTreeMap<Uuid, CandidateHead>,
}

#[derive(Deserialize, Serialize)]
struct EntityHead {
    active: CatalogRevision,
    history: Vec<CatalogRevision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retired: Option<Retired>,
}

#[derive(Deserialize, Serialize)]
struct CandidateHead {
    entity_id: Uuid,
    status: CandidateStatus,
    base: Option<CatalogRevision>,
    current: CatalogRevision,
    history: Vec<CatalogRevision>,
    approved_revision: Option<CatalogRevision>,
}

impl Project {
    /// Reads and checks the file of every page. `pages` is the one to show them.
    pub fn catalog_entities(&self, query: Option<&str>) -> Result<Vec<Entity>> {
        self.require_no_repair_transaction()?;
        let catalog = self.read_catalog()?;
        let is_wanted = |head: &EntityHead| head.retired.is_none();
        let entries = self.entities_of(&catalog, query, is_wanted, Copies::none(self))?;
        self.require_no_repair_transaction()?;
        Ok(entries)
    }

    /// The same pages, each from its copy while its file is unchanged.
    pub(crate) fn copied_entities(&self) -> Result<Vec<Entity>> {
        self.require_no_repair_transaction()?;
        let catalog = self.read_catalog()?;
        let copies = self.copies(ENTITIES, catalog.entities.len());
        let entries = self.entities_of(&catalog, None, |head| head.retired.is_none(), copies)?;
        self.require_no_repair_transaction()?;
        Ok(entries)
    }

    /// Every page, with those taken out of the Story Bible: records may still name them.
    pub(crate) fn catalog_entities_for_repair(&self, query: Option<&str>) -> Result<Vec<Entity>> {
        self.entities_of(&self.read_catalog()?, query, |_| true, Copies::none(self))
    }

    fn entities_of(
        &self,
        catalog: &Catalog,
        query: Option<&str>,
        is_wanted: impl Fn(&EntityHead) -> bool,
        mut copies: Copies,
    ) -> Result<Vec<Entity>> {
        let query = query.map(name_key);
        let mut entries = Vec::new();
        for (&id, head) in catalog.entities.iter().filter(|(_, head)| is_wanted(head)) {
            let record = self.read_copied(ENTITIES, id, &head.active, &mut copies)?;
            let entry = head.view(id, head.active.clone(), record);
            if query.as_ref().is_none_or(|query| {
                entry
                    .metadata
                    .all_names()
                    .any(|name| name_key(name).contains(query))
            }) {
                entries.push(entry);
            }
        }
        copies.finish();
        entries.sort_by_cached_key(|entry| (name_key(&entry.metadata.name), entry.id));
        Ok(entries)
    }

    pub fn catalog_entity(&self, id: Uuid, revision: Option<Uuid>) -> Result<Entity> {
        self.require_no_repair_transaction()?;
        let catalog = self.read_catalog()?;
        let head = catalog
            .entities
            .get(&id)
            .ok_or(CatalogError::UnknownEntity(id))?;
        let revision = match revision {
            Some(revision) => head
                .history
                .iter()
                .find(|entry| entry.id == revision)
                .ok_or(CatalogError::UnknownRevision {
                    entity: id,
                    revision,
                })?,
            None => &head.active,
        };
        let entity = self.read_entity(id, head, revision)?;
        self.require_no_repair_transaction()?;
        Ok(entity)
    }

    pub fn catalog_resolve(&self, name: &str, locale: Option<&Locale>) -> Result<NameResolution> {
        self.require_no_repair_transaction()?;
        validate_label(name, "name")?;
        let key = name_key(name);
        let locale = locale.unwrap_or(&self.config.source_locale);
        let mut ids = Vec::new();
        let catalog = self.read_catalog()?;
        let in_use = catalog.entities.iter();
        for (&id, head) in in_use.filter(|(_, head)| head.retired.is_none()) {
            let (_, entry) = self.read_record(ENTITIES, id, &head.active)?;
            let source_name = locale == &self.config.source_locale
                && entry.source_names().any(|form| name_key(form) == key);
            let locale_name = entry
                .locale_forms
                .get(locale.as_str())
                .is_some_and(|forms| forms.iter().any(|form| name_key(form) == key));
            if source_name || locale_name {
                ids.push(id);
            }
        }
        self.require_no_repair_transaction()?;
        Ok(match ids.as_slice() {
            [] => NameResolution::Missing,
            [id] => NameResolution::Unique { entity_id: *id },
            _ => NameResolution::Ambiguous { entity_ids: ids },
        })
    }

    pub fn catalog_candidates(&self) -> Result<Vec<Candidate>> {
        self.require_no_repair_transaction()?;
        let heads = self.read_catalog()?.candidates;
        let mut copies = self.copies(CANDIDATES, heads.len());
        let mut candidates = Vec::with_capacity(heads.len());
        for (&id, head) in &heads {
            let (markdown, metadata) =
                self.read_copied(CANDIDATES, id, &head.current, &mut copies)?;
            candidates.push(head.view(id, head.current.clone(), metadata, markdown));
        }
        copies.finish();
        self.require_no_repair_transaction()?;
        Ok(candidates)
    }

    pub fn catalog_candidate(&self, id: Uuid, revision: Option<Uuid>) -> Result<Candidate> {
        self.require_no_repair_transaction()?;
        let candidate = self.catalog_candidate_for_repair(id, revision)?;
        self.require_no_repair_transaction()?;
        Ok(candidate)
    }

    pub(crate) fn catalog_candidate_for_repair(
        &self,
        id: Uuid,
        revision: Option<Uuid>,
    ) -> Result<Candidate> {
        let catalog = self.read_catalog()?;
        let head = catalog.candidate(id)?;
        let revision = match revision {
            Some(revision) => head
                .history
                .iter()
                .find(|entry| entry.id == revision)
                .ok_or(CatalogError::UnknownRevision {
                    entity: id,
                    revision,
                })?,
            None => &head.current,
        };
        self.read_candidate(id, head, revision)
    }

    pub fn propose_entity(
        &self,
        source: &Path,
        update: Option<(Uuid, CatalogRevision)>,
    ) -> Result<Candidate> {
        let bytes = storage::read(source, MAX_SOURCE_BYTES)?;
        let markdown = utf8(source, &bytes)?;
        self.propose_entity_markdown(markdown, update)
    }

    pub fn propose_wiki_page(
        &self,
        name: String,
        kind: String,
        body: &str,
        update: Option<(Uuid, CatalogRevision)>,
    ) -> Result<Candidate> {
        let mut metadata = if let Some((id, base)) = &update {
            self.catalog_entity(*id, Some(base.id))?.metadata
        } else {
            EntityMetadata {
                schema_version: SCHEMA_VERSION,
                kind: String::new(),
                name: String::new(),
                aliases: Vec::new(),
                locale_forms: BTreeMap::new(),
                properties: BTreeMap::new(),
                evidence: Vec::new(),
            }
        };
        metadata.name = name;
        metadata.kind = kind;
        let header = toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
        self.propose_entity_markdown(&format!("+++\n{header}+++\n{body}"), update)
    }

    /// Records another name for an entity. The author has said that both are the same.
    pub fn add_entity_alias(&self, id: Uuid, alias: &str) -> Result<Entity> {
        let entity = self.catalog_entity(id, None)?;
        if entity
            .metadata
            .all_names()
            .any(|name| name_key(name) == name_key(alias))
        {
            return Ok(entity);
        }
        let body = entity.body()?.to_owned();
        let mut metadata = entity.metadata;
        metadata.aliases.push(alias.to_owned());
        let header = toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
        let candidate = self.propose_entity_markdown(
            &format!("+++\n{header}+++\n{body}"),
            Some((id, entity.revision)),
        )?;
        self.approve_entity_candidate(candidate.id, &candidate.revision)
    }

    /// Takes another name off a page, through the same review as an edited page.
    pub fn remove_entity_alias(&self, id: Uuid, alias: &str) -> Result<Entity> {
        let entity = self.catalog_entity(id, None)?;
        let is_alias = |name: &String| name_key(name) == name_key(alias);
        if !entity.metadata.aliases.iter().any(is_alias) {
            return Ok(entity);
        }
        let body = entity.body()?.to_owned();
        let mut metadata = entity.metadata;
        metadata.aliases.retain(|name| !is_alias(name));
        let header = toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
        let candidate = self.propose_entity_markdown(
            &format!("+++\n{header}+++\n{body}"),
            Some((id, entity.revision)),
        )?;
        self.approve_entity_candidate(candidate.id, &candidate.revision)
    }

    pub(crate) fn propose_entity_markdown(
        &self,
        markdown: &str,
        update: Option<(Uuid, CatalogRevision)>,
    ) -> Result<Candidate> {
        if markdown.len() as u64 > MAX_SOURCE_BYTES {
            return Err(crate::Error::TooLarge {
                path: self.root.join(CANDIDATES),
                max_bytes: MAX_SOURCE_BYTES,
            });
        }
        let metadata = parse_record(markdown)?;
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        let (entity_id, base) = update.map_or_else(
            || (Uuid::new_v4(), None),
            |(entity, base)| (entity, Some(base)),
        );
        catalog.require_base(entity_id, base.as_ref())?;
        if let Some(base) = &base {
            self.read_record(ENTITIES, entity_id, base)?;
        }
        self.validate_catalog_evidence(&metadata.evidence)?;
        let id = Uuid::new_v4();
        let revision = self.write_record(CANDIDATES, id, markdown.as_bytes())?;
        let head = CandidateHead {
            entity_id,
            status: CandidateStatus::Pending,
            base,
            current: revision.clone(),
            history: vec![revision],
            approved_revision: None,
        };
        let view = head.view(id, head.current.clone(), metadata, markdown.to_owned());
        catalog.candidates.insert(id, head);
        self.write_catalog(&catalog)?;
        Ok(view)
    }

    pub fn revise_entity_candidate(
        &self,
        id: Uuid,
        expected: &CatalogRevision,
        source: &Path,
    ) -> Result<Candidate> {
        let bytes = storage::read(source, MAX_SOURCE_BYTES)?;
        let markdown = utf8(source, &bytes)?;
        let metadata = parse_record(markdown)?;
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        let head = catalog.candidate(id)?;
        head.require_open(id, expected)?;
        catalog.require_base(head.entity_id, head.base.as_ref())?;
        self.validate_catalog_evidence(&metadata.evidence)?;
        let head = catalog
            .candidates
            .get_mut(&id)
            .expect("candidate was just checked");
        if head.current.sha256 != ContentHash::of(&bytes) {
            head.current = self.write_record(CANDIDATES, id, &bytes)?;
            head.history.push(head.current.clone());
        }
        head.status = CandidateStatus::Pending;
        let view = head.view(id, head.current.clone(), metadata, markdown.to_owned());
        self.write_catalog(&catalog)?;
        Ok(view)
    }

    pub fn defer_entity_candidate(
        &self,
        id: Uuid,
        expected: &CatalogRevision,
    ) -> Result<Candidate> {
        self.set_candidate_status(id, expected, CandidateStatus::Deferred)
    }

    pub fn reject_entity_candidate(
        &self,
        id: Uuid,
        expected: &CatalogRevision,
    ) -> Result<Candidate> {
        self.set_candidate_status(id, expected, CandidateStatus::Rejected)
    }

    pub fn approve_entity_candidate(&self, id: Uuid, expected: &CatalogRevision) -> Result<Entity> {
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        let head = catalog.candidate(id)?;
        head.require_revision(id, expected)?;
        if let Some(approved) = &head.approved_revision {
            let entity = catalog
                .entities
                .get(&head.entity_id)
                .ok_or(CatalogError::UnknownEntity(head.entity_id))?;
            return self.read_entity(head.entity_id, entity, approved);
        }
        head.require_open(id, expected)?;
        let entity_id = head.entity_id;
        catalog.require_base(entity_id, head.base.as_ref())?;
        if let Some(base) = &head.base {
            self.read_record(ENTITIES, entity_id, base)?;
        }
        let (markdown, metadata) = self.read_record(CANDIDATES, id, expected)?;
        if head
            .base
            .as_ref()
            .is_some_and(|base| base.sha256 == expected.sha256)
        {
            return Err(CatalogError::UnchangedEntity.into());
        }
        self.validate_catalog_evidence(&metadata.evidence)?;
        let revision = self.write_record(ENTITIES, entity_id, markdown.as_bytes())?;
        let entity = catalog
            .entities
            .entry(entity_id)
            .or_insert_with(|| EntityHead {
                active: revision.clone(),
                history: Vec::new(),
                retired: None,
            });
        entity.active = revision.clone();
        entity.history.push(revision.clone());
        let view = Entity {
            id: entity_id,
            revision: revision.clone(),
            history: entity.history.clone(),
            metadata,
            markdown,
        };
        let candidate = catalog
            .candidates
            .get_mut(&id)
            .expect("candidate was just checked");
        candidate.status = CandidateStatus::Approved;
        candidate.approved_revision = Some(revision);
        self.write_catalog(&catalog)?;
        Ok(view)
    }

    fn set_candidate_status(
        &self,
        id: Uuid,
        expected: &CatalogRevision,
        status: CandidateStatus,
    ) -> Result<Candidate> {
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        let head = catalog
            .candidates
            .get_mut(&id)
            .ok_or(CatalogError::UnknownCandidate(id))?;
        head.require_revision(id, expected)?;
        if head.status == status {
            return self.read_candidate(id, head, expected);
        }
        head.require_open(id, expected)?;
        head.status = status;
        let view = self.read_candidate(id, head, expected)?;
        self.write_catalog(&catalog)?;
        Ok(view)
    }

    fn read_catalog(&self) -> Result<Catalog> {
        let path = self.checked_file_path(CATALOG)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Catalog {
                schema_version: SCHEMA_VERSION,
                entities: BTreeMap::new(),
                candidates: BTreeMap::new(),
            });
        }
        let catalog: Catalog = serde_json::from_slice(&storage::read(&path, MAX_METADATA_BYTES)?)?;
        check_version("entity catalog", catalog.schema_version)?;
        catalog.validate_history()?;
        Ok(catalog)
    }

    fn write_catalog(&self, catalog: &Catalog) -> Result<()> {
        let path = self.checked_file_path(CATALOG)?;
        storage::mkdir(&self.path(BIBLE)?)?;
        write_json(&path, catalog, true)?;
        storage::sync_parent(&path)
    }

    fn record_path(&self, folder: &str, owner: Uuid, revision: Uuid) -> Result<PathBuf> {
        self.checked_file_path(&record_name(folder, owner, revision))
    }

    fn write_record(&self, folder: &str, owner: Uuid, bytes: &[u8]) -> Result<CatalogRevision> {
        storage::mkdir(&self.path(BIBLE)?)?;
        storage::mkdir(&self.path(folder)?)?;
        storage::mkdir(&self.path(&format!("{folder}/{owner}"))?)?;
        let revision = CatalogRevision {
            id: Uuid::new_v4(),
            sha256: ContentHash::of(bytes),
        };
        let path = self.record_path(folder, owner, revision.id)?;
        storage::write(&path, bytes, false)?;
        storage::sync_parent(&path)?;
        Ok(revision)
    }

    fn read_record(
        &self,
        folder: &str,
        owner: Uuid,
        revision: &CatalogRevision,
    ) -> Result<(String, EntityMetadata)> {
        self.read_copied(folder, owner, revision, &mut Copies::none(self))
    }

    /// A record of a list, checked against the hash of its revision wherever it comes from.
    fn read_copied(
        &self,
        folder: &str,
        owner: Uuid,
        revision: &CatalogRevision,
        copies: &mut Copies,
    ) -> Result<(String, EntityMetadata)> {
        let name = record_name(folder, owner, revision.id);
        let bytes = copies.read(&name, MAX_SOURCE_BYTES)?;
        if ContentHash::of(&bytes) != revision.sha256 {
            return Err(CatalogError::CorruptRecord(revision.id).into());
        }
        let markdown = utf8(&self.root.join(&name), &bytes)?;
        Ok((markdown.to_owned(), parse_record(markdown)?))
    }

    fn read_entity(
        &self,
        id: Uuid,
        head: &EntityHead,
        revision: &CatalogRevision,
    ) -> Result<Entity> {
        let record = self.read_record(ENTITIES, id, revision)?;
        Ok(head.view(id, revision.clone(), record))
    }

    fn read_candidate(
        &self,
        id: Uuid,
        head: &CandidateHead,
        revision: &CatalogRevision,
    ) -> Result<Candidate> {
        let (markdown, metadata) = self.read_record(CANDIDATES, id, revision)?;
        Ok(head.view(id, revision.clone(), metadata, markdown))
    }

    fn validate_catalog_evidence(&self, references: &[SourceRef]) -> Result<()> {
        if references.is_empty() {
            return Ok(());
        }
        let mut evidence = Evidence::new(self)?;
        let mut seen = HashSet::new();
        for reference in references {
            if !seen.insert((
                reference.document_id,
                reference.block_id,
                reference.byte_range.start,
                reference.byte_range.end,
            )) {
                return Err(CatalogError::DuplicateEvidence(reference.block_id).into());
            }
            if evidence.state(reference)? != ReferenceState::Current {
                return Err(CatalogError::StaleEvidence(reference.block_id).into());
            }
        }
        Ok(())
    }
}

impl Catalog {
    fn validate_history(&self) -> Result<()> {
        for (&id, entity) in &self.entities {
            if entity.history.last() != Some(&entity.active) {
                return Err(CatalogError::InvalidHistory(id).into());
            }
        }
        for (&id, candidate) in &self.candidates {
            let valid_approval = match &candidate.approved_revision {
                Some(revision) => {
                    candidate.status == CandidateStatus::Approved
                        && self
                            .entities
                            .get(&candidate.entity_id)
                            .is_some_and(|entity| entity.history.contains(revision))
                }
                None => candidate.status != CandidateStatus::Approved,
            };
            if !valid_approval || candidate.history.last() != Some(&candidate.current) {
                return Err(CatalogError::InvalidHistory(id).into());
            }
        }
        Ok(())
    }

    fn candidate(&self, id: Uuid) -> Result<&CandidateHead> {
        Ok(self
            .candidates
            .get(&id)
            .ok_or(CatalogError::UnknownCandidate(id))?)
    }

    fn require_base(&self, entity: Uuid, expected: Option<&CatalogRevision>) -> Result<()> {
        let head = self.entities.get(&entity);
        if head.map(|head| &head.active) != expected
            || head.is_some_and(|head| head.retired.is_some())
        {
            return Err(CatalogError::StaleEntity(entity).into());
        }
        Ok(())
    }
}

fn record_name(folder: &str, owner: Uuid, revision: Uuid) -> String {
    format!("{folder}/{owner}/{revision}.md")
}

impl EntityHead {
    fn view(
        &self,
        id: Uuid,
        revision: CatalogRevision,
        (markdown, metadata): (String, EntityMetadata),
    ) -> Entity {
        Entity {
            id,
            revision,
            history: self.history.clone(),
            metadata,
            markdown,
        }
    }
}

impl CandidateHead {
    fn view(
        &self,
        id: Uuid,
        revision: CatalogRevision,
        metadata: EntityMetadata,
        markdown: String,
    ) -> Candidate {
        Candidate {
            id,
            entity_id: self.entity_id,
            status: self.status,
            base: self.base.clone(),
            revision,
            current_revision: self.current.clone(),
            history: self.history.clone(),
            approved_revision: self.approved_revision.clone(),
            metadata,
            markdown,
        }
    }

    fn require_revision(&self, id: Uuid, expected: &CatalogRevision) -> Result<()> {
        if &self.current != expected {
            return Err(CatalogError::StaleCandidate(id).into());
        }
        Ok(())
    }

    fn require_open(&self, id: Uuid, expected: &CatalogRevision) -> Result<()> {
        self.require_revision(id, expected)?;
        if matches!(
            self.status,
            CandidateStatus::Approved | CandidateStatus::Rejected
        ) {
            return Err(CatalogError::ResolvedCandidate(id).into());
        }
        Ok(())
    }
}

fn parse_record(markdown: &str) -> Result<EntityMetadata> {
    let metadata: EntityMetadata =
        toml::from_str(split_record(markdown)?.0).map_err(CatalogError::from)?;
    check_version("entity Markdown", metadata.schema_version)?;
    validate_label(&metadata.kind, "entity type")?;
    validate_names(metadata.source_names())?;
    for (locale, forms) in &metadata.locale_forms {
        if !locale
            .parse::<Locale>()
            .is_ok_and(|parsed| parsed.as_str() == locale)
            || forms.is_empty()
        {
            return Err(CatalogError::InvalidLocale(locale.clone()).into());
        }
        validate_names(forms.iter().map(String::as_str))?;
    }
    Ok(metadata)
}

impl EntityMetadata {
    pub(crate) fn source_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    pub fn all_names(&self) -> impl Iterator<Item = &str> {
        self.source_names()
            .chain(self.locale_forms.values().flatten().map(String::as_str))
    }
}

pub(crate) fn entity_body(markdown: &str) -> Result<&str> {
    Ok(split_record(markdown)?.1)
}

fn split_record(markdown: &str) -> std::result::Result<(&str, &str), CatalogError> {
    let text = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let (marker, after) = text
        .split_once('\n')
        .ok_or(CatalogError::MissingFrontMatter)?;
    if marker.trim_end_matches('\r') != "+++" {
        return Err(CatalogError::MissingFrontMatter);
    }
    let mut offset = 0;
    for line in after.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "+++" {
            return Ok((&after[..offset], &after[offset + line.len()..]));
        }
        offset += line.len();
    }
    Err(CatalogError::MissingFrontMatter)
}

fn validate_label(name: &str, field: &'static str) -> std::result::Result<(), CatalogError> {
    if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
        return Err(CatalogError::InvalidLabel(field));
    }
    Ok(())
}

pub fn name_key(name: &str) -> String {
    name.split_whitespace()
        .map(|part| {
            part.nfc()
                .flat_map(char::to_lowercase)
                .nfc()
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_names<'a>(
    names: impl Iterator<Item = &'a str>,
) -> std::result::Result<(), CatalogError> {
    let mut seen = HashSet::new();
    for name in names {
        validate_label(name, "name or alias")?;
        if !seen.insert(name_key(name)) {
            return Err(CatalogError::DuplicateName(name.to_owned()));
        }
    }
    Ok(())
}

impl Project {
    pub(crate) fn catalog_ids(&self) -> Result<Vec<Uuid>> {
        let catalog = self.read_catalog()?;
        Ok(catalog
            .entities
            .into_keys()
            .chain(catalog.candidates.into_keys())
            .collect())
    }

    /// Takes the pages of several books, after those of the project itself. Pages that become
    /// one keep all their revisions, and the last one says what both said.
    pub(crate) fn absorb_catalogs(
        &self,
        sources: &[MergeSource],
        relabel: &mut Relabel,
    ) -> Result<()> {
        let mut whole = Catalog {
            schema_version: SCHEMA_VERSION,
            entities: BTreeMap::new(),
            candidates: BTreeMap::new(),
        };
        let mut joined: BTreeMap<Uuid, Vec<(&str, String, EntityMetadata)>> = BTreeMap::new();
        let mut current: BTreeMap<Uuid, Vec<CatalogRevision>> = BTreeMap::new();
        let mut is_changed = false;
        for (index, source) in sources.iter().enumerate() {
            let project = &source.project;
            let catalog = project.read_catalog()?;
            is_changed |=
                index > 0 && !(catalog.entities.is_empty() && catalog.candidates.is_empty());
            let kept = |id: Uuid| relabel.ids.get(&id).copied().unwrap_or(id);
            for (id, mut head) in catalog.entities {
                if let Some(joined) = head.retired.as_mut().and_then(|item| item.joined.as_mut()) {
                    joined.page = kept(joined.page);
                }
                for revision in head.history.iter().filter(|_| index > 0) {
                    let (markdown, _) = project.read_record(ENTITIES, id, revision)?;
                    self.keep_record(ENTITIES, kept(id), revision, &markdown)?;
                }
                let (markdown, metadata) = project.read_record(ENTITIES, id, &head.active)?;
                let page = (source.title.as_str(), markdown, metadata);
                joined.entry(kept(id)).or_default().push(page);
                if index > 0 {
                    current
                        .entry(kept(id))
                        .or_default()
                        .push(head.active.clone());
                }
                match whole.entities.entry(kept(id)) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(head);
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        let known = entry.get_mut();
                        let place = known.history.len() - 1;
                        known.history.splice(place..place, head.history);
                    }
                }
            }
            for (id, mut head) in catalog.candidates {
                for revision in head.history.iter().filter(|_| index > 0) {
                    let (markdown, _) = project.read_record(CANDIDATES, id, revision)?;
                    self.keep_record(CANDIDATES, id, revision, &markdown)?;
                }
                head.entity_id = kept(head.entity_id);
                whole.candidates.insert(id, head);
            }
        }
        for (id, pages) in joined {
            if pages.len() > 1 {
                let head = whole.entities.get_mut(&id).expect("a joined page is known");
                if let Some(page) = join_pages(pages)? {
                    self.make_folder(ENTITIES, id)?;
                    head.active = self.write_record(ENTITIES, id, page.as_bytes())?;
                    head.history.push(head.active.clone());
                }
                let revision = head.active.clone();
                // What was up to date with a page that joins is up to date with the result.
                for old in current.remove(&id).unwrap_or_default() {
                    relabel.pages.insert(old.id, (old.sha256, revision.clone()));
                }
            }
        }
        if !is_changed {
            return Ok(());
        }
        storage::mkdir(&self.path(BIBLE)?)?;
        self.write_catalog(&whole)
    }

    fn keep_record(
        &self,
        folder: &str,
        owner: Uuid,
        revision: &CatalogRevision,
        markdown: &str,
    ) -> Result<()> {
        self.make_folder(folder, owner)?;
        let path = self.record_path(folder, owner, revision.id)?;
        storage::write(&path, markdown.as_bytes(), false)
    }

    fn make_folder(&self, folder: &str, owner: Uuid) -> Result<()> {
        storage::mkdir(&self.path(BIBLE)?)?;
        storage::mkdir(&self.path(folder)?)?;
        storage::mkdir(&self.path(&format!("{folder}/{owner}"))?)
    }
}

/// One page out of several about the same subject. The first gives the title and the kind.
/// Nothing said is dropped: a property that differs is kept beside the first with its book.
/// None when the others add nothing to the first.
fn join_pages(pages: Vec<(&str, String, EntityMetadata)>) -> Result<Option<String>> {
    let mut pages = pages.into_iter();
    let (_, markdown, mut metadata) = pages.next().expect("a page is joined to another");
    let mut body = entity_body(&markdown)?.to_owned();
    let before = (toml::to_string(&metadata).ok(), body.clone());
    for (book, markdown, other) in pages {
        let mut names: HashSet<_> = metadata.source_names().map(name_key).collect();
        for name in other.source_names() {
            if names.insert(name_key(name)) {
                metadata.aliases.push(name.to_owned());
            }
        }
        for (locale, forms) in &other.locale_forms {
            let known = metadata.locale_forms.entry(locale.clone()).or_default();
            for form in forms {
                if known.iter().all(|name| name_key(name) != name_key(form)) {
                    known.push(form.clone());
                }
            }
        }
        for (key, value) in other.properties {
            match metadata.properties.get(&key) {
                None => {
                    metadata.properties.insert(key, value);
                }
                Some(known) if *known == value => {}
                Some(_) => {
                    metadata.properties.insert(format!("{key} ({book})"), value);
                }
            }
        }
        for source in other.evidence {
            if !metadata.evidence.contains(&source) {
                metadata.evidence.push(source);
            }
        }
        let text = entity_body(&markdown)?.trim();
        if !text.is_empty() && !body.contains(text) {
            let before = body.trim_end();
            let gap = if before.is_empty() { "" } else { "\n\n" };
            body = format!("{before}{gap}## {book}\n\n{text}\n");
        }
    }
    let header = toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
    if before == (Some(header.clone()), body.clone()) {
        return Ok(None);
    }
    let page = format!("+++\n{header}+++\n{body}");
    parse_record(&page)?;
    Ok(Some(page))
}
