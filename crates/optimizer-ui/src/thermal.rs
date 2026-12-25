//! The CPU temperature for the CPU tile (GO-052, ADR-040).
//!
//! It is the laptop's thermal zone `THRM`, read through the "Thermal Zone
//! Information" performance counter. That counter is readable by any user,
//! so the product installs and loads no driver (ADR-013). The owner chose
//! the label "CPU temp". It is not proven to be the CPU's own sensor rather
//! than the chassis: the check against OMEN at the same moment is still open
//! (ADR-040). A PC without that zone has no sensor, which is not a failed
//! read.

use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_NO_INSTANCE, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
    PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_NO_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

/// The counter reads tenths of a kelvin: 3402 is 340.2 K, 67.05 °C.
const TENTHS_OF_KELVIN_PER_KELVIN: f64 = 10.0;
const KELVIN_AT_ZERO_CELSIUS: f64 = 273.15;
/// Outside this range a value is not a temperature of this PC, so it is not shown.
const PLAUSIBLE_CELSIUS: std::ops::RangeInclusive<f64> = -40.0..=125.0;

/// Celsius from the counter's tenths of a kelvin, or `None` when the value
/// is not a plausible temperature.
pub fn celsius_from_tenths_kelvin(raw: f64) -> Option<f32> {
    let celsius = raw / TENTHS_OF_KELVIN_PER_KELVIN - KELVIN_AT_ZERO_CELSIUS;
    (celsius.is_finite() && PLAUSIBLE_CELSIUS.contains(&celsius)).then_some(celsius as f32)
}

/// One reading of the CPU temperature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TempRead {
    /// The thermal zone's value, in °C.
    Value(f32),
    /// This PC has no such counter or no `THRM` zone, so there is no sensor
    /// to read.
    NoSensor,
    /// The zone is there, but this read failed or gave no temperature.
    Failed,
}

/// What a PDH status says about a read that gave no value. Adding the counter
/// does not tell whether the zone exists: PDH accepts an instance that does
/// not, as it may be created later (PdhAddCounterW documentation, Remarks).
/// The collection does: for a query of one counter instance that does not
/// exist it returns `PDH_NO_DATA` (PdhCollectQueryData documentation,
/// Remarks). `PDH_CSTATUS_NO_INSTANCE` says the same of the value.
fn without_a_value(status: u32) -> TempRead {
    match status {
        PDH_NO_DATA | PDH_CSTATUS_NO_INSTANCE => TempRead::NoSensor,
        _ => TempRead::Failed,
    }
}

/// The open counter of the thermal zone.
pub struct CpuTemperature {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl CpuTemperature {
    /// `None` when this PC has no such counter, so the tile says there is no
    /// sensor rather than failing to read one. A PC with other thermal zones
    /// but no `THRM` opens all the same, and [`read`](Self::read) tells.
    pub fn open() -> Option<Self> {
        Self::open_counter(w!(
            r"\Thermal Zone Information(\_TZ.THRM)\High Precision Temperature"
        ))
    }

    fn open_counter(path: PCWSTR) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: plain PDH calls; the query is closed on drop.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut this = Self {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        // SAFETY: the query is open; the counter handle is written to `this`.
        if unsafe { PdhAddEnglishCounterW(this.query, path, 0, &mut this.counter) } != 0 {
            return None;
        }
        Some(this)
    }

    /// The temperature now. `NoSensor` when there is no such zone, `Failed`
    /// when the read failed or the value is not plausible.
    pub fn read(&mut self) -> TempRead {
        // SAFETY: the query is open.
        let status = unsafe { PdhCollectQueryData(self.query) };
        if status != 0 {
            return without_a_value(status);
        }
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter is open; `value` is written by PDH.
        let status =
            unsafe { PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, None, &mut value) };
        if status != 0 || !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
            return without_a_value(value.CStatus);
        }
        // SAFETY: the format asked for was PDH_FMT_DOUBLE, so the double is the one set.
        let raw = unsafe { value.Anonymous.doubleValue };
        celsius_from_tenths_kelvin(raw).map_or(TempRead::Failed, TempRead::Value)
    }
}

impl Drop for CpuTemperature {
    fn drop(&mut self) {
        // SAFETY: the query was opened by this value.
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Performance::PDH_INVALID_DATA;

    #[test]
    fn tenths_of_kelvin_become_celsius() {
        // 3402 tenths is 340.2 K, and the Temperature counter reads 340 K at
        // the same moment (checked 19 December 2026).
        let c = celsius_from_tenths_kelvin(3402.0).unwrap();
        assert!((c - 67.05).abs() < 0.01, "{c}");
        assert!((celsius_from_tenths_kelvin(2731.5).unwrap() - 0.0).abs() < 0.01);
    }

    #[test]
    fn implausible_values_are_not_temperatures() {
        assert_eq!(celsius_from_tenths_kelvin(0.0), None);
        assert_eq!(celsius_from_tenths_kelvin(5000.0), None);
        assert_eq!(celsius_from_tenths_kelvin(f64::NAN), None);
    }

    #[test]
    fn a_zone_that_is_not_there_is_no_sensor_not_a_failed_read() {
        assert_eq!(without_a_value(PDH_NO_DATA), TempRead::NoSensor);
        assert_eq!(without_a_value(PDH_CSTATUS_NO_INSTANCE), TempRead::NoSensor);
        assert_eq!(without_a_value(PDH_INVALID_DATA), TempRead::Failed);
        assert_eq!(without_a_value(PDH_CSTATUS_VALID_DATA), TempRead::Failed);
    }

    #[test]
    fn a_counter_that_is_not_there_opens_nothing() {
        // Every Windows PC has this one, so `None` below is not a broken PDH.
        let there = w!(r"\Processor(_Total)\% Processor Time");
        assert!(CpuTemperature::open_counter(there).is_some());
        let not_there = w!(r"\No Such Object\No Such Counter");
        assert!(CpuTemperature::open_counter(not_there).is_none());
    }

    /// Run by hand, to see PDH answer as documented for a zone that is not
    /// there:
    /// `cargo test -p optimizer-ui a_missing_zone_on_this_pc -- --ignored`.
    #[test]
    #[ignore = "reads the live performance counters"]
    fn a_missing_zone_on_this_pc_is_no_sensor() {
        let mut sensor = CpuTemperature::open_counter(w!(
            r"\Thermal Zone Information(\_TZ.NONE)\High Precision Temperature"
        ))
        .expect("PDH accepts an instance that is not there");
        assert_eq!(sensor.read(), TempRead::NoSensor);
    }

    /// Run by hand, to compare with the counter:
    /// `cargo test -p optimizer-ui reads_this_pcs_thermal_zone -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the live thermal zone"]
    fn reads_this_pcs_thermal_zone() {
        let mut sensor = CpuTemperature::open().expect("this PC has the thermal zone counter");
        let TempRead::Value(celsius) = sensor.read() else {
            panic!("no plausible reading of THRM");
        };
        println!("THRM now: {celsius:.2} °C");
        assert!((0.0..=110.0).contains(&celsius));
    }
}
