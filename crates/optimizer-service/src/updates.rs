//! Holding Windows Update during a session (ADR-041).
//!
//! The owner wants no update during play that they did not start (13
//! December 2026). Windows Update is paused the way the Settings app pauses
//! it: the six `Pause...` values under `WindowsUpdate\UX\Settings` give the
//! start and end of a pause. No service is stopped (D7).
//!
//! The pause goes through `operation::apply`, so the values as they were are
//! in the journal first, and `OperationRestorer` writes them back after
//! Stop, a crash or a restart. The pause also ends on its own after
//! [`HOLD`], so a service that never comes back cannot leave updates paused
//! for long. If the user changes the pause meanwhile, restore leaves their
//! choice. A pause the user set that lasts longer than ours is left alone.
//!
//! An update that is already installing goes on: a pause stops new
//! downloads and installs.

use std::collections::BTreeMap;
use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE};

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};

/// How long a pause lasts if nothing ends it sooner.
pub const HOLD: Duration = Duration::from_secs(12 * 60 * 60);

const KEY: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const EXPIRY: &str = "PauseUpdatesExpiryTime";
/// The values the Settings app writes for a pause: when it started and when
/// it ends, for all updates, feature updates and quality updates.
const VALUES: [(&str, Edge); 6] = [
    ("PauseUpdatesStartTime", Edge::Start),
    (EXPIRY, Edge::End),
    ("PauseFeatureUpdatesStartTime", Edge::Start),
    ("PauseFeatureUpdatesEndTime", Edge::End),
    ("PauseQualityUpdatesStartTime", Edge::Start),
    ("PauseQualityUpdatesEndTime", Edge::End),
];

#[derive(Clone, Copy)]
enum Edge {
    Start,
    End,
}

/// Windows Update's pause: there is one, so the target has no fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePause {}

/// The six values, by name. `None`: the value does not exist.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PauseValues(pub BTreeMap<String, Option<String>>);

/// Reads and writes Windows Update's pause.
pub struct WindowsUpdatePause;

impl Operation for WindowsUpdatePause {
    type Target = UpdatePause;
    type State = PauseValues;

    fn module(&self) -> ModuleId {
        ModuleId::WindowsUpdate
    }

    fn name(&self) -> &'static str {
        "pause_windows_update"
    }

    fn read(&self, _target: &UpdatePause) -> Result<PauseValues, OpError> {
        let key =
            match RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(KEY, KEY_QUERY_VALUE) {
                Ok(key) => key,
                // No key: no pause was ever set.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok(PauseValues(
                        VALUES
                            .iter()
                            .map(|(n, _)| ((*n).to_owned(), None))
                            .collect(),
                    ));
                }
                Err(e) => return Err(OpError::Failed(io_error("reading the update pause", &e))),
            };
        let mut values = BTreeMap::new();
        for (name, _) in VALUES {
            let value = match key.get_value::<String, _>(name) {
                Ok(text) => Some(text),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                // Another type than text: not a pause this module knows.
                Err(_) => {
                    return Err(OpError::Gone(format!(
                        "{name} is not text, so the update pause is left as it is"
                    )));
                }
            };
            values.insert(name.to_owned(), value);
        }
        Ok(PauseValues(values))
    }

    fn write(
        &self,
        _recorded: &Recorded,
        _target: &UpdatePause,
        state: &PauseValues,
    ) -> Result<(), OpError> {
        let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
            .create_subkey_with_flags(KEY, KEY_SET_VALUE)
            .map_err(|e| OpError::Failed(io_error("opening the update pause", &e)))?;
        for (name, _) in VALUES {
            let result = match state.0.get(name).cloned().flatten() {
                Some(text) => key.set_value(name, &text),
                None => match key.delete_value(name) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    other => other,
                },
            };
            result.map_err(|e| OpError::Failed(io_error("writing the update pause", &e)))?;
        }
        Ok(())
    }
}

/// Pauses Windows Update for `session_id` until [`HOLD`] from now, unless a
/// pause already lasts that long.
pub fn hold(journal: &mut Journal, session_id: u64) -> ApplyOutcome {
    let op = WindowsUpdatePause;
    let now = unix_secs(SystemTime::now());
    let outcome = match op.read(&UpdatePause {}) {
        Ok(current) => match covered(&current, now + HOLD.as_secs()) {
            Some(until) => {
                ApplyOutcome::Skipped(format!("Windows Update is already paused until {until}"))
            }
            None => operation::apply(journal, session_id, &op, &UpdatePause {}, &paused(now)),
        },
        Err(OpError::Gone(why)) => ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => ApplyOutcome::Failed {
            error,
            record: None,
        },
    };
    log_info!("windows update: {outcome:?}");
    outcome
}

/// The pause from `now` for [`HOLD`].
fn paused(now: u64) -> PauseValues {
    let (start, end) = (utc(now), utc(now + HOLD.as_secs()));
    PauseValues(
        VALUES
            .iter()
            .map(|(name, edge)| {
                let text = match edge {
                    Edge::Start => start.clone(),
                    Edge::End => end.clone(),
                };
                ((*name).to_owned(), Some(text))
            })
            .collect(),
    )
}

/// The end of the current pause, if it lasts until `until` or longer.
fn covered(current: &PauseValues, until: u64) -> Option<String> {
    let expiry = current.0.get(EXPIRY)?.as_deref()?;
    (parse_utc(expiry)? >= until).then(|| expiry.to_owned())
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Seconds since 1970 as the Settings app writes a time:
/// `2026-11-30T00:02:24Z`.
fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The other way round. `None` for any other form.
fn parse_utc(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    let num = |from: usize, to: usize| text.get(from..to)?.parse::<u32>().ok();
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, min, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    let days = days_from_civil(i64::from(y), m, d);
    u64::try_from(days * 86_400 + i64::from(h * 3600 + min * 60 + s)).ok()
}

/// Days since 1970-01-01 as (year, month, day), proleptic Gregorian (Howard
/// Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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

    #[test]
    fn times_are_written_as_the_settings_app_writes_them() {
        // The pause the owner set on 30 November 2026, as Windows wrote it.
        let start = parse_utc("2026-11-30T00:02:24Z").unwrap();
        assert_eq!(utc(start), "2026-11-30T00:02:24Z");
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        for secs in [0, 59, 86_399, 86_400, 1_797_100_217, 4_102_444_800] {
            assert_eq!(parse_utc(&utc(secs)), Some(secs), "{secs}");
        }
        for bad in [
            "",
            "2026-11-30 00:02:24Z",
            "2026-13-01T00:00:00Z",
            "2026-11-30T00:02:24",
        ] {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_pause_sets_all_six_values_for_the_hold() {
        let now = parse_utc("2026-12-13T20:00:00Z").unwrap();
        let values = paused(now);
        assert_eq!(values.0.len(), 6);
        assert_eq!(values.0[EXPIRY].as_deref(), Some("2026-12-14T08:00:00Z"));
        assert_eq!(
            values.0["PauseQualityUpdatesStartTime"].as_deref(),
            Some("2026-12-13T20:00:00Z")
        );
    }

    #[test]
    fn a_longer_pause_of_the_users_is_left_alone() {
        let until = parse_utc("2026-12-14T08:00:00Z").unwrap();
        let with = |expiry: Option<&str>| {
            let mut v = PauseValues::default();
            v.0.insert(EXPIRY.to_owned(), expiry.map(str::to_owned));
            v
        };
        assert_eq!(
            covered(&with(Some("2026-12-20T00:00:00Z")), until).as_deref(),
            Some("2026-12-20T00:00:00Z")
        );
        // The owner's pause of 30 November ran out on 7 December.
        assert_eq!(covered(&with(Some("2026-12-07T00:02:22Z")), until), None);
        assert_eq!(covered(&with(None), until), None);
        assert_eq!(covered(&with(Some("garbage")), until), None);
    }
}
