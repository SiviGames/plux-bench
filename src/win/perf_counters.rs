//! GPU and disk numbers from the documented performance counters (PDH): the
//! same ones `perfmon` shows and Task Manager's GPU column is based on.

use super::util::{from_wide_ptr, wide};
use crate::accounting::{GpuLoad, GpuMemory};
use crate::gpu::{parse_adapter, parse_instance};
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::*;

const VALID: u32 = PDH_CSTATUS_VALID_DATA;
const NEW: u32 = PDH_CSTATUS_NEW_DATA;
/// Lets a sum of percents exceed 100, so that rounding never hides anything.
const NO_CAP: u32 = 0x8000;

pub struct PerfCounters {
    query: PDH_HQUERY,
    engine: Option<PDH_HCOUNTER>,
    process_dedicated: Option<PDH_HCOUNTER>,
    process_shared: Option<PDH_HCOUNTER>,
    adapter_dedicated: Option<PDH_HCOUNTER>,
    adapter_shared: Option<PDH_HCOUNTER>,
    disk_read: Option<PDH_HCOUNTER>,
    disk_write: Option<PDH_HCOUNTER>,
    /// Software "adapters" that must not count as a GPU.
    software_adapters: Vec<u32>,
    buf: Vec<u64>,
    /// Snapshots so far without any answer about the GPU.
    gpu_silent: u32,
}

impl PerfCounters {
    /// `gpu`: whether there is a real GPU to ask about.
    pub fn open(gpu: bool, software_adapters: Vec<u32>) -> Option<Self> {
        unsafe {
            let mut query: PDH_HQUERY = null_mut();
            if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                return None;
            }
            let add = |path: &str| {
                let mut counter: PDH_HCOUNTER = null_mut();
                let path = wide(path);
                (PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0)
                    .then_some(counter)
            };
            let add_gpu = |path: &str| if gpu { add(path) } else { None };
            Some(PerfCounters {
                query,
                engine: add_gpu(r"\GPU Engine(*)\Utilization Percentage"),
                process_dedicated: add_gpu(r"\GPU Process Memory(*)\Dedicated Usage"),
                process_shared: add_gpu(r"\GPU Process Memory(*)\Shared Usage"),
                adapter_dedicated: add_gpu(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                adapter_shared: add_gpu(r"\GPU Adapter Memory(*)\Shared Usage"),
                disk_read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                disk_write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
                software_adapters,
                buf: vec![0; 32 * 1024],
                gpu_silent: 0,
            })
        }
    }

    /// Whether the GPU counters work. The first reading of a rate is always
    /// empty, so they get a few tries.
    pub fn has_gpu(&self) -> bool {
        self.engine.is_some() && self.gpu_silent < 3
    }

    /// Reads all counters at once; the getters below use these values.
    pub fn collect(&mut self) -> bool {
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    pub fn gpu_load(&mut self) -> Option<Vec<GpuLoad>> {
        let mut out = Vec::new();
        let software = self.software_adapters.clone();
        let ok = self.each(self.engine?, |name, percent| {
            if let Some(i) = parse_instance(name) {
                if percent > 0.0 && !software.contains(&i.adapter) {
                    out.push(GpuLoad {
                        pid: i.pid,
                        engine: i.engine,
                        percent,
                    });
                }
            }
        });
        self.gpu_silent = if ok { 0 } else { self.gpu_silent + 1 };
        ok.then_some(out)
    }

    pub fn gpu_memory(&mut self) -> Option<Vec<GpuMemory>> {
        let mut by_pid: HashMap<u32, GpuMemory> = HashMap::new();
        let software = self.software_adapters.clone();
        let mut add = |name: &str, bytes: f64, shared: bool| {
            let Some(i) = parse_instance(name) else {
                return;
            };
            if software.contains(&i.adapter) {
                return;
            }
            let m = by_pid.entry(i.pid).or_insert(GpuMemory {
                pid: i.pid,
                dedicated: 0.0,
                shared: 0.0,
            });
            if shared {
                m.shared += bytes;
            } else {
                m.dedicated += bytes;
            }
        };
        let ok = self.each(self.process_dedicated?, |n, v| add(n, v, false));
        if let Some(c) = self.process_shared {
            self.each(c, |n, v| add(n, v, true));
        }
        ok.then(|| by_pid.into_values().collect())
    }

    /// Dedicated and shared video memory in use on the whole machine.
    pub fn adapter_memory(&mut self) -> (Option<f64>, Option<f64>) {
        let (dedicated, shared) = (self.adapter_dedicated, self.adapter_shared);
        let software = self.software_adapters.clone();
        let mut total = |c: Option<PDH_HCOUNTER>| {
            let mut sum = 0.0;
            self.each(c?, |name, v| {
                if !parse_adapter(name).is_some_and(|a| software.contains(&a)) {
                    sum += v;
                }
            })
            .then_some(sum)
        };
        (total(dedicated), total(shared))
    }

    /// Bytes per second (read, written) of all physical disks.
    pub fn disk(&self) -> Option<(f64, f64)> {
        let value = |c: Option<PDH_HCOUNTER>| unsafe {
            let mut v = PDH_FMT_COUNTERVALUE::default();
            let status = PdhGetFormattedCounterValue(c?, PDH_FMT_DOUBLE, null_mut(), &mut v);
            (status == 0 && matches!(v.CStatus, VALID | NEW)).then_some(v.Anonymous.doubleValue)
        };
        Some((value(self.disk_read)?, value(self.disk_write)?))
    }

    /// Calls `f` with the name and the value of every instance of a wildcard
    /// counter. `false` if the counter could not be read.
    fn each(&mut self, counter: PDH_HCOUNTER, mut f: impl FnMut(&str, f64)) -> bool {
        for _ in 0..5 {
            let mut bytes = (self.buf.len() * 8) as u32;
            let mut count = 0u32;
            let items: *mut PDH_FMT_COUNTERVALUE_ITEM_W = self.buf.as_mut_ptr().cast();
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    counter,
                    PDH_FMT_DOUBLE | NO_CAP,
                    &mut bytes,
                    &mut count,
                    items,
                )
            };
            // Which of the two it is depends on the version of Windows, and
            // only a call without a buffer returns the right size.
            if matches!(status, PDH_MORE_DATA | PDH_INVALID_ARGUMENT) {
                let (mut need, mut count) = (0u32, 0u32);
                let format = PDH_FMT_DOUBLE | NO_CAP;
                let size = unsafe {
                    PdhGetFormattedCounterArrayW(counter, format, &mut need, &mut count, null_mut())
                };
                if size != PDH_MORE_DATA {
                    return false;
                }
                // Some room for instances that appear in the meantime.
                let want = (need as usize).div_ceil(8) + 1024;
                self.buf.resize(want.max(self.buf.len()), 0);
                continue;
            }
            if status != 0 {
                return false;
            }
            for item in unsafe { std::slice::from_raw_parts(items, count as usize) } {
                if matches!(item.FmtValue.CStatus, VALID | NEW) {
                    unsafe {
                        f(
                            &from_wide_ptr(item.szName),
                            item.FmtValue.Anonymous.doubleValue,
                        )
                    }
                }
            }
            return true;
        }
        false
    }
}

impl Drop for PerfCounters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// There is no GPU in CI, but every wildcard counter is read the same way.
    #[test]
    fn a_small_buffer_grows() {
        let mut c = PerfCounters::open(false, Vec::new()).unwrap();
        let mut counter: PDH_HCOUNTER = null_mut();
        let path = wide(r"\Process(*)\ID Process");
        let status = unsafe { PdhAddEnglishCounterW(c.query, path.as_ptr(), 0, &mut counter) };
        if status != 0 {
            println!("no such counter here (Wine): 0x{status:08X}");
            return;
        }
        c.buf = vec![0; 4];
        assert!(c.collect());
        let mut own = false;
        assert!(c.each(counter, |_, id| own |= id == f64::from(std::process::id())));
        assert!(own);
        assert!(c.buf.len() > 1024);
    }
}
