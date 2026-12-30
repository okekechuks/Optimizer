//! Power scheme: switching to the High performance plan for a session and
//! putting the user's plan back (GO-036, ADR-025, docs/OPTIMIZATION_SAFETY.md
//! §5).
//!
//! This module is narrow on purpose:
//!
//! - The only plan it switches to is Windows' built-in High performance
//!   plan, and only if it already exists. It never creates a plan. Windows
//!   hides High performance on modern-standby PCs, where this module does
//!   nothing and says why. Ultimate Performance is never selected or
//!   created (ADR-026).
//! - Only on AC power. On battery, or when the power source is unknown on a
//!   PC with a battery, it does nothing.
//! - It does not switch away from a plan that already favours performance:
//!   Ultimate Performance, High performance, or any copy of them, which
//!   Windows marks with the High performance personality.
//!
//! The active scheme is one machine-wide value. The change goes through
//! `operation::apply`, so the user's plan is in the journal first, and
//! `OperationRestorer` puts it back after Stop, a crash or a restart. If the
//! user picks another plan meanwhile, restore leaves their choice.

use std::fmt;

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, GetSystemPowerStatus, PowerEnumerate, PowerGetActiveScheme,
    PowerReadACValueIndex, PowerSetActiveScheme, SYSTEM_POWER_STATUS,
};
use windows::core::GUID;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};
use crate::plan_setting::{self, Setting};

/// Windows' built-in High performance plan (`SCHEME_MIN`).
pub const HIGH_PERFORMANCE: Scheme = Scheme(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
/// The Ultimate Performance plan. Never selected (GO-038); a user who chose
/// it is left on it.
pub const ULTIMATE_PERFORMANCE: Scheme = Scheme(0xe9a42b02_d5df_448d_aa00_03f14749eb61);

/// `GUID_POWERSCHEME_PERSONALITY`: which built-in plan a plan is based on.
const PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);
/// `NO_SUBGROUP_GUID`: the personality is not in a settings subgroup.
const NO_SUBGROUP: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
/// The personality of High performance, Ultimate Performance and their
/// copies (Power saver is 0, Balanced 2).
const PERSONALITY_HIGH_PERFORMANCE: u32 = 1;

/// The processor settings subgroup, and in it the energy performance
/// preference (ADR-051).
pub(crate) const PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
pub(crate) const ENERGY_PREFERENCE: GUID = GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863);

/// Where Windows notes the power mode that lies over the active plan.
const POWER_SCHEMES: &str = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";

/// A power scheme, by GUID. Recorded as the usual lowercase text form.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scheme(u128);

impl Scheme {
    pub(crate) fn guid(self) -> GUID {
        GUID::from_u128(self.0)
    }

    pub(crate) fn from_guid(guid: &GUID) -> Self {
        Self(guid.to_u128())
    }

    fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('-').collect();
        let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
        if lengths != [8, 4, 4, 4, 12]
            || !parts
                .iter()
                .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return None;
        }
        u128::from_str_radix(&parts.concat(), 16).ok().map(Self)
    }
}

impl fmt::Display for Scheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = format!("{:032x}", self.0);
        write!(
            f,
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    }
}

impl fmt::Debug for Scheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for Scheme {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Scheme {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("not a power scheme GUID"))
    }
}

/// The machine's active scheme: there is one, so the target has no fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveScheme {}

/// Where the PC's power comes from, as far as Windows says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerSource {
    Ac,
    Battery,
    /// Windows does not know, and the PC has a battery.
    Unknown,
}

/// Reads the power source. A PC without a battery is on AC.
pub fn power_source() -> PowerSource {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: one valid out-pointer.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return PowerSource::Unknown;
    }
    source_from(status.ACLineStatus, status.BatteryFlag)
}

fn source_from(ac_line: u8, battery_flag: u8) -> PowerSource {
    match ac_line {
        1 => PowerSource::Ac,
        0 => PowerSource::Battery,
        // 128: no system battery, so mains power.
        _ if battery_flag == 128 => PowerSource::Ac,
        _ => PowerSource::Unknown,
    }
}

/// Switches to High performance for `session_id`, if policy allows: on AC,
/// the plan exists, and the user is not already on a performance plan.
/// Without that plan, as on PCs with modern standby, the processor's energy
/// preference is set to full performance instead (ADR-051). Skips, with the
/// reason, anything else.
pub fn use_high_performance(journal: &mut Journal, session_id: u64) -> ApplyOutcome {
    use_high_performance_on(journal, session_id, power_source())
}

/// [`use_high_performance`] on a PC whose power comes from `source`.
fn use_high_performance_on(
    journal: &mut Journal,
    session_id: u64,
    source: PowerSource,
) -> ApplyOutcome {
    let available = schemes();
    let outcome = if available.contains(&HIGH_PERFORMANCE) {
        switch_if_allowed(journal, session_id, source, &available, HIGH_PERFORMANCE)
    } else {
        raise_energy_preference(journal, session_id, source, power_mode_preference())
    };
    log_info!("power scheme: {outcome:?}");
    outcome
}

/// Sets the plan's energy preference to full performance, unless the Windows
/// power mode (`mode`, its own value) decides it.
fn raise_energy_preference(
    journal: &mut Journal,
    session_id: u64,
    source: PowerSource,
    mode: Option<u32>,
) -> ApplyOutcome {
    match mode {
        Some(0) if source == PowerSource::Ac => {
            ApplyOutcome::Skipped("the Windows power mode already asks for full performance".into())
        }
        Some(_) if source == PowerSource::Ac => {
            ApplyOutcome::Skipped("the Windows power mode sets the energy preference itself".into())
        }
        _ => plan_setting::apply_on(journal, session_id, Setting::EnergyPreference, source),
    }
}

/// The energy preference the active Windows power mode holds. The mode lies
/// over the active plan, so it wins. `None` without a mode, or when the mode
/// leaves the setting to the plan.
fn power_mode_preference() -> Option<u32> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(POWER_SCHEMES)
        .ok()?;
    let text: String = key.get_value("ActiveOverlayAcPowerScheme").ok()?;
    // All zeros is no mode.
    let mode = Scheme::parse(&text).filter(|m| m.0 != 0)?.guid();
    let mut value = 0u32;
    // SAFETY: valid GUID pointers and one out-value, all outliving the call.
    let result = unsafe {
        PowerReadACValueIndex(
            None,
            Some(&mode as *const GUID),
            Some(&PROCESSOR as *const GUID),
            Some(&ENERGY_PREFERENCE as *const GUID),
            &mut value,
        )
    };
    (result == ERROR_SUCCESS).then_some(value)
}

/// Switches to `target` for `session_id`, if policy allows it on `source`
/// with the `available` plans.
fn switch_if_allowed(
    journal: &mut Journal,
    session_id: u64,
    source: PowerSource,
    available: &[Scheme],
    target: Scheme,
) -> ApplyOutcome {
    match check(source, available, target) {
        Ok(()) => switch_to(journal, session_id, target),
        Err(why) => ApplyOutcome::Skipped(why),
    }
}

/// Policy, before anything is read from the active scheme.
fn check(source: PowerSource, available: &[Scheme], target: Scheme) -> Result<(), String> {
    match source {
        PowerSource::Ac => {}
        PowerSource::Battery => return Err("the PC is running on battery".into()),
        PowerSource::Unknown => {
            return Err("Windows cannot tell whether the PC is plugged in".into());
        }
    }
    if target == ULTIMATE_PERFORMANCE {
        return Err("the Ultimate Performance plan is never selected".into());
    }
    if !available.contains(&target) {
        return Err(
            "this PC has no High performance power plan (Windows hides it on PCs with modern standby)"
                .into(),
        );
    }
    Ok(())
}

/// Whether `scheme` favours performance, by its plugged-in personality.
/// `None` if Windows cannot say.
fn favours_performance(scheme: Scheme) -> Option<bool> {
    let guid = scheme.guid();
    let mut personality = 0u32;
    // SAFETY: valid GUID pointers and one out-value, all outliving the call.
    let result = unsafe {
        PowerReadACValueIndex(
            None,
            Some(&guid as *const GUID),
            Some(&NO_SUBGROUP as *const GUID),
            Some(&PERSONALITY as *const GUID),
            &mut personality,
        )
    };
    (result == ERROR_SUCCESS).then_some(personality == PERSONALITY_HIGH_PERFORMANCE)
}

/// Applies `target` unless the user is already on a performance plan.
fn switch_to(journal: &mut Journal, session_id: u64, target: Scheme) -> ApplyOutcome {
    let op = PowerScheme;
    match op.read(&ActiveScheme {}) {
        // A copy made with `powercfg -duplicatescheme` has its own GUID, so
        // the personality is what tells a performance plan.
        Ok(current) => match favours_performance(current) {
            Some(false) if current != HIGH_PERFORMANCE && current != ULTIMATE_PERFORMANCE => {}
            Some(_) => {
                return ApplyOutcome::Skipped(
                    "the active power plan already favours performance".into(),
                );
            }
            None => {
                return ApplyOutcome::Skipped(
                    "Windows cannot say what kind of plan the active power plan is".into(),
                );
            }
        },
        Err(OpError::Gone(why)) => return ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    }
    operation::apply(journal, session_id, &op, &ActiveScheme {}, &target)
}

/// The power schemes on this PC.
pub fn schemes() -> Vec<Scheme> {
    let mut found = Vec::new();
    for index in 0.. {
        let mut guid = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        // SAFETY: the buffer is one GUID and its size is passed.
        let result = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut guid as *mut GUID).cast()),
                &mut size,
            )
        };
        // ERROR_NO_MORE_ITEMS ends the list; any other error ends it too.
        if result != ERROR_SUCCESS {
            break;
        }
        found.push(Scheme::from_guid(&guid));
    }
    found
}

/// Reads and sets the machine's active power scheme.
pub struct PowerScheme;

impl Operation for PowerScheme {
    type Target = ActiveScheme;
    type State = Scheme;

    fn module(&self) -> ModuleId {
        ModuleId::PowerScheme
    }

    fn name(&self) -> &'static str {
        "set_active_scheme"
    }

    fn read(&self, _target: &ActiveScheme) -> Result<Scheme, OpError> {
        let mut active: *mut GUID = std::ptr::null_mut();
        // SAFETY: one out-pointer; the GUID is freed below.
        let result = unsafe { PowerGetActiveScheme(None, &mut active) };
        if result != ERROR_SUCCESS || active.is_null() {
            return Err(OpError::Failed(win32(
                "reading the active power scheme",
                result,
            )));
        }
        // SAFETY: Windows returned a GUID it allocated with LocalAlloc.
        let scheme = Scheme::from_guid(unsafe { &*active });
        unsafe {
            let _ = LocalFree(Some(HLOCAL(active.cast())));
        }
        Ok(scheme)
    }

    fn write(
        &self,
        _recorded: &Recorded,
        _target: &ActiveScheme,
        scheme: &Scheme,
    ) -> Result<(), OpError> {
        if !schemes().contains(scheme) {
            // Restore cannot put back a plan the user has deleted since:
            // `Gone` makes the record not restorable instead of retrying.
            return Err(OpError::Gone(format!(
                "the power plan {scheme} no longer exists; the active plan is left as it is"
            )));
        }
        let guid = scheme.guid();
        // SAFETY: a valid GUID that outlives the call.
        let result = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
        if result != ERROR_SUCCESS {
            return Err(OpError::Failed(win32(
                "setting the active power scheme",
                result,
            )));
        }
        Ok(())
    }
}

fn win32(what: &str, code: WIN32_ERROR) -> ErrorInfo {
    ErrorInfo::new(
        Some(code.0),
        format!(
            "{what} failed: {}",
            windows::core::Error::from(code.to_hresult()).message()
        ),
    )
}

/// Temporary power plans for tests, here and in other modules.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};
    use std::sync::{Mutex, MutexGuard};
    use windows::Win32::System::Power::{
        PowerDeleteScheme, PowerDuplicateScheme, PowerWriteACValueIndex,
    };

    /// Tests that switch the machine's plan run one at a time.
    static MACHINE: Mutex<()> = Mutex::new(());

    /// One test's turn with the machine's plan.
    pub type Turn = Rc<MutexGuard<'static, ()>>;

    /// This thread's turn, waiting for it while another test has it. Asked
    /// for again on the same thread it is the same turn, so a test can hold
    /// it and make several plans.
    pub fn machine() -> Turn {
        thread_local! {
            static HELD: RefCell<Weak<MutexGuard<'static, ()>>> =
                const { RefCell::new(Weak::new()) };
        }
        HELD.with(|held| {
            let mut held = held.borrow_mut();
            held.upgrade().unwrap_or_else(|| {
                let turn = Rc::new(MACHINE.lock().unwrap_or_else(|p| p.into_inner()));
                *held = Rc::downgrade(&turn);
                turn
            })
        })
    }

    /// A copy of the active plan, deleted on drop after the original plan
    /// is active again.
    pub struct TempScheme {
        pub scheme: Scheme,
        pub original: Scheme,
        /// Held until the plan is deleted, so no other test sees it active.
        _turn: Turn,
    }

    impl TempScheme {
        pub fn new() -> Self {
            let turn = machine();
            let original = PowerScheme.read(&ActiveScheme {}).unwrap();
            let mut copy: *mut GUID = std::ptr::null_mut();
            let source = original.guid();
            // SAFETY: valid GUID pointers; the new GUID is freed below.
            let result = unsafe { PowerDuplicateScheme(None, &source, &mut copy) };
            assert_eq!(result, ERROR_SUCCESS, "cannot copy the active plan");
            let scheme = Scheme::from_guid(unsafe { &*copy });
            unsafe {
                let _ = LocalFree(Some(HLOCAL(copy.cast())));
            }
            Self {
                scheme,
                original,
                _turn: turn,
            }
        }

        pub fn activate(&self, scheme: Scheme) {
            let guid = scheme.guid();
            // SAFETY: as in `write`.
            assert_eq!(
                unsafe { PowerSetActiveScheme(None, Some(&guid)) },
                ERROR_SUCCESS
            );
        }
    }

    impl Drop for TempScheme {
        fn drop(&mut self) {
            self.activate(self.original);
            let guid = self.scheme.guid();
            // SAFETY: a valid GUID of a plan this test created.
            unsafe {
                let _ = PowerDeleteScheme(None, &guid);
            }
        }
    }

    /// For a test that switches away from the user's plan: while this is held
    /// the active plan does not favour performance. A server, such as a CI
    /// runner, starts on High performance. `None` when nothing was changed.
    pub fn balanced_start() -> Option<TempScheme> {
        let temp = TempScheme::new();
        if favours_performance(temp.original) != Some(true) {
            return None;
        }
        let guid = temp.scheme.guid();
        // SAFETY: valid GUID pointers that outlive the call.
        let written = unsafe {
            PowerWriteACValueIndex(
                None,
                &guid,
                Some(&NO_SUBGROUP as *const GUID),
                Some(&PERSONALITY as *const GUID),
                2, // Balanced
            )
        };
        assert_eq!(written, ERROR_SUCCESS);
        temp.activate(temp.scheme);
        Some(temp)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{TempScheme, balanced_start, machine};
    use super::*;
    use crate::journal::Status;
    use crate::operation::OperationRestorer;
    use crate::process_target::testing::temp_dir;
    use windows::Win32::System::Power::{PowerDeleteScheme, PowerWriteACValueIndex};

    fn active() -> Scheme {
        PowerScheme.read(&ActiveScheme {}).unwrap()
    }

    #[test]
    fn schemes_read_and_round_trip_as_text() {
        let text = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        assert_eq!(HIGH_PERFORMANCE.to_string(), text);
        assert_eq!(Scheme::parse(text), Some(HIGH_PERFORMANCE));
        assert_eq!(Scheme::parse(&text.to_uppercase()), Some(HIGH_PERFORMANCE));
        assert_eq!(
            serde_json::to_value(HIGH_PERFORMANCE).unwrap(),
            serde_json::json!(text)
        );
        for bad in [
            "",
            "8c5e7fda",
            "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635",
            "zz5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
            "{8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c}",
        ] {
            assert!(Scheme::parse(bad).is_none(), "{bad}");
            assert!(serde_json::from_value::<Scheme>(serde_json::json!(bad)).is_err());
        }
        // This machine has plans, and the active one is among them, with a
        // personality Windows can read.
        let _machine = machine();
        assert!(schemes().contains(&active()));
        assert!(favours_performance(active()).is_some());
    }

    #[test]
    fn policy_needs_ac_power_and_an_existing_plan_and_never_picks_ultimate() {
        let both = [HIGH_PERFORMANCE, ULTIMATE_PERFORMANCE];
        assert_eq!(check(PowerSource::Ac, &both, HIGH_PERFORMANCE), Ok(()));
        assert!(
            check(PowerSource::Battery, &both, HIGH_PERFORMANCE)
                .unwrap_err()
                .contains("battery")
        );
        assert!(check(PowerSource::Unknown, &both, HIGH_PERFORMANCE).is_err());
        assert!(
            check(PowerSource::Ac, &[], HIGH_PERFORMANCE)
                .unwrap_err()
                .contains("no High performance")
        );
        assert!(
            check(PowerSource::Ac, &both, ULTIMATE_PERFORMANCE)
                .unwrap_err()
                .contains("never selected")
        );
        // Power source from Windows' fields.
        assert_eq!(source_from(1, 0), PowerSource::Ac);
        assert_eq!(source_from(0, 0), PowerSource::Battery);
        assert_eq!(source_from(255, 128), PowerSource::Ac, "no battery");
        assert_eq!(source_from(255, 1), PowerSource::Unknown);
    }

    #[test]
    fn a_power_mode_that_decides_the_preference_leaves_the_plan_alone() {
        let dir = temp_dir("power-mode");
        let mut journal = Journal::open(Some(&dir));
        for (mode, expected) in [(0, "already asks"), (50, "sets the energy preference")] {
            let outcome = raise_energy_preference(&mut journal, 1, PowerSource::Ac, Some(mode));
            assert!(
                matches!(&outcome, ApplyOutcome::Skipped(why) if why.contains(expected)),
                "{mode}: {outcome:?}"
            );
        }
        let outcome = raise_energy_preference(&mut journal, 1, PowerSource::Battery, Some(0));
        assert!(
            matches!(&outcome, ApplyOutcome::Skipped(why) if why.contains("battery")),
            "{outcome:?}"
        );
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn on_battery_or_an_unknown_source_nothing_is_recorded_or_switched() {
        let _machine = machine();
        let _start = balanced_start();
        let temp = TempScheme::new();
        let dir = temp_dir("power-g");
        let mut journal = Journal::open(Some(&dir));
        let available = [temp.scheme];
        let on = |journal: &mut Journal, source: PowerSource| {
            switch_if_allowed(journal, 1, source, &available, temp.scheme)
        };
        for (source, expected) in [
            (PowerSource::Battery, "battery"),
            (PowerSource::Unknown, "plugged in"),
        ] {
            // What Start calls, then the same with a plan this PC has for
            // certain. A switch that got through is undone when `temp` drops.
            for outcome in [
                use_high_performance_on(&mut journal, 1, source),
                on(&mut journal, source),
            ] {
                assert!(
                    matches!(&outcome, ApplyOutcome::Skipped(why) if why.contains(expected)),
                    "{source:?}: {outcome:?}"
                );
            }
            assert_eq!(active(), temp.original, "{source:?}");
        }
        assert!(journal.records().is_empty());
        // The same call on AC switches, so it was the source that stopped it.
        let outcome = on(&mut journal, PowerSource::Ac);
        assert!(
            matches!(outcome, ApplyOutcome::Applied { .. }),
            "{outcome:?}"
        );
        assert_eq!(active(), temp.scheme);
        let summary = journal.restore_incomplete(&[&OperationRestorer(PowerScheme)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(active(), temp.original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn switching_records_the_users_plan_and_restore_puts_it_back() {
        let _machine = machine();
        let _start = balanced_start();
        let temp = TempScheme::new();
        let dir = temp_dir("power-a");
        let mut journal = Journal::open(Some(&dir));
        let outcome = switch_to(&mut journal, 1, temp.scheme);
        let ApplyOutcome::Applied { record } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(active(), temp.scheme);
        let r = journal.records().iter().find(|r| r.id == record).unwrap();
        assert_eq!(
            (r.status, r.module.known()),
            (Status::Applied, Some(ModuleId::PowerScheme))
        );
        assert_eq!(r.original, serde_json::json!(temp.original.to_string()));

        // As after a crash: a fresh journal from disk restores it.
        drop(journal);
        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(PowerScheme)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(active(), temp.original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plan_the_user_picks_meanwhile_is_kept() {
        let _machine = machine();
        let _start = balanced_start();
        let target = TempScheme::new();
        let users = TempScheme::new();
        let dir = temp_dir("power-b");
        let mut journal = Journal::open(Some(&dir));
        assert!(matches!(
            switch_to(&mut journal, 1, target.scheme),
            ApplyOutcome::Applied { .. }
        ));
        target.activate(users.scheme); // the user switches plans during the game
        let summary = journal.restore_incomplete(&[&OperationRestorer(PowerScheme)]);
        assert_eq!((summary.not_restorable, summary.remaining), (1, 0));
        assert_eq!(active(), users.scheme, "the user's choice is left");
        drop(users);
        drop(target);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_performance_plan_already_active_is_left_alone() {
        let _machine = machine();
        let dir = temp_dir("power-c");
        let mut journal = Journal::open(Some(&dir));
        // Only checkable where High performance exists; the policy check
        // covers the rest.
        if schemes().contains(&HIGH_PERFORMANCE) {
            let original = active();
            let set = |scheme: Scheme| {
                let guid = scheme.guid();
                // SAFETY: as in `write`.
                assert_eq!(
                    unsafe { PowerSetActiveScheme(None, Some(&guid)) },
                    ERROR_SUCCESS
                );
            };
            set(HIGH_PERFORMANCE);
            let outcome = switch_to(&mut journal, 1, HIGH_PERFORMANCE);
            set(original);
            assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
        }
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_of_a_performance_plan_is_left_alone() {
        let _machine = machine();
        let users = TempScheme::new();
        let target = TempScheme::new();
        // As `powercfg -duplicatescheme` of Ultimate Performance would make:
        // a new GUID with the High performance personality.
        let guid = users.scheme.guid();
        // SAFETY: valid GUID pointers that outlive the call.
        let written = unsafe {
            PowerWriteACValueIndex(
                None,
                &guid,
                Some(&NO_SUBGROUP as *const GUID),
                Some(&PERSONALITY as *const GUID),
                PERSONALITY_HIGH_PERFORMANCE,
            )
        };
        assert_eq!(written, ERROR_SUCCESS);
        assert_eq!(favours_performance(users.scheme), Some(true));
        users.activate(users.scheme);
        let dir = temp_dir("power-e");
        let mut journal = Journal::open(Some(&dir));
        let outcome = switch_to(&mut journal, 1, target.scheme);
        assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(active(), users.scheme);
        assert!(journal.records().is_empty());
        drop(target);
        drop(users);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_deleted_original_plan_is_not_restorable_and_not_retried() {
        let _machine = machine();
        let _start = balanced_start();
        let users = TempScheme::new();
        users.activate(users.scheme);
        let mut target = TempScheme::new(); // its original is the user's copy
        let dir = temp_dir("power-f");
        let mut journal = Journal::open(Some(&dir));
        assert!(matches!(
            switch_to(&mut journal, 1, target.scheme),
            ApplyOutcome::Applied { .. }
        ));
        // The user deletes their plan during the game; it is not active.
        let guid = users.scheme.guid();
        // SAFETY: a valid GUID of a plan this test created.
        assert_eq!(unsafe { PowerDeleteScheme(None, &guid) }, ERROR_SUCCESS);
        let summary = journal.restore_incomplete(&[&OperationRestorer(PowerScheme)]);
        assert_eq!((summary.not_restorable, summary.remaining), (1, 0));
        assert_eq!(active(), target.scheme, "nothing else was guessed");
        // Clean up: back to the plan the test started on.
        target.original = users.original;
        drop(target);
        drop(users);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plan_that_no_longer_exists_is_not_written() {
        let _machine = machine();
        let _start = balanced_start();
        let gone = Scheme(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        let dir = temp_dir("power-d");
        let mut journal = Journal::open(Some(&dir));
        let before = active();
        let outcome = switch_to(&mut journal, 1, gone);
        assert!(
            matches!(outcome, ApplyOutcome::Failed { .. }),
            "{outcome:?}"
        );
        assert_eq!(active(), before);
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
