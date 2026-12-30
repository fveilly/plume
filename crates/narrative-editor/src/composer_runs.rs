use crate::{Error, Result};
use narrative_providers::{Attempt, Outcome, StreamProgress};
use serde::Serialize;
use std::{
    collections::{HashMap, hash_map::Entry},
    future::Future,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use tokio::sync::oneshot;
use uuid::Uuid;

struct Slot {
    /// A run started within another, such as one council stage: stopping
    /// the outer run stops it too.
    group: Option<Uuid>,
    stop: Option<oneshot::Sender<()>>,
    progress: Arc<StreamProgress>,
    activity: Arc<Mutex<Vec<ToolActivity>>>,
    started: Instant,
}

/// One book lookup a run made, as the author sees it while it runs.
#[derive(Clone, Debug, Serialize)]
pub struct ToolActivity {
    pub round: u8,
    pub tool: String,
    /// The query or location the model asked for, shortened.
    pub detail: String,
}

/// What an active run has received so far. Token counts are approximate:
/// one per streamed delta, summed over every request of the run.
#[derive(Debug, Serialize)]
pub struct RunProgress {
    pub elapsed_ms: u64,
    /// The estimated tokens of every request of the run so far.
    pub sent_tokens: u64,
    pub reasoning_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolActivity>,
}

#[derive(Default)]
pub(super) struct ComposerRuns(Mutex<HashMap<Uuid, Slot>>);

impl ComposerRuns {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, Slot>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn begin(&self, id: Uuid) -> Result<ComposerRun<'_>> {
        self.begin_in(id, None)
    }

    /// Begins run `id` within the active run `group`, which stops it too and counts its tokens.
    pub(super) fn begin_in(&self, id: Uuid, group: Option<Uuid>) -> Result<ComposerRun<'_>> {
        let (stop, stopped) = oneshot::channel();
        let mut slots = self.lock();
        let shared = group.and_then(|group| Some(slots.get(&group)?.progress.clone()));
        let progress = shared.unwrap_or_default();
        let activity = Arc::default();
        match slots.entry(id) {
            Entry::Occupied(_) => return Err(Error::ComposerRunActive),
            Entry::Vacant(slot) => slot.insert(Slot {
                group,
                stop: Some(stop),
                progress: progress.clone(),
                activity: Arc::clone(&activity),
                started: Instant::now(),
            }),
        };
        Ok(ComposerRun {
            runs: self,
            id,
            stopped,
            cancelled: false,
            progress,
            activity,
        })
    }

    /// Stops run `id` and the runs begun within it.
    pub(super) fn stop(&self, id: Uuid) -> bool {
        let mut stopped = false;
        for (key, slot) in self.lock().iter_mut() {
            if (*key == id || slot.group == Some(id))
                && let Some(sender) = slot.stop.take()
            {
                stopped |= sender.send(()).is_ok();
            }
        }
        stopped
    }

    pub(super) fn progress(&self, id: Uuid) -> Option<RunProgress> {
        self.lock().get(&id).map(|slot| {
            let (reasoning_tokens, output_tokens) = slot.progress.snapshot();
            RunProgress {
                elapsed_ms: u64::try_from(slot.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                sent_tokens: slot.progress.sent(),
                reasoning_tokens,
                output_tokens,
                tools: slot
                    .activity
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            }
        })
    }
}

pub(super) struct ComposerRun<'a> {
    runs: &'a ComposerRuns,
    id: Uuid,
    stopped: oneshot::Receiver<()>,
    cancelled: bool,
    progress: Arc<StreamProgress>,
    activity: Arc<Mutex<Vec<ToolActivity>>>,
}

impl ComposerRun<'_> {
    /// Whether the author stopped the run, checked between requests.
    pub(super) fn stopped(&mut self) -> bool {
        self.cancelled = self.cancelled || self.stopped.try_recv().is_ok();
        self.cancelled
    }

    /// Shows a book lookup in the run's progress.
    pub(super) fn record_tool(&self, activity: ToolActivity) {
        self.activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(activity);
    }

    /// Counts a request of about `input_units` tokens. Its reply is counted in the result.
    pub(super) fn sends(&self, input_units: usize) -> Arc<StreamProgress> {
        self.progress.add_sent(input_units);
        self.progress()
    }

    /// The counter a provider fills while this run's reply streams in.
    pub(super) fn progress(&self) -> Arc<StreamProgress> {
        self.progress.clone()
    }

    pub(super) async fn receive(
        mut self,
        send: impl Future<Output = Result<Attempt>>,
    ) -> Result<Attempt> {
        let mut attempt = self.send(send).await?;
        // Refuse a stop that would arrive after the reply was kept.
        self.stopped.close();
        if self.stopped() && attempt.metadata.outcome != Outcome::Cancelled {
            attempt.metadata.outcome = Outcome::Cancelled;
            attempt.output = None;
            attempt.tool_calls.clear();
        }
        Ok(attempt)
    }

    /// Sends one request of the run. A stop before or during it cancels the
    /// attempt and disposes of its output and calls; the run stays usable
    /// for its receipts.
    pub(super) async fn send(
        &mut self,
        send: impl Future<Output = Result<Attempt>>,
    ) -> Result<Attempt> {
        let start = Instant::now();
        let cancelled = || Attempt::new(Outcome::Cancelled);
        let result = if self.stopped() {
            Ok(cancelled())
        } else {
            tokio::select! {
                biased;
                _ = &mut self.stopped => {
                    self.cancelled = true;
                    Ok(cancelled())
                }
                result = send => {
                    if self.stopped() {
                        let mut attempt = result.unwrap_or_else(|_| cancelled());
                        attempt.metadata.outcome = Outcome::Cancelled;
                        attempt.output = None;
                        attempt.tool_calls.clear();
                        Ok(attempt)
                    } else {
                        result
                    }
                }
            }
        };
        let mut attempt = result?;
        attempt.metadata.latency_ms =
            u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(attempt)
    }
}

impl Drop for ComposerRun<'_> {
    fn drop(&mut self) {
        self.runs.lock().remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_completed_single_attempt_records_its_elapsed_time() {
        let runs = ComposerRuns::default();
        let active = runs.begin(Uuid::new_v4()).unwrap();
        let attempt = active
            .receive(async {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                Ok(Attempt::new(Outcome::Completed))
            })
            .await
            .unwrap();
        assert!(attempt.metadata.latency_ms >= 10);
    }

    #[tokio::test]
    async fn stop_resolves_only_the_matching_generation_and_disposes_of_its_output() {
        let runs = ComposerRuns::default();
        let active_id = Uuid::new_v4();
        let other_id = Uuid::new_v4();
        let active = runs.begin(active_id).unwrap();
        let other = runs.begin(other_id).unwrap();
        let counted = runs.progress(active_id).unwrap();
        assert_eq!((counted.reasoning_tokens, counted.output_tokens), (0, 0));
        assert!(runs.progress(Uuid::new_v4()).is_none());
        let part = runs.begin_in(Uuid::new_v4(), Some(active_id)).unwrap();
        part.progress().add_sent(12);
        drop(part);
        assert_eq!(runs.progress(active_id).unwrap().sent_tokens, 12);
        assert_eq!(runs.progress(other_id).unwrap().sent_tokens, 0);
        assert!(matches!(
            runs.begin(active_id),
            Err(Error::ComposerRunActive)
        ));
        let (stopped, ()) = tokio::join!(active.receive(std::future::pending()), async {
            assert!(runs.stop(active_id));
            assert!(!runs.stop(active_id));
        });
        let stopped = stopped.unwrap();
        assert_eq!(stopped.metadata.outcome, Outcome::Cancelled);
        assert!(stopped.output.is_none());
        let result = other
            .receive(async { Ok(Attempt::new(Outcome::Completed)) })
            .await
            .unwrap();
        assert_eq!(result.metadata.outcome, Outcome::Completed);
        assert!(!runs.stop(other_id));
        assert!(
            runs.progress(other_id).is_none(),
            "a finished run reports nothing"
        );
        assert!(runs.begin(active_id).is_ok());
    }

    #[tokio::test]
    async fn a_stop_that_arrives_with_the_response_keeps_metadata_and_drops_the_output() {
        let runs = ComposerRuns::default();
        let id = Uuid::new_v4();
        let active = runs.begin(id).unwrap();
        let attempt = active
            .receive(async {
                assert!(runs.stop(id));
                let mut attempt = Attempt::new(Outcome::Completed);
                attempt.metadata.response_id = Some("synthetic-response".into());
                attempt.output = Some("synthetic proposal".into());
                Ok(attempt)
            })
            .await
            .unwrap();
        assert_eq!(attempt.metadata.outcome, Outcome::Cancelled);
        assert_eq!(
            attempt.metadata.response_id.as_deref(),
            Some("synthetic-response")
        );
        assert!(attempt.output.is_none());
    }
}
