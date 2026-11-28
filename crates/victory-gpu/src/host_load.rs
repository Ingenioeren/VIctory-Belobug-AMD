//! Low-frequency host-load context for frame stalls (`VICTORY_HOST_LOAD=1`).
//! Sampled with the copy/memory report, never on a draw, fault or submission.
//! Percentages use total machine CPU capacity, not one core. Foreground is
//! only the state at the sample, not a claim about the whole interval.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, GetCurrentProcessId, GetProcessTimes,
    GetSystemTimes,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    kernel: u64,
    user: u64,
    process: u64,
}

impl CpuTimes {
    /// Kernel time includes idle time. Reject resets and empty intervals
    /// instead of manufacturing a load from a failed or stale sample.
    fn load_since(self, before: Self) -> Option<(f64, f64)> {
        let total = self
            .kernel
            .checked_sub(before.kernel)?
            .checked_add(self.user.checked_sub(before.user)?)?;
        let busy = total.checked_sub(self.idle.checked_sub(before.idle)?)?;
        let process = self.process.checked_sub(before.process)?;
        if total == 0 || process > total {
            return None;
        }
        Some((
            100.0 * busy as f64 / total as f64,
            100.0 * process as f64 / total as f64,
        ))
    }
}

fn ticks(t: FILETIME) -> u64 {
    u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)
}

fn sample() -> Option<CpuTimes> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    let (mut created, mut exited, mut process_kernel, mut process_user) = (zero, zero, zero, zero);
    // SAFETY: plain queries with valid output pointers and our process handle.
    // GetSystemTimes only covers one processor group on larger machines;
    // decline those rather than compare a group with whole-process time.
    unsafe {
        let processors = GetActiveProcessorCount(0xffff);
        if processors == 0
            || processors > 64
            || GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0
            || GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut process_kernel,
                &mut process_user,
            ) == 0
        {
            return None;
        }
    }
    Some(CpuTimes {
        idle: ticks(idle),
        kernel: ticks(kernel),
        user: ticks(user),
        process: ticks(process_kernel).checked_add(ticks(process_user))?,
    })
}

pub(crate) fn log() {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("VICTORY_HOST_LOAD").is_some_and(|v| v == "1")) {
        return;
    }
    static BEFORE: Mutex<Option<(Instant, CpuTimes)>> = Mutex::new(None);
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(now) = sample() else {
        *before = None;
        static WARN: std::sync::Once = std::sync::Once::new();
        WARN.call_once(|| {
            tracing::warn!(
                "host load: CPU counters unavailable or more than 64 processors; no load reported"
            )
        });
        return;
    };
    let at = Instant::now();
    let Some((began, previous)) = before.replace((at, now)) else {
        return;
    };
    let Some((busy, process)) = now.load_since(previous) else {
        return;
    };
    let mut pid = 0;
    // SAFETY: a borrowed window handle and a valid output pointer. No
    // process or window names are inspected, and focus is never changed.
    let foreground_now = unsafe {
        let window = GetForegroundWindow();
        if window.is_null() || GetWindowThreadProcessId(window, &mut pid) == 0 {
            None
        } else {
            Some(pid == GetCurrentProcessId())
        }
    };
    tracing::info!(
        "host load (VICTORY_HOST_LOAD): {:.3} s interval, {:.2}% machine CPU busy, {:.2}% our process CPU, \
         {:.2}% other CPU (estimate); foreground now {:?}",
        at.duration_since(began).as_secs_f64(),
        busy,
        process,
        (busy - process).max(0.0),
        foreground_now
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_includes_idle_and_percentages_use_machine_capacity() {
        let before = CpuTimes {
            idle: 100,
            kernel: 200,
            user: 300,
            process: 50,
        };
        let now = CpuTimes {
            idle: 140,
            kernel: 260,
            user: 340,
            process: 75,
        };
        assert_eq!(now.load_since(before), Some((60.0, 25.0)));
        assert!(before.load_since(now).is_none());
        assert!(now.load_since(now).is_none());
        assert!(CpuTimes { idle: 201, ..now }.load_since(before).is_none());
        assert!(
            CpuTimes {
                process: 151,
                ..now
            }
            .load_since(before)
            .is_none()
        );
    }

    #[test]
    fn windows_counters_advance_without_running_a_title() {
        let before = sample().expect("CPU counters on a Windows host with at most 64 processors");
        std::thread::sleep(std::time::Duration::from_millis(100));
        let (busy, process) = sample().unwrap().load_since(before).expect("CPU interval");
        assert!((0.0..=100.0).contains(&busy));
        assert!((0.0..=100.0).contains(&process));
    }
}
