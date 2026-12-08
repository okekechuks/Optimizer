//! Classifies this machine's real process list. Run with `--nocapture` to
//! read which processes are left unprotected and which are protected for
//! each reason; that listing is the review of the rules against a real
//! system.

use std::collections::BTreeMap;

use game_detection::{ProcessTracker, ProfileSet, sys};
use process_engine::path::ImagePath;
use process_engine::{Category, Classification, Context, Foreground, audio, classify, probe};

#[test]
fn the_real_process_list_is_classified_safely() {
    let processes = sys::snapshot().expect("process snapshot");
    let mut tracker = ProcessTracker::new();
    tracker.reconcile(processes.clone());
    let profiles = ProfileSet::default();
    let sessions = audio::sessions()
        .inspect_err(|e| eprintln!("audio sessions unavailable: {e}"))
        .ok();
    let own_pid = std::process::id();
    let own_session = processes
        .iter()
        .find(|p| p.key.pid == own_pid)
        .and_then(|p| p.session_id);
    let ctx = Context {
        profiles: &profiles,
        tracker: &tracker,
        // The rules are under test, not the foreground check.
        foreground: Foreground::Nothing,
        own_pid,
        user_session: own_session,
        audio: sessions.as_ref(),
    };

    let mut by_reason: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut unprotected = Vec::new();
    for process in &processes {
        let facts = probe(process);
        let result = classify(process, &facts, &ctx);
        let name = process.file_name().to_string();
        match &result {
            Classification::Unprotected => unprotected.push(name.clone()),
            Classification::Protected(p) => by_reason
                .entry(p.category.label())
                .or_default()
                .push(name.clone()),
        }

        // This process is the product.
        if process.key.pid == own_pid {
            let p = result.protection().expect("own process is protected");
            assert_eq!(p.category, Category::Product);
        }
        // Everything that runs from the Windows folder is protected.
        if ImagePath::parse(&process.image).in_windows_folder() {
            assert!(result.is_protected(), "{} is in the Windows folder", name);
        }
        // Nothing is unprotected without its facts having been read.
        if result == Classification::Unprotected {
            assert_eq!(facts.critical, Some(false), "{name}");
            assert_eq!(facts.protected, Some(false), "{name}");
            assert!(facts.account.is_some(), "{name}");
        }
    }

    eprintln!(
        "{} processes, {} unprotected",
        processes.len(),
        unprotected.len()
    );
    for (reason, names) in &by_reason {
        let mut names = names.clone();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        eprintln!("protected {reason} ({}): {}", names.len(), names.join(", "));
    }
    unprotected.sort_by_key(|n| n.to_lowercase());
    unprotected.dedup();
    eprintln!(
        "UNPROTECTED ({}): {}",
        unprotected.len(),
        unprotected.join(", ")
    );
}
