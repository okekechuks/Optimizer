//! `watch`: a development command that prints process starts and stops, and
//! which profiled games are running, to test detection on its own
//! (GO-020 to GO-023). Needs an administrator console for ETW.

use std::error::Error;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Prints one line prefixed with the UTC time of day, so the delay between
/// a process starting or stopping and the event arriving can be measured.
macro_rules! say {
    ($($arg:tt)*) => {
        println!("{} {}", utc_time_of_day(), format_args!($($arg)*))
    };
}

fn utc_time_of_day() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        % 86_400_000;
    format!(
        "{:02}:{:02}:{:02}.{:03}Z",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

use game_detection::sys::{self, ProcessTrace, TraceEvent};
use game_detection::{Change, ProcessInfo, ProcessTracker, ProfileSet};

/// Separate from the service's own session name so a watch run never
/// replaces the installed service's trace.
const SESSION_NAME: &str = "GameOptimizer-ProcessWatch";
const LOST_CHECK_INTERVAL: Duration = Duration::from_secs(5);

pub fn run(profiles: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let profiles = match profiles {
        Some(path) => ProfileSet::load(path)?,
        None => ProfileSet::default(),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(watch(profiles))
}

async fn watch(profiles: ProfileSet) -> Result<(), Box<dyn Error>> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    // Start tracing before the snapshot so nothing starting in between is missed.
    let trace = ProcessTrace::start(SESSION_NAME, move |event| {
        let _ = tx.send(event);
    })?;
    let mut tracker = ProcessTracker::new();
    tracker.reconcile(sys::snapshot()?);
    let unknown = tracker
        .iter()
        .filter(|p| !p.key.create_time_known())
        .count();
    say!(
        "Tracking {} processes ({unknown} without a readable creation time), {} game profiles. Ctrl+C to stop.",
        tracker.len(),
        profiles.profiles().len()
    );

    let mut games = report_games(&profiles, &tracker, Vec::new());
    let mut lost = trace.lost_count().unwrap_or(0);
    let mut lost_check = tokio::time::interval(LOST_CHECK_INTERVAL);
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    let outcome = loop {
        tokio::select! {
            _ = &mut ctrl_c => break Ok(()),
            _ = lost_check.tick() => {
                if let Some(now) = trace.lost_count() && now > lost {
                    lost = now;
                    resync(&mut tracker, "ETW counters report lost events")?;
                }
            }
            event = rx.recv() => match event {
                Some(TraceEvent::Started(info)) => tracker.apply_start(info).iter().for_each(print_change),
                Some(TraceEvent::Stopped { key, image }) => {
                    let tracked = tracker.get_by_pid(key.pid).map(|p| p.key.create_time);
                    match tracker.apply_stop(key, &image) {
                        Some(gone) => print_change(&Change::Stopped(gone)),
                        None => say!(
                            "? stop ignored: {} {} created {} (tracked creation time: {})",
                            key.pid,
                            game_detection::identity::file_name(&image),
                            key.create_time,
                            tracked.map_or("none".into(), |t| t.to_string())
                        ),
                    }
                }
                Some(TraceEvent::Lost) => resync(&mut tracker, "ETW reported lost events")?,
                Some(TraceEvent::Ended(0)) => {
                    break Err("the process trace was stopped by another program".into());
                }
                Some(TraceEvent::Ended(code)) => {
                    break Err(format!("the process trace failed: {}", std::io::Error::from_raw_os_error(code as i32)).into());
                }
                None => break Err("the process trace stopped delivering events".into()),
            }
        }
        games = report_games(&profiles, &tracker, games);
    };
    trace.stop();
    outcome
}

fn resync(tracker: &mut ProcessTracker, why: &str) -> Result<(), Box<dyn Error>> {
    let changes = tracker.reconcile(sys::snapshot()?);
    say!(
        "! {why}: rebuilt from a snapshot ({} changes)",
        changes.len()
    );
    changes.iter().for_each(print_change);
    Ok(())
}

fn print_change(change: &Change) {
    match change {
        Change::Started(p) => say!(
            "+ {:>6}  {}  (created {}, parent {}, session {})",
            p.key.pid,
            p.file_name(),
            p.key.create_time,
            p.parent_pid,
            p.session_id.map_or("?".into(), |s| s.to_string())
        ),
        Change::Stopped(p) => say!(
            "- {:>6}  {}  (created {})",
            p.key.pid,
            p.file_name(),
            p.key.create_time
        ),
    }
}

/// Prints the running games when they differ from `previous`; returns the
/// new description.
fn report_games(
    profiles: &ProfileSet,
    tracker: &ProcessTracker,
    previous: Vec<String>,
) -> Vec<String> {
    let current: Vec<String> = profiles
        .running(tracker)
        .iter()
        .map(|m| {
            let deps: Vec<String> = m
                .dependencies
                .iter()
                .map(|(p, role)| format!("{} {} ({})", p.file_name(), p.key.pid, role.as_str()))
                .collect();
            format!(
                "{} [{}]: game {}; dependencies: {}",
                m.profile.display_name,
                m.profile.id,
                pids(&m.game),
                if deps.is_empty() {
                    "none running".into()
                } else {
                    deps.join(", ")
                }
            )
        })
        .collect();
    if current != previous {
        if current.is_empty() {
            say!("= no profiled game running");
        }
        for line in &current {
            say!("= {line}");
        }
    }
    current
}

fn pids(processes: &[&ProcessInfo]) -> String {
    processes
        .iter()
        .map(|p| format!("{} {}", p.file_name(), p.key.pid))
        .collect::<Vec<_>>()
        .join(", ")
}
