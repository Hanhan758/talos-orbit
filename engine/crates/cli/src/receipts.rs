//! Fail-closed execution ordering. This module never performs a filesystem action.
//! Only an operation with a durable intent may run, and a failed receipt stops
//! the batch. The caller keeps its already-persisted Running state and gate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptStage { Intent, Result, Cancelled, FinalState, GateRelease }

impl ReceiptStage {
    pub fn code(self) -> &'static str {
        match self {
            Self::Intent => "JOURNAL_INTENT",
            Self::Result => "JOURNAL_RESULT",
            Self::Cancelled => "JOURNAL_CANCELLED",
            Self::FinalState => "PLAN_FINALIZE",
            Self::GateRelease => "GATE_RELEASE",
        }
    }
}

pub trait Receipts<I, R> {
    fn intent(&mut self, item: &I) -> Result<(), String>;
    fn result(&mut self, result: &R) -> Result<(), String>;
    fn cancelled(&mut self, results: &[R]) -> Result<(), String>;
}

#[derive(Debug)]
pub struct BatchOutcome<R> {
    pub results: Vec<R>,
    pub cancelled: bool,
}

#[derive(Debug)]
pub struct BatchFailure<R> {
    pub stage: ReceiptStage,
    pub detail: String,
    /// Only results whose journal writes were acknowledged.
    pub confirmed: Vec<R>,
    /// The action returned, but its receipt could not be confirmed. Never retry it.
    pub observed: Option<R>,
    pub not_started_from: usize,
}

pub fn run_batch<I, R>(
    items: &[I], receipts: &mut impl Receipts<I, R>,
    mut cancelled: impl FnMut() -> bool,
    mut execute: impl FnMut(&I) -> R,
    mut cancelled_result: impl FnMut(&I) -> R,
    mut progress: impl FnMut(usize, &I),
) -> Result<BatchOutcome<R>, BatchFailure<R>> {
    let mut results = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        if cancelled() {
            let remaining: Vec<_> = items[idx..].iter().map(&mut cancelled_result).collect();
            if let Err(detail) = receipts.cancelled(&remaining) {
                return Err(BatchFailure { stage: ReceiptStage::Cancelled, detail,
                    confirmed: results, observed: None, not_started_from: idx });
            }
            results.extend(remaining);
            return Ok(BatchOutcome { results, cancelled: true });
        }
        if let Err(detail) = receipts.intent(item) {
            return Err(BatchFailure { stage: ReceiptStage::Intent, detail,
                confirmed: results, observed: None, not_started_from: idx });
        }
        let observed = execute(item);
        if let Err(detail) = receipts.result(&observed) {
            return Err(BatchFailure { stage: ReceiptStage::Result, detail,
                confirmed: results, observed: Some(observed), not_started_from: idx + 1 });
        }
        results.push(observed);
        progress(idx + 1, item);
    }
    Ok(BatchOutcome { results, cancelled: false })
}

/// A final-state write must succeed before releasing the mutation gate.
/// If either operation fails, the caller must return an explicit non-retryable
/// error rather than a successful execution response.
pub fn settle(
    persist_final: impl FnOnce() -> Result<(), String>,
    release_gate: impl FnOnce() -> Result<(), String>,
) -> Result<(), (ReceiptStage, String)> {
    persist_final().map_err(|e| (ReceiptStage::FinalState, e))?;
    release_gate().map_err(|e| (ReceiptStage::GateRelease, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Debug, PartialEq, Eq)]
    struct ResultRow(u8, bool);
    struct MockReceipts { events: RefCell<Vec<String>>, fail: &'static str }
    impl MockReceipts {
        fn append(&self, event: String) -> Result<(), String> {
            self.events.borrow_mut().push(event.clone());
            if event == self.fail { Err("synthetic persistence error".into()) } else { Ok(()) }
        }
    }
    impl Receipts<u8, ResultRow> for MockReceipts {
        fn intent(&mut self, id: &u8) -> Result<(), String> { self.append(format!("intent-{id}")) }
        fn result(&mut self, row: &ResultRow) -> Result<(), String> { self.append(format!("result-{}", row.0)) }
        fn cancelled(&mut self, _: &[ResultRow]) -> Result<(), String> { self.append("cancelled".into()) }
    }
    fn fixture(fail: &'static str) -> MockReceipts { MockReceipts { fail, events: RefCell::new(vec![]) } }

    #[test]
    fn success_requires_intent_then_result_for_each_action() {
        let mut receipts = fixture("");
        let executed = RefCell::new(vec![]);
        let progress = RefCell::new(vec![]);
        let result = run_batch(&[1, 2], &mut receipts, || false,
            |id| { executed.borrow_mut().push(*id); ResultRow(*id, true) },
            |id| ResultRow(*id, false), |idx, _| progress.borrow_mut().push(idx)).unwrap();
        assert_eq!(*receipts.events.borrow(), ["intent-1", "result-1", "intent-2", "result-2"]);
        assert_eq!(*executed.borrow(), [1, 2]);
        assert_eq!(*progress.borrow(), [1, 2]);
        assert_eq!(result.results, [ResultRow(1, true), ResultRow(2, true)]);
        assert!(!result.cancelled);
    }

    #[test]
    fn intent_failure_never_runs_current_or_later_actions() {
        let mut receipts = fixture("intent-2");
        let executed = RefCell::new(vec![]);
        let failure = run_batch(&[1, 2, 3], &mut receipts, || false,
            |id| { executed.borrow_mut().push(*id); ResultRow(*id, true) },
            |id| ResultRow(*id, false), |_, _| {}).unwrap_err();
        assert_eq!(failure.stage, ReceiptStage::Intent);
        assert_eq!(*executed.borrow(), [1]);
        assert_eq!(failure.confirmed, [ResultRow(1, true)]);
        assert!(failure.observed.is_none());
        assert_eq!(failure.not_started_from, 1);
    }

    #[test]
    fn result_failure_stops_batch_and_preserves_observed_but_unconfirmed_action() {
        let mut receipts = fixture("result-2");
        let executed = RefCell::new(vec![]);
        let progress = RefCell::new(vec![]);
        let failure = run_batch(&[1, 2, 3], &mut receipts, || false,
            |id| { executed.borrow_mut().push(*id); ResultRow(*id, true) },
            |id| ResultRow(*id, false), |idx, _| progress.borrow_mut().push(idx)).unwrap_err();
        assert_eq!(failure.stage, ReceiptStage::Result);
        assert_eq!(*executed.borrow(), [1, 2]);
        assert_eq!(*progress.borrow(), [1]);
        assert_eq!(failure.confirmed, [ResultRow(1, true)]);
        assert_eq!(failure.observed, Some(ResultRow(2, true)));
        assert_eq!(failure.not_started_from, 2);
    }

    #[test]
    fn cancellation_receipt_failure_does_not_execute_or_claim_cancellation_persisted() {
        let mut receipts = fixture("cancelled");
        let checked = Cell::new(0);
        let executed = RefCell::new(vec![]);
        let failure = run_batch(&[1, 2, 3], &mut receipts,
            || { let n = checked.get(); checked.set(n + 1); n > 0 },
            |id| { executed.borrow_mut().push(*id); ResultRow(*id, true) },
            |id| ResultRow(*id, false), |_, _| {}).unwrap_err();
        assert_eq!(failure.stage, ReceiptStage::Cancelled);
        assert_eq!(*executed.borrow(), [1]);
        assert_eq!(failure.confirmed, [ResultRow(1, true)]);
        assert_eq!(failure.not_started_from, 1);
    }

    #[test]
    fn successful_cancellation_records_remaining_without_executing_them() {
        let mut receipts = fixture("");
        let result = run_batch(&[1, 2], &mut receipts, || true,
            |_| panic!("cancelled actions must not execute"),
            |id| ResultRow(*id, false), |_, _| panic!("no progress")).unwrap();
        assert!(result.cancelled);
        assert_eq!(result.results, [ResultRow(1, false), ResultRow(2, false)]);
        assert_eq!(*receipts.events.borrow(), ["cancelled"]);
    }

    #[test]
    fn final_write_failure_keeps_gate_closed() {
        let release_called = Cell::new(false);
        let error = settle(|| Err("full".into()), || { release_called.set(true); Ok(()) }).unwrap_err();
        assert_eq!(error.0, ReceiptStage::FinalState);
        assert!(!release_called.get());
    }

    #[test]
    fn failed_gate_release_is_not_a_success() {
        let persisted = Cell::new(false);
        let error = settle(|| { persisted.set(true); Ok(()) },
            || { assert!(persisted.get()); Err("release failed".into()) }).unwrap_err();
        assert_eq!(error.0, ReceiptStage::GateRelease);
    }

    #[test]
    fn settlement_order_is_final_write_then_release() {
        let calls = RefCell::new(vec![]);
        settle(|| { calls.borrow_mut().push("persist"); Ok(()) },
            || { calls.borrow_mut().push("release"); Ok(()) }).unwrap();
        assert_eq!(*calls.borrow(), ["persist", "release"]);
    }
}
