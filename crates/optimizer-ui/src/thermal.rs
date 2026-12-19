//! The CPU temperature for the CPU tile (GO-052, ADR-040).
//!
//! It is the laptop's thermal zone `THRM`, read through the "Thermal Zone
//! Information" performance counter. That counter is readable by any user,
//! so the product installs and loads no driver (ADR-013). The owner chose
//! the label "CPU temp". It is not proven to be the CPU's own sensor rather
//! than the chassis: the check against OMEN at the same moment is still open
//! (ADR-040).

use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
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

/// The open counter of the thermal zone.
pub struct CpuTemperature {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl CpuTemperature {
    /// `None` when this PC has no such counter, so the tile says there is no
    /// sensor rather than failing to read one.
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: plain PDH calls; the query is closed on drop.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut this = Self {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = w!(r"\Thermal Zone Information(\_TZ.THRM)\High Precision Temperature");
        // SAFETY: the query is open; the counter handle is written to `this`.
        if unsafe { PdhAddEnglishCounterW(this.query, path, 0, &mut this.counter) } != 0 {
            return None;
        }
        Some(this)
    }

    /// The temperature now, or `None` when the read failed or the value is
    /// not plausible.
    pub fn read(&mut self) -> Option<f32> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter is open; `value` is written by PDH.
        let status =
            unsafe { PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, None, &mut value) };
        if status != 0 || !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
            return None;
        }
        // SAFETY: the format asked for was PDH_FMT_DOUBLE, so the double is the one set.
        let raw = unsafe { value.Anonymous.doubleValue };
        celsius_from_tenths_kelvin(raw)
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

    /// Run by hand, to compare with the counter:
    /// `cargo test -p optimizer-ui reads_this_pcs_thermal_zone -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the live thermal zone"]
    fn reads_this_pcs_thermal_zone() {
        let mut sensor = CpuTemperature::open().expect("this PC has the THRM counter");
        let celsius = sensor.read().expect("a plausible reading");
        println!("THRM now: {celsius:.2} °C");
        assert!((0.0..=110.0).contains(&celsius));
    }
}
