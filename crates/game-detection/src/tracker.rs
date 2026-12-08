//! The set of running processes (GO-021, GO-022).
//!
//! Kept current from ETW start/stop events and rebuilt from a full snapshot
//! at startup and whenever events were lost. Every update reports what
//! changed, so callers react to lifecycle changes rather than re-scanning.

use std::collections::HashMap;

use crate::identity::{self, ProcessInfo, ProcessKey};

/// A lifecycle change seen by the tracker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Started(ProcessInfo),
    Stopped(ProcessInfo),
}

#[derive(Clone, Debug, Default)]
pub struct ProcessTracker {
    by_pid: HashMap<u32, ProcessInfo>,
}

impl ProcessTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.by_pid.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_pid.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ProcessInfo> {
        self.by_pid.values()
    }

    /// The process currently using `pid`, whichever instance that is.
    pub fn get_by_pid(&self, pid: u32) -> Option<&ProcessInfo> {
        self.by_pid.get(&pid)
    }

    /// The process with exactly this identity, if it is still running.
    /// A key held from earlier never resolves to a newer process that
    /// reused the PID.
    pub fn get(&self, key: ProcessKey) -> Option<&ProcessInfo> {
        self.by_pid.get(&key.pid).filter(|p| p.key == key)
    }

    /// Processes created by `parent` that are still running.
    pub fn children<'a>(
        &'a self,
        parent: &'a ProcessInfo,
    ) -> impl Iterator<Item = &'a ProcessInfo> {
        self.by_pid.values().filter(move |c| c.is_child_of(parent))
    }

    /// Records a process start.
    ///
    /// If another process is still recorded under the same PID, its stop
    /// event was missed; it is reported as stopped before the new one is
    /// reported as started. A start for a process already recorded (the
    /// snapshot and an event raced) changes nothing.
    pub fn apply_start(&mut self, info: ProcessInfo) -> Vec<Change> {
        match self.by_pid.get_mut(&info.key.pid) {
            Some(existing) if existing.same_instance(&info) => {
                let mut merged = info;
                fill_gaps(&mut merged, existing);
                *existing = merged;
                Vec::new()
            }
            Some(_) => {
                let old = self.by_pid.insert(info.key.pid, info.clone());
                old.map(Change::Stopped)
                    .into_iter()
                    .chain([Change::Started(info)])
                    .collect()
            }
            None => {
                self.by_pid.insert(info.key.pid, info.clone());
                vec![Change::Started(info)]
            }
        }
    }

    /// Records a process stop. A stop for an earlier instance of a PID that
    /// a newer process now uses is ignored.
    pub fn apply_stop(&mut self, key: ProcessKey, image: &str) -> Option<ProcessInfo> {
        let current = self.by_pid.get(&key.pid)?;
        if identity::same_instance(current.key, &current.image, key, image) {
            self.by_pid.remove(&key.pid)
        } else {
            None
        }
    }

    /// Replaces the tracked set with a fresh snapshot and reports the
    /// difference: processes that ended (or whose PID was reused) as
    /// stopped, then new processes as started, each sorted by PID.
    pub fn reconcile(&mut self, snapshot: Vec<ProcessInfo>) -> Vec<Change> {
        let old = std::mem::take(&mut self.by_pid);
        let mut started = Vec::new();
        for mut fresh in snapshot {
            match old.get(&fresh.key.pid) {
                Some(prev) if prev.same_instance(&fresh) => fill_gaps(&mut fresh, prev),
                _ => started.push(fresh.clone()),
            }
            self.by_pid.insert(fresh.key.pid, fresh);
        }
        let mut stopped: Vec<ProcessInfo> = old
            .into_values()
            .filter(|prev| {
                !self
                    .by_pid
                    .get(&prev.key.pid)
                    .is_some_and(|now| now.same_instance(prev))
            })
            .collect();
        stopped.sort_by_key(|p| p.key.pid);
        started.sort_by_key(|p| p.key.pid);
        stopped
            .into_iter()
            .map(Change::Stopped)
            .chain(started.into_iter().map(Change::Started))
            .collect()
    }
}

/// Completes `into` with anything `from` knows that it does not. Both must
/// describe the same instance.
fn fill_gaps(into: &mut ProcessInfo, from: &ProcessInfo) {
    if !into.key.create_time_known() {
        into.key.create_time = from.key.create_time;
    }
    if into.parent_pid == 0 {
        into.parent_pid = from.parent_pid;
    }
    if into.session_id.is_none() {
        into.session_id = from.session_id;
    }
    let has_path = |s: &str| s.contains('\\');
    if into.image.is_empty() || (!has_path(&into.image) && has_path(&from.image)) {
        into.image.clone_from(&from.image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{UNKNOWN_CREATE_TIME, info};

    fn started(c: &[Change]) -> Vec<u32> {
        c.iter()
            .filter_map(|c| match c {
                Change::Started(p) => Some(p.key.pid),
                Change::Stopped(_) => None,
            })
            .collect()
    }

    fn stopped(c: &[Change]) -> Vec<u32> {
        c.iter()
            .filter_map(|c| match c {
                Change::Stopped(p) => Some(p.key.pid),
                Change::Started(_) => None,
            })
            .collect()
    }

    #[test]
    fn start_then_stop() {
        let mut t = ProcessTracker::new();
        let p = info(10, 100, 1, "game.exe");
        assert_eq!(t.apply_start(p.clone()), vec![Change::Started(p.clone())]);
        assert_eq!(t.apply_stop(p.key, &p.image), Some(p));
        assert!(t.is_empty());
    }

    #[test]
    fn stale_stop_does_not_remove_process_that_reused_the_pid() {
        let mut t = ProcessTracker::new();
        let newer = info(10, 200, 1, "other.exe");
        t.apply_start(newer.clone());
        // Late stop event for the previous owner of PID 10.
        assert_eq!(t.apply_stop(ProcessKey::new(10, 100), "game.exe"), None);
        assert_eq!(t.get_by_pid(10), Some(&newer));
    }

    #[test]
    fn reused_pid_does_not_inherit_old_identity() {
        let mut t = ProcessTracker::new();
        let old = info(10, 100, 1, "game.exe");
        t.apply_start(old.clone());
        let new = info(10, 300, 1, "game.exe");
        let changes = t.apply_start(new.clone());
        assert_eq!(
            changes,
            vec![Change::Stopped(old.clone()), Change::Started(new.clone())]
        );
        assert_eq!(t.get(old.key), None, "old key must not resolve");
        assert_eq!(t.get(new.key), Some(&new));
    }

    #[test]
    fn duplicate_start_is_no_change_and_fills_gaps() {
        let mut t = ProcessTracker::new();
        let mut from_snapshot = info(10, UNKNOWN_CREATE_TIME, 0, "game.exe");
        from_snapshot.session_id = None;
        t.apply_start(from_snapshot);
        let from_etw = info(10, 100, 5, r"\Device\HarddiskVolume3\g\game.exe");
        assert!(t.apply_start(from_etw.clone()).is_empty());
        assert_eq!(t.get_by_pid(10), Some(&from_etw));
    }

    #[test]
    fn stop_with_unknown_tracked_time_checks_the_name() {
        let mut t = ProcessTracker::new();
        t.apply_start(info(10, UNKNOWN_CREATE_TIME, 1, "game.exe"));
        assert_eq!(t.apply_stop(ProcessKey::new(10, 100), "other.exe"), None);
        assert!(
            t.apply_stop(ProcessKey::new(10, 100), r"\Device\X\GAME.EXE")
                .is_some()
        );
    }

    #[test]
    fn reconcile_reports_the_difference() {
        let mut t = ProcessTracker::new();
        t.apply_start(info(1, 10, 0, "kept.exe"));
        t.apply_start(info(2, 20, 0, "gone.exe"));
        t.apply_start(info(3, 30, 0, "reused.exe"));

        let changes = t.reconcile(vec![
            info(1, 10, 0, "kept.exe"),
            info(3, 99, 0, "newer.exe"),
            info(4, 40, 0, "new.exe"),
        ]);
        assert_eq!(stopped(&changes), vec![2, 3]);
        assert_eq!(started(&changes), vec![3, 4]);
        assert_eq!(t.len(), 3);
        assert_eq!(t.get_by_pid(3).unwrap().file_name(), "newer.exe");
    }

    #[test]
    fn reconcile_keeps_details_the_snapshot_could_not_read() {
        let mut t = ProcessTracker::new();
        let full = info(7, 70, 3, r"\Device\HarddiskVolume3\a\anticheat.exe");
        t.apply_start(full.clone());
        let changes = t.reconcile(vec![info(7, UNKNOWN_CREATE_TIME, 3, "anticheat.exe")]);
        assert!(changes.is_empty());
        assert_eq!(t.get_by_pid(7), Some(&full));
    }

    #[test]
    fn children_ignore_a_parent_pid_that_was_reused() {
        let mut t = ProcessTracker::new();
        let launcher = info(100, 1_000, 4, "launcher.exe");
        t.apply_start(launcher.clone());
        t.apply_start(info(200, 2_000, 100, "game.exe"));
        t.apply_start(info(300, 3_000, 100, "helper.exe"));
        let mut kids: Vec<u32> = t.children(&launcher).map(|p| p.key.pid).collect();
        kids.sort();
        assert_eq!(kids, vec![200, 300]);

        // The launcher exits and PID 100 goes to an unrelated, newer process.
        t.apply_stop(launcher.key, &launcher.image);
        let impostor = info(100, 5_000, 4, "unrelated.exe");
        t.apply_start(impostor.clone());
        assert_eq!(t.children(&impostor).count(), 0);
    }
}
