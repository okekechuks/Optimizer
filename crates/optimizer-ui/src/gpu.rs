//! GPU usage and temperature for the home-page strip (GO-053, GO-054).
//!
//! The sources are the ones Task Manager uses, and none needs administrator
//! rights or a driver of our own:
//!
//! - **Which GPU.** DXGI lists the adapters. On a laptop with two GPUs the
//!   one with the most dedicated memory is shown, which is the discrete one.
//!   Software adapters are skipped.
//! - **Usage.** The "GPU Engine" performance counters give each process's
//!   use of each engine of each adapter. As in Task Manager, an adapter's
//!   usage is that of its busiest engine, summed over processes.
//! - **Temperature.** The graphics kernel's adapter performance data
//!   (`D3DKMTQueryAdapterInfo`), which recent drivers fill in. A driver that does not
//!   report a temperature gives none, and none is shown.
//!
//! A discrete GPU of a laptop sleeps when nothing uses it. Asking it for its
//! temperature might wake it, so the temperature is asked only while the
//! GPU shows activity. While idle the tile says so, without a number.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTER_PERFDATACAPS, D3DKMT_CLOSEADAPTER,
    D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter,
    D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
    KMTQAITYPE_ADAPTERPERFDATA_CAPS,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

/// Microsoft's vendor id: the Basic Render Driver, a software adapter.
const MICROSOFT_VENDOR: u32 = 0x1414;

/// A GPU, as DXGI lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub luid: Luid,
    /// Bytes of memory of its own.
    pub dedicated: u64,
}

/// An adapter's locally unique id, as the counters name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Luid {
    pub high: u32,
    pub low: u32,
}

impl From<LUID> for Luid {
    fn from(luid: LUID) -> Self {
        Self {
            high: luid.HighPart as u32,
            low: luid.LowPart,
        }
    }
}

impl From<Luid> for LUID {
    fn from(luid: Luid) -> Self {
        Self {
            LowPart: luid.low,
            HighPart: luid.high as i32,
        }
    }
}

/// The hardware GPUs of this PC. `None` when DXGI could not be opened, which
/// is a failure and not the same as a PC with no GPU (an empty list).
pub fn try_adapters() -> Option<Vec<Adapter>> {
    // SAFETY: creates a COM object; no apartment is needed for DXGI.
    let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
    let mut found = Vec::new();
    for index in 0.. {
        // SAFETY: plain COM calls; the error ends the list.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
            || desc.VendorId == MICROSOFT_VENDOR
        {
            continue;
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        found.push(Adapter {
            name: String::from_utf16_lossy(&desc.Description[..len])
                .trim()
                .to_owned(),
            luid: desc.AdapterLuid.into(),
            dedicated: desc.DedicatedVideoMemory as u64,
        });
    }
    Some(found)
}

/// The GPU to show: the one with the most memory of its own, which is the
/// discrete one on a PC with two. The first listed wins a tie.
pub fn main_adapter(adapters: &[Adapter]) -> Option<&Adapter> {
    adapters.iter().rev().max_by_key(|a| a.dedicated)
}

/// One instance of the "GPU Engine" counters, such as
/// `pid_1234_luid_0x00000000_0x0000D1F6_phys_0_eng_3_engtype_3D`.
#[derive(Debug, PartialEq, Eq)]
struct Engine {
    luid: Luid,
    phys: u32,
    eng: u32,
}

fn parse_instance(name: &str) -> Option<Engine> {
    let parts: Vec<&str> = name.split('_').collect();
    let after = |key: &str, skip: usize| {
        parts
            .iter()
            .position(|p| p.eq_ignore_ascii_case(key))
            .and_then(|i| parts.get(i + 1 + skip).copied())
    };
    let hex = |s: &str| {
        let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
        u32::from_str_radix(s, 16).ok()
    };
    Some(Engine {
        luid: Luid {
            high: hex(after("luid", 0)?)?,
            low: hex(after("luid", 1)?)?,
        },
        phys: after("phys", 0)?.parse().ok()?,
        eng: after("eng", 0)?.parse().ok()?,
    })
}

/// The usage of one adapter from the counters' `(instance, percent)` pairs:
/// each engine's use summed over processes, and the busiest engine. `None`
/// if no instance names the adapter.
fn adapter_usage(items: &[(String, f64)], luid: Luid) -> Option<f64> {
    let mut engines: Vec<((u32, u32), f64)> = Vec::new();
    for (name, value) in items {
        let Some(engine) = parse_instance(name) else {
            continue;
        };
        if engine.luid != luid || !value.is_finite() {
            continue;
        }
        let key = (engine.phys, engine.eng);
        match engines.iter_mut().find(|(k, _)| *k == key) {
            Some((_, sum)) => *sum += value.max(0.0),
            None => engines.push((key, value.max(0.0))),
        }
    }
    engines
        .iter()
        .map(|(_, sum)| *sum)
        .reduce(f64::max)
        .map(|busiest| busiest.clamp(0.0, 100.0))
}

/// The "GPU Engine" usage counters of every process.
struct UsageCounter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl UsageCounter {
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: plain PDH calls; the query is closed on drop.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut this = Self {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = w!(r"\GPU Engine(*)\Utilization Percentage");
        if unsafe { PdhAddEnglishCounterW(this.query, path, 0, &mut this.counter) } != 0 {
            return None;
        }
        // A rate counter: the first value comes with the second collection.
        unsafe { PdhCollectQueryData(this.query) };
        Some(this)
    }

    /// Every instance and its percent since the last read.
    fn read(&mut self) -> Option<Vec<(String, f64)>> {
        // SAFETY: the buffer is sized as PDH asks, in whole items so that it
        // is aligned for them; PDH puts the names after the items.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        for _ in 0..3 {
            let (mut bytes, mut count) = (0u32, 0u32);
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    None,
                )
            };
            if status != PDH_MORE_DATA {
                return (status == 0).then(Vec::new);
            }
            let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut buffer =
                vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item)];
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    Some(buffer.as_mut_ptr()),
                )
            };
            if status == PDH_MORE_DATA {
                // Instances came and went between the calls.
                continue;
            }
            if status != 0 {
                return None;
            }
            let items = buffer
                .iter()
                .take(count as usize)
                .filter(|i| {
                    matches!(
                        i.FmtValue.CStatus,
                        PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                    )
                })
                .filter_map(|i| {
                    let name = unsafe { i.szName.to_string() }.ok()?;
                    Some((name, unsafe { i.FmtValue.Anonymous.doubleValue }))
                })
                .collect();
            return Some(items);
        }
        None
    }
}

impl Drop for UsageCounter {
    fn drop(&mut self) {
        // SAFETY: the query was opened by this value.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// An adapter's temperature, from the graphics kernel.
struct Temperature {
    adapter: u32,
}

impl Temperature {
    /// `None` if the adapter cannot be opened or its driver reports no
    /// temperature.
    fn open(luid: Luid) -> Option<Self> {
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid.into(),
            hAdapter: 0,
        };
        // SAFETY: plain kernel-thunk calls with structures of their size.
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) }.is_err() {
            return None;
        }
        let this = Self {
            adapter: open.hAdapter,
        };
        let mut caps = D3DKMT_ADAPTER_PERFDATACAPS::default();
        this.query(
            KMTQAITYPE_ADAPTERPERFDATA_CAPS,
            (&raw mut caps).cast(),
            size_of_val(&caps),
        )?;
        // A driver without a temperature sensor reports no maximum.
        (caps.TemperatureMax > 0).then_some(this)
    }

    fn query(
        &self,
        kind: windows::Wdk::Graphics::Direct3D::KMTQUERYADAPTERINFOTYPE,
        data: *mut core::ffi::c_void,
        size: usize,
    ) -> Option<()> {
        let mut info = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.adapter,
            Type: kind,
            pPrivateDriverData: data,
            PrivateDriverDataSize: size as u32,
        };
        // SAFETY: `data` points to `size` writable bytes of the type `kind`
        // asks for.
        unsafe { D3DKMTQueryAdapterInfo(&mut info) }.ok().ok()
    }

    /// Degrees Celsius, or `None` if the driver gave none.
    fn read(&self) -> Option<f32> {
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        self.query(
            KMTQAITYPE_ADAPTERPERFDATA,
            (&raw mut data).cast(),
            size_of_val(&data),
        )?;
        celsius(data.Temperature)
    }
}

impl Drop for Temperature {
    fn drop(&mut self) {
        let close = D3DKMT_CLOSEADAPTER {
            hAdapter: self.adapter,
        };
        // SAFETY: the handle was opened by this value.
        let _ = unsafe { D3DKMTCloseAdapter(&close) };
    }
}

/// The kernel's temperature, in tenths of a degree, as degrees. 0 and
/// values no GPU reaches mean the driver gave none.
fn celsius(tenths: u32) -> Option<f32> {
    let degrees = tenths as f32 / 10.0;
    (tenths > 0 && degrees < 150.0).then_some(degrees)
}

/// What one sample found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// The GPU shown, if there is one.
    pub name: Option<String>,
    /// Percent, once two samples were taken.
    pub usage: Option<u8>,
    /// Degrees Celsius, if the driver reports it and the GPU is active.
    pub temperature: Option<f32>,
    /// The GPU showed no activity, so its temperature was not asked.
    pub idle: bool,
    /// The usage counters could not be read.
    pub usage_unavailable: bool,
    /// DXGI could not be opened, so it is not known whether there is a GPU.
    pub adapter_failed: bool,
    /// The driver reports no temperature sensor, as against a read that
    /// failed.
    pub no_temperature_sensor: bool,
}

/// Samples the main GPU. Sampled only while the window is shown.
pub struct Sampler {
    adapter: Option<Adapter>,
    /// DXGI could not be opened when the sampler was made.
    adapters_failed: bool,
    usage: Option<UsageCounter>,
    temperature: Option<Temperature>,
    /// The usage counters have been collected once.
    primed: bool,
}

impl Sampler {
    pub fn new() -> Self {
        let listed = try_adapters();
        let adapters_failed = listed.is_none();
        let adapter = listed.as_deref().and_then(main_adapter).cloned();
        let temperature = adapter.as_ref().and_then(|a| Temperature::open(a.luid));
        Self {
            usage: adapter.as_ref().and_then(|_| UsageCounter::open()),
            adapter,
            adapters_failed,
            temperature,
            primed: false,
        }
    }

    /// Starts the usage rate over: the next sample only sets a baseline. Used
    /// after a gap in sampling, so that no figure averages the gap.
    pub fn restart(&mut self) {
        self.primed = false;
    }

    pub fn sample(&mut self) -> Reading {
        let Some(adapter) = &self.adapter else {
            return Reading {
                adapter_failed: self.adapters_failed,
                ..Reading::default()
            };
        };
        let mut reading = Reading {
            name: Some(adapter.name.clone()),
            no_temperature_sensor: self.temperature.is_none(),
            ..Reading::default()
        };
        let Some(counter) = self.usage.as_mut() else {
            reading.usage_unavailable = true;
            return reading;
        };
        let items = counter.read();
        let first = !self.primed;
        self.primed = true;
        let Some(items) = items else {
            reading.usage_unavailable = true;
            return reading;
        };
        if first {
            return reading;
        }
        // No instance of the adapter: no process uses it, so it is idle.
        let usage = adapter_usage(&items, adapter.luid).unwrap_or(0.0);
        reading.usage = Some(usage.round() as u8);
        reading.idle = usage < 0.5;
        if !reading.idle {
            reading.temperature = self.temperature.as_ref().and_then(Temperature::read);
        }
        reading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DGPU: Luid = Luid {
        high: 0,
        low: 0xD1F6,
    };

    fn item(name: &str, value: f64) -> (String, f64) {
        (name.to_owned(), value)
    }

    #[test]
    fn counter_instances_are_read_as_task_manager_names_them() {
        assert_eq!(
            parse_instance("pid_1234_luid_0x00000000_0x0000D1F6_phys_0_eng_3_engtype_VideoDecode"),
            Some(Engine {
                luid: DGPU,
                phys: 0,
                eng: 3,
            })
        );
        assert_eq!(
            parse_instance("pid_8_luid_0x00000001_0x0000abcd_phys_1_eng_12_engtype_3D"),
            Some(Engine {
                luid: Luid {
                    high: 1,
                    low: 0xABCD
                },
                phys: 1,
                eng: 12,
            })
        );
        assert_eq!(parse_instance("_Total"), None);
        assert_eq!(parse_instance("pid_1_luid_zz_0x1_phys_0_eng_0"), None);
    }

    #[test]
    fn usage_is_the_busiest_engine_summed_over_processes() {
        let items = [
            item(
                "pid_1_luid_0x00000000_0x0000D1F6_phys_0_eng_0_engtype_3D",
                30.0,
            ),
            item(
                "pid_2_luid_0x00000000_0x0000D1F6_phys_0_eng_0_engtype_3D",
                25.0,
            ),
            item(
                "pid_2_luid_0x00000000_0x0000D1F6_phys_0_eng_3_engtype_Copy",
                40.0,
            ),
            // Another adapter does not count.
            item(
                "pid_3_luid_0x00000000_0x00001111_phys_0_eng_0_engtype_3D",
                99.0,
            ),
            item("garbage", 50.0),
        ];
        assert_eq!(adapter_usage(&items, DGPU), Some(55.0));
        // A sum above 100 is shown as 100.
        let busy = [
            item(
                "pid_1_luid_0x00000000_0x0000D1F6_phys_0_eng_0_engtype_3D",
                70.0,
            ),
            item(
                "pid_2_luid_0x00000000_0x0000D1F6_phys_0_eng_0_engtype_3D",
                60.0,
            ),
        ];
        assert_eq!(adapter_usage(&busy, DGPU), Some(100.0));
        assert_eq!(adapter_usage(&[], DGPU), None);
        let odd = [item(
            "pid_1_luid_0x00000000_0x0000D1F6_phys_0_eng_0_engtype_3D",
            f64::NAN,
        )];
        assert_eq!(adapter_usage(&odd, DGPU), None);
    }

    #[test]
    fn the_gpu_with_the_most_memory_of_its_own_is_shown() {
        let gpu = |name: &str, low, dedicated| Adapter {
            name: name.into(),
            luid: Luid { high: 0, low },
            dedicated,
        };
        let hybrid = [
            gpu("Intel UHD", 1, 128 << 20),
            gpu("NVIDIA RTX", 2, 6 << 30),
        ];
        assert_eq!(main_adapter(&hybrid).unwrap().name, "NVIDIA RTX");
        let tie = [gpu("first", 1, 0), gpu("second", 2, 0)];
        assert_eq!(main_adapter(&tie).unwrap().name, "first");
        assert_eq!(main_adapter(&[]), None);
    }

    #[test]
    fn a_temperature_the_driver_did_not_give_is_none() {
        assert_eq!(celsius(0), None);
        assert_eq!(celsius(615), Some(61.5));
        assert_eq!(celsius(4000), None);
    }

    #[test]
    fn luids_convert_both_ways() {
        let luid = LUID {
            LowPart: 0xD1F6,
            HighPart: -1,
        };
        let ours = Luid::from(luid);
        assert_eq!(ours.high, u32::MAX);
        assert_eq!(LUID::from(ours), luid);
    }
}
