use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    future::{Future, ready},
    pin::pin,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// Live counts of a reply that streams in, readable while it arrives. Each
/// delta event counts as one token, the unit servers usually stream, so the
/// counts approximate the provider's own usage report.
#[derive(Debug, Default)]
pub struct StreamProgress {
    sent: AtomicU64,
    reasoning: AtomicU64,
    output: AtomicU64,
}

impl StreamProgress {
    /// Approximate reasoning and answer tokens received so far.
    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.reasoning.load(Ordering::Relaxed),
            self.output.load(Ordering::Relaxed),
        )
    }

    /// The estimated tokens of the requests sent so far.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub fn add_sent(&self, tokens: usize) {
        self.sent.fetch_add(tokens as u64, Ordering::Relaxed);
    }

    pub(crate) fn add_reasoning(&self) {
        self.reasoning.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn add_output(&self) {
        self.output.fetch_add(1, Ordering::Relaxed);
    }
}

/// Splits server-sent events into JSON payloads as response chunks arrive.
#[derive(Default)]
pub(crate) struct EventLines {
    pending: Vec<u8>,
}

impl EventLines {
    pub(crate) fn feed(&mut self, chunk: &[u8], mut each: impl FnMut(&Value)) {
        self.pending.extend_from_slice(chunk);
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            if let Some(data) = line.strip_prefix(b"data:")
                && let Ok(value) = serde_json::from_slice::<Value>(data.trim_ascii())
            {
                each(&value);
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    /// Input tokens the provider stored for later requests, when it says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct OpenAiResponseMetadata {
    pub organization: Option<String>,
    pub requests: Option<RateLimitWindow>,
    pub tokens: Option<RateLimitWindow>,
    pub project_tokens: Option<RateLimitWindow>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct RateLimitWindow {
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    pub reset_after: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Cancelled,
    HttpError,
    ConnectionError,
    TransportError,
    InvalidResponse,
    Incomplete,
    Refused,
    ProviderFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    EntitlementUnavailable,
    AuthorizationRequired,
    AllowanceExhausted,
    RateLimited,
}

#[derive(Debug, Serialize)]
pub struct AttemptMetadata {
    pub outcome: Outcome,
    pub latency_ms: u64,
    pub http_status: Option<u16>,
    pub request_id: Option<String>,
    pub response_id: Option<String>,
    pub actual_model: Option<String>,
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_response: Option<OpenAiResponseMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<PauseReason>,
    /// The request field a provider refused, when it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected_param: Option<String>,
}

pub struct Attempt {
    pub metadata: AttemptMetadata,
    pub output: Option<String>,
    /// What an incomplete reply wrote before the output limit. Never a finished reply: whoever
    /// reads it must find in it a part that ends.
    pub partial: Option<String>,
    /// The tools a completed reply asked to call instead of answering.
    pub tool_calls: Vec<crate::ToolCall>,
    pub(crate) retry_after: Option<Duration>,
}

impl Attempt {
    pub fn new(outcome: Outcome) -> Self {
        Self {
            metadata: AttemptMetadata {
                outcome,
                latency_ms: 0,
                http_status: None,
                request_id: None,
                response_id: None,
                actual_model: None,
                usage: None,
                openai_response: None,
                pause_reason: None,
                rejected_param: None,
            },
            output: None,
            partial: None,
            tool_calls: Vec::new(),
            retry_after: None,
        }
    }
}

const MAX_ATTEMPTS: u8 = 3;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

pub(crate) async fn response_bytes(
    response: &mut reqwest::Response,
    attempt: &mut Attempt,
    mut observe: impl FnMut(&[u8]),
) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= MAX_RESPONSE_BYTES - bytes.len() => {
                observe(&chunk);
                bytes.extend_from_slice(&chunk);
            }
            Ok(Some(_)) => {
                attempt.metadata.outcome = Outcome::InvalidResponse;
                return None;
            }
            Ok(None) => return Some(bytes),
            Err(_) => return None,
        }
    }
}

/// A durable recorder is called before dispatch and after every observed result.
/// A failed write aborts the operation before any further dispatch.
pub async fn run_attempts<F, E>(
    mut send: impl FnMut() -> F,
    cancelled: impl Future<Output = ()>,
    mut record: impl FnMut(u8, Option<&AttemptMetadata>) -> Result<(), E>,
) -> Result<Attempt, E>
where
    F: Future<Output = Attempt>,
{
    let mut cancelled = pin!(cancelled);
    for number in 1..=MAX_ATTEMPTS {
        tokio::select! {
            biased;
            () = &mut cancelled => return Ok(Attempt::new(Outcome::Cancelled)),
            () = ready(()) => {}
        }
        record(number, None)?;
        let started = Instant::now();
        let mut attempt = tokio::select! {
            biased;
            () = &mut cancelled => Attempt::new(Outcome::Cancelled),
            attempt = send() => attempt,
        };
        attempt.metadata.latency_ms =
            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        record(number, Some(&attempt.metadata))?;
        let Some(delay) = attempt.retry_after else {
            return Ok(attempt);
        };
        if number == MAX_ATTEMPTS || delay > MAX_RETRY_WAIT {
            return Ok(attempt);
        }
        let backoff = Duration::from_millis(250 * 2_u64.pow(u32::from(number - 1)));
        tokio::select! {
            biased;
            () = &mut cancelled => return Ok(Attempt::new(Outcome::Cancelled)),
            () = tokio::time::sleep(delay.max(backoff)) => {}
        }
    }
    unreachable!("at least one attempt and the final iteration always returns")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_lines_join_events_split_across_chunks() {
        let mut lines = EventLines::default();
        let mut seen = Vec::new();
        for chunk in [
            &b"data: {\"a\""[..],
            b":1}\n\ndata: [DONE]\n",
            b"event: x\ndata: {\"b\":2}\n",
        ] {
            lines.feed(chunk, |value| seen.push(value.clone()));
        }
        assert_eq!(
            seen,
            [serde_json::json!({"a": 1}), serde_json::json!({"b": 2})]
        );
    }
    use std::{
        cell::Cell,
        future::{pending, poll_fn},
        task::Poll,
    };

    #[tokio::test]
    async fn repeated_transient_errors_have_exactly_three_recorded_attempts() {
        let mut records = Vec::new();
        let result = run_attempts(
            || {
                let mut attempt = Attempt::new(Outcome::HttpError);
                attempt.retry_after = Some(Duration::ZERO);
                ready(attempt)
            },
            pending(),
            |number, result| {
                records.push((number, result.map(|result| result.outcome)));
                Ok::<_, ()>(())
            },
        )
        .await
        .unwrap();
        assert_eq!(result.metadata.outcome, Outcome::HttpError);
        let retry = Some(Outcome::HttpError);
        assert_eq!(
            records,
            [
                (1, None),
                (1, retry),
                (2, None),
                (2, retry),
                (3, None),
                (3, retry)
            ]
        );
    }

    #[tokio::test]
    async fn cancellation_during_backoff_prevents_the_next_attempt() {
        let received = Cell::new(false);
        let stopped = poll_fn(|_| {
            if received.get() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        let mut records = Vec::new();
        let result = run_attempts(
            || {
                let mut attempt = Attempt::new(Outcome::HttpError);
                attempt.retry_after = Some(Duration::from_secs(3));
                ready(attempt)
            },
            stopped,
            |number, result| {
                records.push(number);
                received.set(result.is_some());
                Ok::<_, ()>(())
            },
        )
        .await
        .unwrap();
        assert_eq!(result.metadata.outcome, Outcome::Cancelled);
        assert_eq!(records, [1, 1]);
    }

    #[tokio::test]
    async fn long_retry_wait_stops_and_a_failed_ledger_write_prevents_dispatch() {
        let dispatched = Cell::new(0);
        let send = || {
            dispatched.set(dispatched.get() + 1);
            let mut attempt = Attempt::new(Outcome::HttpError);
            attempt.retry_after = Some(Duration::from_secs(6));
            ready(attempt)
        };
        let stopped = run_attempts(send, pending(), |_, _| Err("storage unavailable")).await;
        assert!(matches!(stopped, Err("storage unavailable")));
        assert_eq!(dispatched.get(), 0);
        let attempt = run_attempts(send, pending(), |_, _| Ok::<_, ()>(()))
            .await
            .unwrap();
        assert_eq!(attempt.metadata.outcome, Outcome::HttpError);
        assert_eq!(dispatched.get(), 1);
    }
}
