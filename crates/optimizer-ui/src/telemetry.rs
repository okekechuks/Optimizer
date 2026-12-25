//! Live CPU / GPU / RAM figures for the home-page strip.
//!
//! Real values only: CPU usage (GetSystemTimes), CPU temperature (`thermal`,
//! GO-052, ADR-040), RAM (GlobalMemoryStatusEx), and GPU usage and
//! temperature (`gpu`, GO-053, GO-054). Sampling is driven by a UI timer that
//! runs only while the window is shown and not minimised. A sample asked for
//! within [`MIN_BETWEEN_SAMPLES`] of the last one reads nothing, so no rate
//! covers a few milliseconds only.
//!
//! A tile is in one of four states (GO-060), and says which:
//! - loading: "Measuring…", until a rate has two samples;
//! - unavailable: N/A with the reason, "No sensor";
//! - error: "Could not read" or "GPU unavailable", for a read that failed;
//! - stale: the last real figure, dimmed and "Last read Ns ago", for up to
//!   [`STALE_FOR`] after a read failed. After that the tile shows the error.
//!
//! After a gap in sampling (the window was hidden or minimised, or the
//! interface was blocked) every rate starts over, so a figure never averages
//! the gap.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use crate::thermal::TempRead;
use crate::{MetricView, SystemStats};
use crate::{gpu, thermal};

const UNAVAILABLE: &str = "N/A";
/// The label under the CPU temperature (owner's choice, ADR-040).
const CPU_TEMP: &str = "CPU temp";
const NO_SENSOR: &str = "No sensor";
const COULD_NOT_READ: &str = "Could not read";
/// Tiles not refreshed for this long start their rates over.
const RESUME_AFTER: Duration = Duration::from_secs(5);
/// A sample asked for sooner than this after the last one shows the same
/// tiles again. At startup the window is shown, and so sampled, right after
/// the first sample. Shorter than the UI timer's interval.
const MIN_BETWEEN_SAMPLES: Duration = Duration::from_secs(1);
/// How long the last real figure is shown, as stale, after a read failed.
const STALE_FOR: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64, // includes idle time
    pub user: u64,
}

/// Busy percentage between two samples, or `None` if no time elapsed.
pub fn cpu_usage_percent(prev: CpuTimes, now: CpuTimes) -> Option<u8> {
    let idle = now.idle.checked_sub(prev.idle)?;
    let total = now
        .kernel
        .checked_sub(prev.kernel)?
        .checked_add(now.user.checked_sub(prev.user)?)?;
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(idle);
    Some(
        ((busy as f64 / total as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8,
    )
}

/// Bytes as gigabytes (1024³), one decimal, e.g. "8.2 GB" (matches Task Manager).
pub fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn filetime_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn read_cpu_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimes {
        idle: filetime_u64(idle),
        kernel: filetime_u64(kernel),
        user: filetime_u64(user),
    })
}

#[derive(Clone, Copy)]
struct Memory {
    total: u64,
    available: u64,
}

fn read_memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

fn usage_metric(value: String, sub: &str, usage: Option<u8>, missing: &str) -> MetricView {
    MetricView {
        value: value.into(),
        sub: sub.into(),
        usage: usage.map_or(-1, i32::from),
        usage_text: match usage {
            Some(pct) => format!("{pct}% usage").into(),
            None => missing.into(),
        },
        stale: false,
    }
}

/// The last real figure of one tile, so that a read that fails for a moment
/// shows as stale, not as a blank or a made-up zero.
#[derive(Default)]
struct Held {
    last: Option<(Instant, MetricView)>,
}

impl Held {
    /// `fresh` when it is a real reading. When it is not: the last real one,
    /// marked stale and saying how old it is, for [`STALE_FOR`]; after that
    /// `fresh`, which says why there is no figure.
    fn show(&mut self, now: Instant, fresh: MetricView, real: bool) -> MetricView {
        if real {
            self.last = Some((now, fresh.clone()));
            return fresh;
        }
        match &self.last {
            Some((at, view)) if now.saturating_duration_since(*at) <= STALE_FOR => {
                let age = now.saturating_duration_since(*at).as_secs();
                let mut view = view.clone();
                view.stale = true;
                view.usage_text = format!("Last read {age}s ago").into();
                view
            }
            _ => fresh,
        }
    }
}

/// What the three tiles remember between samples.
#[derive(Default)]
struct Tiles {
    last_cpu: Option<CpuTimes>,
    last_at: Option<Instant>,
    held: [Held; 3],
    /// What the last sample showed.
    shown: Option<SystemStats>,
}

impl Tiles {
    /// What the last sample showed, when it is too recent for another one
    /// ([`MIN_BETWEEN_SAMPLES`]).
    fn recent(&self, now: Instant) -> Option<SystemStats> {
        let at = self.last_at?;
        if now.saturating_duration_since(at) < MIN_BETWEEN_SAMPLES {
            self.shown.clone()
        } else {
            None
        }
    }

    /// Notes a sample at `now`. True when the tiles were not refreshed for
    /// [`RESUME_AFTER`]: the CPU rate and the held figures start over, and the
    /// caller starts the GPU rate over too.
    fn begin(&mut self, now: Instant) -> bool {
        let resumed = self
            .last_at
            .is_some_and(|at| now.saturating_duration_since(at) > RESUME_AFTER);
        if resumed {
            self.last_cpu = None;
            self.held = Default::default();
        }
        self.last_at = Some(now);
        resumed
    }

    fn stats(
        &mut self,
        now: Instant,
        cpu: Option<CpuTimes>,
        memory: Option<Memory>,
        gpu: &gpu::Reading,
        temp: TempRead,
    ) -> SystemStats {
        // CPU: usage needs two samples; the first call only sets a baseline.
        let usage = match (self.last_cpu, cpu) {
            (Some(prev), Some(cpu)) => cpu_usage_percent(prev, cpu),
            _ => None,
        };
        let missing = if cpu.is_none() {
            COULD_NOT_READ
        } else {
            "Measuring…"
        };
        self.last_cpu = cpu;
        // The CPU tile is real only when both its readings are; a failed
        // temperature read makes it stale like any other failed read.
        let cpu_real = usage.is_some() && matches!(temp, TempRead::Value(_));

        // Either GPU figure makes the tile a real one: a failed usage counter
        // must not hide the temperature that was read (GO-054).
        let gpu_real = gpu.usage.is_some() || gpu.temperature.is_some();

        let stats = SystemStats {
            cpu: self.held[0].show(now, cpu_metric(temp, usage, missing), cpu_real),
            gpu: self.held[1].show(now, gpu_metric(gpu), gpu_real),
            ram: self.held[2].show(now, ram_metric(memory), memory.is_some_and(|m| m.total > 0)),
        };
        self.shown = Some(stats.clone());
        stats
    }
}

pub struct Sampler {
    tiles: Tiles,
    gpu: gpu::Sampler,
    /// `None` when this PC has no thermal zone counter at all.
    temperature: Option<thermal::CpuTemperature>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            tiles: Tiles::default(),
            gpu: gpu::Sampler::new(),
            temperature: thermal::CpuTemperature::open(),
        }
    }

    /// The tiles now; the last ones again if they are only just read.
    pub fn sample(&mut self) -> SystemStats {
        let now = Instant::now();
        match self.tiles.recent(now) {
            Some(shown) => shown,
            None => self.measure(now),
        }
    }

    /// Reads every source, however recently they were read.
    fn measure(&mut self, now: Instant) -> SystemStats {
        if self.tiles.begin(now) {
            self.gpu.restart();
        }
        let reading = self.gpu.sample();
        let temp = self
            .temperature
            .as_mut()
            .map_or(TempRead::NoSensor, thermal::CpuTemperature::read);
        self.tiles
            .stats(now, read_cpu_times(), read_memory(), &reading, temp)
    }
}

/// The CPU tile: the temperature, or why there is none, and the CPU load.
fn cpu_metric(temp: TempRead, usage: Option<u8>, missing: &str) -> MetricView {
    let (value, sub) = match temp {
        TempRead::Value(t) => (format!("{t:.0}°C"), CPU_TEMP),
        TempRead::NoSensor => (UNAVAILABLE.to_owned(), NO_SENSOR),
        TempRead::Failed => (UNAVAILABLE.to_owned(), COULD_NOT_READ),
    };
    usage_metric(value, sub, usage, missing)
}

/// The RAM tile: used memory and its share, or that it could not be read.
fn ram_metric(memory: Option<Memory>) -> MetricView {
    match memory {
        Some(mem) if mem.total > 0 => {
            let used = mem.total.saturating_sub(mem.available);
            let pct = ((used as f64 / mem.total as f64) * 100.0).round() as u8;
            usage_metric(format_gb(used), "Used", Some(pct), "")
        }
        _ => usage_metric(UNAVAILABLE.into(), "Used", None, COULD_NOT_READ),
    }
}

/// The GPU tile: its temperature, or why there is none, and its usage.
pub fn gpu_metric(reading: &gpu::Reading) -> MetricView {
    let missing = if reading.adapter_failed {
        "GPU unavailable"
    } else if reading.name.is_none() {
        "No GPU found"
    } else if reading.usage_unavailable {
        COULD_NOT_READ
    } else {
        "Measuring…"
    };
    // The temperature was asked for: the GPU is busy, or its usage counters
    // failed and cannot tell.
    let asked = reading.usage.is_some() || reading.usage_unavailable;
    let (value, sub) = match (reading.temperature, reading.idle) {
        (Some(t), _) => (format!("{t:.0}°C"), "Temp"),
        // Not asked, so as not to wake a sleeping laptop GPU.
        (None, true) => ("Idle".to_owned(), ""),
        // It was asked for and none came: say why.
        (None, false) if asked && reading.no_temperature_sensor => {
            (UNAVAILABLE.to_owned(), "No sensor")
        }
        (None, false) if asked => (UNAVAILABLE.to_owned(), COULD_NOT_READ),
        (None, false) => (UNAVAILABLE.to_owned(), "Temp"),
    };
    usage_metric(value, sub, reading.usage, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
        CpuTimes { idle, kernel, user }
    }

    #[test]
    fn cpu_usage_from_deltas() {
        let prev = times(1_000, 2_000, 500);
        let now = times(1_075, 2_080, 520);
        // total = 80 + 20 = 100, idle = 75, busy = 25
        assert_eq!(cpu_usage_percent(prev, now), Some(25));
    }

    #[test]
    fn cpu_usage_fully_idle_and_fully_busy() {
        let prev = times(0, 0, 0);
        assert_eq!(cpu_usage_percent(prev, times(100, 100, 0)), Some(0));
        assert_eq!(cpu_usage_percent(prev, times(0, 50, 50)), Some(100));
    }

    #[test]
    fn cpu_usage_needs_elapsed_time() {
        let t = times(10, 20, 30);
        assert_eq!(cpu_usage_percent(t, t), None);
    }

    #[test]
    fn cpu_usage_rejects_counters_going_backwards() {
        assert_eq!(cpu_usage_percent(times(10, 20, 30), times(5, 20, 30)), None);
    }

    /// GO-056: what one sample of the strip costs on this PC. Run by hand:
    /// `cargo test -p optimizer-ui sampling_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures the live system"]
    fn sampling_cost() {
        let started = std::time::Instant::now();
        let mut sampler = Sampler::new();
        let opened = started.elapsed();
        sampler.sample();
        // `measure`, so that every round reads the sources.
        let rounds = 20;
        let mut worst = std::time::Duration::ZERO;
        let cpu_before = process_cpu();
        let wall = std::time::Instant::now();
        for _ in 0..rounds {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let one = std::time::Instant::now();
            let stats = sampler.measure(one);
            worst = worst.max(one.elapsed());
            assert!(stats.cpu.usage >= -1 && stats.cpu.usage <= 100);
        }
        let cpu = process_cpu().saturating_sub(cpu_before);
        let slept = std::time::Duration::from_millis(250) * rounds;
        let busy = wall.elapsed().saturating_sub(slept);
        println!(
            "opening {} ms; per sample {:.1} ms on average, {} ms at worst; \
             CPU time per sample {:.1} ms; last GPU tile: {:?}",
            opened.as_millis(),
            busy.as_secs_f64() * 1000.0 / f64::from(rounds),
            worst.as_millis(),
            cpu.as_secs_f64() * 1000.0 / f64::from(rounds),
            sampler.measure(std::time::Instant::now()).gpu
        );
    }

    /// CPU time this process has used, kernel and user.
    fn process_cpu() -> std::time::Duration {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut a, mut b, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: the pseudo-handle of this process; writes four FILETIMEs.
        let _ =
            unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user) };
        std::time::Duration::from_nanos((filetime_u64(kernel) + filetime_u64(user)) * 100)
    }

    #[test]
    fn the_gpu_tile_shows_only_what_was_read() {
        let mut reading = gpu::Reading::default();
        let tile = gpu_metric(&reading);
        assert_eq!((tile.value.as_str(), tile.usage), ("N/A", -1));
        assert_eq!(tile.usage_text.as_str(), "No GPU found");

        reading.name = Some("GPU".into());
        assert_eq!(gpu_metric(&reading).usage_text.as_str(), "Measuring…");
        reading.usage = Some(0);
        reading.idle = true;
        let tile = gpu_metric(&reading);
        assert_eq!((tile.value.as_str(), tile.usage), ("Idle", 0));
        reading.usage = Some(42);
        reading.idle = false;
        reading.temperature = Some(61.4);
        let tile = gpu_metric(&reading);
        assert_eq!(tile.value.as_str(), "61°C");
        assert_eq!(tile.usage_text.as_str(), "42% usage");
        // A driver without a temperature: no number is made up.
        reading.temperature = None;
        assert_eq!(gpu_metric(&reading).value.as_str(), "N/A");
    }

    fn named_gpu() -> gpu::Reading {
        gpu::Reading {
            name: Some("GPU".into()),
            ..gpu::Reading::default()
        }
    }

    #[test]
    fn the_gpu_tile_says_why_it_has_no_reading() {
        let failed = gpu::Reading {
            adapter_failed: true,
            ..gpu::Reading::default()
        };
        assert_eq!(gpu_metric(&failed).usage_text.as_str(), "GPU unavailable");

        let mut unreadable = gpu::Reading {
            usage_unavailable: true,
            ..named_gpu()
        };
        let tile = gpu_metric(&unreadable);
        assert_eq!(tile.usage_text.as_str(), COULD_NOT_READ);
        assert_eq!(tile.sub.as_str(), COULD_NOT_READ);
        unreadable.no_temperature_sensor = true;
        assert_eq!(gpu_metric(&unreadable).sub.as_str(), "No sensor");
    }

    #[test]
    fn a_failed_usage_counter_does_not_hide_the_gpu_temperature() {
        let mut tiles = Tiles::default();
        let t0 = Instant::now();
        let good = gpu::Reading {
            usage: Some(42),
            temperature: Some(61.0),
            ..named_gpu()
        };
        tiles.stats(t0, None, None, &good, NO_SENSOR_READ);

        let no_usage = gpu::Reading {
            usage_unavailable: true,
            temperature: Some(63.0),
            ..named_gpu()
        };
        let later = t0 + Duration::from_secs(2);
        let tile = tiles
            .stats(later, None, None, &no_usage, NO_SENSOR_READ)
            .gpu;
        assert!(!tile.stale);
        assert_eq!((tile.value.as_str(), tile.usage), ("63°C", -1));
        assert_eq!(tile.usage_text.as_str(), COULD_NOT_READ);
    }

    #[test]
    fn a_sample_a_few_milliseconds_after_the_last_reads_nothing() {
        let mut tiles = Tiles::default();
        let gpu = named_gpu();
        let t0 = Instant::now();
        assert!(tiles.recent(t0).is_none());

        tiles.begin(t0);
        let first = tiles.stats(t0, Some(times(0, 0, 0)), None, &gpu, TEMP);
        // The window is shown right after the startup sample: the same tiles,
        // and the baseline of the rates stays where it was.
        let again = tiles.recent(t0 + Duration::from_millis(50));
        assert_eq!(again, Some(first));
        // The timer's next tick reads again.
        assert!(tiles.recent(t0 + Duration::from_secs(2)).is_none());
    }

    #[test]
    fn a_gpu_with_no_sensor_is_not_a_failed_read() {
        let mut reading = gpu::Reading {
            usage: Some(42),
            ..named_gpu()
        };
        let tile = gpu_metric(&reading);
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("N/A", COULD_NOT_READ)
        );
        reading.no_temperature_sensor = true;
        let tile = gpu_metric(&reading);
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("N/A", "No sensor")
        );
        assert_eq!(tile.usage, 42);
    }

    #[test]
    fn the_ram_tile_says_when_it_could_not_be_read() {
        let gb = 1024 * 1024 * 1024;
        let tile = ram_metric(Some(Memory {
            total: 16 * gb,
            available: 4 * gb,
        }));
        assert_eq!((tile.value.as_str(), tile.usage), ("12.0 GB", 75));

        for failed in [
            None,
            Some(Memory {
                total: 0,
                available: 0,
            }),
        ] {
            let tile = ram_metric(failed);
            assert_eq!((tile.value.as_str(), tile.usage), ("N/A", -1));
            assert_eq!(tile.usage_text.as_str(), COULD_NOT_READ);
        }
    }

    /// A thermal read that worked, at 40 °C.
    const TEMP: TempRead = TempRead::Value(40.0);
    /// This PC has no thermal zone counter.
    const NO_SENSOR_READ: TempRead = TempRead::NoSensor;

    #[test]
    fn the_cpu_tile_measures_then_reads_then_says_it_could_not() {
        let mut tiles = Tiles::default();
        let gpu = named_gpu();
        let t0 = Instant::now();
        let second = Duration::from_secs(1);

        // The first sample is only a baseline.
        let tile = tiles.stats(t0, Some(times(0, 0, 0)), None, &gpu, TEMP).cpu;
        assert_eq!(tile.usage_text.as_str(), "Measuring…");
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("40°C", "CPU temp")
        );

        let tile = tiles
            .stats(t0 + second, Some(times(75, 80, 20)), None, &gpu, TEMP)
            .cpu;
        assert_eq!((tile.usage, tile.stale), (25, false));

        // The CPU read fails: the last figure shows, dimmed, with its age.
        let tile = tiles.stats(t0 + 3 * second, None, None, &gpu, TEMP).cpu;
        assert!(tile.stale);
        assert_eq!(tile.usage, 25);
        assert_eq!(tile.value.as_str(), "40°C");
        assert_eq!(tile.usage_text.as_str(), "Last read 2s ago");

        // It keeps failing: after STALE_FOR the tile says so instead.
        let tile = tiles.stats(t0 + 9 * second, None, None, &gpu, TEMP).cpu;
        assert!(!tile.stale);
        assert_eq!(tile.usage, -1);
        assert_eq!(tile.usage_text.as_str(), COULD_NOT_READ);
    }

    #[test]
    fn a_failed_temperature_read_makes_the_cpu_tile_stale_too() {
        let mut tiles = Tiles::default();
        let gpu = named_gpu();
        let t0 = Instant::now();
        let second = Duration::from_secs(1);

        tiles.stats(t0, Some(times(0, 0, 0)), None, &gpu, TEMP);
        tiles.stats(t0 + second, Some(times(75, 80, 20)), None, &gpu, TEMP);
        // The CPU load reads fine, but the thermal zone does not.
        let tile = tiles
            .stats(
                t0 + 2 * second,
                Some(times(150, 160, 40)),
                None,
                &gpu,
                TempRead::Failed,
            )
            .cpu;
        assert!(tile.stale);
        assert_eq!(tile.value.as_str(), "40°C");
    }

    #[test]
    fn the_cpu_temperature_is_shown_or_says_why() {
        let tile = cpu_metric(TempRead::Value(61.4), Some(12), "Measuring…");
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("61°C", "CPU temp")
        );
        assert_eq!((tile.usage, tile.usage_text.as_str()), (12, "12% usage"));

        let tile = cpu_metric(NO_SENSOR_READ, None, "Measuring…");
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("N/A", "No sensor")
        );

        let tile = cpu_metric(TempRead::Failed, Some(12), "Measuring…");
        assert_eq!(
            (tile.value.as_str(), tile.sub.as_str()),
            ("N/A", COULD_NOT_READ)
        );
        assert_eq!(tile.usage, 12);
    }

    #[test]
    fn a_failed_read_shows_the_last_real_figure_as_stale_then_the_error() {
        let mut held = Held::default();
        let t0 = Instant::now();
        let real = usage_metric("40°C".into(), "Temp", Some(40), "");
        let failed = usage_metric("N/A".into(), "Temp", None, COULD_NOT_READ);

        // Nothing real yet: the error shows as it is.
        let shown = held.show(t0, failed.clone(), false);
        assert!(!shown.stale);
        assert_eq!(shown.usage_text.as_str(), COULD_NOT_READ);

        assert!(!held.show(t0, real, true).stale);
        let shown = held.show(t0 + Duration::from_secs(3), failed.clone(), false);
        assert!(shown.stale);
        assert_eq!(shown.value.as_str(), "40°C");
        assert_eq!(shown.usage_text.as_str(), "Last read 3s ago");

        let shown = held.show(t0 + STALE_FOR + Duration::from_secs(1), failed, false);
        assert!(!shown.stale);
        assert_eq!(shown.usage_text.as_str(), COULD_NOT_READ);
    }

    #[test]
    fn a_gap_in_sampling_starts_the_rates_over() {
        let mut tiles = Tiles::default();
        let gpu = named_gpu();
        let t0 = Instant::now();
        let second = Duration::from_secs(1);

        assert!(!tiles.begin(t0));
        tiles.stats(t0, Some(times(0, 0, 0)), None, &gpu, NO_SENSOR_READ);
        assert!(!tiles.begin(t0 + second));
        let tile = tiles
            .stats(
                t0 + second,
                Some(times(75, 80, 20)),
                None,
                &gpu,
                NO_SENSOR_READ,
            )
            .cpu;
        assert_eq!(tile.usage, 25);

        // Quick refreshes inside the limit change nothing.
        assert!(!tiles.begin(t0 + 4 * second));
        assert!(tiles.last_cpu.is_some());

        // The window was hidden for a minute. The old baseline is dropped, so
        // the first figure after it is not an average over the gap, and the
        // held figure from before it is not shown as if it were recent.
        assert!(tiles.begin(t0 + 64 * second));
        assert!(tiles.last_cpu.is_none());
        let tile = tiles
            .stats(
                t0 + 64 * second,
                Some(times(900, 950, 60)),
                None,
                &gpu,
                NO_SENSOR_READ,
            )
            .cpu;
        assert_eq!(tile.usage_text.as_str(), "Measuring…");
        let tile = tiles
            .stats(t0 + 65 * second, None, None, &gpu, NO_SENSOR_READ)
            .cpu;
        assert!(!tile.stale);
        assert_eq!(tile.usage_text.as_str(), COULD_NOT_READ);
    }

    #[test]
    fn formats_gigabytes() {
        assert_eq!(
            format_gb(8 * 1024 * 1024 * 1024 + 200 * 1024 * 1024),
            "8.2 GB"
        );
        assert_eq!(format_gb(0), "0.0 GB");
    }
}
