use crate::SharedHostState;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use versyxdesk_core::desktop::native_proto::HostTelemetryPayload;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::FILETIME;
#[cfg(target_os = "windows")]
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
#[cfg(target_os = "windows")]
use windows::Win32::System::Threading::GetSystemTimes;

/// Initial baseline interval so a newly connected client receives an accurate host CPU reading
/// quickly (~250 ms) instead of waiting a full 2-second sampling window.
const INITIAL_CPU_SAMPLE_WINDOW: Duration = Duration::from_millis(250);

/// Steady-state host CPU/RAM telemetry sampling interval while >= 1 capable client is connected.
const TELEMETRY_SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSample {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

#[inline]
pub fn filetime_to_u64(low: u32, high: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

/// Computes host-wide CPU usage percentage (`0.0..=100.0`, rounded to 0.1%) from two Win32
/// `GetSystemTimes` snapshots.
///
/// On Windows, `kernel` **includes** `idle`, so:
/// - `total = (curr.kernel - prev.kernel) + (curr.user - prev.user)`
/// - `busy  = total - (curr.idle - prev.idle)`
pub fn compute_cpu_percent(prev: CpuSample, curr: CpuSample) -> Option<f32> {
    let idle_delta = curr.idle.saturating_sub(prev.idle);
    let kernel_delta = curr.kernel.saturating_sub(prev.kernel);
    let user_delta = curr.user.saturating_sub(prev.user);
    let total = kernel_delta.saturating_add(user_delta);
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(idle_delta);
    let pct = ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
    let rounded = ((pct * 10.0).round() as f32) / 10.0;
    Some(if rounded == 0.0 { 0.0 } else { rounded })
}

/// Computes `(ram_used_mb, ram_total_mb, ram_percent)` from physical memory byte totals.
pub fn compute_ram_stats(total_bytes: u64, avail_bytes: u64) -> (u64, u64, f32) {
    const MIB: u64 = 1024 * 1024;
    if total_bytes == 0 {
        return (0, 0, 0.0);
    }
    let total_mb = total_bytes / MIB;
    let used_bytes = total_bytes.saturating_sub(avail_bytes);
    let used_mb = (used_bytes / MIB).min(total_mb);
    let pct = ((used_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0);
    let rounded = ((pct * 10.0).round() as f32) / 10.0;
    (used_mb, total_mb, if rounded == 0.0 { 0.0 } else { rounded })
}

#[cfg(target_os = "windows")]
fn read_cpu_sample() -> Option<CpuSample> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok();
    if !ok {
        return None;
    }
    Some(CpuSample {
        idle: filetime_to_u64(idle.dwLowDateTime, idle.dwHighDateTime),
        kernel: filetime_to_u64(kernel.dwLowDateTime, kernel.dwHighDateTime),
        user: filetime_to_u64(user.dwLowDateTime, user.dwHighDateTime),
    })
}

#[cfg(not(target_os = "windows"))]
fn read_cpu_sample() -> Option<CpuSample> {
    None
}

#[cfg(target_os = "windows")]
fn read_ram_stats() -> Option<(u64, u64, f32)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return None;
    }
    Some(compute_ram_stats(
        status.ullTotalPhys,
        status.ullAvailPhys,
    ))
}

#[cfg(not(target_os = "windows"))]
fn read_ram_stats() -> Option<(u64, u64, f32)> {
    None
}

#[allow(clippy::too_many_arguments)]
fn run_telemetry_loop<F, G>(
    allow_telemetry: Arc<AtomicBool>,
    telemetry_listeners: Arc<AtomicU64>,
    telemetry_wake: Arc<(Mutex<()>, Condvar)>,
    telemetry_tx: watch::Sender<Option<HostTelemetryPayload>>,
    shutdown_rx: watch::Receiver<bool>,
    initial_window: Duration,
    sample_interval: Duration,
    mut read_cpu: F,
    mut read_ram: G,
) where
    F: FnMut() -> Option<CpuSample>,
    G: FnMut() -> Option<(u64, u64, f32)>,
{
    let mut prev_cpu: Option<CpuSample> = None;
    let mut last_cpu_percent: Option<f32> = None;

    while !*shutdown_rx.borrow() {
        let should_run = allow_telemetry.load(Ordering::Acquire)
            && telemetry_listeners.load(Ordering::Acquire) > 0;

        if !should_run {
            prev_cpu = None;
            last_cpu_percent = None;
            // Clear stale snapshot so a client reconnecting hours later waits ~250 ms for
            // fresh metrics instead of flashing stale CPU/RAM readings.
            telemetry_tx.send_if_modified(|cur| {
                if cur.is_some() {
                    *cur = None;
                    true
                } else {
                    false
                }
            });
            let (lock, cvar) = &*telemetry_wake;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            drop(cvar.wait_while(guard, |_| {
                !*shutdown_rx.borrow()
                    && (!allow_telemetry.load(Ordering::Acquire)
                        || telemetry_listeners.load(Ordering::Acquire) == 0)
            }));
            continue;
        }

        let wait_dur = if prev_cpu.is_none() {
            prev_cpu = read_cpu();
            initial_window
        } else {
            sample_interval
        };

        {
            let (lock, cvar) = &*telemetry_wake;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            // Use `wait_timeout_while` so multi-client join/leave notifications or spurious OS
            // wakeups never break the sampling cadence early or trigger <15.6 ms zero-delta spikes.
            let _ = cvar.wait_timeout_while(guard, wait_dur, |_| {
                !*shutdown_rx.borrow()
                    && allow_telemetry.load(Ordering::Acquire)
                    && telemetry_listeners.load(Ordering::Acquire) > 0
            });
        }

        if *shutdown_rx.borrow()
            || !allow_telemetry.load(Ordering::Acquire)
            || telemetry_listeners.load(Ordering::Acquire) == 0
        {
            continue;
        }

        let curr_cpu = read_cpu();
        let cpu_percent = match (prev_cpu, curr_cpu) {
            (Some(prev), Some(curr)) => match compute_cpu_percent(prev, curr) {
                Some(pct) => {
                    last_cpu_percent = Some(pct);
                    pct
                }
                None => match last_cpu_percent {
                    // Carry forward the last valid reading if kernel ticks did not advance yet.
                    Some(prev_pct) => prev_pct,
                    None => {
                        if curr_cpu.is_some() {
                            prev_cpu = curr_cpu;
                        }
                        continue;
                    }
                },
            },
            _ => last_cpu_percent.unwrap_or(0.0),
        };
        if curr_cpu.is_some() {
            prev_cpu = curr_cpu;
        }

        let (ram_used_mb, ram_total_mb, ram_percent) = read_ram().unwrap_or((0, 0, 0.0));

        let payload = HostTelemetryPayload {
            cpu_percent,
            ram_used_mb,
            ram_total_mb,
            ram_percent,
        }
        .sanitized();
        telemetry_tx.send_replace(Some(payload));
    }
}

/// Spawns the single shared host CPU/RAM telemetry sampler thread.
///
/// Parks on a `Condvar` (`wait_while`) at strictly 0 wakeups/sec whenever `telemetry_listeners == 0`
/// or `!allow_telemetry`. While >= 1 capable client is connected, samples `GetSystemTimes` +
/// `GlobalMemoryStatusEx` every 2 seconds and publishes sanitized `HostTelemetryPayload` snapshots.
pub fn spawn_host_telemetry_thread(
    shared: Arc<SharedHostState>,
    shutdown_rx: watch::Receiver<bool>,
) {
    let allow_telemetry = shared.allow_telemetry.clone();
    let telemetry_listeners = shared.telemetry_listeners.clone();
    let telemetry_wake = shared.telemetry_wake.clone();
    let telemetry_tx = shared.telemetry_tx.clone();
    let _ = std::thread::Builder::new()
        .name("versyxdesk-host-telemetry".into())
        .spawn(move || {
            run_telemetry_loop(
                allow_telemetry,
                telemetry_listeners,
                telemetry_wake,
                telemetry_tx,
                shutdown_rx,
                INITIAL_CPU_SAMPLE_WINDOW,
                TELEMETRY_SAMPLE_INTERVAL,
                read_cpu_sample,
                read_ram_stats,
            );
        });
}

#[cfg(test)]
mod tests {
    use super::{
        CpuSample, compute_cpu_percent, compute_ram_stats, filetime_to_u64, run_telemetry_loop,
    };
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};
    use tokio::sync::watch;
    use versyxdesk_core::desktop::native_proto::HostTelemetryPayload;

    #[test]
    fn filetime_combines_high_and_low_words() {
        assert_eq!(filetime_to_u64(0x1234_5678, 0x0000_0001), 0x0000_0001_1234_5678);
        assert_eq!(filetime_to_u64(0, 0), 0);
        assert_eq!(filetime_to_u64(u32::MAX, u32::MAX), u64::MAX);
    }

    #[test]
    fn cpu_percent_accounts_for_kernel_including_idle() {
        // 1000 total ticks: 800 kernel (of which 700 is idle) + 200 user => 300 busy => 30.0%
        let prev = CpuSample {
            idle: 1_000,
            kernel: 2_000,
            user: 500,
        };
        let curr = CpuSample {
            idle: 1_700,
            kernel: 2_800,
            user: 700,
        };
        assert_eq!(compute_cpu_percent(prev, curr), Some(30.0));

        // 100% idle (idle_delta == kernel_delta, user_delta == 0) => 0.0%
        let all_idle = CpuSample {
            idle: 2_000,
            kernel: 3_000,
            user: 500,
        };
        assert_eq!(compute_cpu_percent(prev, all_idle), Some(0.0));

        // 100% busy (idle_delta == 0) => 100.0%
        let all_busy = CpuSample {
            idle: 1_000,
            kernel: 2_400,
            user: 1_100,
        };
        assert_eq!(compute_cpu_percent(prev, all_busy), Some(100.0));

        // Zero elapsed ticks => None
        assert_eq!(compute_cpu_percent(prev, prev), None);

        // Counter rollback / idle > total safely saturates to 0.0%
        let weird_idle = CpuSample {
            idle: 5_000,
            kernel: 2_100,
            user: 600,
        };
        assert_eq!(compute_cpu_percent(prev, weird_idle), Some(0.0));
    }

    #[test]
    fn ram_stats_handles_typical_zero_and_overflow_bounds() {
        const GIB: u64 = 1024 * 1024 * 1024;
        // 16 GiB total, 4 GiB available -> 12288 / 16384 MiB (75.0%)
        assert_eq!(compute_ram_stats(16 * GIB, 4 * GIB), (12_288, 16_384, 75.0));

        // Zero total RAM fails cleanly without division by zero
        assert_eq!(compute_ram_stats(0, 0), (0, 0, 0.0));
        assert_eq!(compute_ram_stats(0, 1024), (0, 0, 0.0));

        // Avail > total saturates to 0 used, 0.0%
        assert_eq!(compute_ram_stats(8 * GIB, 12 * GIB), (0, 8_192, 0.0));

        // 0 available => 100.0%
        assert_eq!(compute_ram_stats(8 * GIB, 0), (8_192, 8_192, 100.0));
    }

    #[test]
    fn telemetry_loop_parks_idle_ignores_spurious_wakes_and_clears_stale_on_disconnect() {
        let allow = Arc::new(AtomicBool::new(true));
        let listeners = Arc::new(AtomicU64::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));
        let (tel_tx, tel_rx) = watch::channel::<Option<HostTelemetryPayload>>(None);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let sample_calls = Arc::new(AtomicU64::new(0));
        let sample_calls_bg = sample_calls.clone();
        let allow_bg = allow.clone();
        let listeners_bg = listeners.clone();
        let wake_bg = wake.clone();

        let notify_wake = |w: &Arc<(Mutex<()>, Condvar)>| {
            let (lock, cvar) = &**w;
            let _g = lock.lock().unwrap();
            cvar.notify_all();
        };

        let handle = std::thread::spawn(move || {
            run_telemetry_loop(
                allow_bg,
                listeners_bg,
                wake_bg,
                tel_tx,
                shutdown_rx,
                Duration::from_millis(30),
                Duration::from_millis(180),
                move || {
                    let n = sample_calls_bg.fetch_add(1, Ordering::SeqCst);
                    // First sample (baseline): idle=1000, kernel=2000, user=500
                    // Second sample (+30 ms): +700 idle, +800 kernel, +200 user => 30.0% CPU
                    // Third sample: identical ticks (zero delta) -> must carry forward 30.0%, NOT 0.0%!
                    match n {
                        0 => Some(CpuSample {
                            idle: 1_000,
                            kernel: 2_000,
                            user: 500,
                        }),
                        _ => Some(CpuSample {
                            idle: 1_700,
                            kernel: 2_800,
                            user: 700,
                        }),
                    }
                },
                || Some((8_192, 16_384, 50.0)),
            );
        });

        // 1. With 0 listeners, thread remains parked (0 samples taken, snapshot None).
        std::thread::sleep(Duration::from_millis(45));
        assert_eq!(sample_calls.load(Ordering::SeqCst), 0);
        assert!(tel_rx.borrow().is_none());

        // 2. Client 1 joins -> baseline + initial 30 ms sample -> publishes 30.0% CPU, 50.0% RAM.
        listeners.store(1, Ordering::SeqCst);
        notify_wake(&wake);
        let dl1 = Instant::now() + Duration::from_secs(2);
        while tel_rx.borrow().is_none() {
            assert!(Instant::now() < dl1, "timed out waiting for initial telemetry sample");
            std::thread::sleep(Duration::from_millis(10));
        }
        let first = tel_rx.borrow().unwrap();
        assert_eq!(first.cpu_percent, 30.0);
        assert_eq!(first.ram_used_mb, 8_192);
        let calls_after_first = sample_calls.load(Ordering::SeqCst);

        // 3. Multi-client churn (1 -> 2 -> 1) + spurious notify_all MUST NOT break the 180 ms
        //    cadence early or emit a bogus 0.0% CPU spike!
        listeners.store(2, Ordering::SeqCst);
        notify_wake(&wake);
        std::thread::sleep(Duration::from_millis(25));
        listeners.store(1, Ordering::SeqCst);
        notify_wake(&wake);
        std::thread::sleep(Duration::from_millis(25));
        assert_eq!(
            sample_calls.load(Ordering::SeqCst),
            calls_after_first,
            "multi-client churn must not bypass sampling interval"
        );
        assert_eq!(tel_rx.borrow().unwrap().cpu_percent, 30.0);

        // 4. After steady-state 180 ms elapses with identical CPU ticks (delta == 0), carry
        //    forward 30.0% rather than emitting bogus 0.0%.
        std::thread::sleep(Duration::from_millis(190));
        assert!(sample_calls.load(Ordering::SeqCst) > calls_after_first);
        assert_eq!(tel_rx.borrow().unwrap().cpu_percent, 30.0);

        // 5. Last listener disconnects (1 -> 0) -> clears stale snapshot back to None immediately.
        listeners.store(0, Ordering::SeqCst);
        notify_wake(&wake);
        let dl2 = Instant::now() + Duration::from_secs(2);
        while tel_rx.borrow().is_some() {
            assert!(Instant::now() < dl2, "stale telemetry snapshot must clear when idle");
            std::thread::sleep(Duration::from_millis(10));
        }

        // 6. Clean shutdown wakes parked thread and joins cleanly.
        let _ = shutdown_tx.send(true);
        notify_wake(&wake);
        handle.join().expect("telemetry thread joins cleanly");
    }
}
