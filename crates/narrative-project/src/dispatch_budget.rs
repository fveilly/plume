//! Durable reservations for concurrent attempts in one approved execution plan.

use crate::{Project, Result, check_version, storage, write_json};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;
use uuid::Uuid;

const DIRECTORY: &str = ".narrative/usage/budgets";

#[derive(Debug, Error)]
pub enum BudgetError {
    #[error("dispatch budget {0} belongs to a different project, plan, or limit")]
    Binding(Uuid),
    #[error("dispatch budget cannot admit another attempt")]
    Exhausted,
    #[error("an attempt under a monetary ceiling requires an upper cost estimate")]
    MissingCost,
    #[error("attempt {0:?} has a different binding or is in the wrong reservation state")]
    Attempt(AttemptId),
    #[error("usage receipt for {0:?} does not match its dispatch reservation")]
    Receipt(AttemptId),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Estimate {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Observed {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_micros: Option<u64>,
}

impl Observed {
    fn incomplete(self, tracks_cost: bool) -> bool {
        self.input_tokens.is_none()
            || self.output_tokens.is_none()
            || (tracks_cost && self.cost_micros.is_none())
    }

    fn merge(self, next: Self, id: AttemptId) -> Result<Self> {
        let merge = |old: Option<u64>, new: Option<u64>| {
            if old.is_some() && new.is_some() && old != new {
                Err(BudgetError::Receipt(id))
            } else {
                Ok(old.or(new))
            }
        };
        Ok(Self {
            input_tokens: merge(self.input_tokens, next.input_tokens)?,
            output_tokens: merge(self.output_tokens, next.output_tokens)?,
            cost_micros: merge(self.cost_micros, next.cost_micros)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AttemptId {
    pub run_id: Uuid,
    pub number: u8,
}

pub(crate) struct AttemptBinding<'a> {
    pub id: AttemptId,
    pub request_sha256: &'a ContentHash,
    pub estimate: Estimate,
    pub requires_receipt: bool,
}

/// Stored in a finished provider receipt alongside the run and request binding.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptLink {
    pub budget_id: Uuid,
    pub observed: Observed,
}

/// Units accounted for against the ceiling, including reserved units with unknown usage.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Status {
    pub calls: u128,
    pub input_tokens: u128,
    pub output_tokens: u128,
    pub cost_micros: u128,
    pub unstarted: Vec<AttemptId>,
    pub unresolved: Vec<AttemptId>,
}

impl Status {
    fn account(&mut self, estimate: Estimate, observed: Observed) {
        self.calls += 1;
        self.input_tokens += u128::from(observed.input_tokens.unwrap_or(estimate.input_tokens));
        self.output_tokens += u128::from(observed.output_tokens.unwrap_or(estimate.output_tokens));
        self.cost_micros += u128::from(observed.cost_micros.or(estimate.cost_micros).unwrap_or(0));
    }

    fn fits(&self, limits: Limits) -> bool {
        self.calls <= u128::from(limits.calls)
            && self.input_tokens <= u128::from(limits.input_tokens)
            && self.output_tokens <= u128::from(limits.output_tokens)
            && limits
                .cost_micros
                .is_none_or(|cap| self.cost_micros <= u128::from(cap))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema_version: u32,
    project_id: Uuid,
    budget_id: Uuid,
    plan_sha256: ContentHash,
    limits: Limits,
    entries: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: AttemptId,
    request_sha256: ContentHash,
    estimate: Estimate,
    state: State,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum State {
    Held,
    Started,
    Finished { observed: Observed },
    Released,
}

#[derive(Deserialize)]
struct ProviderReceipt {
    id: Uuid,
    attempt: u8,
    request_sha256: ContentHash,
    state: String,
    dispatch_budget: Option<ReceiptLink>,
}

pub struct DispatchBudget<'a> {
    project: &'a Project,
    id: Uuid,
    plan_sha256: ContentHash,
    limits: Limits,
}

impl Project {
    /// The caller validates the approved plan and supplies its immutable accounting ceiling.
    pub fn open_dispatch_budget(
        &self,
        id: Uuid,
        plan_sha256: ContentHash,
        limits: Limits,
    ) -> Result<DispatchBudget<'_>> {
        let _lock = self.lock_with_pending_repair()?;
        let usage = self.path(".narrative/usage")?;
        storage::mkdir(&usage)?;
        let directory = self.path(DIRECTORY)?;
        storage::mkdir(&directory)?;
        storage::sync_parent(&directory)?;
        storage::sync_parent(&usage)?;
        let budget = DispatchBudget {
            project: self,
            id,
            plan_sha256,
            limits,
        };
        let path = budget.path()?;
        if storage::metadata(&path)?.is_some() {
            budget.read()?;
        } else {
            write_json(
                &path,
                &Ledger {
                    schema_version: SCHEMA_VERSION,
                    project_id: self.config().project_id,
                    budget_id: id,
                    plan_sha256: budget.plan_sha256.clone(),
                    limits,
                    entries: Vec::new(),
                },
                false,
            )?;
            storage::sync_parent(&path)?;
        }
        Ok(budget)
    }

    /// The usage a ledger records, reconciled with receipts in memory,
    /// without creating or rewriting the ledger: an empty status when no
    /// attempt was ever reserved. Read-only views use this.
    pub fn dispatch_budget_status(
        &self,
        id: Uuid,
        plan_sha256: ContentHash,
        limits: Limits,
    ) -> Result<Status> {
        let _lock = self.lock_with_pending_repair()?;
        let budget = DispatchBudget {
            project: self,
            id,
            plan_sha256,
            limits,
        };
        if storage::metadata(&budget.path()?)?.is_none() {
            return Ok(Status::default());
        }
        let mut ledger = budget.read()?;
        budget.reconcile(&mut ledger)?;
        Ok(ledger.status())
    }
}

impl DispatchBudget<'_> {
    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn project(&self) -> &Project {
        self.project
    }

    pub(crate) fn matches(
        &self,
        project_id: Uuid,
        id: Uuid,
        plan_sha256: &ContentHash,
        limits: Limits,
    ) -> bool {
        self.project.config().project_id == project_id
            && self.id == id
            && &self.plan_sha256 == plan_sha256
            && self.limits == limits
    }

    pub(crate) fn check_attempts<'a>(
        &self,
        attempts: impl IntoIterator<Item = AttemptBinding<'a>>,
    ) -> Result<()> {
        let _lock = self.project.lock_with_pending_repair()?;
        let mut ledger = self.read()?;
        if self.reconcile(&mut ledger)? {
            self.save(&ledger)?;
        }
        for attempt in attempts {
            if !ledger.entries.iter().any(|entry| {
                entry.id == attempt.id
                    && &entry.request_sha256 == attempt.request_sha256
                    && entry.estimate == attempt.estimate
                    && (!attempt.requires_receipt || matches!(entry.state, State::Finished { .. }))
            }) {
                return Err(BudgetError::Attempt(attempt.id).into());
            }
        }
        Ok(())
    }

    pub fn hold(
        &self,
        id: AttemptId,
        request_sha256: &ContentHash,
        estimate: Estimate,
    ) -> Result<()> {
        let _lock = self.project.lock_with_pending_repair()?;
        let mut ledger = self.read()?;
        if ledger.entries.iter().any(|entry| entry.id == id) {
            return Err(BudgetError::Attempt(id).into());
        }
        if self.limits.cost_micros.is_some() && estimate.cost_micros.is_none() {
            return Err(BudgetError::MissingCost.into());
        }
        if self.reconcile(&mut ledger)? {
            self.save(&ledger)?;
        }
        let mut status = ledger.status();
        status.account(estimate, Observed::default());
        if !status.fits(self.limits) {
            return Err(BudgetError::Exhausted.into());
        }
        ledger.entries.push(Entry {
            id,
            request_sha256: request_sha256.clone(),
            estimate,
            state: State::Held,
        });
        self.save(&ledger)
    }

    /// Persist the dispatch boundary before invoking the transport. Starting twice is rejected.
    pub fn start(&self, id: AttemptId, request_sha256: &ContentHash) -> Result<()> {
        self.transition_held(id, request_sha256, State::Started)
    }

    /// Safe even after restart. A started request may still consume tokens or incur a charge.
    pub fn release_unstarted(&self, id: AttemptId, request_sha256: &ContentHash) -> Result<()> {
        self.transition_held(id, request_sha256, State::Released)
    }

    /// Reconcile any finished receipts published before an interruption.
    pub fn status(&self) -> Result<Status> {
        let _lock = self.project.lock_with_pending_repair()?;
        let mut ledger = self.read()?;
        if self.reconcile(&mut ledger)? {
            self.save(&ledger)?;
        }
        Ok(ledger.status())
    }

    fn transition_held(
        &self,
        id: AttemptId,
        request_sha256: &ContentHash,
        next: State,
    ) -> Result<()> {
        let _lock = self.project.lock_with_pending_repair()?;
        let mut ledger = self.read()?;
        let index = ledger
            .entries
            .iter()
            .position(|entry| {
                entry.id == id
                    && &entry.request_sha256 == request_sha256
                    && matches!(entry.state, State::Held)
            })
            .ok_or(BudgetError::Attempt(id))?;
        if matches!(next, State::Started) {
            if self.reconcile(&mut ledger)? {
                self.save(&ledger)?;
            }
            if !ledger.status().fits(self.limits) {
                return Err(BudgetError::Exhausted.into());
            }
        }
        ledger.entries[index].state = next;
        self.save(&ledger)
    }

    fn reconcile(&self, ledger: &mut Ledger) -> Result<bool> {
        let mut changed = false;
        for entry in &mut ledger.entries {
            let tracks_cost =
                self.limits.cost_micros.is_some() || entry.estimate.cost_micros.is_some();
            let previous = match entry.state {
                State::Started => None,
                State::Finished { observed } if observed.incomplete(tracks_cost) => Some(observed),
                _ => continue,
            };
            let id = entry.id;
            let Some(receipt) = self.project.provider_attempt(id.run_id, id.number)? else {
                continue;
            };
            let receipt: ProviderReceipt = serde_json::from_value(receipt)?;
            if receipt.id != id.run_id
                || receipt.attempt != id.number
                || receipt.request_sha256 != entry.request_sha256
            {
                return Err(BudgetError::Receipt(id).into());
            }
            if receipt.state == "started" {
                continue;
            }
            let link = receipt
                .dispatch_budget
                .filter(|link| link.budget_id == self.id && receipt.state == "finished")
                .ok_or(BudgetError::Receipt(id))?;
            let observed = previous.unwrap_or_default().merge(link.observed, id)?;
            if Some(observed) != previous {
                entry.state = State::Finished { observed };
                changed = true;
            }
        }
        Ok(changed)
    }

    fn path(&self) -> Result<PathBuf> {
        self.project
            .checked_file_path(&format!("{DIRECTORY}/{}.json", self.id))
    }

    fn read(&self) -> Result<Ledger> {
        let ledger: Ledger =
            serde_json::from_slice(&storage::read(&self.path()?, storage::MAX_METADATA_BYTES)?)?;
        check_version("dispatch budget", ledger.schema_version)?;
        if ledger.project_id != self.project.config().project_id
            || ledger.budget_id != self.id
            || ledger.plan_sha256 != self.plan_sha256
            || ledger.limits != self.limits
        {
            return Err(BudgetError::Binding(self.id).into());
        }
        Ok(ledger)
    }

    fn save(&self, ledger: &Ledger) -> Result<()> {
        let path = self.path()?;
        write_json(&path, ledger, true)?;
        storage::sync_parent(&path)
    }
}

impl Ledger {
    fn status(&self) -> Status {
        let mut status = Status::default();
        for entry in &self.entries {
            let observed = match entry.state {
                State::Held | State::Started => Observed::default(),
                State::Finished { observed } => observed,
                State::Released => continue,
            };
            status.account(entry.estimate, observed);
            match entry.state {
                State::Held => status.unstarted.push(entry.id),
                State::Started => status.unresolved.push(entry.id),
                State::Finished { observed }
                    if observed.incomplete(
                        self.limits.cost_micros.is_some() || entry.estimate.cost_micros.is_some(),
                    ) =>
                {
                    status.unresolved.push(entry.id)
                }
                _ => {}
            }
        }
        status
    }
}
