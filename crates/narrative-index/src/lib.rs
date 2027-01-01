use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{Manifest, Project, Revision};
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior, params};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub mod knowledge;

const INDEX_VERSION: i32 = 2;
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"NARS");
const MAX_QUERY_BYTES: usize = 1024;
const PREVIEW_CHARS: usize = 240;
pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 100;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error("manuscript search database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error(
        "unsupported database in .narrative/index.sqlite (application ID {application_id}, version {version})"
    )]
    UnsupportedIndex { application_id: i32, version: i32 },
    #[error("the manuscript index contains a result outside its recorded source revision")]
    InvalidHit,
    #[error(
        "search query must contain a letter or number and use at most {MAX_QUERY_BYTES} UTF-8 bytes"
    )]
    InvalidQuery,
    #[error("search limit must be between 1 and {MAX_LIMIT}")]
    InvalidLimit,
    #[error("the scoped manuscript revision changed before lexical search")]
    StaleScope,
    #[error("knowledge index JSON: {0}")]
    KnowledgeJson(#[from] serde_json::Error),
    #[error("the knowledge projection contains a reference outside its portable document")]
    InvalidKnowledgeReference,
    #[error("the knowledge reference scope is stale or unresolved")]
    StaleKnowledgeScope,
    #[error("the knowledge reference grant has the wrong project or approval scope")]
    InvalidKnowledgeGrant,
    #[error("the scoped knowledge references could not be verified")]
    KnowledgeUnavailable,
}

#[derive(Debug, Serialize)]
pub struct SearchResults {
    pub schema_version: u32,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub file_name: String,
    pub chapter: usize,
    pub scene: usize,
    pub block: usize,
    pub scene_id: Uuid,
    pub scene_layout_resolved: bool,
    pub source_ref: SourceRef,
    pub preview: String,
    pub preview_truncated: bool,
}

/// Synchronize with the latest recorded revision of every imported chapter.
/// Returns the number of chapters whose text was indexed in this call.
pub fn refresh(project: &Project) -> Result<usize, Error> {
    or_afresh(project, || refresh_once(project))
}

fn refresh_once(project: &Project) -> Result<usize, Error> {
    // One index holds every book of a saga, whichever of them is asked for.
    let project = &project.whole();
    let mut connection = open(project)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let manifest = project.manifest()?;
    let updated = synchronize(&transaction, project, &manifest)?;
    transaction.commit()?;
    Ok(updated)
}

pub fn search(project: &Project, query: &str, limit: usize) -> Result<SearchResults, Error> {
    search_scoped(project, &literal_phrase(query)?, limit, None)
}

/// The paragraphs that share the most telling words with `words`, each matched as the beginning
/// of a word, without case or accents.
pub fn search_words(
    project: &Project,
    words: &[String],
    limit: usize,
) -> Result<SearchResults, Error> {
    let terms = words
        .iter()
        .map(|word| Ok(format!("{} *", literal_phrase(word)?)))
        .collect::<Result<Vec<_>, Error>>()?;
    if terms.is_empty() || words.iter().map(String::len).sum::<usize>() > MAX_QUERY_BYTES {
        return Err(Error::InvalidQuery);
    }
    search_scoped(project, &terms.join(" OR "), limit, None)
}

pub struct EarlierScenes<'a> {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: &'a ContentHash,
    /// One-based scene number. Only earlier scenes can match.
    pub before_scene: usize,
}

pub fn search_earlier_scenes(
    project: &Project,
    scope: EarlierScenes<'_>,
    query: &str,
    limit: usize,
) -> Result<SearchResults, Error> {
    search_scoped(project, &literal_phrase(query)?, limit, Some(scope))
}

fn search_scoped(
    project: &Project,
    expression: &str,
    limit: usize,
    scope: Option<EarlierScenes<'_>>,
) -> Result<SearchResults, Error> {
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(Error::InvalidLimit);
    }
    or_afresh(project, || {
        search_once(project, expression, limit, scope.as_ref())
    })
}

fn search_once(
    project: &Project,
    expression: &str,
    limit: usize,
    scope: Option<&EarlierScenes<'_>>,
) -> Result<SearchResults, Error> {
    let view = project;
    let project = &view.whole();
    let mut connection = open(project)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let manifest = project.manifest()?;
    if let Some(scope) = scope {
        let valid = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == scope.document_id)
            .and_then(|chapter| chapter.latest())
            .is_some_and(|revision| {
                revision.id == scope.revision_id
                    && revision.sha256 == *scope.revision_sha256
                    && revision.scene_layout_resolved()
                    && (1..=revision.scenes.len()).contains(&scope.before_scene)
            });
        if !valid {
            return Err(Error::StaleScope);
        }
    }
    synchronize(&transaction, project, &manifest)?;

    let span = view.span_in(&manifest);
    let positions = matches(&transaction, expression, limit, scope, &span)?;
    transaction.commit()?;
    let mut hits = materialize_hits(project, &manifest, positions)?;
    for hit in &mut hits {
        hit.chapter -= span.start;
    }
    Ok(SearchResults {
        schema_version: SCHEMA_VERSION,
        hits,
    })
}

/// Does the work again with a new index when the one there is damaged. Everything in it comes from
/// the project. The damaged file is kept aside, in case it was something else.
fn or_afresh<T>(project: &Project, work: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
    let error = match work() {
        Err(Error::Database(error)) => error,
        other => return other,
    };
    if !matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    ) {
        return Err(error.into());
    }
    let path = project.search_database_path()?;
    let beside = |suffix: &str| {
        let mut name = path.clone().into_os_string();
        name.push(suffix);
        PathBuf::from(name)
    };
    if fs::rename(&path, beside("-damaged")).is_err() {
        return Err(error.into());
    }
    for suffix in ["-journal", "-wal", "-shm"] {
        // What was left of the old index must not be read into the new one.
        if fs::remove_file(beside(suffix)).is_err() && beside(suffix).exists() {
            return Err(error.into());
        }
    }
    work()
}

fn open(project: &Project) -> Result<Connection, Error> {
    let connection = Connection::open_with_flags(
        project.search_database_path()?,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "trusted_schema", false)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(connection)
}

fn initialize(transaction: &Transaction<'_>) -> Result<(), Error> {
    let application_id: i32 =
        transaction.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match (application_id, version) {
        (APPLICATION_ID, INDEX_VERSION) => Ok(()),
        (APPLICATION_ID, 1) => {
            transaction.execute_batch(include_str!("knowledge/schema.sql"))?;
            transaction.pragma_update(None, "user_version", INDEX_VERSION)?;
            Ok(())
        }
        (0, 0)
            if !transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema)",
                [],
                |row| row.get::<_, bool>(0),
            )? =>
        {
            transaction.execute_batch(include_str!("schema.sql"))?;
            transaction.execute_batch(include_str!("knowledge/schema.sql"))?;
            transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
            transaction.pragma_update(None, "user_version", INDEX_VERSION)?;
            Ok(())
        }
        _ => Err(Error::UnsupportedIndex {
            application_id,
            version,
        }),
    }
}

struct IndexedChapter {
    revision_id: Uuid,
    sha256: String,
    position: usize,
}

fn synchronize(
    transaction: &Transaction<'_>,
    project: &Project,
    manifest: &Manifest,
) -> Result<usize, Error> {
    initialize(transaction)?;
    let mut select = transaction.prepare(
        "SELECT document_id, revision_id, revision_sha256, chapter_index FROM indexed_documents",
    )?;
    let mut previous = select
        .query_map([], |row| {
            Ok((
                row.get::<_, Uuid>(0)?,
                IndexedChapter {
                    revision_id: row.get(1)?,
                    sha256: row.get(2)?,
                    position: row.get::<_, u32>(3)? as usize,
                },
            ))
        })?
        .collect::<Result<HashMap<_, _>, _>>()?;

    let mut updated = 0;
    for (position, chapter) in manifest.chapters.iter().enumerate() {
        let revision = chapter
            .latest()
            .ok_or_else(|| narrative_project::Error::MissingRevision(chapter.file_name.clone()))?;
        let document_id = chapter.document_id;
        if let Some(record) = previous.remove(&document_id) {
            if record.revision_id == revision.id && record.sha256 == revision.sha256.as_str() {
                if record.position != position {
                    transaction.execute(
                        "UPDATE indexed_documents SET chapter_index = ?1 WHERE document_id = ?2",
                        params![position as i64, document_id],
                    )?;
                }
                continue;
            }
            remove_chapter(transaction, document_id)?;
        }
        index_chapter(transaction, project, position, document_id, revision)?;
        updated += 1;
    }
    for document_id in previous.into_keys() {
        remove_chapter(transaction, document_id)?;
    }
    Ok(updated)
}

fn remove_chapter(transaction: &Transaction<'_>, document_id: Uuid) -> Result<(), Error> {
    transaction.execute(
        "DELETE FROM manuscript_fts WHERE rowid IN (
            SELECT id FROM indexed_blocks WHERE document_id = ?1
        )",
        [document_id],
    )?;
    transaction.execute(
        "DELETE FROM indexed_documents WHERE document_id = ?1",
        [document_id],
    )?;
    Ok(())
}

fn index_chapter(
    transaction: &Transaction<'_>,
    project: &Project,
    position: usize,
    document_id: Uuid,
    revision: &Revision,
) -> Result<(), Error> {
    let source = project.load_snapshot(revision)?;
    transaction.execute(
        "INSERT INTO indexed_documents
         (document_id, revision_id, revision_sha256, chapter_index) VALUES (?1, ?2, ?3, ?4)",
        params![
            document_id,
            revision.id,
            revision.sha256.as_str(),
            position as i64
        ],
    )?;
    let mut insert_block = transaction.prepare_cached(
        "INSERT INTO indexed_blocks (document_id, scene_index, block_index)
         VALUES (?1, ?2, ?3) RETURNING id",
    )?;
    let mut insert_text = transaction
        .prepare_cached("INSERT INTO manuscript_fts (rowid, search_text) VALUES (?1, ?2)")?;
    for (scene_index, scene) in revision.scenes.iter().enumerate() {
        for (block_index, block) in scene.blocks.iter().enumerate() {
            let text = block.byte_range.slice(&source).ok_or(Error::InvalidHit)?;
            let normalized: String = text.nfc().collect();
            let id: i64 = insert_block.query_row(
                params![document_id, scene_index as i64, block_index as i64],
                |row| row.get(0),
            )?;
            insert_text.execute(params![id, normalized])?;
        }
    }
    Ok(())
}

fn literal_phrase(query: &str) -> Result<String, Error> {
    if query.len() > MAX_QUERY_BYTES
        || query.contains('\0')
        || !query.chars().any(char::is_alphanumeric)
    {
        return Err(Error::InvalidQuery);
    }
    let normalized: String = query.trim().nfc().collect();
    Ok(format!("\"{}\"", normalized.replace('"', "\"\"")))
}

struct Position {
    document_id: Uuid,
    chapter_index: usize,
    scene_index: usize,
    block_index: usize,
}

fn matches(
    transaction: &Transaction<'_>,
    expression: &str,
    limit: usize,
    scope: Option<&EarlierScenes<'_>>,
    chapters: &Range<usize>,
) -> Result<Vec<Position>, Error> {
    let mut select = transaction.prepare(
        "SELECT d.document_id, d.chapter_index, b.scene_index, b.block_index
         FROM manuscript_fts
         JOIN indexed_blocks b ON b.id = manuscript_fts.rowid
         JOIN indexed_documents d ON d.document_id = b.document_id
         WHERE manuscript_fts MATCH ?1
           AND (?3 IS NULL OR (d.document_id = ?3 AND b.scene_index < ?4))
           AND d.chapter_index >= ?5 AND d.chapter_index < ?6
         ORDER BY rank, d.chapter_index, b.scene_index, b.block_index
         LIMIT ?2",
    )?;
    let rows = select.query_map(
        params![
            expression,
            limit as i64,
            scope.map(|scope| scope.document_id),
            scope.map(|scope| (scope.before_scene - 1) as i64),
            chapters.start as i64,
            chapters.end as i64,
        ],
        |row| {
            Ok(Position {
                document_id: row.get(0)?,
                chapter_index: row.get::<_, u32>(1)? as usize,
                scene_index: row.get::<_, u32>(2)? as usize,
                block_index: row.get::<_, u32>(3)? as usize,
            })
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn materialize_hits(
    project: &Project,
    manifest: &Manifest,
    positions: Vec<Position>,
) -> Result<Vec<SearchHit>, Error> {
    // Load and verify one snapshot at a time even when ranking interleaves chapters.
    let mut by_chapter = BTreeMap::<_, Vec<_>>::new();
    for (rank, position) in positions.into_iter().enumerate() {
        by_chapter
            .entry(position.chapter_index)
            .or_default()
            .push((rank, position));
    }
    let mut hits = Vec::new();
    for (chapter_index, positions) in by_chapter {
        let chapter = manifest
            .chapters
            .get(chapter_index)
            .ok_or(Error::InvalidHit)?;
        let revision = chapter.latest().ok_or(Error::InvalidHit)?;
        let source = project.load_snapshot(revision)?;
        for (rank, position) in positions {
            if position.document_id != chapter.document_id {
                return Err(Error::InvalidHit);
            }
            let scene = revision
                .scenes
                .get(position.scene_index)
                .ok_or(Error::InvalidHit)?;
            let block = scene
                .blocks
                .get(position.block_index)
                .ok_or(Error::InvalidHit)?;
            let text = block.byte_range.slice(&source).ok_or(Error::InvalidHit)?;
            let mut chars = text.chars();
            let preview = chars.by_ref().take(PREVIEW_CHARS).collect();
            hits.push((
                rank,
                SearchHit {
                    file_name: chapter.file_name.clone(),
                    chapter: chapter_index + 1,
                    scene: position.scene_index + 1,
                    block: position.block_index + 1,
                    scene_id: scene.id,
                    scene_layout_resolved: revision.scene_layout_resolved(),
                    source_ref: revision.source_ref(chapter.document_id, block),
                    preview,
                    preview_truncated: chars.next().is_some(),
                },
            ));
        }
    }
    hits.sort_unstable_by_key(|(rank, _)| *rank);
    Ok(hits.into_iter().map(|(_, hit)| hit).collect())
}
