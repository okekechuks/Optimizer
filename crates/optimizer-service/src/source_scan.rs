//! Reads the workspace's product code to hold three promises that no test of
//! behaviour can: nothing ends or suspends a process (GO-035), no Windows
//! service is stopped or disabled outside the installer (GO-039, D7), and no
//! GPU vendor library or clock or voltage control is used (GO-057, ADR-040).
//! A new use of one of the names below fails here, so it gets a review before
//! it ships.

use std::fs;
use std::path::{Path, PathBuf};

/// Names that end or suspend a process or a thread, or start a program that
/// could.
const NEVER: &[&str] = &[
    "TerminateProcess",
    "TerminateThread",
    "TerminateJobObject",
    "AssignProcessToJobObject",
    "PROCESS_TERMINATE",
    "PROCESS_SUSPEND_RESUME",
    "PROCESS_ALL_ACCESS",
    "THREAD_TERMINATE",
    "THREAD_SUSPEND_RESUME",
    "THREAD_ALL_ACCESS",
    "SuspendThread",
    "NtSuspendProcess",
    "DebugActiveProcess",
    "CreateRemoteThread",
    "EndTask",
    ".kill(",
    "start_kill",
    "kill_on_drop",
    // Running taskkill, sc or a script would do any of it.
    "Command::new",
    "CreateProcess",
    "ShellExecute",
    "WinExec",
];

/// Names that stop, disable or remove a service. Only the installer may use
/// them, on this product's own service.
const INSTALLER_ONLY: &[&str] = &[
    "ControlService",
    "ChangeServiceConfig",
    "DeleteService",
    "OpenService",
    "OpenSCManager",
    "SERVICE_STOP",
    "SERVICE_CHANGE_CONFIG",
    "SERVICE_ALL_ACCESS",
    "create_service",
    "change_config",
];

const INSTALLER: &str = "optimizer-service/src/install.rs";

/// GPU vendor libraries and clock or voltage controls, lower case, as they
/// are matched against a lower-cased line or manifest. ADR-040 keeps them
/// out of v1, and overclocking out of the product.
const GPU_VENDOR: &[&str] = &[
    "nvapi",
    "nvml",
    "atiadl",
    "adl2_",
    "adlx",
    "overdrive",
    "igcl",
    "ctlsetfreq",
    "overclock",
    "voltage",
];

/// Every GPU vendor or clock name in `text`, one line at a time.
fn gpu_vendor_uses(file: &str, text: &str) -> Vec<String> {
    text.lines()
        .flat_map(|line| {
            let lower = line.to_ascii_lowercase();
            GPU_VENDOR
                .iter()
                .filter(move |name| lower.contains(**name))
                .map(move |name| format!("{file}: {name}: {}", line.trim()))
        })
        .collect()
}

/// Every forbidden use in `code`, the product code of `file`.
fn violations(file: &str, code: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in code.lines() {
        let mut flag = |what: &str| found.push(format!("{file}: {what}: {}", line.trim()));
        for name in NEVER.iter().filter(|name| line.contains(**name)) {
            flag(name);
        }
        if file != INSTALLER {
            for name in INSTALLER_ONLY.iter().filter(|name| line.contains(**name)) {
                flag(name);
            }
            // Elsewhere a service may only be asked how it is.
            if line
                .split("ServiceAccess::")
                .skip(1)
                .any(|right| !right.starts_with("QUERY_STATUS"))
            {
                flag("a right over a service");
            }
        }
        // A service is also disabled by writing its registry key. One
        // exception is the TCP/IP interface values the Nagle switch sets
        // (ADR-042), which lie under the TCP/IP service's key but are not
        // how a service starts. The other is the note of the active power
        // mode, which is no service's key and is only read (ADR-051).
        let nagle = file == "optimizer-service/src/nagle.rs"
            && line.ends_with(r#"\Services\Tcpip\Parameters\Interfaces";"#);
        let power_mode = file == "optimizer-service/src/power.rs"
            && line.ends_with(r#"\Control\Power\User\PowerSchemes";"#);
        if line.contains("CurrentControlSet") && !line.contains("KEY_READ") && !nagle && !power_mode
        {
            flag("the services' registry keys, not to read");
        }
    }
    found.extend(gpu_vendor_uses(file, code));
    found
}

/// `source` without its comment lines and its test-only items, and the names
/// of the modules it declares for tests only. Relies on rustfmt's layout: an
/// item that opens a block ends at a `}` indented as its attribute is.
fn product_code(source: &str) -> (String, Vec<String>) {
    let mut kept = String::new();
    let mut test_modules = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        if code != "#[cfg(test)]" {
            kept.push_str(line);
            kept.push('\n');
            continue;
        }
        let indent = &line[..line.len() - code.len()];
        // What the attribute is on, past other attributes and comments.
        let item = lines
            .by_ref()
            .map(str::trim)
            .find(|l| !l.starts_with("//") && !l.starts_with("#["))
            .expect("an item after #[cfg(test)]");
        if let Some(declared) = item.strip_suffix(';') {
            let mut words = declared.split_whitespace().rev();
            if let (Some(name), Some("mod")) = (words.next(), words.next()) {
                test_modules.push(name.to_owned());
            }
        }
        // One line: a declaration, a field or an empty body.
        if item.ends_with([';', ',', '}']) {
            continue;
        }
        lines
            .by_ref()
            .find(|l| {
                l.strip_prefix(indent)
                    .is_some_and(|rest| rest == "}" || rest == "};")
            })
            .unwrap_or_else(|| panic!("no end found for {item}"));
    }
    (kept, test_modules)
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// The product code of every crate in the workspace, each file named by its
/// path under `crates`.
fn workspace() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for entry in fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        rust_files(&dir.join("src"), &mut files);
        if dir.join("build.rs").exists() {
            files.push(dir.join("build.rs"));
        }
    }
    let mut test_only = Vec::new();
    let mut read = Vec::new();
    for file in files {
        let (code, modules) = product_code(&fs::read_to_string(&file).unwrap());
        // `mod x;` is beside a crate root or `mod.rs`, else in a folder of
        // the declaring file's name.
        let beside = ["main.rs", "lib.rs", "mod.rs"]
            .iter()
            .any(|name| file.ends_with(name));
        let folder = if beside {
            file.parent().unwrap().to_owned()
        } else {
            file.with_extension("")
        };
        test_only.extend(modules.into_iter().map(|name| folder.join(name)));
        read.push((file, code));
    }
    read.into_iter()
        .filter(|(file, _)| {
            !test_only
                .iter()
                .any(|module| file.starts_with(module) || *file == module.with_extension("rs"))
        })
        .map(|(file, code)| {
            let name = file.strip_prefix(crates).unwrap().to_string_lossy();
            (name.replace('\\', "/"), code)
        })
        .collect()
}

/// The header of every `Operation` the product code implements, for the test
/// that holds `server::restorers` to their number. The one for `Arc` only
/// passes another one on.
pub fn operations() -> Vec<String> {
    let mut found = Vec::new();
    for (file, code) in workspace() {
        for line in code.lines().map(str::trim_start) {
            if line.starts_with("impl")
                && line.contains("Operation for ")
                && !line.contains("for Arc<")
            {
                found.push(format!("{file}: {line}"));
            }
        }
    }
    found
}

#[test]
fn product_code_ends_nothing_and_leaves_services_alone() {
    let files = workspace();
    // The scan is of the real code, with the test-only files left out.
    for (file, known) in [
        ("optimizer-service/src/priority.rs", "SetPriorityClass"),
        (INSTALLER, "service.stop()"),
        (
            "optimizer-ui/src/service_client.rs",
            "ServiceAccess::QUERY_STATUS",
        ),
        ("network-engine/src/wfp.rs", "fn "),
    ] {
        assert!(
            files
                .iter()
                .any(|(name, code)| name == file && code.contains(known)),
            "{file} was not scanned"
        );
    }
    for left_out in [
        "network-engine/src/testing.rs",
        "optimizer-service/src/source_scan.rs",
    ] {
        assert!(files.iter().all(|(name, _)| name != left_out), "{left_out}");
    }
    let found: Vec<String> = files
        .iter()
        .flat_map(|(name, code)| violations(name, code))
        .collect();
    assert!(found.is_empty(), "{found:#?}");
}

/// GO-010: each crate uses only the workspace crates ARCHITECTURE §3 allows.
#[test]
fn crates_depend_only_in_the_documented_direction() {
    let allowed: &[(&str, &[&str])] = &[
        ("optimizer-core", &[]),
        ("game-detection", &[]),
        ("network-engine", &[]),
        ("process-engine", &["game-detection"]),
        ("optimizer-ui", &["optimizer-core", "process-engine"]),
        (
            "optimizer-service",
            &[
                "game-detection",
                "network-engine",
                "optimizer-core",
                "process-engine",
            ],
        ),
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = Vec::new();
    for entry in fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        let Ok(manifest) = fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let mut used: Vec<String> = manifest
            .lines()
            .filter_map(|line| line.split(r#"path = "../"#).nth(1))
            .map(|rest| rest.split('"').next().unwrap_or_default().to_owned())
            .collect();
        used.sort();
        used.dedup();
        let (_, wanted) = allowed
            .iter()
            .find(|(crate_name, _)| *crate_name == name)
            .unwrap_or_else(|| panic!("{name} is not in ARCHITECTURE §3"));
        assert_eq!(used, *wanted, "{name}");
        seen.push(name);
    }
    assert_eq!(seen.len(), allowed.len(), "{seen:?}");
}

#[test]
fn no_crate_depends_on_a_gpu_vendor_library() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut read = 0;
    let mut found = Vec::new();
    // The lock file names every crate pulled in, not only the direct ones.
    let root = crates.parent().unwrap();
    let mut manifests = vec![root.join("Cargo.toml"), root.join("Cargo.lock")];
    for entry in fs::read_dir(crates).unwrap() {
        manifests.push(entry.unwrap().path().join("Cargo.toml"));
    }
    for manifest in manifests {
        if let Ok(text) = fs::read_to_string(&manifest) {
            read += 1;
            found.extend(gpu_vendor_uses(&manifest.to_string_lossy(), &text));
        }
    }
    assert!(read >= 8, "{read} manifests read");
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_gpu_vendor_library_or_clock_control_is_flagged() {
    let code = "let lib = LoadLibraryW(w!(\"nvapi64.dll\"));\nADL2_Overdrive8_Setting_Set(ctx);\nlet plan = power::Scheme::active();\n";
    let found = violations("some/src/gpu.rs", code);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found[0].contains("nvapi"), "{found:#?}");
    assert!(found.iter().all(|f| !f.contains("Scheme")), "{found:#?}");
}

#[test]
fn the_scan_reads_product_code_and_not_test_code() {
    let source = r#"#[cfg(test)]
mod testing;
impl Module {
    #[cfg(test)]
    pub fn for_tests() {
        TerminateProcess(handle, 1);
    }

    pub fn in_the_product() {
        SuspendThread(thread);
    }
}
// A comment may say child.kill() is never used.
fn stops_a_service() {
    manager.open_service(name, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP);
}
#[cfg(test)]
mod tests {
    fn ends_its_own_child() {
        child.kill();
    }
}
"#;
    let (code, test_modules) = product_code(source);
    assert_eq!(test_modules, ["testing"]);
    let found = violations("some/src/module.rs", &code);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].contains("SuspendThread"), "{found:#?}");
    assert!(found[1].contains("a right over a service"), "{found:#?}");
    // The installer may stop its own service, and still ends no process.
    assert_eq!(violations(INSTALLER, &code).len(), 1);
}
