//! Process identity that survives PID reuse (GO-022).
//!
//! Windows reuses process IDs, sometimes quickly. A PID alone therefore says
//! nothing about *which* process it refers to. The creation time (a FILETIME
//! read from the kernel) is fixed for the life of a process, so the pair
//! (PID, creation time) names one process instance.

/// One process instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey {
    pub pid: u32,
    /// Creation time as a FILETIME (100 ns units since 1601, UTC).
    /// [`UNKNOWN_CREATE_TIME`] when it could not be read.
    pub create_time: u64,
}

/// Creation time placeholder for a process whose times could not be read
/// (for example a protected process when not running as the service).
pub const UNKNOWN_CREATE_TIME: u64 = 0;

impl ProcessKey {
    pub fn new(pid: u32, create_time: u64) -> Self {
        Self { pid, create_time }
    }

    pub fn create_time_known(&self) -> bool {
        self.create_time != UNKNOWN_CREATE_TIME
    }
}

/// What the detector knows about a running process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub key: ProcessKey,
    /// PID of the creating process *at creation time*. That PID may since
    /// have been reused; see [`ProcessInfo::is_child_of`].
    pub parent_pid: u32,
    /// Terminal Services session, when known.
    pub session_id: Option<u32>,
    /// Full NT image path (`\Device\HarddiskVolume3\...\game.exe`) when it
    /// could be read, otherwise the bare executable name from the process
    /// list. May be empty for kernel pseudo-processes.
    pub image: String,
}

impl ProcessInfo {
    /// The executable file name, such as `game.exe`.
    pub fn file_name(&self) -> &str {
        file_name(&self.image)
    }

    /// True if `parent` is the process that created this one. The parent PID
    /// alone is not enough: a parent that exited may have had its PID reused
    /// by a newer process, which cannot be older than its child.
    pub fn is_child_of(&self, parent: &ProcessInfo) -> bool {
        if self.parent_pid != parent.key.pid || self.key == parent.key {
            return false;
        }
        !(self.key.create_time_known() && parent.key.create_time_known())
            || parent.key.create_time <= self.key.create_time
    }

    /// True if `self` and `other` describe the same process instance.
    ///
    /// When both creation times are known they decide. When either is
    /// unknown, the executable names must agree; this is weaker, so callers
    /// should prefer sources that read creation times.
    pub fn same_instance(&self, other: &ProcessInfo) -> bool {
        same_instance(self.key, &self.image, other.key, &other.image)
    }
}

/// See [`ProcessInfo::same_instance`].
pub fn same_instance(a: ProcessKey, a_image: &str, b: ProcessKey, b_image: &str) -> bool {
    if a.pid != b.pid {
        return false;
    }
    if a.create_time_known() && b.create_time_known() {
        return a.create_time == b.create_time;
    }
    let (a, b) = (file_name(a_image), file_name(b_image));
    a.is_empty() || b.is_empty() || a.to_lowercase() == b.to_lowercase()
}

/// The last component of a Windows path.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[cfg(test)]
pub(crate) fn info(pid: u32, create_time: u64, parent_pid: u32, image: &str) -> ProcessInfo {
    ProcessInfo {
        key: ProcessKey::new(pid, create_time),
        parent_pid,
        session_id: Some(1),
        image: image.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_handles_nt_paths_and_bare_names() {
        assert_eq!(
            file_name(r"\Device\HarddiskVolume3\Games\Foo\foo.exe"),
            "foo.exe"
        );
        assert_eq!(file_name("foo.exe"), "foo.exe");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn child_must_not_be_older_than_parent() {
        let parent = info(100, 5_000, 4, "launcher.exe");
        let child = info(200, 6_000, 100, "game.exe");
        assert!(child.is_child_of(&parent));

        // PID 100 was reused by a process created after the child: not its parent.
        let impostor = info(100, 7_000, 4, "other.exe");
        assert!(!child.is_child_of(&impostor));
    }

    #[test]
    fn same_instance_uses_create_time_when_known() {
        let a = info(42, 1_000, 1, "a.exe");
        assert!(a.same_instance(&info(42, 1_000, 1, "a.exe")));
        assert!(!a.same_instance(&info(42, 2_000, 1, "a.exe")));
        assert!(!a.same_instance(&info(43, 1_000, 1, "a.exe")));
    }

    #[test]
    fn same_instance_falls_back_to_name_when_time_unknown() {
        let known = info(42, 1_000, 1, r"\Device\HarddiskVolume1\x\A.EXE");
        assert!(known.same_instance(&info(42, UNKNOWN_CREATE_TIME, 1, "a.exe")));
        assert!(!known.same_instance(&info(42, UNKNOWN_CREATE_TIME, 1, "b.exe")));
    }
}
