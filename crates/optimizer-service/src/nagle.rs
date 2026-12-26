//! "Disable Nagle packet delay" for the session (ADR-042 §1, re-enabled by
//! the owner on 27 December 2026).
//!
//! On each network interface that has a default gateway, two values under
//! `Tcpip\Parameters\Interfaces\<interface>` are set to 1: `TcpAckFrequency`
//! (documented by Microsoft: acknowledge every segment, no delayed ACK) and
//! `TCPNoDelay` (not documented for Windows 10 or 11). Whether Windows reads
//! them for connections that are already open, or only after the adapter
//! restarts, is not established (ADR-042). Nothing here restarts an adapter.
//!
//! The values as they were go into the journal first, and
//! `OperationRestorer` writes them back after Stop, a crash or a restart,
//! only while they are still the session's. An absent value is deleted
//! again.

use std::collections::BTreeMap;
use std::io;

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE};

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};

const INTERFACES: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
/// The two values, in the order they are written.
pub const VALUES: [&str; 2] = ["TcpAckFrequency", "TCPNoDelay"];

/// One interface, by the name of its key: its GUID in braces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub interface: String,
}

/// The two values, by name. `None`: the value does not exist.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NagleValues(pub BTreeMap<String, Option<u32>>);

impl NagleValues {
    fn off() -> Self {
        Self(VALUES.iter().map(|n| ((*n).to_owned(), Some(1))).collect())
    }
}

/// Reads and writes the two values of one interface.
pub struct NagleOff;

impl Operation for NagleOff {
    type Target = Interface;
    type State = NagleValues;

    fn module(&self) -> ModuleId {
        ModuleId::Nagle
    }

    fn name(&self) -> &'static str {
        "set_tcp_no_delay"
    }

    fn read(&self, target: &Interface) -> Result<NagleValues, OpError> {
        read_values(&RegKey::predef(HKEY_LOCAL_MACHINE), &key_of(target)?)
    }

    fn write(&self, _: &Recorded, target: &Interface, state: &NagleValues) -> Result<(), OpError> {
        write_values(&RegKey::predef(HKEY_LOCAL_MACHINE), &key_of(target)?, state)
    }
}

/// The interface's key, after checking its name is a braced GUID.
fn key_of(target: &Interface) -> Result<String, OpError> {
    let name = &target.interface;
    let ok = name.len() == 38
        && name.starts_with('{')
        && name.ends_with('}')
        && name[1..37]
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-');
    if !ok {
        return Err(OpError::Gone(format!("{name} is not an interface name")));
    }
    Ok(format!(r"{INTERFACES}\{name}"))
}

fn read_values(root: &RegKey, path: &str) -> Result<NagleValues, OpError> {
    let key = match root.open_subkey_with_flags(path, KEY_QUERY_VALUE) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(OpError::Gone(
                "the network interface no longer exists".into(),
            ));
        }
        Err(e) => return Err(OpError::Failed(io_error("reading the interface", &e))),
    };
    let mut values = BTreeMap::new();
    for name in VALUES {
        let value = match key.get_value::<u32, _>(name) {
            Ok(v) => Some(v),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => {
                return Err(OpError::Gone(format!(
                    "{name} is not a number, so the interface is left as it is"
                )));
            }
        };
        values.insert(name.to_owned(), value);
    }
    Ok(NagleValues(values))
}

fn write_values(root: &RegKey, path: &str, state: &NagleValues) -> Result<(), OpError> {
    let key = match root.open_subkey_with_flags(path, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(OpError::Gone(
                "the network interface no longer exists".into(),
            ));
        }
        Err(e) => return Err(OpError::Failed(io_error("opening the interface", &e))),
    };
    for name in VALUES {
        let result = match state.0.get(name).copied().flatten() {
            Some(v) => key.set_value(name, &v),
            None => match key.delete_value(name) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        };
        result.map_err(|e| OpError::Failed(io_error("writing the interface", &e)))?;
    }
    Ok(())
}

/// Whether the interface key has a default gateway, set by DHCP or by hand.
fn has_gateway(key: &RegKey) -> bool {
    ["DhcpDefaultGateway", "DefaultGateway"].iter().any(|name| {
        key.get_value::<Vec<String>, _>(name)
            .is_ok_and(|gateways| gateways.iter().any(|g| !g.trim().is_empty()))
    })
}

/// The interfaces under `path` in `root` with a default gateway.
fn with_gateway(root: &RegKey, path: &str) -> Vec<String> {
    let Ok(all) = root.open_subkey_with_flags(path, KEY_READ) else {
        return Vec::new();
    };
    all.enum_keys()
        .flatten()
        .filter(|name| {
            all.open_subkey_with_flags(name, KEY_READ)
                .is_ok_and(|k| has_gateway(&k))
        })
        .collect()
}

/// Turns delayed ACK and Nagle off on every interface with a default
/// gateway for `session_id`. One outcome per interface.
pub fn apply(journal: &mut Journal, session_id: u64) -> Vec<ApplyOutcome> {
    let found = with_gateway(&RegKey::predef(HKEY_LOCAL_MACHINE), INTERFACES);
    if found.is_empty() {
        let outcome = ApplyOutcome::Skipped("no network interface has a default gateway".into());
        log_info!("nagle: {outcome:?}");
        return vec![outcome];
    }
    found
        .into_iter()
        .map(|interface| {
            let outcome = operation::apply(
                journal,
                session_id,
                &NagleOff,
                &Interface {
                    interface: interface.clone(),
                },
                &NagleValues::off(),
            );
            log_info!("nagle: {interface}: {outcome:?}");
            outcome
        })
        .collect()
}

fn io_error(what: &str, error: &io::Error) -> ErrorInfo {
    ErrorInfo::new(
        error.raw_os_error().map(|c| c as u32),
        format!("{what} failed: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::OperationRestorer;
    use crate::process_target::testing::temp_dir;
    use std::sync::Arc;
    use winreg::enums::HKEY_CURRENT_USER;

    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// [`NagleOff`] on test keys of its own under HKCU, removed at the end.
    /// The machine's interfaces are never touched.
    struct TestInterfaces(String);

    impl TestInterfaces {
        fn new(tag: &str) -> Arc<Self> {
            let path = format!(r"Software\GameOptimizer-test-{}-{tag}", std::process::id());
            let _ = hkcu().delete_subkey_all(&path);
            hkcu().create_subkey(&path).unwrap();
            Arc::new(Self(path))
        }
        fn add(&self, name: &str) -> RegKey {
            hkcu()
                .create_subkey(format!(r"{}\{name}", self.0))
                .unwrap()
                .0
        }
        fn path(&self, target: &Interface) -> String {
            format!(r"{}\{}", self.0, target.interface)
        }
    }

    impl Drop for TestInterfaces {
        fn drop(&mut self) {
            let _ = hkcu().delete_subkey_all(&self.0);
        }
    }

    impl Operation for TestInterfaces {
        type Target = Interface;
        type State = NagleValues;
        fn module(&self) -> ModuleId {
            NagleOff.module()
        }
        fn name(&self) -> &'static str {
            NagleOff.name()
        }
        fn read(&self, t: &Interface) -> Result<NagleValues, OpError> {
            read_values(&hkcu(), &self.path(t))
        }
        fn write(&self, _: &Recorded, t: &Interface, s: &NagleValues) -> Result<(), OpError> {
            write_values(&hkcu(), &self.path(t), s)
        }
    }

    const WIFI: &str = "{11111111-2222-3333-4444-555555555555}";
    const IDLE: &str = "{66666666-7777-8888-9999-000000000000}";

    #[test]
    fn only_interfaces_with_a_gateway_are_chosen() {
        let test = TestInterfaces::new("nagle-gw");
        test.add(WIFI)
            .set_value("DhcpDefaultGateway", &vec!["192.0.2.1".to_owned()])
            .unwrap();
        test.add(IDLE)
            .set_value("DhcpDefaultGateway", &vec![String::new()])
            .unwrap();
        assert_eq!(with_gateway(&hkcu(), &test.0), [WIFI]);
    }

    #[test]
    fn the_values_are_set_and_put_back_as_they_were() {
        let test = TestInterfaces::new("nagle-back");
        test.add(WIFI).set_value("TcpAckFrequency", &2u32).unwrap();
        let target = Interface {
            interface: WIFI.into(),
        };
        let before = test.read(&target).unwrap();
        assert_eq!(before.0["TCPNoDelay"], None);
        let dir = temp_dir("nagle-back");
        let mut journal = Journal::open(Some(&dir));
        let outcome = operation::apply(&mut journal, 1, &*test, &target, &NagleValues::off());
        assert!(
            matches!(outcome, ApplyOutcome::Applied { .. }),
            "{outcome:?}"
        );
        assert_eq!(test.read(&target).unwrap(), NagleValues::off());
        drop(journal);
        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(test.clone())]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(
            test.read(&target).unwrap(),
            before,
            "absent is deleted again"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_that_is_not_an_interface_is_refused() {
        for bad in [
            "",
            "..",
            r"{x}\..\Run",
            "{11111111-2222-3333-4444-55555555555}",
        ] {
            let target = Interface {
                interface: bad.into(),
            };
            assert!(matches!(key_of(&target), Err(OpError::Gone(_))), "{bad}");
        }
        assert!(
            key_of(&Interface {
                interface: WIFI.into()
            })
            .is_ok()
        );
    }
}
