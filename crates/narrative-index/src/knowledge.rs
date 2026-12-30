//! Derived, author-local navigation for portable knowledge records.

mod projection;

use crate::{Error, MAX_LIMIT, initialize, open};
use narrative_core::SourceRef;
use narrative_project::{
    Project, ReferenceState,
    canon::{SceneRef, Visibility},
    knowledge::{
        ApprovedFacts, AssertionRef, AssertionRevision, Branch, Discovery, Disposition,
        KnowledgeBindings, LiteraryRelation, LiteraryUsage, Property, Provenance, Records,
        ReviewBinding, ReviewReceipt, ReviewStatus, ReviewTarget, SourceAnchor, SupportBasis,
        SupportRelation, SupportState,
    },
};
use rusqlite::{TransactionBehavior, params_from_iter, types::Value};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub use projection::{Refresh, refresh};

#[derive(Clone, Copy)]
pub enum Target<'a> {
    Property(Uuid),
    Assertion(&'a AssertionRef),
    /// Find overlaps in the same pinned revision and block.
    Passage(&'a SourceRef),
    Scene(&'a SceneRef),
}

/// Both views are for an authorized local author. Reader preview shows the configured
/// disclosure cutoff and still includes draft labels. It conveys no approval or external grant.
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    Author {
        branch: Branch,
        include_history: bool,
    },
    ReaderPreview {
        at: &'a SceneRef,
    },
}

/// An exact scene and review allowlist assembled by a trusted caller after author authorization.
/// Request arguments from an external client cannot supply their own grant.
pub struct ReaderGrant<'a> {
    pub project_id: Uuid,
    pub at: &'a SceneRef,
    pub approval_ids: &'a [Uuid],
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReferenceKind {
    Support {
        relation: SupportRelation,
        state: SupportState,
        basis: SupportBasis,
    },
    LiteraryUsage {
        relation: LiteraryRelation,
        discovery: Discovery,
    },
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ReferenceHit {
    pub id: Uuid,
    pub property_id: Uuid,
    pub assertion: Option<AssertionRef>,
    pub kind: ReferenceKind,
    pub review_status: ReviewStatus,
    pub source: Option<SourceRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    pub freshness: Option<ReferenceState>,
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct ReferenceResults {
    pub hits: Vec<ReferenceHit>,
    pub has_more: bool,
}

#[derive(Debug, Serialize)]
pub struct GrantedCoverage {
    pub evidence_links: usize,
    pub literary_usages: usize,
    pub has_more: bool,
    pub semantic_coverage: &'static str,
}

pub fn approved_coverage(
    project: &Project,
    grant: ReaderGrant<'_>,
) -> Result<GrantedCoverage, Error> {
    let result = approved_references(project, Target::Scene(grant.at), grant, MAX_LIMIT)?;
    let literary_usages = result
        .hits
        .iter()
        .filter(|hit| matches!(hit.kind, ReferenceKind::LiteraryUsage { .. }))
        .count();
    Ok(GrantedCoverage {
        evidence_links: result.hits.len() - literary_usages,
        literary_usages,
        has_more: result.has_more,
        semantic_coverage: "not_qualified",
    })
}

pub fn author_references(
    project: &Project,
    target: Target<'_>,
    scope: Scope<'_>,
    limit: usize,
) -> Result<ReferenceResults, Error> {
    query_references(project, target, scope, limit, None)
}

pub fn approved_references(
    project: &Project,
    target: Target<'_>,
    grant: ReaderGrant<'_>,
    limit: usize,
) -> Result<ReferenceResults, Error> {
    if grant.project_id != project.config().project_id
        || grant.approval_ids.len() > MAX_LIMIT
        || grant.approval_ids.iter().any(Uuid::is_nil)
        || matches!(target, Target::Scene(scene) if scene != grant.at)
    {
        return Err(Error::InvalidKnowledgeGrant);
    }
    let exact_approvals = grant.approval_ids.iter().copied().collect::<HashSet<_>>();
    query_references(
        project,
        target,
        Scope::ReaderPreview { at: grant.at },
        limit,
        Some(exact_approvals),
    )
    .map_err(|error| match error {
        Error::InvalidLimit | Error::StaleKnowledgeScope | Error::InvalidKnowledgeGrant => error,
        _ => Error::KnowledgeUnavailable,
    })
}

fn query_references(
    project: &Project,
    target: Target<'_>,
    scope: Scope<'_>,
    limit: usize,
    grant: Option<HashSet<Uuid>>,
) -> Result<ReferenceResults, Error> {
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(Error::InvalidLimit);
    }

    let mut connection = open(project)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    initialize(&transaction)?;
    let snapshot = project.load_knowledge()?;
    projection::synchronize(&transaction, project.config().project_id, snapshot.as_ref())?;
    let facts = project.approved_facts()?;
    let mut bindings = KnowledgeBindings::new(project)?;
    let reviews = project.knowledge_reviews()?;
    let view = QueryView::new(&mut bindings, target, scope, &reviews, grant)?;
    let Some(snapshot) = snapshot else {
        transaction.commit()?;
        return Ok(ReferenceResults::default());
    };

    let results = read_links(
        &transaction,
        &snapshot.records,
        &facts,
        &mut bindings,
        target,
        view,
        limit,
    )?;
    transaction.commit()?;
    Ok(results)
}

struct QueryView<'a> {
    branch: Branch,
    include_history: bool,
    cutoff: Option<(usize, usize)>,
    reviews: ReviewIndex<'a>,
    grant: Option<HashSet<Uuid>>,
}

impl<'a> QueryView<'a> {
    fn new(
        bindings: &mut KnowledgeBindings<'_>,
        target: Target<'_>,
        scope: Scope<'_>,
        reviews: &'a [ReviewReceipt],
        grant: Option<HashSet<Uuid>>,
    ) -> Result<Self, Error> {
        let reviews = ReviewIndex::new(reviews);
        let view = match scope {
            Scope::Author {
                branch,
                include_history,
            } => Self {
                branch,
                include_history,
                cutoff: None,
                reviews,
                grant,
            },
            Scope::ReaderPreview { at } => Self {
                branch: Branch::Main,
                include_history: false,
                cutoff: Some(
                    bindings
                        .scene_position(at)?
                        .ok_or(Error::StaleKnowledgeScope)?,
                ),
                reviews,
                grant,
            },
        };
        if let Target::Passage(source) = target {
            if view.grant.is_some() && bindings.source_position(source)? != view.cutoff {
                return Err(Error::StaleKnowledgeScope);
            }
            match bindings.source_state(source)? {
                ReferenceState::Current => {}
                ReferenceState::Stale if view.include_history => {}
                _ => return Err(Error::StaleKnowledgeScope),
            }
        }
        Ok(view)
    }
}

fn read_links(
    connection: &rusqlite::Connection,
    records: &Records,
    facts: &ApprovedFacts,
    bindings: &mut KnowledgeBindings<'_>,
    target: Target<'_>,
    view: QueryView<'_>,
    limit: usize,
) -> Result<ReferenceResults, Error> {
    let mut parameters = vec![match view.branch {
        Branch::Main => Value::Null,
        Branch::Alternative { id } => uuid_value(id),
    }];
    let scene_position = match target {
        Target::Scene(scene) => Some(
            bindings
                .scene_position(scene)?
                .ok_or(Error::StaleKnowledgeScope)?,
        ),
        _ => None,
    };
    let filter = match target {
        Target::Property(id) => {
            parameters.push(uuid_value(id));
            "property_id = ?2"
        }
        Target::Assertion(pin) => {
            parameters.push(uuid_value(pin.revision.id));
            "revision_id = ?2"
        }
        Target::Passage(source) => {
            parameters.extend([
                uuid_value(source.document_id),
                uuid_value(source.revision_id),
                uuid_value(source.block_id),
                Value::Integer(source.byte_range.start as i64),
                Value::Integer(source.byte_range.end as i64),
            ]);
            "document_id = ?2 AND source_revision = ?3 AND block_id = ?4
             AND byte_end > ?5 AND byte_start < ?6"
        }
        Target::Scene(scene) => {
            parameters.extend([
                uuid_value(scene.source.document_id),
                uuid_value(scene.source.revision_id),
            ]);
            "document_id = ?2 AND source_revision = ?3"
        }
    };
    let mut statement = connection.prepare(&format!(
        "SELECT kind, ordinal, support_ordinal FROM knowledge_links
         WHERE branch_id IS ?1 AND {filter} AND (active = 1 OR {include_history})
         ORDER BY kind, ordinal, support_ordinal",
        include_history = i32::from(view.include_history)
    ))?;
    let mut rows = statement.query(params_from_iter(parameters))?;

    let assertions = records
        .assertions
        .iter()
        .map(|record| (record.revision_id, record))
        .collect::<HashMap<_, _>>();
    let mut latest = HashMap::new();
    for record in &records.assertions {
        latest
            .entry(record.id)
            .and_modify(|number: &mut _| *number = record.revision_number.max(*number))
            .or_insert(record.revision_number);
    }
    // The author keeps working with the approved revision while a successor waits or after it is
    // turned down. Readers never fall back to an earlier approval.
    let current = |assertion: &AssertionRevision| {
        latest.get(&assertion.id) == Some(&assertion.revision_number)
            || (view.cutoff.is_none()
                && facts
                    .active(assertion.id)
                    .is_some_and(|active| active.revision_id == assertion.revision_id))
    };
    let properties = records
        .properties
        .iter()
        .map(|property| (property.id, property))
        .collect::<HashMap<_, _>>();

    let mut results = ReferenceResults::default();
    while let Some(row) = rows.next()? {
        let mut link = Link::resolve(
            records,
            &assertions,
            row.get(0)?,
            row.get::<_, u32>(1)? as usize,
            row.get::<_, u32>(2)? as usize,
        )?;
        let property = properties
            .get(&link.property_id)
            .ok_or(Error::InvalidKnowledgeReference)?;
        let review = view
            .reviews
            .link_decision(records.project_id, property, &link)?;
        link.review_status = reviewed_status(link.review_status, review);
        if link.branch != view.branch
            || (!view.include_history && link.is_inactive())
            || (!view.include_history
                && link.is_support()
                && link.assertion.is_some_and(|assertion| !current(assertion)))
            || !link.matches(target)?
        {
            continue;
        }
        if let Some(position) = scene_position
            && let Some(anchor) = link.anchor
            && bindings.source_position(&anchor.source)? != Some(position)
        {
            continue;
        }

        let assertion_review = if link.is_support() {
            review
        } else {
            link.assertion
                .map(|assertion| {
                    view.reviews
                        .assertion_decision(records.project_id, property, assertion)
                })
                .transpose()?
                .flatten()
        };
        if let Some(cutoff) = view.cutoff {
            if !reader_can_see(bindings, link.visibility, cutoff)? {
                continue;
            }
            if !link.is_support()
                && let Some(assertion) = link.assertion
                && (!current(assertion)
                    || assertion.branch != Branch::Main
                    || inactive_review(reviewed_status(assertion.review_status, assertion_review))
                    || !reader_can_see(bindings, &assertion.visibility, cutoff)?)
            {
                continue;
            }
            let Some(anchor) = link.anchor else {
                continue; // Author notes do not have a reader-facing source location.
            };
            if !bindings
                .source_position(&anchor.source)?
                .is_some_and(|position| {
                    if view.grant.is_some() {
                        position == cutoff
                    } else {
                        position <= cutoff
                    }
                })
            {
                continue;
            }
        }

        if let Some(grant) = &view.grant {
            let Some(assertion) = link.assertion else {
                continue;
            };
            if !approved_by_grant(grant, review)
                || !approved_by_grant(grant, assertion_review)
                || !bindings.assertion_support_is_current(assertion)?
            {
                continue;
            }
        }

        let freshness = link
            .anchor
            .map(|anchor| bindings.anchor_state(anchor))
            .transpose()?;
        if !view.include_history && freshness.is_some_and(|state| state != ReferenceState::Current)
        {
            continue;
        }
        if results.hits.len() == limit {
            results.has_more = true;
            break;
        }
        results
            .hits
            .push(link.hit(freshness, view.grant.is_none())?);
    }
    Ok(results)
}

fn reader_can_see(
    bindings: &mut KnowledgeBindings<'_>,
    visibility: &Visibility,
    cutoff: (usize, usize),
) -> Result<bool, Error> {
    let Visibility::Disclosed {
        reader_from: Some(scene),
        ..
    } = visibility
    else {
        return Ok(false);
    };
    Ok(bindings
        .scene_position(scene)?
        .is_some_and(|position| position <= cutoff))
}

fn uuid_value(id: Uuid) -> Value {
    Value::Blob(id.as_bytes().to_vec())
}

struct ReviewIndex<'a> {
    assertions: HashMap<Uuid, Vec<&'a ReviewReceipt>>,
    usages: HashMap<Uuid, Vec<&'a ReviewReceipt>>,
}

impl<'a> ReviewIndex<'a> {
    fn new(reviews: &'a [ReviewReceipt]) -> Self {
        let mut index = Self {
            assertions: HashMap::new(),
            usages: HashMap::new(),
        };
        for review in reviews {
            let entries = match &review.binding.target {
                ReviewTarget::Assertion { assertion } => {
                    index.assertions.entry(assertion.revision.id)
                }
                ReviewTarget::LiteraryUsage { usage } => index.usages.entry(usage.id),
            };
            entries.or_default().push(review);
        }
        index
    }

    fn link_decision(
        &self,
        project_id: Uuid,
        property: &Property,
        link: &Link<'_>,
    ) -> Result<Option<&'a ReviewReceipt>, Error> {
        if let Some(usage) = link.usage {
            let Some(reviews) = self.usages.get(&usage.id) else {
                return Ok(None);
            };
            let target = ReviewTarget::LiteraryUsage {
                usage: usage.reference()?,
            };
            matching_decision(reviews, project_id, property, target)
        } else if let Some(assertion) = link.assertion {
            self.assertion_decision(project_id, property, assertion)
        } else {
            Ok(None)
        }
    }

    fn assertion_decision(
        &self,
        project_id: Uuid,
        property: &Property,
        assertion: &AssertionRevision,
    ) -> Result<Option<&'a ReviewReceipt>, Error> {
        let Some(reviews) = self.assertions.get(&assertion.revision_id) else {
            return Ok(None);
        };
        let target = ReviewTarget::Assertion {
            assertion: assertion
                .reference()
                .map_err(narrative_project::knowledge::StoreError::from)
                .map_err(narrative_project::Error::from)?,
        };
        matching_decision(reviews, project_id, property, target)
    }
}

fn matching_decision<'a>(
    reviews: &[&'a ReviewReceipt],
    project_id: Uuid,
    property: &Property,
    target: ReviewTarget,
) -> Result<Option<&'a ReviewReceipt>, Error> {
    let binding = ReviewBinding {
        project_id,
        property: property.reference()?,
        target,
    };
    Ok(reviews
        .iter()
        .rev()
        .copied()
        .find(|review| review.binding == binding))
}

fn reviewed_status(fallback: ReviewStatus, review: Option<&ReviewReceipt>) -> ReviewStatus {
    match review.map(|review| review.disposition) {
        Some(Disposition::Approved) => ReviewStatus::Accepted,
        Some(Disposition::Rejected) => ReviewStatus::Rejected,
        Some(Disposition::Withdrawn) => ReviewStatus::Superseded,
        None => fallback,
    }
}

fn approved_by_grant(grant: &HashSet<Uuid>, review: Option<&ReviewReceipt>) -> bool {
    review.is_some_and(|review| {
        review.disposition == Disposition::Approved && grant.contains(&review.id)
    })
}

struct Link<'a> {
    id: Uuid,
    property_id: Uuid,
    assertion: Option<&'a AssertionRevision>,
    kind: ReferenceKind,
    review_status: ReviewStatus,
    branch: Branch,
    visibility: &'a Visibility,
    anchor: Option<&'a SourceAnchor>,
    usage: Option<&'a LiteraryUsage>,
}

impl<'a> Link<'a> {
    fn resolve(
        records: &'a Records,
        assertions: &HashMap<Uuid, &'a AssertionRevision>,
        kind: i64,
        ordinal: usize,
        support_ordinal: usize,
    ) -> Result<Self, Error> {
        if kind == 0 {
            let assertion = records
                .assertions
                .get(ordinal)
                .ok_or(Error::InvalidKnowledgeReference)?;
            let support = assertion
                .supports
                .get(support_ordinal)
                .ok_or(Error::InvalidKnowledgeReference)?;
            let anchor = match &support.provenance {
                Provenance::Text { anchor } => Some(anchor),
                Provenance::Manual { .. } => None,
            };
            Ok(Self {
                id: support.id,
                property_id: assertion.property_id,
                assertion: Some(assertion),
                kind: ReferenceKind::Support {
                    relation: support.relation,
                    state: support.state,
                    basis: support.basis.clone(),
                },
                review_status: assertion.review_status,
                branch: assertion.branch,
                visibility: &assertion.visibility,
                anchor,
                usage: None,
            })
        } else {
            let usage = records
                .usages
                .get(ordinal)
                .ok_or(Error::InvalidKnowledgeReference)?;
            let assertion = usage
                .assertion
                .as_ref()
                .map(|pin| {
                    assertions
                        .get(&pin.revision.id)
                        .copied()
                        .ok_or(Error::InvalidKnowledgeReference)
                })
                .transpose()?;
            Ok(Self {
                id: usage.id,
                property_id: usage.property_id,
                assertion,
                kind: ReferenceKind::LiteraryUsage {
                    relation: usage.relation,
                    discovery: usage.discovery.clone(),
                },
                review_status: usage.review_status,
                branch: usage.branch,
                visibility: &usage.visibility,
                anchor: Some(&usage.target),
                usage: Some(usage),
            })
        }
    }

    fn is_support(&self) -> bool {
        matches!(self.kind, ReferenceKind::Support { .. })
    }

    fn is_inactive(&self) -> bool {
        inactive_review(self.review_status)
            || matches!(
                self.kind,
                ReferenceKind::Support {
                    state: SupportState::Stale | SupportState::Withdrawn,
                    ..
                }
            )
    }

    fn matches(&self, target: Target<'_>) -> Result<bool, Error> {
        Ok(match target {
            Target::Property(id) => self.property_id == id,
            Target::Assertion(pin) => self.assertion_pin()?.as_ref() == Some(pin),
            Target::Passage(source) => self.anchor.is_some_and(|anchor| {
                let pinned = &anchor.source;
                pinned.document_id == source.document_id
                    && pinned.revision_id == source.revision_id
                    && pinned.revision_sha256 == source.revision_sha256
                    && pinned.block_id == source.block_id
                    && pinned.byte_range.end > source.byte_range.start
                    && pinned.byte_range.start < source.byte_range.end
            }),
            Target::Scene(_) => self.anchor.is_some(),
        })
    }

    fn assertion_pin(&self) -> Result<Option<AssertionRef>, Error> {
        self.assertion
            .map(AssertionRevision::reference)
            .transpose()
            .map_err(|error| {
                narrative_project::Error::Knowledge(
                    narrative_project::knowledge::StoreError::Contract(error),
                )
                .into()
            })
    }

    fn hit(
        self,
        freshness: Option<ReferenceState>,
        include_quote: bool,
    ) -> Result<ReferenceHit, Error> {
        Ok(ReferenceHit {
            id: self.id,
            property_id: self.property_id,
            assertion: self.assertion_pin()?,
            kind: self.kind,
            review_status: self.review_status,
            source: self.anchor.map(|anchor| anchor.source.clone()),
            quote: self
                .anchor
                .filter(|_| include_quote)
                .map(|anchor| anchor.quote.clone()),
            freshness,
        })
    }
}

fn inactive_review(status: ReviewStatus) -> bool {
    matches!(
        status,
        ReviewStatus::Rejected | ReviewStatus::Stale | ReviewStatus::Superseded
    )
}
