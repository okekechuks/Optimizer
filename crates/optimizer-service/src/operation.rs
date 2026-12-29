//! Reversible operations: the contract every module change goes through
//! (GO-031, ADR-020, docs/OPTIMIZATION_SAFETY.md §6.1).
//!
//! A module describes one kind of change by implementing [`Operation`]:
//! how to read a target's current state, and how to write a state to it.
//! It does not drive the lifecycle itself. [`apply`] and the restorer from
//! [`OperationRestorer`] do, always in this order:
//!
//! 1. Identify and validate the target, and read its current state.
//! 2. Record the original state in the journal and make it durable.
//! 3. Write the new state.
//! 4. Read it back to verify it.
//! 5. Mark the record applied, or put the original back if anything failed.
//!    The mark is saved with the next journal save, not on its own; if the
//!    service dies first the record stays `Recorded`, which recovery treats
//!    like `Applied` (ADR-034).
//!
//! Restoring reads the target first. If it is gone, or something else has
//! changed it since, nothing is written and the record says why (§6.4).
//!
//! Step 2 cannot be skipped: [`Operation::write`] takes a [`Recorded`],
//! which only this module can create, and only once the journal has saved
//! the record. A module therefore has no way to apply a change through this
//! interface without a durable record of the original state.

use std::fmt;
use std::sync::Arc;

use optimizer_core::protocol::ModuleId;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::journal::{ErrorInfo, Journal, NewRecord, Record, RestoreResult, Restorer};
use crate::log::{log_info, log_warn};

/// Proof that the original state of a change is on disk in the journal.
/// Its field is private, so only this module can make one.
#[derive(Debug)]
pub struct Recorded {
    record: u64,
}

impl Recorded {
    /// The journal record this change belongs to.
    #[cfg(test)]
    pub fn record(&self) -> u64 {
        self.record
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpError {
    /// The target does not exist, is no longer the one that was recorded
    /// (for a process: same PID, different creation time), is in a state
    /// this operation never touches (for a process: a priority class it does
    /// not manage), or the state to write no longer exists (for the power
    /// plan: a plan deleted since). Applying skips it; restoring leaves it as
    /// it is and records why.
    Gone(String),
    /// Reading or writing failed.
    Failed(ErrorInfo),
}

/// One kind of reversible change, such as setting a process's priority class.
pub trait Operation: Send + Sync {
    /// What identifies the target and lets `read` check it is still the same
    /// one. Recorded in the journal.
    type Target: Serialize + DeserializeOwned;
    /// The state that is read, applied and restored. Equality is what
    /// verification checks.
    type State: Serialize + DeserializeOwned + PartialEq + fmt::Debug;

    fn module(&self) -> ModuleId;

    /// The journal's operation name: lowercase, digits and underscores.
    fn name(&self) -> &'static str;

    /// Checks the target is still the one described and reads its state.
    /// Changes nothing.
    fn read(&self, target: &Self::Target) -> Result<Self::State, OpError>;

    /// Writes `state` to the target. Only called with a durable record.
    /// Must not touch anything but the target.
    fn write(
        &self,
        recorded: &Recorded,
        target: &Self::Target,
        state: &Self::State,
    ) -> Result<(), OpError>;
}

/// So one instance can be both used by its module and registered as a
/// restorer.
impl<T: Operation + ?Sized> Operation for Arc<T> {
    type Target = T::Target;
    type State = T::State;

    fn module(&self) -> ModuleId {
        (**self).module()
    }
    fn name(&self) -> &'static str {
        (**self).name()
    }
    fn read(&self, target: &Self::Target) -> Result<Self::State, OpError> {
        (**self).read(target)
    }
    fn write(
        &self,
        recorded: &Recorded,
        target: &Self::Target,
        state: &Self::State,
    ) -> Result<(), OpError> {
        (**self).write(recorded, target, state)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Changed and verified.
    Applied { record: u64 },
    /// Nothing was changed that needs putting back. Usually nothing was
    /// recorded either: the target is already in the desired state, or it
    /// does not exist. If the target ended while it was being changed, a
    /// record was made, and it is closed as not restorable (ADR-034).
    Skipped(String),
    /// Not applied. The target is as it was: either nothing was written, or
    /// what was written has been put back and verified.
    Failed {
        error: ErrorInfo,
        record: Option<u64>,
    },
    /// Applying failed partway and putting the original back failed too. The
    /// record stays incomplete, so Restore and recovery try again.
    NeedsRestore { error: ErrorInfo, record: u64 },
}

fn error(detail: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(None, detail)
}

/// Applies `desired` to `target` for `session_id`, following the lifecycle
/// above.
pub fn apply<O: Operation>(
    journal: &mut Journal,
    session_id: u64,
    op: &O,
    target: &O::Target,
    desired: &O::State,
) -> ApplyOutcome {
    let name = op.name();
    // 1. Identify, validate and read.
    let original = match op.read(target) {
        Ok(state) => state,
        Err(OpError::Gone(why)) => return ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    };
    if original == *desired {
        return ApplyOutcome::Skipped("already in the desired state".into());
    }

    // 2. Record the original durably. Without that, nothing is written.
    let values = (
        serde_json::to_value(target),
        serde_json::to_value(&original),
        serde_json::to_value(desired),
    );
    let (Ok(target_json), Ok(original_json), Ok(desired_json)) = values else {
        return ApplyOutcome::Failed {
            error: error("the change cannot be recorded"),
            record: None,
        };
    };
    let record = match journal.begin(NewRecord {
        session_id,
        module: op.module(),
        operation: name.to_owned(),
        target: target_json,
        original: original_json,
        desired: desired_json,
    }) {
        Ok(id) => id,
        Err(err) => {
            return ApplyOutcome::Failed {
                error: error(err.to_string()),
                record: None,
            };
        }
    };
    let recorded = Recorded { record };

    // 3 and 4. Write, then read back.
    let result = op
        .write(&recorded, target, desired)
        .and_then(|()| op.read(target));
    let (failure, gone) = match result {
        Ok(now) if now == *desired => {
            // 5. The mark is saved with the next save. If that never comes,
            // the record stays `Recorded`, which recovery and Restore treat
            // like `Applied`.
            if let Err(err) = journal.mark_applied_lazy(record) {
                log_warn!("journal record {record}: applied, but not marked: {err}");
            }
            log_info!("journal record {record}: {name} applied");
            return ApplyOutcome::Applied { record };
        }
        Ok(now) => (
            error(format!("the change did not take effect (found {now:?})")),
            false,
        ),
        Err(OpError::Gone(why)) => (error(why), true),
        Err(OpError::Failed(error)) => (error, false),
    };
    if gone {
        // Not a fault: the target ended, or changed hands, meanwhile.
        log_info!(
            "journal record {record}: {name}: {}; closing the record",
            failure.detail
        );
    } else {
        log_warn!("journal record {record}: {name} failed: {}", failure.detail);
    }
    let detail = failure.detail.clone();
    let outcome = roll_back(journal, op, &recorded, target, &original, failure);
    if gone && !matches!(outcome, ApplyOutcome::Skipped(_)) {
        // The target was reported gone at the write, yet the roll back did not
        // find it so: that is a failure after all, and it gets its warning.
        log_warn!("journal record {record}: {name} failed: {detail}");
    }
    outcome
}

/// Records a change this session caused without writing it: the target is
/// already in `desired` because of an earlier change of the session, and
/// would be in `original` without it. Used for a child process that
/// inherited Below Normal from a parent the session lowered (ADR-033). The
/// record is restored like any other, so Restore and recovery put the
/// target back to `original`. Nothing is written here.
pub fn adopt<O: Operation>(
    journal: &mut Journal,
    session_id: u64,
    op: &O,
    target: &O::Target,
    original: &O::State,
    desired: &O::State,
) -> ApplyOutcome {
    let name = op.name();
    match op.read(target) {
        Ok(now) if now == *desired => {}
        Ok(now) => return ApplyOutcome::Skipped(format!("it is {now:?}, not {desired:?}")),
        Err(OpError::Gone(why)) => return ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    }
    let values = (
        serde_json::to_value(target),
        serde_json::to_value(original),
        serde_json::to_value(desired),
    );
    let (Ok(target_json), Ok(original_json), Ok(desired_json)) = values else {
        return ApplyOutcome::Failed {
            error: error("the change cannot be recorded"),
            record: None,
        };
    };
    let record = match journal.begin(NewRecord {
        session_id,
        module: op.module(),
        operation: name.to_owned(),
        target: target_json,
        original: original_json,
        desired: desired_json,
    }) {
        Ok(id) => id,
        Err(err) => {
            return ApplyOutcome::Failed {
                error: error(err.to_string()),
                record: None,
            };
        }
    };
    // Saved with the next save. If that never comes, the record stays
    // `Recorded`, which recovery and Restore treat like `Applied`.
    if let Err(err) = journal.mark_applied_lazy(record) {
        log_warn!("journal record {record}: adopted, but not marked: {err}");
    }
    log_info!("journal record {record}: {name} adopted (inherited)");
    ApplyOutcome::Applied { record }
}

/// Puts the original back after a failed apply. Unlike a restore later on,
/// this writes even if the state is neither the original nor the desired
/// one: this process wrote last, so a partial state is its own.
fn roll_back<O: Operation>(
    journal: &mut Journal,
    op: &O,
    recorded: &Recorded,
    target: &O::Target,
    original: &O::State,
    error: ErrorInfo,
) -> ApplyOutcome {
    let record = recorded.record;
    let failed = |error| ApplyOutcome::Failed {
        error,
        record: Some(record),
    };
    let marked = match op.read(target) {
        Ok(now) if now == *original => {
            // Nothing changed.
            let marked = journal.mark_not_applied(record, error.clone());
            report(record, marked);
            return failed(error);
        }
        Err(OpError::Gone(why)) => {
            // The target ended during the change, or is no longer one this
            // operation touches. Nothing is left to put back and nothing was
            // wrong, so this is a skip, not a failure (ADR-034). The record
            // is still closed, and says why.
            let marked = journal.mark_not_restorable(record, &why);
            report(record, marked);
            return ApplyOutcome::Skipped(why);
        }
        _ => match write_verified(op, recorded, target, original) {
            Ok(()) => journal.mark_restored(record),
            Err(OpError::Gone(why)) => {
                // The original cannot be written any more: say so, do not retry.
                let marked = journal.mark_not_restorable(record, &why);
                report(record, marked);
                return failed(error);
            }
            Err(OpError::Failed(restore_error)) => {
                log_warn!(
                    "journal record {record}: putting the original back failed: {}",
                    restore_error.detail
                );
                let marked = journal.mark_restore_failed(record, restore_error);
                report(record, marked);
                return ApplyOutcome::NeedsRestore { error, record };
            }
        },
    };
    report(record, marked);
    failed(error)
}

/// A status that could not be saved leaves the record incomplete, which is
/// safe: Restore and recovery check the target again.
fn report(record: u64, marked: Result<(), crate::journal::JournalError>) {
    if let Err(err) = marked {
        log_warn!("journal record {record}: status not saved: {err}");
    }
}

/// Writes `state` and reads it back. `Gone` means the state cannot be
/// written at all; retrying will not help.
fn write_verified<O: Operation>(
    op: &O,
    recorded: &Recorded,
    target: &O::Target,
    state: &O::State,
) -> Result<(), OpError> {
    op.write(recorded, target, state)?;
    match op.read(target)? {
        now if now == *state => Ok(()),
        now => Err(OpError::Failed(error(format!(
            "the state did not take effect (found {now:?})"
        )))),
    }
}

/// Restores the records of one operation kind, for recovery and Restore.
/// Registered with the service for every operation a module can perform.
pub struct OperationRestorer<O>(pub O);

impl<O: Operation> Restorer for OperationRestorer<O> {
    fn handles(&self, record: &Record) -> bool {
        record.module.known() == Some(self.0.module()) && record.operation == self.0.name()
    }

    fn restore(&self, record: &Record) -> RestoreResult {
        let op = &self.0;
        let (Ok(target), Ok(original), Ok(desired)) = (
            serde_json::from_value::<O::Target>(record.target.clone()),
            serde_json::from_value::<O::State>(record.original.clone()),
            serde_json::from_value::<O::State>(record.desired.clone()),
        ) else {
            return RestoreResult::NotRestorable(
                "the record cannot be read by this version".into(),
            );
        };
        let recorded = Recorded { record: record.id };
        match op.read(&target) {
            Err(OpError::Gone(why)) => RestoreResult::NotRestorable(why),
            Err(OpError::Failed(error)) => RestoreResult::Failed(error),
            // Never applied (a crash before the write), or already put back.
            Ok(now) if now == original => RestoreResult::Restored,
            // Changed by something else since: writing would be a guess.
            Ok(now) if now != desired => RestoreResult::NotRestorable(format!(
                "changed by something else since (found {now:?}); left as it is"
            )),
            Ok(_) => match write_verified(op, &recorded, &target, &original) {
                Ok(()) => RestoreResult::Restored,
                Err(OpError::Gone(why)) => RestoreResult::NotRestorable(why),
                Err(OpError::Failed(error)) => RestoreResult::Failed(error),
            },
        }
    }
}

/// A proof of a record, for tests that set up a starting state.
#[cfg(test)]
pub(crate) mod testing {
    pub fn recorded(record: u64) -> super::Recorded {
        super::Recorded { record }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::Status;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        /// The write fails and changes nothing.
        Refuse,
        /// The write reports success but changes nothing.
        Ignore,
        /// The write changes the value to garbage, then fails.
        Partial,
        /// The target disappears while it is being written.
        Vanish,
    }

    /// Stands in for the system: named integer settings.
    struct Fake {
        journal_dir: PathBuf,
        values: Mutex<HashMap<String, i64>>,
        /// Faults for the next writes, in order.
        faults: Mutex<Vec<Fault>>,
        writes: Mutex<usize>,
    }

    impl Fake {
        fn new(journal_dir: &Path, values: &[(&str, i64)]) -> Arc<Self> {
            Arc::new(Self {
                journal_dir: journal_dir.to_owned(),
                values: Mutex::new(values.iter().map(|(k, v)| (k.to_string(), *v)).collect()),
                faults: Mutex::new(Vec::new()),
                writes: Mutex::new(0),
            })
        }
        fn get(&self, key: &str) -> Option<i64> {
            self.values.lock().unwrap().get(key).copied()
        }
        fn set(&self, key: &str, value: i64) {
            self.values.lock().unwrap().insert(key.into(), value);
        }
        fn fail_next(&self, faults: &[Fault]) {
            *self.faults.lock().unwrap() = faults.to_vec();
        }
        fn writes(&self) -> usize {
            *self.writes.lock().unwrap()
        }
    }

    impl Operation for Fake {
        type Target = String;
        type State = i64;

        fn module(&self) -> ModuleId {
            ModuleId::PowerScheme
        }
        fn name(&self) -> &'static str {
            "set_value"
        }
        fn read(&self, key: &String) -> Result<i64, OpError> {
            self.get(key)
                .ok_or_else(|| OpError::Gone(format!("{key} no longer exists")))
        }
        fn write(&self, recorded: &Recorded, key: &String, value: &i64) -> Result<(), OpError> {
            *self.writes.lock().unwrap() += 1;
            // The acceptance test of GO-031: when anything is written, a
            // separate reader of the journal on disk already finds the record.
            let on_disk = Journal::open(Some(&self.journal_dir));
            assert!(
                on_disk.records().iter().any(|r| r.id == recorded.record()),
                "write {} before its record is on disk",
                recorded.record()
            );
            let fault = {
                let mut faults = self.faults.lock().unwrap();
                (!faults.is_empty()).then(|| faults.remove(0))
            };
            match fault {
                None => {
                    self.read(key)?;
                    self.set(key, *value);
                    Ok(())
                }
                Some(Fault::Refuse) => Err(OpError::Failed(ErrorInfo::new(Some(5), "denied"))),
                Some(Fault::Ignore) => Ok(()),
                Some(Fault::Partial) => {
                    self.set(key, -999);
                    Err(OpError::Failed(ErrorInfo::new(Some(31), "device error")))
                }
                Some(Fault::Vanish) => {
                    self.values.lock().unwrap().remove(key);
                    Err(OpError::Gone(format!("{key} no longer exists")))
                }
            }
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("go-op-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn status(journal: &Journal, id: u64) -> Status {
        journal
            .records()
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .status
    }

    fn key() -> String {
        "volume".into()
    }

    #[test]
    fn a_change_is_recorded_before_it_is_written_then_verified() {
        let dir = temp_dir("apply");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(Some(&dir));
        let outcome = apply(&mut journal, 3, &fake, &key(), &20);
        let ApplyOutcome::Applied { record } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(fake.get("volume"), Some(20));
        // The record is on disk. Its mark may still be only in memory, until
        // the next save (ADR-034).
        let saved = Journal::open(Some(&dir));
        let r = &saved.records()[0];
        assert_eq!((r.id, r.session_id), (record, 3));
        assert!(matches!(r.status, Status::Recorded | Status::Applied));
        assert_eq!(r.original, serde_json::json!(10));
        assert_eq!(r.desired, serde_json::json!(20));
        assert_eq!(status(&journal, record), Status::Applied, "in memory");
        journal.flush().unwrap();
        let saved = Journal::open(Some(&dir));
        assert_eq!(status(&saved, record), Status::Applied, "after the flush");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_written_without_a_usable_journal() {
        let dir = temp_dir("no-journal");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(None);
        let outcome = apply(&mut journal, 1, &fake, &key(), &20);
        assert!(
            matches!(outcome, ApplyOutcome::Failed { record: None, .. }),
            "{outcome:?}"
        );
        assert_eq!(fake.writes(), 0);
        assert_eq!(fake.get("volume"), Some(10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_recorded_when_there_is_nothing_to_change() {
        let dir = temp_dir("skip");
        let fake = Fake::new(&dir, &[("volume", 20)]);
        let mut journal = Journal::open(Some(&dir));
        assert!(matches!(
            apply(&mut journal, 1, &fake, &key(), &20),
            ApplyOutcome::Skipped(_)
        ));
        assert!(matches!(
            apply(&mut journal, 1, &fake, &"missing".to_string(), &20),
            ApplyOutcome::Skipped(_)
        ));
        assert!(journal.records().is_empty());
        assert_eq!(fake.writes(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refused_or_ignored_write_is_recorded_as_not_applied() {
        for fault in [Fault::Refuse, Fault::Ignore] {
            let dir = temp_dir(&format!("{fault:?}"));
            let fake = Fake::new(&dir, &[("volume", 10)]);
            fake.fail_next(&[fault]);
            let mut journal = Journal::open(Some(&dir));
            let outcome = apply(&mut journal, 1, &fake, &key(), &20);
            let ApplyOutcome::Failed {
                record: Some(id), ..
            } = outcome
            else {
                panic!("{fault:?}: {outcome:?}");
            };
            assert_eq!(status(&journal, id), Status::NotApplied, "{fault:?}");
            assert_eq!(fake.get("volume"), Some(10));
            assert_eq!(fake.writes(), 1, "{fault:?}: nothing to put back");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_partial_write_is_rolled_back_and_verified() {
        let dir = temp_dir("partial");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        fake.fail_next(&[Fault::Partial]);
        let mut journal = Journal::open(Some(&dir));
        let outcome = apply(&mut journal, 1, &fake, &key(), &20);
        let ApplyOutcome::Failed {
            record: Some(id),
            error,
        } = outcome
        else {
            panic!("{outcome:?}");
        };
        assert_eq!(error.code, Some(31), "the apply error is reported");
        assert_eq!(fake.get("volume"), Some(10));
        assert_eq!(status(&journal, id), Status::Restored);
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_roll_back_is_left_for_restore() {
        let dir = temp_dir("needs-restore");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        fake.fail_next(&[Fault::Partial, Fault::Refuse]);
        let mut journal = Journal::open(Some(&dir));
        let outcome = apply(&mut journal, 1, &fake, &key(), &20);
        let ApplyOutcome::NeedsRestore { record, .. } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(status(&journal, record), Status::RestoreFailed);
        assert_eq!(fake.get("volume"), Some(-999));
        assert_eq!(journal.incomplete().count(), 1, "left for Restore");

        // Later, a restore cannot tell this leftover from a value someone
        // else set, so it does not guess (§6.4): the record says why, and
        // the value is left for a person to see.
        let restorer = OperationRestorer(fake.clone());
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!((summary.not_restorable, summary.remaining), (1, 0));
        assert_eq!(fake.get("volume"), Some(-999));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_restore_is_retried_while_the_value_is_still_the_desired_one() {
        let dir = temp_dir("retry");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(Some(&dir));
        let ApplyOutcome::Applied { record } = apply(&mut journal, 1, &fake, &key(), &20) else {
            panic!()
        };
        let restorer = OperationRestorer(fake.clone());
        fake.fail_next(&[Fault::Refuse]);
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!((summary.failed, summary.remaining), (1, 1));
        assert_eq!(status(&journal, record), Status::RestoreFailed);
        assert_eq!(fake.get("volume"), Some(20));

        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(fake.get("volume"), Some(10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recovery_after_a_crash_restores_through_the_same_operation() {
        let dir = temp_dir("recovery");
        let fake = Fake::new(&dir, &[("volume", 10), ("brightness", 50)]);
        {
            let mut journal = Journal::open(Some(&dir));
            assert!(matches!(
                apply(&mut journal, 4, &fake, &key(), &20),
                ApplyOutcome::Applied { .. }
            ));
            assert!(matches!(
                apply(&mut journal, 4, &fake, &"brightness".to_string(), &80),
                ApplyOutcome::Applied { .. }
            ));
        } // the service dies here

        let mut journal = Journal::open(Some(&dir));
        let restorer = OperationRestorer(fake.clone());
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(
            (fake.get("volume"), fake.get("brightness")),
            (Some(10), Some(50))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_record_whose_change_never_happened_is_restored_without_writing() {
        // As after a crash between the record and the write.
        let dir = temp_dir("never-applied");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(Some(&dir));
        journal
            .begin(NewRecord {
                session_id: 1,
                module: ModuleId::PowerScheme,
                operation: "set_value".into(),
                target: "volume".into(),
                original: 10.into(),
                desired: 20.into(),
            })
            .unwrap();
        let summary = journal.restore_incomplete(&[&OperationRestorer(fake.clone())]);
        assert_eq!(summary.restored, 1);
        assert_eq!(fake.writes(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_does_not_guess_when_the_target_changed_or_is_gone() {
        let dir = temp_dir("no-guess");
        let fake = Fake::new(&dir, &[("volume", 10), ("brightness", 50)]);
        let mut journal = Journal::open(Some(&dir));
        let ApplyOutcome::Applied { record: changed } = apply(&mut journal, 1, &fake, &key(), &20)
        else {
            panic!()
        };
        let ApplyOutcome::Applied { record: gone } =
            apply(&mut journal, 1, &fake, &"brightness".to_string(), &80)
        else {
            panic!()
        };
        fake.set("volume", 35); // the user changed it meanwhile
        fake.values.lock().unwrap().remove("brightness");
        let writes = fake.writes();

        let summary = journal.restore_incomplete(&[&OperationRestorer(fake.clone())]);
        assert_eq!((summary.not_restorable, summary.remaining), (2, 0));
        assert_eq!(fake.get("volume"), Some(35), "the user's value is kept");
        assert_eq!(fake.writes(), writes);
        assert_eq!(status(&journal, changed), Status::NotRestorable);
        assert_eq!(status(&journal, gone), Status::NotRestorable);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_record_this_version_cannot_read_is_not_restorable() {
        let dir = temp_dir("bad-record");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(Some(&dir));
        journal
            .begin(NewRecord {
                session_id: 1,
                module: ModuleId::PowerScheme,
                operation: "set_value".into(),
                target: serde_json::json!({"not": "a key"}),
                original: 10.into(),
                desired: 20.into(),
            })
            .unwrap();
        let summary = journal.restore_incomplete(&[&OperationRestorer(fake.clone())]);
        assert_eq!(summary.not_restorable, 1);
        assert_eq!(fake.writes(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_restorer_only_handles_its_own_module_and_operation() {
        let dir = temp_dir("handles");
        let restorer = OperationRestorer(Fake::new(&dir, &[]));
        let mut journal = Journal::open(Some(&dir));
        let mut new = |module, operation: &str| {
            let id = journal
                .begin(NewRecord {
                    session_id: 1,
                    module,
                    operation: operation.into(),
                    target: "x".into(),
                    original: 1.into(),
                    desired: 2.into(),
                })
                .unwrap();
            journal
                .records()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .clone()
        };
        assert!(restorer.handles(&new(ModuleId::PowerScheme, "set_value")));
        assert!(!restorer.handles(&new(ModuleId::ProcessEcoqos, "set_value")));
        assert!(!restorer.handles(&new(ModuleId::PowerScheme, "other")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_lost_applied_mark_does_not_weaken_recovery() {
        let dir = temp_dir("lost-mark");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        let mut journal = Journal::open(Some(&dir));
        let ApplyOutcome::Applied { record } = apply(&mut journal, 1, &fake, &key(), &20) else {
            panic!()
        };
        drop(journal); // the service dies before any later save

        let mut journal = Journal::open(Some(&dir));
        assert_eq!(
            status(&journal, record),
            Status::Recorded,
            "the mark was lost"
        );
        let summary = journal.restore_incomplete(&[&OperationRestorer(fake.clone())]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(fake.get("volume"), Some(10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_restore_whose_marks_were_lost_is_repeated_without_writing() {
        let dir = temp_dir("lost-restore-marks");
        let fake = Fake::new(&dir, &[("a", 1), ("b", 2), ("c", 3)]);
        let restorer = OperationRestorer(fake.clone());
        let mut journal = Journal::open(Some(&dir));
        for (name, value) in [("a", 10), ("b", 20), ("c", 30)] {
            assert!(matches!(
                apply(&mut journal, 1, &fake, &name.to_string(), &value),
                ApplyOutcome::Applied { .. }
            ));
        }
        // Everything is put back, and the service dies before that is saved.
        let open: Vec<Record> = journal.incomplete().cloned().collect();
        for record in &open {
            assert_eq!(restorer.restore(record), RestoreResult::Restored);
        }
        drop(journal);
        let writes = fake.writes();

        // Recovery asks again. The targets are already back, so it writes
        // nothing, and closes the records.
        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!((summary.restored, summary.remaining), (3, 0));
        assert_eq!(fake.writes(), writes);
        assert_eq!(
            (fake.get("a"), fake.get("b"), fake.get("c")),
            (Some(1), Some(2), Some(3))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_target_changed_or_removed_after_a_lost_restore_is_left_alone() {
        let dir = temp_dir("lost-restore-changed");
        let fake = Fake::new(&dir, &[("a", 1), ("b", 2), ("c", 3)]);
        let restorer = OperationRestorer(fake.clone());
        let mut journal = Journal::open(Some(&dir));
        for (name, value) in [("a", 10), ("b", 20), ("c", 30)] {
            apply(&mut journal, 1, &fake, &name.to_string(), &value);
        }
        let open: Vec<Record> = journal.incomplete().cloned().collect();
        for record in &open {
            restorer.restore(record);
        }
        drop(journal);
        // Meanwhile, the user changes one setting and another is removed.
        fake.set("b", 99);
        fake.values.lock().unwrap().remove("c");
        let writes = fake.writes();

        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!(
            (summary.restored, summary.not_restorable, summary.remaining),
            (1, 2, 0)
        );
        assert_eq!(fake.writes(), writes, "nothing is written");
        assert_eq!(
            (fake.get("a"), fake.get("b"), fake.get("c")),
            (Some(1), Some(99), None)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_apply_or_an_adopt_makes_one_durable_save_and_a_rolled_back_one_two() {
        let dir = temp_dir("saves");
        let fake = Fake::new(&dir, &[("volume", 10), ("tone", 5), ("bass", 7)]);
        let mut journal = Journal::open(Some(&dir));
        let saves = |journal: &Journal| journal.stats().saves;

        assert!(matches!(
            apply(&mut journal, 1, &fake, &key(), &20),
            ApplyOutcome::Applied { .. }
        ));
        assert_eq!(saves(&journal), 1, "the record; its mark waits");
        assert!(journal.is_dirty());

        // Recording what is already so, without writing.
        assert!(matches!(
            adopt(&mut journal, 1, &fake, &key(), &10, &20),
            ApplyOutcome::Applied { .. }
        ));
        assert_eq!(saves(&journal), 2);

        // A change that is refused or half written is closed at once.
        fake.fail_next(&[Fault::Refuse]);
        apply(&mut journal, 1, &fake, &"tone".to_string(), &6);
        assert_eq!(saves(&journal), 4, "the record and the mark");
        fake.fail_next(&[Fault::Partial]);
        apply(&mut journal, 1, &fake, &"bass".to_string(), &8);
        assert_eq!(saves(&journal), 6, "the record and the roll back");
        assert!(!journal.is_dirty(), "those saves carried the waiting mark");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_target_that_vanishes_during_the_change_is_skipped_and_its_record_closed() {
        let dir = temp_dir("vanish");
        let fake = Fake::new(&dir, &[("volume", 10)]);
        fake.fail_next(&[Fault::Vanish]);
        let mut journal = Journal::open(Some(&dir));
        let outcome = apply(&mut journal, 1, &fake, &key(), &20);
        assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fake.get("volume"), None);

        // The record was made before the write. It is closed, with the
        // reason, on disk, and nothing is left to restore.
        let saved = Journal::open(Some(&dir));
        assert_eq!(saved.records().len(), 1);
        let record = &saved.records()[0];
        assert_eq!(record.status, Status::NotRestorable);
        assert!(
            record
                .error
                .as_ref()
                .is_some_and(|e| e.detail.contains("no longer exists")),
            "{record:?}"
        );
        assert_eq!(saved.incomplete().count(), 0);

        // The module's report counts it as skipped, not failed.
        let mut results = crate::background::Results::new(crate::background::Policy::THROTTLE);
        results.record(crate::background::Action::EcoQos, &outcome);
        assert_eq!(
            results.reports()[0].outcome,
            optimizer_core::protocol::ModuleOutcome::Skipped
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
