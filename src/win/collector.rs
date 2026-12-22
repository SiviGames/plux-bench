//! Takes the snapshots: one pass over all counter sources.

use super::net_trace::NetTrace;
use super::perf_counters::PerfCounters;
use super::processes::ProcessList;
use super::sysinfo::{self, Adapter};
use super::util::{filetime_u64, is_elevated};
use crate::accounting::{RawSnapshot, RawSystem};
use crate::model::{Capabilities, CpuSource, SystemInfo};
use crate::recorder::Source;
use crate::spi::RawProc;
use std::ptr::null_mut;
use std::time::Instant;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::Threading::{GetActiveProcessorGroupCount, GetSystemTimes};

pub struct WinSource {
    start: Instant,
    processors: u32,
    /// More than 64 processors, which Windows splits into groups.
    groups: bool,
    use_cycles: bool,
    processes: ProcessList,
    counters: Option<PerfCounters>,
    net: Option<NetTrace>,
    adapters: Vec<Adapter>,
}

impl WinSource {
    pub fn open() -> Result<Self, String> {
        let adapters = sysinfo::adapters();
        let (software, hardware): (Vec<_>, Vec<_>) = adapters.iter().partition(|a| a.software);
        let software_ids = software.iter().map(|a| a.luid).collect();
        Ok(WinSource {
            start: Instant::now(),
            processors: sysinfo::logical_processors(),
            groups: unsafe { GetActiveProcessorGroupCount() } > 1,
            use_cycles: !sysinfo::is_arm(),
            processes: ProcessList::open()?,
            counters: PerfCounters::open(!hardware.is_empty(), software_ids),
            net: NetTrace::open(),
            adapters,
        })
    }
}

/// Names of the running programs, without recording anything.
pub fn running() -> Result<Vec<RawProc>, String> {
    ProcessList::open()?.read()
}

/// The clock in which the scheduler counts the cycles of a process.
fn clock_cycles() -> Option<u64> {
    #[cfg(target_arch = "x86_64")]
    return Some(unsafe { core::arch::x86_64::_rdtsc() });
    #[cfg(not(target_arch = "x86_64"))]
    None
}

impl Source for WinSource {
    fn snapshot(&mut self) -> Result<RawSnapshot, String> {
        if let Some(n) = &self.net {
            n.flush();
        }
        // The process list and both clocks are read next to each other,
        // because everything per second is computed from them.
        let time = self.start.elapsed().as_secs_f64();
        let clock = self.use_cycles.then(clock_cycles).flatten();
        let procs = self.processes.read()?;
        let mut system = RawSystem {
            // `GetSystemTimes` sees only one group.
            cpu: if self.groups {
                idle_process(&procs, time, self.processors)
            } else {
                system_times()
            },
            net: interface_bytes(),
            ..Default::default()
        };
        if let Some((used, commit)) = memory() {
            system.mem_used = Some(used);
            system.commit = Some(commit);
        }
        let (mut gpu_load, mut gpu_memory) = (None, None);
        if let Some(c) = self.counters.as_mut() {
            if c.collect() {
                gpu_load = c.gpu_load();
                gpu_memory = c.gpu_memory();
                (system.vram, system.vram_shared) = c.adapter_memory();
                system.disk = c.disk();
            }
        }
        Ok(RawSnapshot {
            time,
            clock_cycles: clock,
            processors: self.processors,
            procs,
            gpu_load,
            gpu_memory,
            net: self.net.as_mut().and_then(NetTrace::take),
            system,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            elevated: is_elevated(),
            cpu: if self.use_cycles {
                CpuSource::Cycles
            } else {
                CpuSource::Time
            },
            disk: self.processes.disk_source(),
            app_network: self.net.is_some(),
            network_gaps: self.net.as_ref().is_some_and(NetTrace::incomplete),
            gpu: self.counters.as_ref().is_some_and(PerfCounters::has_gpu),
        }
    }

    fn system_info(&self) -> SystemInfo {
        sysinfo::system_info(&self.adapters)
    }
}

/// (idle, total) processor time.
fn system_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    // Kernel time includes the idle time.
    (ok != 0).then(|| {
        (
            filetime_u64(idle),
            filetime_u64(kernel) + filetime_u64(user),
        )
    })
}

/// The same from the process list: the time of process 0 is the idle time of
/// all processors. `time` in seconds.
fn idle_process(procs: &[RawProc], time: f64, processors: u32) -> Option<(u64, u64)> {
    let idle = procs.iter().find(|p| p.pid == 0)?.cpu_time;
    Some((idle, (time * 1e7 * f64::from(processors)) as u64))
}

/// (RAM in use, commit charge) in bytes.
fn memory() -> Option<(f64, f64)> {
    let mut p = PERFORMANCE_INFORMATION::default();
    let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
    if unsafe { K32GetPerformanceInfo(&mut p, size) } == 0 {
        return None;
    }
    let used = p.PhysicalTotal.saturating_sub(p.PhysicalAvailable) * p.PageSize;
    Some((used as f64, (p.CommitTotal * p.PageSize) as f64))
}

/// (received, sent) bytes of the real network cards. Virtual adapters (VPN,
/// Hyper-V) pass their traffic through a real one and would count it twice.
fn interface_bytes() -> Option<(u64, u64)> {
    const HARDWARE: u8 = 1;
    const FILTER: u8 = 2;
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let total = rows
            .iter()
            .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & (HARDWARE | FILTER) == HARDWARE)
            .fold((0u64, 0u64), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(table.cast());
        Some(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Computers with several groups are rare, so the two ways are compared
    /// on a usual one.
    #[test]
    fn both_ways_to_the_idle_time_agree() {
        let mut list = ProcessList::open().unwrap();
        let processors = sysinfo::logical_processors();
        let start = Instant::now();
        let mut read = || {
            let time = start.elapsed().as_secs_f64();
            let times = system_times().unwrap();
            let procs = list.read().unwrap();
            Some((times, idle_process(&procs, time, processors)?))
        };
        let Some(before) = read() else {
            println!("no idle process here (Wine)");
            return;
        };
        std::thread::sleep(std::time::Duration::from_secs(2));
        let after = read().unwrap();
        let busy =
            |a: (u64, u64), b: (u64, u64)| 100.0 - (b.0 - a.0) as f64 / (b.1 - a.1) as f64 * 100.0;
        let (one, other) = (busy(before.0, after.0), busy(before.1, after.1));
        println!("busy: {one:.1} % by GetSystemTimes, {other:.1} % by the idle process");
        if std::env::var_os("GITHUB_ACTIONS").is_some() {
            assert!((one - other).abs() < 5.0, "{one} {other}");
        }
    }
}
