//! Works out the network plan (ADR-038) for this machine's real process
//! list. It blocks nothing. Run with `--nocapture` to read which program
//! files would lose network access during a session and why the others keep
//! it; that listing is the review of the plan against a real system.

use std::collections::BTreeMap;

use game_detection::{ProcessTracker, ProfileSet, sys};
use process_engine::network::{KeepOnline, plan};
use process_engine::path::ImagePath;
use process_engine::{Context, Foreground, probe};

#[test]
fn the_real_process_list_gives_a_safe_network_plan() {
    let processes = sys::snapshot().expect("process snapshot");
    let mut tracker = ProcessTracker::new();
    tracker.reconcile(processes.clone());
    let profiles = ProfileSet::default();
    let own_pid = std::process::id();
    let own_session = processes
        .iter()
        .find(|p| p.key.pid == own_pid)
        .and_then(|p| p.session_id);
    let ctx = Context {
        profiles: &profiles,
        tracker: &tracker,
        // Not used by the plan (D3).
        foreground: Foreground::Unknown,
        own_pid,
        user_session: own_session,
        audio: None,
    };
    let mut facts = BTreeMap::new();
    let plan = plan(
        &processes,
        |p| *facts.entry(p.key).or_insert_with(|| probe(p)),
        &ctx,
        &KeepOnline::new(),
    );

    for process in &processes {
        let Some(file) = plan.get(&process.image) else {
            assert!(
                process.image.trim().is_empty(),
                "{} has no plan",
                process.image
            );
            continue;
        };
        let name = &file.name;
        if process.key.pid == own_pid {
            assert!(!file.blocked(), "this product's own file {name} is blocked");
        }
        if ImagePath::parse(&process.image).in_windows_folder() {
            assert!(!file.blocked(), "{name} is in the Windows folder");
        }
        if process.session_id != own_session {
            assert!(
                !file.blocked(),
                "{name} also runs outside the user's session"
            );
        }
        if file.blocked() {
            let f = facts[&process.key];
            assert_eq!(f.critical, Some(false), "{name}");
            assert_eq!(f.protected, Some(false), "{name}");
            assert!(f.account.is_some(), "{name}");
        }
    }

    let mut kept: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in plan.kept() {
        let why = file.keep.as_deref().unwrap_or_default();
        let label = why.split(':').next().unwrap_or(why).to_owned();
        kept.entry(label).or_default().push(file.name.clone());
    }
    let mut blocked: Vec<String> = plan
        .blocked()
        .map(|f| format!("{} ({})", f.name, f.processes.len()))
        .collect();
    blocked.sort();
    eprintln!(
        "{} processes, {} program files: {} kept online, {} to be blocked",
        processes.len(),
        plan.files().count(),
        plan.kept().count(),
        blocked.len()
    );
    for (label, mut names) in kept {
        names.sort();
        names.dedup();
        eprintln!("kept, {label} ({}): {}", names.len(), names.join(", "));
    }
    eprintln!("TO BE BLOCKED ({}): {}", blocked.len(), blocked.join(", "));
}
