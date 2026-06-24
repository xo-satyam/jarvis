//! Transaction & rollback (Plan §7).
//!
//! Multi-step destructive operations create a checkpoint before each step. If
//! any step fails, all previous steps are rolled back in reverse order. Disk
//! space is verified before creating checkpoints. External actions that can't
//! be rolled back (sent emails) are flagged for extra confirmation.

use crate::error::{JarvisError, Result};

/// A reversible step: a forward action plus the inverse needed to undo it.
pub struct Step {
    pub name: String,
    /// Returns Ok on success. On failure the transaction rolls back.
    pub forward: Box<dyn FnMut() -> Result<()> + Send>,
    /// Undo for this step. None = irreversible (e.g. sent email) → blocks
    /// rollback past this point and is surfaced to the user up front.
    pub undo: Option<Box<dyn FnMut() -> Result<()> + Send>>,
}

impl Step {
    pub fn reversible(
        name: impl Into<String>,
        forward: impl FnMut() -> Result<()> + Send + 'static,
        undo: impl FnMut() -> Result<()> + Send + 'static,
    ) -> Self {
        Step {
            name: name.into(),
            forward: Box::new(forward),
            undo: Some(Box::new(undo)),
        }
    }
    pub fn irreversible(
        name: impl Into<String>,
        forward: impl FnMut() -> Result<()> + Send + 'static,
    ) -> Self {
        Step {
            name: name.into(),
            forward: Box::new(forward),
            undo: None,
        }
    }
}

/// Outcome of running a transaction.
#[derive(Debug, PartialEq)]
pub enum TxOutcome {
    Committed { steps: usize },
    RolledBack { failed_step: String, undone: Vec<String>, undo_errors: Vec<String> },
}

pub struct Transaction {
    steps: Vec<Step>,
}

impl Transaction {
    pub fn new() -> Self {
        Transaction { steps: vec![] }
    }

    pub fn add(mut self, step: Step) -> Self {
        self.steps.push(step);
        self
    }

    /// True if any step is irreversible — caller must get extra confirmation
    /// before running (Plan §7).
    pub fn has_irreversible(&self) -> bool {
        self.steps.iter().any(|s| s.undo.is_none())
    }

    /// Verify free disk space before checkpointing. `available` and `needed`
    /// are bytes; injected so it's testable without touching the filesystem.
    pub fn verify_disk(available: u64, needed: u64) -> Result<()> {
        if available < needed {
            return Err(JarvisError::DiskFull(format!(
                "need {needed} bytes for checkpoints, only {available} available"
            )));
        }
        Ok(())
    }

    /// Execute all steps. On any failure, undo completed steps in reverse order.
    pub fn run(mut self) -> TxOutcome {
        let mut completed: Vec<usize> = vec![];
        for (i, step) in self.steps.iter_mut().enumerate() {
            match (step.forward)() {
                Ok(()) => completed.push(i),
                Err(e) => {
                    tracing::warn!(step = %step.name, error = %e, "step failed; rolling back");
                    let failed_step = step.name.clone();
                    let mut undone = vec![];
                    let mut undo_errors = vec![];
                    // Reverse order rollback.
                    for &j in completed.iter().rev() {
                        let s = &mut self.steps[j];
                        match &mut s.undo {
                            Some(undo) => match undo() {
                                Ok(()) => undone.push(s.name.clone()),
                                Err(ue) => undo_errors.push(format!("{}: {ue}", s.name)),
                            },
                            None => undo_errors
                                .push(format!("{}: irreversible, cannot undo", s.name)),
                        }
                    }
                    return TxOutcome::RolledBack { failed_step, undone, undo_errors };
                }
            }
        }
        TxOutcome::Committed { steps: completed.len() }
    }
}

impl Default for Transaction {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn disk_check_blocks_when_full() {
        assert!(Transaction::verify_disk(100, 200).is_err());
        assert!(Transaction::verify_disk(500, 200).is_ok());
    }

    #[test]
    fn all_steps_commit() {
        let log = Arc::new(Mutex::new(vec![]));
        let (l1, l2) = (log.clone(), log.clone());
        let tx = Transaction::new()
            .add(Step::reversible("a", move || { l1.lock().unwrap().push("a"); Ok(()) }, || Ok(())))
            .add(Step::reversible("b", move || { l2.lock().unwrap().push("b"); Ok(()) }, || Ok(())));
        assert_eq!(tx.run(), TxOutcome::Committed { steps: 2 });
        assert_eq!(*log.lock().unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn failure_rolls_back_in_reverse() {
        let undo_log = Arc::new(Mutex::new(vec![]));
        let (u1, u2) = (undo_log.clone(), undo_log.clone());
        let tx = Transaction::new()
            .add(Step::reversible("step1", || Ok(()), move || { u1.lock().unwrap().push("undo1"); Ok(()) }))
            .add(Step::reversible("step2", || Ok(()), move || { u2.lock().unwrap().push("undo2"); Ok(()) }))
            .add(Step::reversible("step3", || Err(JarvisError::Other("boom".into())), || Ok(())));
        match tx.run() {
            TxOutcome::RolledBack { failed_step, undone, .. } => {
                assert_eq!(failed_step, "step3");
                assert_eq!(undone, vec!["step2", "step1"]); // reverse order
            }
            other => panic!("expected rollback, got {other:?}"),
        }
        assert_eq!(*undo_log.lock().unwrap(), vec!["undo2", "undo1"]);
    }

    #[test]
    fn irreversible_flagged() {
        let tx = Transaction::new().add(Step::irreversible("send_email", || Ok(())));
        assert!(tx.has_irreversible());
    }
}
