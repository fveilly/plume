//! What comparing the scenes of the book with the Story Bible gave, one record for each scene.
//!
//! A record is derived and disposable: it says what a model found in one state of a scene and of
//! the facts it was compared with, and the next check of the scene replaces it. What the author
//! dismissed is kept apart from it, since no check may undo that.

use crate::{
    MAX_METADATA_BYTES, Project, Result, SCHEMA_VERSION, check_version, storage, write_json,
};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

const CHECKS: &str = ".narrative/checks";
pub(crate) const DISMISSALS: &str = ".narrative/check-dismissals";

/// Contradictions of one fact that the author says are none.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DismissedPoint {
    pub fact: String,
    /// The words of the scene that may stand beside the fact.
    pub quotes: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Dismissals {
    schema_version: u32,
    scene_id: Uuid,
    points: Vec<DismissedPoint>,
}

impl DismissedPoint {
    /// Whether some words are those the author dismissed. A model seldom cuts a quote twice at the
    /// same place, but words more than twice as long say something else too.
    fn has(&self, quote: &str) -> bool {
        self.quotes.iter().any(|known| {
            let (short, long) = if known.len() < quote.len() {
                (known.as_str(), quote)
            } else {
                (quote, known.as_str())
            };
            long.contains(short) && 2 * short.len() >= long.len()
        })
    }

    pub fn covers(&self, fact: &str, quotes: &[String]) -> bool {
        self.fact == fact && quotes.iter().all(|quote| self.has(quote))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneCheckRecord {
    pub schema_version: u32,
    pub document_id: Uuid,
    pub scene_id: Uuid,
    /// The version of the rules the scene was checked by.
    pub rules_version: u32,
    pub text_sha256: ContentHash,
    /// The facts the scene was compared with, each by the start of its hash. A fact that is gone
    /// since takes nothing from the result, and a new one asks for another check.
    pub facts: BTreeSet<String>,
    pub model: String,
    /// Whether the check came from the offline stand-in for a model.
    pub simulated: bool,
    pub run_id: Uuid,
    pub checked_at_unix_ms: u64,
    pub check: serde_json::Value,
}

impl Project {
    /// What the author dismissed in a scene.
    pub fn dismissed_points(&self, scene_id: Uuid) -> Result<Vec<DismissedPoint>> {
        let path = self.checked_file_path(&format!("{DISMISSALS}/{scene_id}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        let kept: Dismissals = serde_json::from_slice(&bytes)?;
        check_version("check dismissals", kept.schema_version)?;
        Ok(kept.points)
    }

    /// Dismisses a point of a scene, or takes that back.
    pub fn dismiss_point(
        &self,
        scene_id: Uuid,
        point: DismissedPoint,
        dismissed: bool,
    ) -> Result<()> {
        let _lock = self.lock()?;
        // A file that cannot be read is not replaced: it holds decisions of the author.
        let mut points = self.dismissed_points(scene_id)?;
        let known = points.iter_mut().find(|known| known.fact == point.fact);
        match (known, dismissed) {
            (Some(known), true) => {
                let new = point.quotes.into_iter();
                let new: Vec<_> = new.filter(|quote| !known.quotes.contains(quote)).collect();
                known.quotes.extend(new);
            }
            (None, true) => points.push(point),
            (Some(known), false) => {
                let is_back = |quote: &String| {
                    let one = DismissedPoint {
                        fact: String::new(),
                        quotes: vec![quote.clone()],
                    };
                    point.quotes.iter().any(|quote| one.has(quote))
                };
                known.quotes.retain(|quote| !is_back(quote));
            }
            (None, false) => return Ok(()),
        }
        points.retain(|point| !point.quotes.is_empty());
        storage::mkdir(&self.path(DISMISSALS)?)?;
        let path = self.path(&format!("{DISMISSALS}/{scene_id}.json"))?;
        let kept = Dismissals {
            schema_version: SCHEMA_VERSION,
            scene_id,
            points,
        };
        write_json(&path, &kept, true)?;
        storage::sync_parent(&path)
    }

    pub fn record_scene_check(&self, record: &SceneCheckRecord) -> Result<()> {
        storage::mkdir(&self.path(CHECKS)?)?;
        let path = self.path(&format!("{CHECKS}/{}.json", record.scene_id))?;
        write_json(&path, record, true)?;
        storage::sync_parent(&path)
    }

    /// The last check of a scene. An unreadable one counts as missing, since the scene can be
    /// checked again.
    pub fn scene_check(&self, scene_id: Uuid) -> Result<Option<SceneCheckRecord>> {
        let path = self.checked_file_path(&format!("{CHECKS}/{scene_id}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = match storage::read(&path, MAX_METADATA_BYTES) {
            Err(crate::Error::TooLarge { .. }) => return Ok(None),
            read => read?,
        };
        let record = serde_json::from_slice::<SceneCheckRecord>(&bytes).ok();
        Ok(record.filter(|record| record.scene_id == scene_id))
    }
}
