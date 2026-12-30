//! One plugged-in value of the active power plan, for the session: Wi-Fi
//! power saving at maximum performance, hard disks that do not turn off
//! (ADR-042 §2, ADR-026 §3, re-enabled by the owner on 27 December 2026),
//! and the processor's energy preference at full performance (ADR-051).
//!
//! Only the AC value of the plan that is active at Start is written, and
//! only on AC power. The battery value is never touched. The change goes
//! through `operation::apply`, so the plan's value is in the journal first,
//! and `OperationRestorer` writes it back after Stop, a crash or a restart,
//! only while the value is still the session's. This edits a value inside
//! the user's own plan, so until a restore succeeds the change stays in it.

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Power::{
    PowerReadACValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex,
};
use windows::core::GUID;

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};
use crate::power::{self, ActiveScheme, PowerScheme, PowerSource, Scheme};

/// Which plan value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Wireless Adapter Settings, Power Saving Mode: 0 is Maximum
    /// Performance, 3 Maximum Power Saving.
    WifiPower,
    /// Hard disk, Turn off hard disk after, in seconds: 0 is never.
    DiskTimeout,
    /// Processor, energy performance preference, 0 to 100: 0 favours
    /// performance.
    EnergyPreference,
}

impl Setting {
    fn subgroup(self) -> GUID {
        match self {
            Self::WifiPower => GUID::from_u128(0x19cbb8fa_5279_450e_9fac_8a3d5fedd0c1),
            Self::DiskTimeout => GUID::from_u128(0x0012ee47_9041_4b5d_9b77_535fba8b1442),
            Self::EnergyPreference => power::PROCESSOR,
        }
    }

    fn setting(self) -> GUID {
        match self {
            Self::WifiPower => GUID::from_u128(0x12bbebe6_58d6_4636_95bb_3217ef867c1a),
            Self::DiskTimeout => GUID::from_u128(0x6738e2c4_e8a5_4a42_b16a_e040e769756e),
            Self::EnergyPreference => power::ENERGY_PREFERENCE,
        }
    }

    /// What the session sets: maximum performance, or never turn off.
    /// Each setting's value for that is 0.
    pub const fn desired(self) -> u32 {
        0
    }

    fn label(self) -> &'static str {
        match self {
            Self::WifiPower => "wi-fi power",
            Self::DiskTimeout => "disk sleep",
            Self::EnergyPreference => "energy preference",
        }
    }
}

/// The plan whose value is changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTarget {
    pub scheme: Scheme,
}

/// Reads and writes one AC value of a plan.
pub struct PlanValue(pub Setting);

impl Operation for PlanValue {
    type Target = PlanTarget;
    type State = u32;

    fn module(&self) -> ModuleId {
        match self.0 {
            Setting::WifiPower => ModuleId::WifiPower,
            Setting::DiskTimeout => ModuleId::DiskSleep,
            Setting::EnergyPreference => ModuleId::PowerScheme,
        }
    }

    fn name(&self) -> &'static str {
        match self.0 {
            Setting::WifiPower => "set_wifi_power_ac",
            Setting::DiskTimeout => "set_disk_timeout_ac",
            Setting::EnergyPreference => "set_energy_preference_ac",
        }
    }

    fn read(&self, target: &PlanTarget) -> Result<u32, OpError> {
        if !power::schemes().contains(&target.scheme) {
            return Err(OpError::Gone(format!(
                "the power plan {} no longer exists",
                target.scheme
            )));
        }
        let (scheme, subgroup, setting) =
            (target.scheme.guid(), self.0.subgroup(), self.0.setting());
        let mut value = 0u32;
        // SAFETY: valid GUID pointers and one out-value, all outliving the call.
        let result = unsafe {
            PowerReadACValueIndex(
                None,
                Some(&scheme as *const GUID),
                Some(&subgroup as *const GUID),
                Some(&setting as *const GUID),
                &mut value,
            )
        };
        if result != ERROR_SUCCESS {
            // A PC without the setting, such as one with no Wi-Fi adapter.
            return Err(OpError::Gone(format!(
                "the {} setting cannot be read in this plan: {}",
                self.0.label(),
                message(result)
            )));
        }
        Ok(value)
    }

    fn write(&self, _recorded: &Recorded, target: &PlanTarget, value: &u32) -> Result<(), OpError> {
        let (scheme, subgroup, setting) =
            (target.scheme.guid(), self.0.subgroup(), self.0.setting());
        // SAFETY: valid GUID pointers that outlive the call.
        let result = unsafe {
            PowerWriteACValueIndex(
                None,
                &scheme,
                Some(&subgroup as *const GUID),
                Some(&setting as *const GUID),
                *value,
            )
        };
        if result != ERROR_SUCCESS {
            return Err(OpError::Failed(win32(
                "writing the power plan value",
                result,
            )));
        }
        // A plan's new value takes effect when the plan is set active again.
        if PowerScheme.read(&ActiveScheme {}).ok() == Some(target.scheme) {
            // SAFETY: a valid GUID that outlives the call.
            let result = unsafe { PowerSetActiveScheme(None, Some(&scheme)) };
            if result != ERROR_SUCCESS {
                return Err(OpError::Failed(win32("applying the power plan", result)));
            }
        }
        Ok(())
    }
}

/// Sets `setting` in the active plan for `session_id`, on AC power only.
pub fn apply(journal: &mut Journal, session_id: u64, setting: Setting) -> ApplyOutcome {
    let outcome = apply_on(journal, session_id, setting, power::power_source());
    log_info!("{}: {outcome:?}", setting.label());
    outcome
}

pub(crate) fn apply_on(
    journal: &mut Journal,
    session_id: u64,
    setting: Setting,
    source: PowerSource,
) -> ApplyOutcome {
    match source {
        PowerSource::Ac => {}
        PowerSource::Battery => {
            return ApplyOutcome::Skipped("the PC is running on battery".into());
        }
        PowerSource::Unknown => {
            return ApplyOutcome::Skipped(
                "Windows cannot tell whether the PC is plugged in".into(),
            );
        }
    }
    let scheme = match PowerScheme.read(&ActiveScheme {}) {
        Ok(scheme) => scheme,
        Err(OpError::Gone(why)) => return ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    };
    operation::apply(
        journal,
        session_id,
        &PlanValue(setting),
        &PlanTarget { scheme },
        &setting.desired(),
    )
}

fn message(code: WIN32_ERROR) -> String {
    windows::core::Error::from(code.to_hresult()).message()
}

fn win32(what: &str, code: WIN32_ERROR) -> ErrorInfo {
    ErrorInfo::new(Some(code.0), format!("{what} failed: {}", message(code)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::OperationRestorer;
    use crate::power::testing::TempScheme;
    use crate::process_target::testing::temp_dir;

    fn set(scheme: Scheme, setting: Setting, value: u32) {
        let (s, g, k) = (scheme.guid(), setting.subgroup(), setting.setting());
        // SAFETY: valid GUID pointers that outlive the call.
        let result = unsafe {
            PowerWriteACValueIndex(
                None,
                &s,
                Some(&g as *const GUID),
                Some(&k as *const GUID),
                value,
            )
        };
        assert_eq!(result, ERROR_SUCCESS);
    }

    fn get(scheme: Scheme, setting: Setting) -> u32 {
        PlanValue(setting).read(&PlanTarget { scheme }).unwrap()
    }

    /// On a copy of the active plan, made active for the test: the value is
    /// recorded, set to 0 and put back, also from a journal read from disk.
    #[test]
    fn the_value_is_recorded_set_and_put_back() {
        let temp = TempScheme::new();
        temp.activate(temp.scheme);
        for (setting, before) in [
            (Setting::DiskTimeout, 1200),
            (Setting::WifiPower, 2),
            (Setting::EnergyPreference, 25),
        ] {
            // The Wi-Fi setting is missing on a PC without the subgroup.
            if setting == Setting::WifiPower
                && PlanValue(setting)
                    .read(&PlanTarget {
                        scheme: temp.scheme,
                    })
                    .is_err()
            {
                continue;
            }
            set(temp.scheme, setting, before);
            let dir = temp_dir(&format!("plan-{}", setting.desired() + before));
            let mut journal = Journal::open(Some(&dir));
            let outcome = apply_on(&mut journal, 1, setting, PowerSource::Ac);
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{setting:?}: {outcome:?}"
            );
            assert_eq!(get(temp.scheme, setting), 0);
            drop(journal);
            let mut journal = Journal::open(Some(&dir));
            let summary = journal.restore_incomplete(&[&OperationRestorer(PlanValue(setting))]);
            assert_eq!((summary.restored, summary.remaining), (1, 0), "{setting:?}");
            assert_eq!(get(temp.scheme, setting), before);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn on_battery_or_already_zero_nothing_is_recorded() {
        let temp = TempScheme::new();
        temp.activate(temp.scheme);
        let dir = temp_dir("plan-skip");
        let mut journal = Journal::open(Some(&dir));
        set(temp.scheme, Setting::DiskTimeout, 600);
        for source in [PowerSource::Battery, PowerSource::Unknown] {
            let outcome = apply_on(&mut journal, 1, Setting::DiskTimeout, source);
            assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
        }
        assert_eq!(get(temp.scheme, Setting::DiskTimeout), 600);
        set(temp.scheme, Setting::DiskTimeout, 0);
        let outcome = apply_on(&mut journal, 1, Setting::DiskTimeout, PowerSource::Ac);
        assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_value_the_user_changes_during_the_session_is_kept() {
        let temp = TempScheme::new();
        temp.activate(temp.scheme);
        set(temp.scheme, Setting::DiskTimeout, 900);
        let dir = temp_dir("plan-user");
        let mut journal = Journal::open(Some(&dir));
        let outcome = apply_on(&mut journal, 1, Setting::DiskTimeout, PowerSource::Ac);
        assert!(
            matches!(outcome, ApplyOutcome::Applied { .. }),
            "{outcome:?}"
        );
        set(temp.scheme, Setting::DiskTimeout, 300); // the user's own choice
        let summary =
            journal.restore_incomplete(&[&OperationRestorer(PlanValue(Setting::DiskTimeout))]);
        assert_eq!((summary.not_restorable, summary.remaining), (1, 0));
        assert_eq!(get(temp.scheme, Setting::DiskTimeout), 300);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
