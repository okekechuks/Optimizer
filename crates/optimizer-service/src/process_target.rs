//! What every per-process module shares (ADR-022): which process a change
//! is for, the policy gates before it, and opening the process safely.
//!
//! A module describes one change with [`Change`] and calls
//! [`change_process`], which runs the gates in order:
//!
//! 1. The executable is on the explicit approved list.
//! 2. Its start time is known, so its ID cannot be mistaken later.
//! 3. `process-engine` does not protect it (ADR-021).
//! 4. Its current state is one the module may start from. A state someone
//!    set on purpose is left alone.
//!
//! Only then does `operation::apply` record the original and make the change.

use std::collections::HashSet;
use std::fmt;

use game_detection::ProcessInfo;
use process_engine::{Classification, Context, Facts, Protection, classify};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS,
};

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation};

/// A process, by ID and start time, so a reused ID is never mistaken for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub pid: u32,
    pub create_time: u64,
}

/// The executables the user or policy has approved for a change, by file
/// name. Nothing outside it is touched, however it is classified.
#[derive(Clone, Debug, Default)]
pub struct Approved(HashSet<String>);

impl Approved {
    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self(
            names
                .into_iter()
                .map(|n| n.as_ref().trim().to_lowercase())
                .filter(|n| !n.is_empty())
                .collect(),
        )
    }

    fn contains(&self, file_name: &str) -> bool {
        self.0.contains(&file_name.to_lowercase())
    }
}

/// Why a process was not changed, as the skip reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotApproved(String),
    Protected(Protection),
    /// Its start time is unknown, so its ID could later belong to another
    /// program.
    NoIdentity,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotApproved(name) => write!(f, "{name} is not on the approved list"),
            Self::Protected(protection) => protection.fmt(f),
            Self::NoIdentity => f.write_str(
                "its start time could not be read, so it could not be told apart \
                 from a later process with the same ID",
            ),
        }
    }
}

/// Policy: may this process be changed at all? Pure; changes and reads
/// nothing in the system.
pub fn check(
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
) -> Result<Target, Refusal> {
    let name = process.file_name();
    if !approved.contains(name) {
        return Err(Refusal::NotApproved(name.to_owned()));
    }
    // Before classification, which would also protect it, so this rule
    // does not depend on the classifier.
    if !process.key.create_time_known() {
        return Err(Refusal::NoIdentity);
    }
    if let Classification::Protected(protection) = classify(process, facts, ctx) {
        return Err(Refusal::Protected(protection));
    }
    Ok(Target {
        pid: process.key.pid,
        create_time: process.key.create_time,
    })
}

/// One module's change to a process.
pub struct Change<'a, O: Operation<Target = Target>> {
    pub op: &'a O,
    /// For the log, such as `priority`.
    pub label: &'static str,
    pub desired: O::State,
    /// Whether the current state is one this change may start from, and if
    /// not, why it is left alone.
    pub ready: fn(&O::State) -> Result<(), String>,
}

/// Applies `change` to `process` for `session_id`, if every gate allows it.
/// Skips, with the reason, anything else.
pub fn change_process<O: Operation<Target = Target>>(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
    change: &Change<'_, O>,
) -> ApplyOutcome {
    let label = change.label;
    let name = process.file_name();
    let target = match check(process, facts, ctx, approved) {
        Ok(target) => target,
        Err(refusal) => {
            // Most processes are simply not approved; logging each of them
            // would fill the log on every session.
            if !matches!(refusal, Refusal::NotApproved(_)) {
                log_info!("{label}: skipped {name} ({}): {refusal}", process.key.pid);
            }
            return ApplyOutcome::Skipped(refusal.to_string());
        }
    };
    let skip = |why: String| {
        log_info!("{label}: skipped {name} ({}): {why}", target.pid);
        ApplyOutcome::Skipped(why)
    };
    match change.op.read(&target) {
        Ok(current) => {
            if let Err(why) = (change.ready)(&current) {
                return skip(why);
            }
        }
        Err(OpError::Gone(why)) => return skip(why),
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    }
    let outcome = operation::apply(journal, session_id, change.op, &target, &change.desired);
    log_info!("{label}: {name} ({}): {outcome:?}", target.pid);
    outcome
}

/// Opens the process, and confirms it is still the one in `target` and has
/// not exited. Every read and write of a per-process module goes through
/// this, on the handle it returns.
pub fn open(target: &Target, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle, OpError> {
    // SAFETY: plain Win32 call; the handle is closed by the guard.
    let handle = unsafe { OpenProcess(access, false, target.pid) }.map_err(|e| {
        if win32_code(&e) == 87 {
            // ERROR_INVALID_PARAMETER: no process has this ID.
            OpError::Gone("the process has ended".into())
        } else {
            OpError::Failed(win_error("opening the process", &e))
        }
    })?;
    let handle = Handle(handle);
    match creation_time(handle.0) {
        Some(time) if time == target.create_time => {}
        Some(_) => {
            return Err(OpError::Gone(
                "its process ID now belongs to a different program".into(),
            ));
        }
        None => {
            return Err(OpError::Failed(last_error(
                "confirming which process this is",
            )));
        }
    }
    let mut exit_code = 0u32;
    // SAFETY: a valid handle and an out-pointer.
    unsafe { GetExitCodeProcess(handle.0, &mut exit_code) }
        .map_err(|e| OpError::Failed(win_error("checking the process", &e)))?;
    if exit_code != STILL_ACTIVE.0 as u32 {
        return Err(OpError::Gone("the process has ended".into()));
    }
    Ok(handle)
}

pub fn creation_time(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: four valid FILETIME out-pointers.
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// An open process handle, closed on drop.
pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned open by the call that created it.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The Win32 error code inside an `HRESULT` made from one.
fn win32_code(error: &windows::core::Error) -> u32 {
    let hr = error.code().0 as u32;
    if hr >> 16 == 0x8007 { hr & 0xFFFF } else { hr }
}

pub fn win_error(what: &str, error: &windows::core::Error) -> ErrorInfo {
    ErrorInfo::new(
        Some(win32_code(error)),
        format!("{what} failed: {}", error.message()),
    )
}

pub fn last_error(what: &str) -> ErrorInfo {
    win_error(what, &windows::core::Error::from_thread())
}

/// Real processes and a classification context for module tests.
#[cfg(test)]
pub mod testing {
    use super::*;
    use game_detection::{ProcessTracker, ProfileSet, sys};
    use process_engine::{AudioSessions, Foreground};
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, NORMAL_PRIORITY_CLASS,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        TerminateProcess, WaitForSingleObject,
    };

    /// A real, harmless process outside the Windows folder: a copy of ping
    /// that waits two minutes.
    pub struct Sleeper {
        pub child: Child,
        dir: PathBuf,
        pub name: String,
    }

    impl Sleeper {
        pub fn start(tag: &str) -> Self {
            Self::start_as(&format!("gotest-sleeper-{tag}.exe"))
        }

        /// Runs under the given file name, in a folder of its own.
        pub fn start_as(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("go-proc-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let name = name.to_owned();
            let system = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
            std::fs::copy(
                PathBuf::from(system).join(r"System32\PING.EXE"),
                dir.join(&name),
            )
            .unwrap();
            let child = Command::new(dir.join(&name))
                .args(["-n", "120", "127.0.0.1"])
                // Normal whatever the test's own class is: a CI runner's
                // programs run at Below Normal.
                .creation_flags(NORMAL_PRIORITY_CLASS.0)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            Self { child, dir, name }
        }

        /// std's child handle, with full access.
        pub fn handle(&self) -> HANDLE {
            HANDLE(self.child.as_raw_handle())
        }

        pub fn target(&self) -> Target {
            Target {
                pid: self.child.id(),
                create_time: creation_time(self.handle()).unwrap(),
            }
        }

        pub fn info(&self) -> ProcessInfo {
            sys::snapshot()
                .unwrap()
                .into_iter()
                .find(|p| p.key.pid == self.child.id())
                .expect("the sleeper is in the process list")
        }

        pub fn approved(&self) -> Approved {
            Approved::new([&self.name])
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A real parent at Below Normal and the program it started, which
    /// inherited that class from it: `cmd` running a copy of ping.
    pub struct Family {
        parent: Child,
        child: ProcessInfo,
        dir: PathBuf,
    }

    impl Family {
        pub fn start(tag: &str) -> Self {
            Self::spawn(
                tag,
                |cmd, program| {
                    cmd.args(["/d", "/c"])
                        .arg(program)
                        .args(["-n", "120", "127.0.0.1"]);
                },
                |_| {},
            )
        }

        /// As [`start`](Self::start), but `cmd` waits about two seconds before
        /// it starts its program, and `before` runs with `cmd` in that time.
        pub fn start_after(tag: &str, before: impl FnOnce(&ProcessInfo)) -> Self {
            Self::spawn(
                tag,
                // The line does not start with a quote, so `cmd` keeps the
                // quotes around the path.
                |cmd, program| {
                    cmd.raw_arg(format!(
                        "/d /c ping -n 3 127.0.0.1 >nul & \"{}\" -n 120 127.0.0.1",
                        program.display()
                    ));
                },
                before,
            )
        }

        fn spawn(
            tag: &str,
            arguments: impl FnOnce(&mut Command, &Path),
            before: impl FnOnce(&ProcessInfo),
        ) -> Self {
            let name = format!("gotest-heir-{tag}.exe");
            let dir = std::env::temp_dir().join(format!("go-proc-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let system = PathBuf::from(std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()));
            let program = dir.join(&name);
            std::fs::copy(system.join(r"System32\PING.EXE"), &program).unwrap();
            let mut command = Command::new(system.join(r"System32\cmd.exe"));
            arguments(&mut command, &program);
            let mut parent = command
                .creation_flags(BELOW_NORMAL_PRIORITY_CLASS.0)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let listed = sys::snapshot()
                .unwrap()
                .into_iter()
                .find(|p| p.key.pid == parent.id())
                .expect("cmd is in the process list");
            before(&listed);
            // cmd takes a moment to start it.
            let deadline = Instant::now() + Duration::from_secs(10);
            let child = loop {
                let found = sys::snapshot().unwrap().into_iter().find(|p| {
                    p.parent_pid == parent.id() && p.file_name().eq_ignore_ascii_case(&name)
                });
                if let Some(child) = found {
                    break child;
                }
                if Instant::now() >= deadline {
                    let _ = parent.kill();
                    panic!("cmd did not start its program");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            Self { parent, child, dir }
        }

        pub fn parent(&self) -> ProcessInfo {
            sys::snapshot()
                .unwrap()
                .into_iter()
                .find(|p| p.key.pid == self.parent.id())
                .expect("the parent is in the process list")
        }

        pub fn child(&self) -> ProcessInfo {
            self.child.clone()
        }

        /// Ends `cmd`; its program keeps running.
        pub fn end_parent(&mut self) {
            // Listed is not yet started up: a program whose parent ends before
            // it has joined the console ends too.
            std::thread::sleep(Duration::from_secs(1));
            let _ = self.parent.kill();
            let _ = self.parent.wait();
        }

        fn child_target(&self) -> Target {
            Target {
                pid: self.child.key.pid,
                create_time: self.child.key.create_time,
            }
        }

        /// The child's priority class.
        pub fn child_class(&self) -> u32 {
            let process = open(&self.child_target(), PROCESS_QUERY_LIMITED_INFORMATION)
                .expect("the child is running");
            // SAFETY: a valid process handle with query access.
            unsafe { GetPriorityClass(process.0) }
        }
    }

    impl Drop for Family {
        fn drop(&mut self) {
            let access =
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
            if let Ok(process) = open(&self.child_target(), access) {
                // SAFETY: a valid handle to the program this test started.
                let _ = unsafe { TerminateProcess(process.0, 1) };
                // Its file cannot be removed until it has ended.
                // SAFETY: as above.
                let _ = unsafe { WaitForSingleObject(process.0, 5000) };
            }
            let _ = self.parent.kill();
            let _ = self.parent.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Runs `f` with a context for this machine: no games, nothing in the
    /// foreground, no audio, and this test's own session being optimised.
    pub fn with_context<R>(f: impl FnOnce(&Context<'_>) -> R) -> R {
        let snapshot = sys::snapshot().unwrap();
        let user_session = snapshot
            .iter()
            .find(|p| p.key.pid == std::process::id())
            .and_then(|p| p.session_id);
        let mut tracker = ProcessTracker::new();
        tracker.reconcile(snapshot);
        let profiles = ProfileSet::default();
        let audio = AudioSessions::default();
        f(&Context {
            profiles: &profiles,
            tracker: &tracker,
            foreground: Foreground::Nothing,
            own_pid: std::process::id(),
            user_session,
            audio: Some(&audio),
        })
    }

    pub fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("go-proc-j-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
