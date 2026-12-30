use crate::{Error, initialize, open};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Project,
    knowledge::{Branch, KnowledgeSnapshot, Provenance, Records, SupportState},
};
use rusqlite::{OptionalExtension, Statement, Transaction, TransactionBehavior, params};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refresh {
    Unchanged,
    Appended,
    Rebuilt,
}

/// Refreshes the author-local index from the current portable document.
pub fn refresh(project: &Project) -> Result<Refresh, Error> {
    let mut connection = open(project)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    initialize(&transaction)?;
    let snapshot = project.load_knowledge()?;
    let refresh = synchronize(&transaction, project.config().project_id, snapshot.as_ref())?;
    transaction.commit()?;
    Ok(refresh)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    properties: usize,
    revisions: usize,
    usages: usize,
}

impl Counts {
    fn of(records: &Records) -> Self {
        Self {
            properties: records.properties.len(),
            revisions: records.assertions.len(),
            usages: records.usages.len(),
        }
    }

    fn prefix(self, records: &Records) -> Result<Option<ContentHash>, Error> {
        let Some(properties) = records.properties.get(..self.properties) else {
            return Ok(None);
        };
        let Some(assertions) = records.assertions.get(..self.revisions) else {
            return Ok(None);
        };
        let Some(usages) = records.usages.get(..self.usages) else {
            return Ok(None);
        };
        Ok(Some(ContentHash::of(&serde_json::to_vec(&(
            properties, assertions, usages,
        ))?)))
    }
}

struct Generation {
    project_id: Uuid,
    document: Option<String>,
    prefix: String,
    counts: Counts,
}

pub(super) fn synchronize(
    transaction: &Transaction<'_>,
    project_id: Uuid,
    snapshot: Option<&KnowledgeSnapshot>,
) -> Result<Refresh, Error> {
    let previous = transaction.query_row(
        "SELECT project_id, document_sha256, prefix_sha256, property_count, revision_count, usage_count
         FROM knowledge_generation WHERE singleton = 1",
        [],
        |row| Ok(Generation {
            project_id: row.get(0)?,
            document: row.get(1)?,
            prefix: row.get(2)?,
            counts: Counts {
                properties: row.get::<_, u32>(3)? as usize,
                revisions: row.get::<_, u32>(4)? as usize,
                usages: row.get::<_, u32>(5)? as usize,
            },
        }),
    ).optional()?.filter(|generation| generation.project_id == project_id);
    let document = snapshot.map(|snapshot| snapshot.sha256.as_str());
    if previous
        .as_ref()
        .is_some_and(|generation| generation.document.as_deref() == document)
    {
        return Ok(Refresh::Unchanged);
    }
    let mut counts = Counts::default();
    let mut prefix = ContentHash::of(b"");
    let mut start = Counts::default();
    let mut refresh = Refresh::Rebuilt;
    if let Some(snapshot) = snapshot {
        let records = &snapshot.records;
        if let Some(generation) = &previous
            && generation
                .counts
                .prefix(records)?
                .is_some_and(|hash| hash.as_str() == generation.prefix)
        {
            start = generation.counts;
            refresh = if start == Counts::of(records) {
                Refresh::Unchanged
            } else {
                Refresh::Appended
            };
        }
        counts = Counts::of(records);
        prefix = counts
            .prefix(records)?
            .expect("complete counts come from these records");
    }
    if refresh == Refresh::Rebuilt {
        transaction.execute("DELETE FROM knowledge_properties", [])?;
    }
    if let Some(snapshot) = snapshot {
        project_tail(transaction, &snapshot.records, start)?;
    }
    transaction.execute(
        "INSERT OR REPLACE INTO knowledge_generation
         (singleton, project_id, document_sha256, prefix_sha256, property_count, revision_count, usage_count)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project_id, document, prefix.as_str(),
            counts.properties as i64, counts.revisions as i64, counts.usages as i64
        ],
    )?;
    Ok(refresh)
}

fn project_tail(
    transaction: &Transaction<'_>,
    records: &Records,
    start: Counts,
) -> Result<(), Error> {
    let mut insert_property =
        transaction.prepare("INSERT INTO knowledge_properties (id) VALUES (?1)")?;
    for property in &records.properties[start.properties..] {
        insert_property.execute([property.id])?;
    }
    let mut insert_revision = transaction.prepare(
        "INSERT INTO knowledge_revisions (id, property_id, assertion_id, revision_number) VALUES (?1, ?2, ?3, ?4)"
    )?;
    let mut insert_link = transaction.prepare(
        "INSERT INTO knowledge_links
         (kind, ordinal, support_ordinal, property_id, revision_id, branch_id, active,
          document_id, source_revision, block_id, byte_start, byte_end)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for (ordinal, assertion) in records.assertions.iter().enumerate().skip(start.revisions) {
        insert_revision.execute(params![
            assertion.revision_id,
            assertion.property_id,
            assertion.id,
            assertion.revision_number.get(),
        ])?;
        for (support_ordinal, support) in assertion.supports.iter().enumerate() {
            let source = match &support.provenance {
                Provenance::Text { anchor } => Some(&anchor.source),
                Provenance::Manual { .. } => None,
            };
            NewLink {
                kind: 0,
                ordinal,
                support_ordinal,
                property: assertion.property_id,
                revision: Some(assertion.revision_id),
                branch: assertion.branch,
                active: support.state == SupportState::Active,
                source,
            }
            .insert(&mut insert_link)?;
        }
    }
    for (ordinal, usage) in records.usages.iter().enumerate().skip(start.usages) {
        NewLink {
            kind: 1,
            ordinal,
            support_ordinal: 0,
            property: usage.property_id,
            revision: usage.assertion.as_ref().map(|pin| pin.revision.id),
            branch: usage.branch,
            active: true,
            source: Some(&usage.target.source),
        }
        .insert(&mut insert_link)?;
    }
    Ok(())
}

struct NewLink<'a> {
    kind: i64,
    ordinal: usize,
    support_ordinal: usize,
    property: Uuid,
    revision: Option<Uuid>,
    branch: Branch,
    active: bool,
    source: Option<&'a SourceRef>,
}

impl NewLink<'_> {
    fn insert(self, statement: &mut Statement<'_>) -> rusqlite::Result<()> {
        let branch = match self.branch {
            Branch::Main => None,
            Branch::Alternative { id } => Some(id),
        };
        statement.execute(params![
            self.kind,
            self.ordinal as i64,
            self.support_ordinal as i64,
            self.property,
            self.revision,
            branch,
            self.active,
            self.source.map(|source| source.document_id),
            self.source.map(|source| source.revision_id),
            self.source.map(|source| source.block_id),
            self.source.map(|source| source.byte_range.start as i64),
            self.source.map(|source| source.byte_range.end as i64),
        ])?;
        Ok(())
    }
}
