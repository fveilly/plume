//! Keeps the events and claims that were read, so that a long book does not read thousands of
//! files for each page it shows. The files stay the truth: a copy serves only while the date and
//! the size of its file are those it was read with. Changes always start from the file.

use super::{CanonRecord, History, RECORDS};
use crate::{
    Project, Result, at,
    memory::{Stamp, is_settled, stamp},
    storage,
};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::SystemTime,
};
use uuid::Uuid;

pub(super) struct Known {
    /// Without a date, nothing would tell that the file changed.
    stamp: Option<Stamp>,
    pub(super) history: History,
    active: OnceLock<Option<CanonRecord>>,
}

impl Known {
    /// The approved record, whose text is read once.
    fn active(&self) -> Result<Option<&CanonRecord>> {
        if self.active.get().is_none() {
            let version = self.history.active();
            let record = version.map(|version| self.history.record(version));
            let _ = self.active.set(record.transpose()?);
        }
        Ok(self.active.get().and_then(Option::as_ref))
    }
}

/// Shared by every view of one open project.
#[derive(Clone, Default)]
pub(crate) struct CanonMemory(Arc<Mutex<HashMap<Uuid, Arc<Known>>>>);

impl CanonMemory {
    fn known(&self) -> MutexGuard<'_, HashMap<Uuid, Arc<Known>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Project {
    /// Every history, in the order of the ids.
    pub(super) fn canon_histories(&self) -> Result<Vec<Arc<Known>>> {
        let directory = self.path(RECORDS)?;
        if storage::metadata(&directory)?.is_none() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        for entry in at(&directory, fs::read_dir(&directory))? {
            let entry = at(&directory, entry)?;
            let name = entry.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(".json"));
            if let Some(id) = id.and_then(|id| id.parse::<Uuid>().ok()) {
                let metadata = at(&directory, entry.metadata())?;
                found.push((id, stamp(&metadata)));
            }
        }
        found.sort_unstable_by_key(|(id, _)| *id);
        let mut known = self.canon.known().clone();
        let is_kept = |(id, stamp): &&(Uuid, Option<Stamp>)| {
            known.get(id).is_some_and(|kept| kept.stamp == *stamp)
        };
        let missing = found.len() - found.iter().filter(is_kept).count();
        let mut copies = self.copies(RECORDS, missing);
        let mut histories = Vec::with_capacity(found.len());
        for (id, stamp) in found {
            let kept = known.remove(&id).filter(|kept| kept.stamp == stamp);
            histories.push(match kept {
                Some(kept) => kept,
                None => Arc::new(Known {
                    stamp,
                    history: self.read_canon_copy(id, &mut copies)?,
                    active: OnceLock::new(),
                }),
            });
        }
        if missing == histories.len() {
            copies.finish();
        }
        let now = SystemTime::now();
        let settled = histories
            .iter()
            .filter(|known| known.stamp.is_some_and(|stamp| is_settled(stamp, now)));
        let settled = settled.map(|known| (known.history.id, known.clone()));
        *self.canon.known() = settled.collect();
        Ok(histories)
    }

    pub(crate) fn active_canon(&self) -> Result<Vec<CanonRecord>> {
        let mut records = Vec::new();
        for known in self.canon_histories()? {
            records.extend(known.active()?.cloned());
        }
        Ok(records)
    }

    /// The approved records, in the order of their ids.
    pub fn approved_canon(&self) -> Result<Vec<CanonRecord>> {
        self.require_no_repair_transaction()?;
        let records = self.active_canon()?;
        self.require_no_repair_transaction()?;
        Ok(records)
    }
}
