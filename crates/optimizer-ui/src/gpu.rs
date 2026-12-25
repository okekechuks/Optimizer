//! GPU usage and temperature for the home-page strip (GO-053, GO-054).
//!
//! The sources are the ones Task Manager uses, and none needs administrator
//! rights or a driver of our own:
//!
//! - **Which GPU.** DXGI lists the adapters. On a laptop with two GPUs the
//!   one with the most dedicated memory is shown, which is the discrete one.
//!   Software adapters are skipped. A driver reset or reinstall can give an
//!   adapter a new id, so they are listed again when DXGI says they changed.
//! - **Usage.** The "GPU Engine" performance counters give each process's
//!   use of each engine of each adapter. As in Task Manager, an adapter's
//!   usage is that of its busiest engine, summed over processes.
//! - **Temperature.** The graphics kernel's adapter performance data
//!   (`D3DKMTQueryAdapterInfo`), which recent drivers fill in. A driver that does not
//!   report a temperature gives none, and none is shown.
//!
//! A discrete GPU of a laptop sleeps when nothing uses it. Asking it for its
//! temperature might wake it, so the temperature is asked only while the
//! GPU shows activity. While idle the tile says so, without a number. When
//! the usage counters fail, activity is not known and the temperature is
//! asked all the same: they must not hide a working sensor (GO-054).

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

/// The hardware GPUs of this PC, and the DXGI factory that listed them. `None`
/// when DXGI could not be opened, which is a failure and not the same as a PC
/// with no GPU (an empty list).
pub fn try_adapters() -> Option<(IDXGIFactory1, Vec<Adapter>)> {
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
    Some((factory, found))
}

/// The GPU to show: the one with the most memory of its own, which is the
/// discrete one on a PC with two. The first listed wins a tie.
pub fn main_adapter(adapters: &[Adapter]) -> Option<&Adapter> {
    adapters.iter().rev().max_by_key(|a| a.dedicated)
}

/// Whether the sources have to be opened again: the GPU to show (`listed`) is
/// not the one that is open (`shown`). It is another one, or the same one under
/// a new id, or it has come or gone.
fn is_replaced(shown: Option<&Adapter>, listed: Option<&Adapter>) -> bool {
    shown.map(|a| a.luid) != listed.map(|a| a.luid)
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
    /// Degrees Celsius, if the driver reports it and it was asked for: the
    /// GPU is active, or its usage counters failed.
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

/// What the usage counters gave for one sample.
#[derive(Clone, Copy)]
enum Usage {
    /// The first collection since opening or a restart, which is only the
    /// baseline of the rate.
    Baseline,
    /// The counters could not be read.
    Unavailable,
    /// The busiest engine's use since the last collection.
    Percent(f64),
}

/// Puts the usage and the temperature into `reading`. The temperature is asked
/// while the GPU shows activity, so as not to wake a sleeping one, and also
/// when the counters failed and so cannot tell.
fn fill(reading: &mut Reading, usage: Usage, temperature: impl FnOnce() -> Option<f32>) {
    match usage {
        Usage::Baseline => {}
        Usage::Unavailable => {
            reading.usage_unavailable = true;
            reading.temperature = temperature();
        }
        Usage::Percent(percent) => {
            reading.usage = Some(percent.round() as u8);
            reading.idle = percent < 0.5;
            if !reading.idle {
                reading.temperature = temperature();
            }
        }
    }
}

/// Samples the main GPU. Sampled only while the window is shown.
pub struct Sampler {
    /// The DXGI factory that listed the adapters. It knows when they have
    /// changed since.
    factory: Option<IDXGIFactory1>,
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
        let mut this = Self {
            factory: None,
            adapter: None,
            adapters_failed: listed.is_none(),
            usage: None,
            temperature: None,
            primed: false,
        };
        if let Some((factory, adapters)) = listed {
            this.factory = Some(factory);
            this.open(main_adapter(&adapters).cloned());
        }
        this
    }

    /// Opens the sources of `adapter`. The usage rate starts over.
    fn open(&mut self, adapter: Option<Adapter>) {
        self.temperature = adapter.as_ref().and_then(|a| Temperature::open(a.luid));
        self.usage = adapter.as_ref().and_then(|_| UsageCounter::open());
        self.adapter = adapter;
        self.primed = false;
    }

    /// A driver reset or reinstall can give an adapter a new LUID. No counter
    /// names the old one again, which would read as an idle GPU for good.
    /// `is_current` says, without listing anything, whether DXGI's adapters
    /// changed. Only then are they listed again, and the sources reopened if
    /// the GPU to show has another LUID.
    fn follow_adapter_changes(
        &mut self,
        is_current: impl FnOnce(&IDXGIFactory1) -> bool,
        list: impl FnOnce() -> Option<(IDXGIFactory1, Vec<Adapter>)>,
    ) {
        if self.factory.as_ref().is_none_or(is_current) {
            return;
        }
        // A factory keeps its list, so a new one is made. If that fails, the
        // next sample tries again.
        let Some((factory, adapters)) = list() else {
            return;
        };
        self.factory = Some(factory);
        self.take_listing(&adapters);
    }

    /// Reopens the sources if the GPU to show, of `adapters` as listed anew,
    /// has another LUID than the open one.
    fn take_listing(&mut self, adapters: &[Adapter]) {
        let listed = main_adapter(adapters);
        if is_replaced(self.adapter.as_ref(), listed) {
            self.open(listed.cloned());
        }
    }

    /// A sampler that asks no GPU for anything.
    #[cfg(test)]
    pub(crate) fn without_a_gpu() -> Self {
        Self {
            factory: None,
            adapter: None,
            adapters_failed: false,
            usage: None,
            temperature: None,
            primed: false,
        }
    }

    /// Starts the usage rate over: the next sample only sets a baseline. Used
    /// after a gap in sampling, so that no figure averages the gap.
    pub fn restart(&mut self) {
        self.primed = false;
    }

    pub fn sample(&mut self) -> Reading {
        // SAFETY: a plain COM call.
        self.sample_following(|f| unsafe { f.IsCurrent() }.as_bool(), try_adapters)
    }

    /// [`Sampler::sample`], with the way to ask DXGI whether its list is still
    /// current and the way to list anew, so that a change can be tested.
    fn sample_following(
        &mut self,
        is_current: impl FnOnce(&IDXGIFactory1) -> bool,
        list: impl FnOnce() -> Option<(IDXGIFactory1, Vec<Adapter>)>,
    ) -> Reading {
        self.follow_adapter_changes(is_current, list);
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
        let items = self.usage.as_mut().and_then(UsageCounter::read);
        let first = !self.primed;
        self.primed = true;
        let usage = match items {
            None => Usage::Unavailable,
            Some(_) if first => Usage::Baseline,
            // No instance of the adapter: no process uses it, so it is idle.
            Some(items) => Usage::Percent(adapter_usage(&items, adapter.luid).unwrap_or(0.0)),
        };
        let sensor = self.temperature.as_ref();
        fill(&mut reading, usage, || sensor.and_then(Temperature::read));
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
    fn a_gpu_with_a_new_luid_is_opened_again() {
        let gpu = |low| Adapter {
            name: "NVIDIA RTX".into(),
            luid: Luid { high: 0, low },
            dedicated: 6 << 30,
        };
        assert!(!is_replaced(Some(&gpu(1)), Some(&gpu(1))));
        // After a driver reset: the same card under another id.
        assert!(is_replaced(Some(&gpu(1)), Some(&gpu(2))));
        assert!(is_replaced(Some(&gpu(1)), None));
        assert!(is_replaced(None, Some(&gpu(1))));
        assert!(!is_replaced(None, None));
    }

    #[test]
    fn a_new_listing_opens_the_gpu_under_its_new_luid() {
        // Ids that no adapter of this PC has, so no temperature is opened.
        let card = |low| Adapter {
            name: "made-up card".into(),
            luid: Luid {
                high: u32::MAX,
                low,
            },
            dedicated: 6 << 30,
        };
        // A real factory, for the listing to hand on.
        let listed = |adapters: Vec<Adapter>| {
            let (factory, _) = try_adapters().expect("DXGI opens");
            Some((factory, adapters))
        };
        let mut sampler = Sampler {
            factory: listed(Vec::new()).map(|(factory, _)| factory),
            adapter: Some(card(1)),
            primed: true,
            ..Sampler::without_a_gpu()
        };
        // Nothing changed, as DXGI says of a factory just made: not listed.
        assert_eq!(sampler.sample().name.as_deref(), Some("made-up card"));
        assert_eq!(sampler.adapter, Some(card(1)));

        // Changed, but it cannot be listed: the next sample tries again.
        sampler.sample_following(|_| false, || None);
        assert_eq!(sampler.adapter, Some(card(1)));
        // Listed anew, with the same card under the same id: nothing starts
        // over.
        sampler.sample_following(|_| false, || listed(vec![card(1)]));
        assert!(sampler.usage.is_none());

        // After a driver reset: the counters are opened again, and this
        // sample is only their baseline.
        let reading = sampler.sample_following(|_| false, || listed(vec![card(2)]));
        assert_eq!(sampler.adapter, Some(card(2)));
        assert_eq!(reading.usage, None);
        // A PC without the GPU counters has none to open.
        assert_eq!(sampler.usage.is_some(), UsageCounter::open().is_some());

        // The card is gone.
        let reading = sampler.sample_following(|_| false, || listed(Vec::new()));
        assert_eq!(reading.name, None);
        assert_eq!(sampler.adapter, None);
        assert!(sampler.usage.is_none());
    }

    /// Windows' software renderer is listed by DXGI and is not a GPU to show.
    #[test]
    fn the_software_renderer_is_not_listed() {
        let (factory, listed) = try_adapters().expect("DXGI opens");
        let software = (0..)
            // SAFETY: plain COM calls; the error ends the list.
            .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
            .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
            .find(|desc| desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0)
            .expect("DXGI lists its software renderer");
        assert!(
            listed
                .iter()
                .all(|a| a.luid != Luid::from(software.AdapterLuid)),
            "{listed:?}"
        );
    }

    /// The LUID that DXGI gives is the one the counters name. Run by hand:
    /// `cargo test -p optimizer-ui the_counters_name_the_gpu -- --ignored`.
    #[test]
    #[ignore = "reads the live GPU counters; the main GPU must be in use"]
    fn the_counters_name_the_gpu_that_dxgi_lists() {
        let (_, adapters) = try_adapters().expect("DXGI opens");
        let main = main_adapter(&adapters).expect("this PC has a GPU");
        let mut counter = UsageCounter::open().expect("the GPU Engine counters open");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let items = counter.read().expect("the counters read");
        assert!(
            items
                .iter()
                .any(|(name, _)| parse_instance(name).is_some_and(|e| e.luid == main.luid)),
            "no counter instance names {main:?}; is it awake?"
        );
    }

    #[test]
    fn a_failed_usage_counter_still_reads_the_temperature() {
        let filled = |usage: Usage| {
            let mut reading = Reading::default();
            let mut asked = false;
            fill(&mut reading, usage, || {
                asked = true;
                Some(61.0)
            });
            (reading, asked)
        };

        let (reading, _) = filled(Usage::Unavailable);
        assert!(reading.usage_unavailable);
        assert_eq!((reading.usage, reading.temperature), (None, Some(61.0)));
        // An idle GPU reads 0 and is not asked, so as not to wake it.
        let (reading, asked) = filled(Usage::Percent(0.0));
        assert_eq!((reading.usage, reading.idle), (Some(0), true));
        assert!(!asked);
        let (reading, _) = filled(Usage::Percent(42.4));
        assert_eq!((reading.usage, reading.temperature), (Some(42), Some(61.0)));
        let (reading, asked) = filled(Usage::Baseline);
        assert_eq!(reading, Reading::default());
        assert!(!asked);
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
