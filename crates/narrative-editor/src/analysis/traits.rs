//! What stays true of a person, a place or a thing whatever happens: looks, family, trade. The
//! scenes suggest it, and the bible keeps it as timeless facts that rest on their passages.
//!
//! The recorded traits follow the scenes as a whole, since one trait can be told many times.
//! What the author wrote, corrected or removed is left alone.

use super::{
    portraits::covers,
    review::{AUTHOR, Book, GONE, REWRITTEN, Statement, withdraw_facts, words},
};
use crate::{Error, Result};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Project,
    analysis::{ANALYSIS_ACTOR, FIRST_VERSION_WITH_TRAITS, TraitKind, TraitRefusal, TraitWords},
    knowledge::{
        AssertionRevision, Attribution, EpistemicStatus, Provenance, SourceAnchor, StoryScope,
        Value, ValueType,
    },
};
use serde::Deserialize;
use std::collections::{BTreeSet, HashSet};
use uuid::Uuid;

/// The traits one call records.
const MAX_ADDED: usize = 100;
/// The passages one trait keeps.
const MAX_PASSAGES: usize = 6;

/// The support of a trait that no passage of the book tells.
const NOTE: &str = "The author wrote it on the page.";

/// A trait the author adds to a page. The book may not tell it, so it needs no passage.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedTrait {
    pub subject: Uuid,
    pub kind: TraitKind,
    pub value: String,
}

/// One trait of a page as the current scenes tell it.
struct Told {
    page: Uuid,
    kind: TraitKind,
    value: String,
    passages: Vec<(SourceRef, String)>,
}

/// A recorded trait.
pub(super) struct Known<'a> {
    pub(super) page: Uuid,
    pub(super) kind: TraitKind,
    pub(super) text: String,
    pub(super) fact: &'a AssertionRevision,
}

/// What brings the bible up to date with the scenes.
#[derive(Default)]
pub(super) struct Changes {
    added: Vec<Told>,
    dropped: Vec<Uuid>,
}

impl Changes {
    pub(super) fn count(&self) -> usize {
        self.added.len() + self.dropped.len()
    }
}

/// The kind of a trait, when the fact is one.
pub(crate) fn kind_of(book: &Book, fact: &AssertionRevision) -> Option<(Uuid, TraitKind)> {
    if fact.story_scope != StoryScope::Timeless {
        return None;
    }
    let property = book.facts.property(fact.property_id)?;
    Some((
        property.subject_id,
        TraitKind::from_predicate(&property.predicate)?,
    ))
}

impl Book {
    pub(super) fn known_traits(&self) -> Vec<Known<'_>> {
        self.facts
            .all_active()
            .filter_map(|fact| {
                let (page, kind) = kind_of(self, fact)?;
                let Value::Text { text } = &fact.value else {
                    return None;
                };
                Some(Known {
                    page,
                    kind,
                    text: text.clone(),
                    fact,
                })
            })
            .collect()
    }

    /// Whether a scene still has to be read for its traits.
    pub(super) fn lacks_traits(&self, scene: usize) -> bool {
        self.analyses[scene].as_ref().is_none_or(|analysis| {
            !analysis.simulated && analysis.prompt_version < FIRST_VERSION_WITH_TRAITS
        })
    }

    /// The traits the scenes tell of the pages, each one once.
    fn told_traits(&self) -> Vec<Told> {
        let portraits = self.portraits().into_iter();
        portraits
            .filter_map(|portrait| Some((portrait.page?, portrait.lines)))
            .flat_map(|(page, lines)| lines.into_iter().map(move |line| (page, line)))
            .map(|(page, line)| {
                let mut passages: Vec<(SourceRef, String)> = Vec::new();
                for passage in line.sources {
                    if passages.len() < MAX_PASSAGES && !passages.contains(&passage) {
                        passages.push(passage);
                    }
                }
                Told {
                    page,
                    kind: line.kind,
                    value: line.value,
                    passages,
                }
            })
            .collect()
    }

    pub(super) fn trait_changes(&self) -> Result<Changes> {
        let told = self.told_traits();
        let known = self.known_traits();
        let same = |told: &Told, known: &Known| {
            told.page == known.page
                && told.kind == known.kind
                && words(&told.value) == words(&known.text)
        };
        let rests_on = |told: &Told, known: &Known| {
            let quotes =
                |support: &'_ narrative_project::knowledge::Support| match &support.provenance {
                    Provenance::Text { anchor } => Some(anchor.quote.clone()),
                    _ => None,
                };
            let known: BTreeSet<_> = known.fact.supports.iter().filter_map(quotes).collect();
            let told: BTreeSet<_> = told
                .passages
                .iter()
                .map(|(_, quote)| quote.clone())
                .collect();
            known == told
        };
        // One whose passages changed is recorded again where the scenes now tell it.
        let holds = |known: &Known| {
            known.fact.attribution == Attribution::Author
                || self.facts.passage(known.fact).is_some()
        };
        let on_a_page = |known: &Known| {
            let mut pages = self.pages.values().flatten();
            pages.any(|page| page.id == known.page)
        };
        let gone: Vec<_> = known
            .iter()
            .filter(|known| {
                known.fact.attribution == Attribution::Narrator
                    && !(holds(known)
                        && told
                            .iter()
                            .any(|told| same(told, known) && rests_on(told, known)))
                    && on_a_page(known)
            })
            .collect();
        // What rests on a text that has not been read again may still be true.
        let unread: HashSet<Uuid> = (0..self.scenes.len())
            .filter(|scene| self.lacks_traits(*scene))
            .map(|scene| self.scenes[scene].document_id)
            .collect();
        let documents = |project: &Project| -> Result<HashSet<Uuid>> {
            Ok(project
                .present_chapters()?
                .iter()
                .map(|chapter| chapter.chapter().document_id)
                .collect())
        };
        let (mut here, mut everywhere) = (HashSet::new(), HashSet::new());
        if !gone.is_empty() {
            here = documents(&self.project)?;
            everywhere = documents(&self.project.whole())?;
        }
        let is_read = |fact: &AssertionRevision| {
            fact.supports
                .iter()
                .all(|support| match &support.provenance {
                    Provenance::Text { anchor } => {
                        let id = anchor.source.document_id;
                        !unread.contains(&id) && (here.contains(&id) || !everywhere.contains(&id))
                    }
                    _ => false,
                })
        };
        let dropped = gone
            .into_iter()
            .filter(|known| is_read(known.fact))
            .map(|known| known.fact.revision_id)
            .collect();
        let added = told
            .into_iter()
            .filter(|told| {
                !known.iter().any(|known| {
                    (same(told, known)
                        && holds(known)
                        && (rests_on(told, known) || !is_read(known.fact)))
                        || (known.fact.attribution == Attribution::Author
                            && known.page == told.page
                            && known.kind == told.kind
                            && covers(&known.text, &told.value))
                })
            })
            .collect();
        Ok(Changes { added, dropped })
    }

    /// Brings the recorded traits up to date with the scenes read so far.
    pub(super) fn settle_traits(&self) -> Result<()> {
        let changes = self.trait_changes()?;
        // Added first: an interruption leaves a trait told twice rather than none.
        let is_last = changes.added.len() <= MAX_ADDED;
        let statements = changes
            .added
            .into_iter()
            .take(MAX_ADDED)
            .map(|told| {
                let passages = told
                    .passages
                    .into_iter()
                    .map(|(source, quote)| Provenance::Text {
                        anchor: SourceAnchor {
                            source,
                            span_sha256: ContentHash::of(quote.as_bytes()),
                            quote,
                        },
                    })
                    .collect();
                (
                    StoryScope::Timeless,
                    statement(told.page, told.kind, told.value),
                    passages,
                )
            })
            .collect();
        self.record_statements(statements, Attribution::Narrator, ANALYSIS_ACTOR)?;
        if is_last {
            self.withdraw(changes.dropped)?;
        }
        Ok(())
    }

    pub(super) fn withdraw_traits(&self) -> Result<()> {
        let known = self.known_traits().into_iter();
        let found = known.filter(|known| known.fact.attribution == Attribution::Narrator);
        self.withdraw(found.map(|known| known.fact.revision_id).collect())
    }

    fn withdraw(&self, facts: Vec<Uuid>) -> Result<()> {
        withdraw_facts(&self.project, facts, ANALYSIS_ACTOR)
    }

    /// Checks a trait the author adds.
    pub(super) fn added_trait(&self, added: &AddedTrait) -> Result<(TraitKind, Uuid, String)> {
        let value = added.value.split_whitespace().collect::<Vec<_>>().join(" ");
        if value.is_empty() {
            return Err(Error::InvalidTask("Give this line a value of its kind."));
        }
        Ok((added.kind, self.chosen(added.subject)?.id, value))
    }

    /// Records traits the author wrote. One that the page already has is left as it is.
    pub(super) fn add_traits(&self, added: Vec<(TraitKind, Uuid, String)>) -> Result<()> {
        let known = self.known_traits();
        let statements = added
            .into_iter()
            .filter(|(kind, page, value)| {
                !known.iter().any(|known| {
                    known.page == *page && known.kind == *kind && words(&known.text) == words(value)
                })
            })
            .map(|(kind, page, value)| {
                let note = NOTE.to_owned();
                (
                    StoryScope::Timeless,
                    statement(page, kind, value),
                    vec![Provenance::Manual { note }],
                )
            })
            .collect();
        self.record_statements(statements, Attribution::Author, AUTHOR)
    }

    /// What keeps the analysis from saying a trait again, once the author changed or removed it:
    /// its own words, and those of the scenes it stands for.
    pub(super) fn trait_refusals(&self, fact: &AssertionRevision) -> Vec<TraitRefusal> {
        let (Some((page, kind)), Value::Text { text }) = (kind_of(self, fact), &fact.value) else {
            return Vec::new();
        };
        let own = TraitWords {
            kind,
            value: text.clone(),
        };
        let behind = self.words_behind(page, kind, &fact.value);
        let said = std::iter::once(own).chain(behind);
        said.map(|TraitWords { kind, value }| TraitRefusal { page, kind, value })
            .collect()
    }

    /// The passages of a trait must still read as they did for the author to word it again.
    pub(super) fn check_trait(&self, fact: &AssertionRevision) -> Result<()> {
        kind_of(self, fact).ok_or(GONE)?;
        let is_written = |support: &narrative_project::knowledge::Support| {
            matches!(support.provenance, Provenance::Manual { .. })
        };
        if fact.supports.iter().any(is_written) || self.facts.passage(fact).is_some() {
            return Ok(());
        }
        Err(REWRITTEN)
    }
}

fn statement(page: Uuid, kind: TraitKind, value: String) -> Statement {
    Statement {
        subject: page,
        predicate: kind.predicate(),
        value_type: ValueType::Text,
        // Someone has several looks and trades: each one is followed on its own.
        argument_key: Some(value.clone()),
        value: Value::Text { text: value },
        epistemic_status: EpistemicStatus::Assertion,
    }
}
