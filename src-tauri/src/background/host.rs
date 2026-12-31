use crate::store::now;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    ptr::{null, null_mut},
    time::Duration,
};
use sysinfo::System;
use windows_sys::Win32::{
    Foundation::{CloseHandle, SYSTEMTIME},
    System::{Performance::*, Power::*, SystemInformation::GetLocalTime, Threading::*},
    UI::{
        Shell::*,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sample {
    pub at: i64,
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub available: Option<u64>,
    pub memory: Option<u64>,
    pub free: Option<u64>,
    pub ac: Option<bool>,
    pub suppressed: bool,
    pub minute: i64,
    #[serde(skip)]
    pub foreground: String,
    pub power_active: bool,
    pub power_error: bool,
}
impl Sample {
    pub(super) fn exhausted(&self) -> Option<&'static str> {
        if self.available.is_some_and(|v| v < 768 * 1024 * 1024) {
            return Some("Low available memory");
        }
        if self.free.is_some_and(|v| v < 256 * 1024 * 1024) {
            return Some("Local staging disk almost full");
        }
        None
    }
    pub fn pressure(&self) -> Option<&'static str> {
        if let Some(reason) = self.exhausted() {
            return Some(reason);
        }
        if self.cpu.is_some_and(|v| v >= 98.) {
            return Some("CPU is saturated");
        }
        None
    }
    pub fn interference(&self) -> Option<&'static str> {
        if self.at <= 0
            || self.cpu.is_none_or(|v| !v.is_finite() || v < 0.)
            || self.gpu.is_none_or(|v| !v.is_finite() || v < 0.)
            || self.available.is_none()
            || self.memory.is_none_or(|m| m == 0)
        {
            return Some("Missing performance counters");
        }
        if let Some(reason) = self.pressure() {
            return Some(reason);
        }
        if self.cpu.is_some_and(|v| v > 75.) {
            return Some("High competing CPU use");
        }
        if self.gpu.is_some_and(|v| v > 60.) {
            return Some("High competing GPU use");
        }
        if self.available.is_some_and(|v| v < 1536 * 1024 * 1024) {
            return Some("Competing memory use");
        }
        None
    }
}

pub(crate) struct Engines {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}
impl Drop for Engines {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}
impl Engines {
    fn open() -> Option<Self> {
        Self::job(false)
    }
    pub(crate) fn job(memory: bool) -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut sample = Self {
            query,
            counter: null_mut(),
        };
        let name: Vec<_> = (if memory {
            r"\GPU Process Memory(*)\Dedicated Usage"
        } else {
            r"\GPU Engine(*)\Utilization Percentage"
        })
        .encode_utf16()
        .chain([0])
        .collect();
        if unsafe { PdhAddEnglishCounterW(query, name.as_ptr(), 0, &mut sample.counter) } != 0 {
            return None;
        }
        unsafe {
            PdhCollectQueryData(query);
        }
        Some(sample)
    }
    fn read(&self) -> Option<f32> {
        self.for_job(None, false)
    }
    pub(crate) fn for_job(&self, ids: Option<&[u32]>, memory: bool) -> Option<f32> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let mut size = 0u32;
        let mut count = 0u32;
        if unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                null_mut(),
            )
        } != PDH_MORE_DATA
        {
            return None;
        }
        if size == 0 || size > 16 * 1024 * 1024 {
            return None;
        }
        type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
        let mut items = vec![Item::default(); (size as usize).div_ceil(size_of::<Item>()) + 32];
        size = std::mem::size_of_val(items.as_slice()) as u32;
        let start = items.as_ptr() as usize;
        let end = start + size as usize;
        if unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                items.as_mut_ptr(),
            )
        } != 0
        {
            return None;
        }
        let mut engines = HashMap::<String, f64>::new();
        for item in items.get(..count as usize)? {
            if !matches!(
                item.FmtValue.CStatus,
                PDH_CSTATUS_NEW_DATA | PDH_CSTATUS_VALID_DATA
            ) {
                continue;
            }
            let address = item.szName as usize;
            if address < start || address >= end || !address.is_multiple_of(2) {
                continue;
            }
            // The returned names occupy the same PDH-owned output buffer.
            let chars =
                unsafe { std::slice::from_raw_parts(item.szName, ((end - address) / 2).min(2048)) };
            let Some(n) = chars.iter().position(|c| *c == 0) else {
                continue;
            };
            let name = String::from_utf16_lossy(&chars[..n]);
            let Some((prefix, engine)) = name.split_once("_luid_") else {
                continue;
            };
            if let Some(ids) = ids
                && !prefix
                    .strip_prefix("pid_")
                    .and_then(|p| p.parse().ok())
                    .is_some_and(|pid| ids.contains(&pid))
            {
                continue;
            }
            let pct = unsafe { item.FmtValue.Anonymous.doubleValue };
            if pct.is_finite() && pct >= 0. {
                *engines.entry(engine.to_string()).or_default() += pct;
            }
        }
        if memory {
            return (!engines.is_empty()).then(|| engines.values().sum::<f64>() as f32);
        }
        engines
            .into_values()
            .reduce(f64::max)
            .map(|v| v.clamp(0., 100.) as f32)
    }
}
fn foreground() -> String {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    }
    if pid == 0 {
        return String::new();
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return String::new();
    }
    let mut name = [0u16; 32768];
    let mut length = name.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut length) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        return String::new();
    }
    Path::new(&String::from_utf16_lossy(&name[..length as usize]))
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}
pub fn minute() -> i64 {
    let mut time = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut time);
    }
    time.wHour as i64 * 60 + time.wMinute as i64
}
pub struct Monitor {
    system: System,
    engines: Option<Engines>,
}
impl Monitor {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        Self {
            system,
            engines: Engines::open(),
        }
    }
    pub fn read(&mut self, root: &Path, watch: bool) -> Sample {
        self.system.refresh_memory();
        self.system.refresh_cpu_usage();
        let mut battery = SYSTEM_POWER_STATUS::default();
        let ac = if unsafe { GetSystemPowerStatus(&mut battery) } != 0 {
            match battery.ACLineStatus {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            }
        } else {
            None
        };
        let mut status = 0;
        let can_notify = unsafe { SHQueryUserNotificationState(&mut status) } >= 0
            && status == QUNS_ACCEPTS_NOTIFICATIONS;
        let cpu = self.system.global_cpu_usage();
        let total = self.system.total_memory();
        Sample {
            at: now(),
            cpu: (cpu.is_finite() && !self.system.cpus().is_empty()).then_some(cpu),
            gpu: self.engines.as_ref().and_then(Engines::read),
            available: (total > 0).then(|| self.system.available_memory()),
            memory: (total > 0).then_some(total),
            ac,
            suppressed: !can_notify,
            minute: minute(),
            free: crate::storage::free(root).ok(),
            foreground: if watch { foreground() } else { String::new() },
            ..Default::default()
        }
    }
}
pub fn benchmark(root: &Path) -> Sample {
    let mut probe = Monitor::new();
    std::thread::sleep(Duration::from_millis(650));
    probe.read(root, false)
}

// Acquire and release the power request on the same dedicated supervisor
// thread. Never request display, away or manual sleep suppression.
#[derive(Default)]
pub struct Power {
    pub active: bool,
}
impl Power {
    pub fn update(&mut self, value: bool) -> bool {
        if self.active == value {
            return true;
        }
        let flags = if value {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        if unsafe { SetThreadExecutionState(flags) } == 0 {
            return false;
        }
        self.active = value;
        true
    }
}
impl Drop for Power {
    fn drop(&mut self) {
        self.update(false);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_native_load_without_changing_system_policy() {
        let s = benchmark(&std::env::temp_dir());
        eprintln!("Resource probe {}", serde_json::to_string(&s).unwrap());
        assert!(s.cpu.is_some_and(|v| (0.0..=100.1).contains(&v)));
        assert!(s.memory.unwrap() > 0 && s.free.unwrap() > 0);
        assert!((0..1440).contains(&s.minute));
        assert!(s.gpu.is_none_or(|v| (0.0..=100.0).contains(&v)));
        let mut other = s.clone();
        other.gpu = Some(99.0);
        assert!(other.interference().is_some());
        assert!(Sample::default().interference().is_some());
        assert!(!serde_json::to_string(&s).unwrap().contains("foreground"));
    }
}
