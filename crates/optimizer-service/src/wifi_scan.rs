//! Part of "Disable Wi-Fi power saving": Windows' background Wi-Fi scan off
//! and streaming mode on for the session (ADR-050).
//!
//! A background scan takes the radio off its channel, which shows up as a
//! short ping spike. Both settings belong to the Native Wi-Fi API, for one
//! interface. Windows puts them back to their defaults when the interface
//! disconnects, so [`keep`] sets them again after a reconnect.
//!
//! The values as they were go into the journal first, and
//! `OperationRestorer` writes them back after Stop, a crash or a restart.
//! `wlanapi.dll` is loaded when first needed, so the service still starts on
//! a PC without the wireless service.

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, OnceLock};

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WLAN_INTF_OPCODE,
    wlan_interface_state_connected, wlan_intf_opcode_background_scan_enabled,
    wlan_intf_opcode_media_streaming_mode,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, PCSTR, s, w};

use crate::journal::{ErrorInfo, Journal};
use crate::log::{log_info, log_warn};
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};

/// The two settings of one interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modes {
    pub background_scan: bool,
    pub streaming: bool,
}

/// What a session sets.
pub const DURING_SESSION: Modes = Modes {
    background_scan: false,
    streaming: true,
};

/// One wireless interface, by its GUID in hexadecimal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub guid: String,
}

/// The system calls, so that tests use a fake.
pub trait Radio: Send + Sync {
    /// The interfaces connected to a network.
    fn connected(&self) -> Result<Vec<Adapter>, String>;
    /// `Gone` when the interface is not there or not connected.
    fn read(&self, adapter: &Adapter) -> Result<Modes, OpError>;
    fn write(&self, adapter: &Adapter, modes: Modes) -> Result<(), OpError>;
}

/// Reads and writes the two settings of one interface.
pub struct WifiScan<R = System>(pub R);

impl<R: Radio> Operation for WifiScan<R> {
    type Target = Adapter;
    type State = Modes;

    fn module(&self) -> ModuleId {
        ModuleId::WifiPower
    }

    fn name(&self) -> &'static str {
        "set_wifi_scan"
    }

    fn read(&self, target: &Adapter) -> Result<Modes, OpError> {
        self.0.read(target)
    }

    fn write(&self, _recorded: &Recorded, target: &Adapter, modes: &Modes) -> Result<(), OpError> {
        self.0.write(target, *modes)
    }
}

/// Stops the scan on every connected interface for `session_id`. Also
/// returns the interfaces whose settings the session now holds.
pub fn apply<R: Radio>(
    journal: &mut Journal,
    session_id: u64,
    op: &WifiScan<R>,
) -> (Vec<ApplyOutcome>, Vec<Adapter>) {
    let adapters = match op.0.connected() {
        Ok(adapters) if !adapters.is_empty() => adapters,
        Ok(_) => {
            let why = "no Wi-Fi interface is connected".to_owned();
            log_info!("wi-fi scan: {why}");
            return (vec![ApplyOutcome::Skipped(why)], Vec::new());
        }
        Err(why) => {
            log_info!("wi-fi scan: {why}");
            return (vec![ApplyOutcome::Skipped(why)], Vec::new());
        }
    };
    let mut held = Vec::new();
    let outcomes = adapters
        .into_iter()
        .map(|adapter| {
            let outcome = operation::apply(journal, session_id, op, &adapter, &DURING_SESSION);
            log_info!("wi-fi scan: {outcome:?}");
            if matches!(outcome, ApplyOutcome::Applied { .. }) {
                held.push(adapter);
            }
            outcome
        })
        .collect();
    (outcomes, held)
}

/// Sets the session's settings again where Windows has reset them, as after
/// a reconnect. Writes only on interfaces the session already has a record
/// for.
pub fn keep<R: Radio>(op: &WifiScan<R>, held: &[Adapter]) {
    for adapter in held {
        match op.0.read(adapter) {
            Ok(now) if now != DURING_SESSION => match op.0.write(adapter, DURING_SESSION) {
                Ok(()) => log_info!("wi-fi scan: set again (Windows had reset it)"),
                Err(err) => log_warn!("wi-fi scan: could not set it again: {err:?}"),
            },
            // Still set, or not connected now.
            _ => {}
        }
    }
}

/// Closes the client handle. Called once the settings have been put back.
pub fn release() {
    let open = client().take();
    if let Some(open) = open
        && let Some(api) = api()
    {
        // SAFETY: a handle WlanOpenHandle returned, closed once.
        unsafe { (api.close)(HANDLE(open as *mut c_void), std::ptr::null()) };
    }
}

/// An export before it is given its type.
type Proc = unsafe extern "system" fn() -> isize;
type OpenFn = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type CloseFn = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type EnumFn =
    unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
type QueryFn = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut i32,
) -> u32;
type SetFn = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    u32,
    *const c_void,
    *const c_void,
) -> u32;
type FreeFn = unsafe extern "system" fn(*const c_void);

struct Api {
    open: OpenFn,
    close: CloseFn,
    enumerate: EnumFn,
    query: QueryFn,
    set: SetFn,
    free: FreeFn,
}

/// The functions of `wlanapi.dll`, or `None` on a PC without it.
fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(load).as_ref()
}

fn load() -> Option<Api> {
    // SAFETY: loads a system DLL from System32 only; it is never unloaded.
    let dll = unsafe { LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let dll = dll.ok()?;
    let find = |name: PCSTR| {
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(dll, name) }
    };
    // SAFETY: each pointer comes from the export of that name, and each type
    // is the documented signature of that export.
    unsafe {
        Some(Api {
            open: std::mem::transmute::<Proc, OpenFn>(find(s!("WlanOpenHandle"))?),
            close: std::mem::transmute::<Proc, CloseFn>(find(s!("WlanCloseHandle"))?),
            enumerate: std::mem::transmute::<Proc, EnumFn>(find(s!("WlanEnumInterfaces"))?),
            query: std::mem::transmute::<Proc, QueryFn>(find(s!("WlanQueryInterface"))?),
            set: std::mem::transmute::<Proc, SetFn>(find(s!("WlanSetInterface"))?),
            free: std::mem::transmute::<Proc, FreeFn>(find(s!("WlanFreeMemory"))?),
        })
    }
}

/// The one client handle. Windows applies a setting while any client asks
/// for it, so the session and its restore use the same handle.
fn client() -> MutexGuard<'static, Option<usize>> {
    static CLIENT: Mutex<Option<usize>> = Mutex::new(None);
    CLIENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_client<T>(
    call: impl FnOnce(&'static Api, HANDLE) -> Result<T, OpError>,
) -> Result<T, OpError> {
    let Some(api) = api() else {
        return Err(OpError::Gone("this PC has no wireless service".into()));
    };
    let mut handle = client();
    let open = match *handle {
        Some(open) => HANDLE(open as *mut c_void),
        None => {
            let (mut version, mut new) = (0u32, HANDLE::default());
            // SAFETY: client version 2 and two out-values that outlive the
            // call.
            let code = unsafe { (api.open)(2, std::ptr::null(), &mut version, &mut new) };
            if code != ERROR_SUCCESS.0 {
                return Err(OpError::Gone(format!(
                    "the wireless service is not available ({code})"
                )));
            }
            *handle = Some(new.0 as usize);
            new
        }
    };
    call(api, open)
}

/// The interfaces as (GUID, connected).
fn interfaces(api: &Api, client: HANDLE) -> Result<Vec<(GUID, bool)>, OpError> {
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    // SAFETY: an open handle and an out-pointer that outlives the call.
    let code = unsafe { (api.enumerate)(client, std::ptr::null(), &mut list) };
    if code != ERROR_SUCCESS.0 || list.is_null() {
        return Err(failed("listing the Wi-Fi interfaces", code));
    }
    // SAFETY: on success the list holds `dwNumberOfItems` entries, one after
    // the other from `InterfaceInfo`, and is freed here once read.
    let found = unsafe {
        let count = (*list).dwNumberOfItems as usize;
        let first = std::ptr::addr_of!((*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
        let found = std::slice::from_raw_parts(first, count)
            .iter()
            .map(|i| (i.InterfaceGuid, i.isState == wlan_interface_state_connected))
            .collect();
        (api.free)(list.cast());
        found
    };
    Ok(found)
}

/// The GUID of `adapter`, if it is there and connected.
fn connected_guid(api: &Api, client: HANDLE, adapter: &Adapter) -> Result<GUID, OpError> {
    let wanted = u128::from_str_radix(&adapter.guid, 16)
        .map_err(|_| OpError::Gone("the interface cannot be read".into()))?;
    let found = interfaces(api, client)?
        .into_iter()
        .find(|(guid, _)| guid.to_u128() == wanted);
    match found {
        Some((guid, true)) => Ok(guid),
        Some(_) => Err(OpError::Gone(
            "Wi-Fi is not connected: Windows has reset its settings".into(),
        )),
        None => Err(OpError::Gone("the Wi-Fi interface is gone".into())),
    }
}

fn query(
    api: &Api,
    client: HANDLE,
    guid: &GUID,
    opcode: WLAN_INTF_OPCODE,
) -> Result<bool, OpError> {
    let (mut size, mut data, mut kind) = (0u32, std::ptr::null_mut::<c_void>(), 0i32);
    // SAFETY: an open handle, a valid GUID and out-values that outlive the
    // call.
    let code = unsafe {
        (api.query)(
            client,
            guid,
            opcode,
            std::ptr::null(),
            &mut size,
            &mut data,
            &mut kind,
        )
    };
    if code != ERROR_SUCCESS.0 || data.is_null() {
        return Err(failed("reading a Wi-Fi setting", code));
    }
    // SAFETY: on success `data` holds `size` bytes, a BOOL for these two
    // opcodes, and is freed here once read.
    let value = unsafe {
        let value = (size as usize >= size_of::<i32>()).then(|| data.cast::<i32>().read());
        (api.free)(data);
        value
    };
    value
        .map(|v| v != 0)
        .ok_or_else(|| failed("reading a Wi-Fi setting", 0))
}

fn set(
    api: &Api,
    client: HANDLE,
    guid: &GUID,
    opcode: WLAN_INTF_OPCODE,
    on: bool,
) -> Result<(), OpError> {
    let value = i32::from(on);
    // SAFETY: an open handle, a valid GUID and one BOOL that outlives the
    // call.
    let code = unsafe {
        (api.set)(
            client,
            guid,
            opcode,
            size_of::<i32>() as u32,
            std::ptr::from_ref(&value).cast(),
            std::ptr::null(),
        )
    };
    if code != ERROR_SUCCESS.0 {
        return Err(failed("writing a Wi-Fi setting", code));
    }
    Ok(())
}

fn failed(what: &str, code: u32) -> OpError {
    OpError::Failed(ErrorInfo::new(
        Some(code),
        format!("{what} failed ({code})"),
    ))
}

/// The real interfaces of this PC.
pub struct System;

impl Radio for System {
    fn connected(&self) -> Result<Vec<Adapter>, String> {
        with_client(interfaces)
            .map(|found| {
                found
                    .into_iter()
                    .filter(|(_, connected)| *connected)
                    .map(|(guid, _)| Adapter {
                        guid: format!("{:032x}", guid.to_u128()),
                    })
                    .collect()
            })
            .map_err(|err| match err {
                OpError::Gone(why) => why,
                OpError::Failed(error) => error.detail,
            })
    }

    fn read(&self, adapter: &Adapter) -> Result<Modes, OpError> {
        with_client(|api, client| {
            let guid = connected_guid(api, client, adapter)?;
            Ok(Modes {
                background_scan: query(
                    api,
                    client,
                    &guid,
                    wlan_intf_opcode_background_scan_enabled,
                )?,
                streaming: query(api, client, &guid, wlan_intf_opcode_media_streaming_mode)?,
            })
        })
    }

    fn write(&self, adapter: &Adapter, modes: Modes) -> Result<(), OpError> {
        with_client(|api, client| {
            let guid = connected_guid(api, client, adapter)?;
            set(
                api,
                client,
                &guid,
                wlan_intf_opcode_background_scan_enabled,
                modes.background_scan,
            )?;
            set(
                api,
                client,
                &guid,
                wlan_intf_opcode_media_streaming_mode,
                modes.streaming,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::OperationRestorer;
    use crate::process_target::testing::temp_dir;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// One connected interface per entry; an absent one is disconnected.
    #[derive(Default)]
    struct Fake(Mutex<HashMap<String, Modes>>);

    const DEFAULTS: Modes = Modes {
        background_scan: true,
        streaming: false,
    };

    impl Fake {
        fn with_one() -> Arc<Self> {
            let fake = Self::default();
            fake.0.lock().unwrap().insert("a".into(), DEFAULTS);
            Arc::new(fake)
        }

        fn modes(&self) -> Option<Modes> {
            self.0.lock().unwrap().get("a").copied()
        }

        fn put(&self, modes: Option<Modes>) {
            let mut all = self.0.lock().unwrap();
            match modes {
                Some(modes) => all.insert("a".into(), modes),
                None => all.remove("a"),
            };
        }
    }

    impl Radio for Arc<Fake> {
        fn connected(&self) -> Result<Vec<Adapter>, String> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .keys()
                .map(|guid| Adapter { guid: guid.clone() })
                .collect())
        }

        fn read(&self, adapter: &Adapter) -> Result<Modes, OpError> {
            self.0
                .lock()
                .unwrap()
                .get(&adapter.guid)
                .copied()
                .ok_or_else(|| OpError::Gone("not connected".into()))
        }

        fn write(&self, adapter: &Adapter, modes: Modes) -> Result<(), OpError> {
            self.0.lock().unwrap().insert(adapter.guid.clone(), modes);
            Ok(())
        }
    }

    #[test]
    fn the_scan_is_stopped_recorded_and_put_back() {
        let dir = temp_dir("wifi-scan");
        let fake = Fake::with_one();
        let op = WifiScan(fake.clone());
        let mut journal = Journal::open(Some(&dir));
        let (outcomes, held) = apply(&mut journal, 1, &op);
        assert!(
            matches!(outcomes[..], [ApplyOutcome::Applied { .. }]),
            "{outcomes:?}"
        );
        assert_eq!(held.len(), 1);
        assert_eq!(fake.modes(), Some(DURING_SESSION));
        drop(journal);
        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(WifiScan(fake.clone()))]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(fake.modes(), Some(DEFAULTS));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_by_a_reconnect_is_set_again_and_still_put_back() {
        let dir = temp_dir("wifi-scan-keep");
        let fake = Fake::with_one();
        let op = WifiScan(fake.clone());
        let mut journal = Journal::open(Some(&dir));
        let (_, held) = apply(&mut journal, 1, &op);
        // Disconnected: nothing to write.
        fake.put(None);
        keep(&op, &held);
        assert_eq!(fake.modes(), None);
        // Reconnected, with Windows' defaults.
        fake.put(Some(DEFAULTS));
        keep(&op, &held);
        assert_eq!(fake.modes(), Some(DURING_SESSION));
        let summary = journal.restore_incomplete(&[&OperationRestorer(WifiScan(fake.clone()))]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(fake.modes(), Some(DEFAULTS));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disconnect_before_restore_closes_the_record_without_writing() {
        let dir = temp_dir("wifi-scan-gone");
        let fake = Fake::with_one();
        let op = WifiScan(fake.clone());
        let mut journal = Journal::open(Some(&dir));
        apply(&mut journal, 1, &op);
        fake.put(None);
        let summary = journal.restore_incomplete(&[&OperationRestorer(WifiScan(fake.clone()))]);
        assert_eq!((summary.not_restorable, summary.remaining), (1, 0));
        assert_eq!(fake.modes(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn with_no_connected_interface_nothing_is_recorded() {
        let dir = temp_dir("wifi-scan-none");
        let op = WifiScan(Arc::new(Fake::default()));
        let mut journal = Journal::open(Some(&dir));
        let (outcomes, held) = apply(&mut journal, 1, &op);
        assert!(matches!(outcomes[..], [ApplyOutcome::Skipped(_)]));
        assert!(held.is_empty());
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
