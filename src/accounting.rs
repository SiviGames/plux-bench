//! Turns two consecutive snapshots of raw counters into one [`Sample`].

use crate::matcher::{AppSpec, Owner, ProcId, Tracker};
use crate::model::{AppRecord, ImageCount, Metric, Sample, Values};
use crate::spi::RawProc;
use std::collections::HashMap;

/// Load of one GPU engine caused by one process, already in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuLoad {
    pub pid: u32,
    /// Identifies the engine (adapter + engine number).
    pub engine: u64,
    pub percent: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuMemory {
    pub pid: u32,
    pub dedicated: f64,
    pub shared: f64,
}

/// Machine-wide counters. `None` = not available.
#[derive(Clone, Debug, Default)]
pub struct RawSystem {
    /// (idle, total) processor time, cumulative, any unit.
    pub cpu: Option<(u64, u64)>,
    pub mem_used: Option<f64>,
    pub commit: Option<f64>,
    pub vram: Option<f64>,
    pub vram_shared: Option<f64>,
    /// Bytes per second.
    pub disk: Option<(f64, f64)>,
    /// (received, sent) bytes, cumulative.
    pub net: Option<(u64, u64)>,
}

/// Everything read from Windows at one moment.
#[derive(Clone, Debug, Default)]
pub struct RawSnapshot {
    /// Monotonic seconds.
    pub time: f64,
    /// The processor's reference clock at the same moment, if usable.
    pub clock_cycles: Option<u64>,
    pub processors: u32,
    pub procs: Vec<RawProc>,
    pub gpu_load: Option<Vec<GpuLoad>>,
    pub gpu_memory: Option<Vec<GpuMemory>>,
    /// Bytes (received, sent) per process since the previous snapshot.
    pub net: Option<HashMap<u32, (u64, u64)>>,
    pub system: RawSystem,
}

#[derive(Clone, Copy)]
struct Counters {
    created: u64,
    cpu_time: u64,
    cycles: u64,
    read: u64,
    write: u64,
}

struct Previous {
    time: f64,
    clock_cycles: Option<u64>,
    procs: HashMap<u32, Counters>,
    cpu: Option<(u64, u64)>,
    net: Option<(u64, u64)>,
}

pub struct Accountant {
    tracker: Tracker,
    apps: Vec<AppRecord>,
    prev: Option<Previous>,
    start: f64,
}

/// Running totals of one program within one sample.
#[derive(Clone, Default)]
struct Sum {
    processes: u32,
    cpu_time: u64,
    cycles: u64,
    mem: u64,
    commit: u64,
    read: u64,
    write: u64,
    vram: f64,
    vram_shared: f64,
    net: (u64, u64),
    engines: HashMap<u64, f64>,
}

fn delta(now: Option<(u64, u64)>, before: Option<(u64, u64)>) -> Option<(f64, f64)> {
    let (n, b) = (now?, before?);
    Some((n.0.checked_sub(b.0)? as f64, n.1.checked_sub(b.1)? as f64))
}

/// Task Manager's rule: the load of the busiest engine, not the sum of all.
fn busiest(engines: &HashMap<u64, f64>) -> f64 {
    engines.values().fold(0.0, |a: f64, &b| a.max(b)).min(100.0)
}

impl Accountant {
    pub fn new(specs: Vec<AppSpec>, own_pid: u32) -> Self {
        let apps = specs
            .iter()
            .map(|s| AppRecord {
                label: s.label.clone(),
                images: Vec::new(),
            })
            .collect();
        Accountant {
            tracker: Tracker::new(specs, own_pid),
            apps,
            prev: None,
            start: 0.0,
        }
    }

    /// Programs with the executables seen so far.
    pub fn apps(&self) -> &[AppRecord] {
        &self.apps
    }

    /// Time of the previous snapshot.
    pub fn last_time(&self) -> Option<f64> {
        self.prev.as_ref().map(|p| p.time)
    }

    pub fn into_apps(self) -> Vec<AppRecord> {
        self.apps
    }

    /// Takes a snapshot as the new starting point without producing a sample.
    /// The first one also becomes the zero of the time axis.
    pub fn rebase(&mut self, raw: &RawSnapshot) {
        if self.prev.is_none() {
            self.start = raw.time;
        }
        self.assign(raw);
        self.remember(raw);
    }

    fn assign(&mut self, raw: &RawSnapshot) -> Vec<Owner> {
        let ids: Vec<ProcId> = raw
            .procs
            .iter()
            .map(|p| ProcId {
                pid: p.pid,
                parent: p.parent,
                created: p.created,
                name: &p.name,
            })
            .collect();
        let owners = self.tracker.assign(&ids);

        let mut seen: HashMap<(usize, &str), u32> = HashMap::new();
        for (p, o) in raw.procs.iter().zip(&owners) {
            if let Owner::App(i) = o {
                *seen.entry((*i, p.name.as_str())).or_default() += 1;
            }
        }
        for ((i, name), n) in seen {
            let images = &mut self.apps[i].images;
            match images.iter_mut().find(|x| x.name == name) {
                Some(x) => x.max = x.max.max(n),
                None => images.push(ImageCount {
                    name: name.to_string(),
                    max: n,
                }),
            }
            images.sort_by(|a, b| b.max.cmp(&a.max).then_with(|| a.name.cmp(&b.name)));
        }
        owners
    }

    fn remember(&mut self, raw: &RawSnapshot) {
        self.prev = Some(Previous {
            time: raw.time,
            clock_cycles: raw.clock_cycles,
            procs: raw
                .procs
                .iter()
                .map(|p| {
                    let c = Counters {
                        created: p.created,
                        cpu_time: p.cpu_time,
                        cycles: p.cycles,
                        read: p.read_bytes,
                        write: p.write_bytes,
                    };
                    (p.pid, c)
                })
                .collect(),
            cpu: raw.system.cpu,
            net: raw.system.net,
        });
    }

    /// Computes the sample for the time since the previous snapshot.
    pub fn step(&mut self, raw: &RawSnapshot) -> Option<Sample> {
        let owners = self.assign(raw);
        let prev = self.prev.take()?;
        let dt = raw.time - prev.time;
        if dt <= 0.0 {
            self.prev = Some(prev);
            return None;
        }

        // Slot 0 is plux-bench itself, slot i + 1 is program i.
        let slot = |o: Owner| match o {
            Owner::Own => Some(0),
            Owner::App(i) => Some(i + 1),
            Owner::Other => None,
        };
        let mut sums = vec![Sum::default(); self.apps.len() + 1];
        let mut slot_of: HashMap<u32, usize> = HashMap::new();
        let mut all_cycles = 0u64;
        for (p, &o) in raw.procs.iter().zip(&owners) {
            // A process that was not there before has spent everything it has
            // within this interval.
            let before = prev
                .procs
                .get(&p.pid)
                .filter(|c| c.created == p.created)
                .copied()
                .unwrap_or(Counters {
                    created: p.created,
                    cpu_time: 0,
                    cycles: 0,
                    read: 0,
                    write: 0,
                });
            let cycles = p.cycles.saturating_sub(before.cycles);
            all_cycles = all_cycles.saturating_add(cycles);
            let Some(i) = slot(o) else { continue };
            slot_of.insert(p.pid, i);
            let s = &mut sums[i];
            s.processes += 1;
            s.cpu_time += p.cpu_time.saturating_sub(before.cpu_time);
            s.cycles += cycles;
            s.mem += p.private_working_set;
            s.commit += p.commit;
            s.read += p.read_bytes.saturating_sub(before.read);
            s.write += p.write_bytes.saturating_sub(before.write);
        }

        let mut all_engines: HashMap<u64, f64> = HashMap::new();
        for g in raw.gpu_load.iter().flatten() {
            *all_engines.entry(g.engine).or_default() += g.percent;
            if let Some(&i) = slot_of.get(&g.pid) {
                *sums[i].engines.entry(g.engine).or_default() += g.percent;
            }
        }
        for g in raw.gpu_memory.iter().flatten() {
            if let Some(&i) = slot_of.get(&g.pid) {
                sums[i].vram += g.dedicated;
                sums[i].vram_shared += g.shared;
            }
        }
        for (pid, (recv, sent)) in raw.net.iter().flatten() {
            if let Some(&i) = slot_of.get(pid) {
                sums[i].net.0 += recv;
                sums[i].net.1 += sent;
            }
        }

        // Cycles one busy machine would have spent; unusable if the system
        // does not count cycles at all.
        let cycle_capacity = match (raw.clock_cycles, prev.clock_cycles) {
            (Some(now), Some(before)) if now > before && all_cycles > 0 => {
                Some((now - before) as f64 * raw.processors as f64)
            }
            _ => None,
        };
        let time_capacity = dt * 1e7 * raw.processors.max(1) as f64;

        let to_values = |s: &Sum| {
            let mut v = Values::default();
            v.set(Metric::Processes, Some(s.processes as f64));
            if s.processes == 0 {
                return v;
            }
            let by_time = (s.cpu_time as f64 / time_capacity * 100.0).min(100.0);
            let by_cycles = cycle_capacity.map(|c| (s.cycles as f64 / c * 100.0).min(100.0));
            v.set(Metric::CpuTime, Some(by_time));
            v.set(Metric::Cpu, Some(by_cycles.unwrap_or(by_time)));
            v.set(Metric::Mem, Some(s.mem as f64));
            v.set(Metric::Commit, Some(s.commit as f64));
            v.set(Metric::DiskRead, Some(s.read as f64 / dt));
            v.set(Metric::DiskWrite, Some(s.write as f64 / dt));
            if raw.gpu_load.is_some() {
                v.set(Metric::Gpu, Some(busiest(&s.engines)));
            }
            if raw.gpu_memory.is_some() {
                v.set(Metric::Vram, Some(s.vram));
                v.set(Metric::VramShared, Some(s.vram_shared));
            }
            if raw.net.is_some() {
                v.set(Metric::NetRecv, Some(s.net.0 as f64 / dt));
                v.set(Metric::NetSend, Some(s.net.1 as f64 / dt));
            }
            v
        };

        let mut system = Values::default();
        let sys = &raw.system;
        let cpu = delta(sys.cpu, prev.cpu)
            .filter(|d| d.1 > 0.0)
            .map(|(idle, total)| ((1.0 - idle / total) * 100.0).clamp(0.0, 100.0));
        system.set(Metric::Cpu, cpu);
        system.set(Metric::CpuTime, cpu);
        system.set(Metric::Mem, sys.mem_used);
        system.set(Metric::Commit, sys.commit);
        system.set(
            Metric::Gpu,
            raw.gpu_load.as_ref().map(|_| busiest(&all_engines)),
        );
        system.set(Metric::Vram, sys.vram);
        system.set(Metric::VramShared, sys.vram_shared);
        system.set(Metric::DiskRead, sys.disk.map(|d| d.0));
        system.set(Metric::DiskWrite, sys.disk.map(|d| d.1));
        let net = delta(sys.net, prev.net);
        system.set(Metric::NetRecv, net.map(|d| d.0 / dt));
        system.set(Metric::NetSend, net.map(|d| d.1 / dt));
        let count = raw.procs.iter().filter(|p| p.pid != 0).count();
        system.set(Metric::Processes, Some(count as f64));

        let sample = Sample {
            t: raw.time - self.start,
            dt,
            system,
            own: to_values(&sums[0]),
            apps: sums[1..].iter().map(to_values).collect(),
        };
        self.remember(raw);
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: u32 = 99;

    fn acc(names: &[&str]) -> Accountant {
        let specs = names.iter().map(|n| AppSpec::parse(n).unwrap()).collect();
        Accountant::new(specs, OWN)
    }

    fn proc(pid: u32, parent: u32, name: &str) -> RawProc {
        RawProc {
            pid,
            parent,
            created: pid as u64,
            name: name.into(),
            private_working_set: 100,
            commit: 200,
            ..Default::default()
        }
    }

    fn snap(time: f64, procs: Vec<RawProc>) -> RawSnapshot {
        RawSnapshot {
            time,
            processors: 4,
            procs,
            ..Default::default()
        }
    }

    fn near(a: Option<f64>, b: f64) {
        let a = a.expect("value");
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn sums_the_process_tree_and_computes_rates() {
        let mut a = acc(&["app"]);
        let mut p1 = proc(1, 0, "app.exe");
        let mut p2 = proc(2, 1, "helper.exe");
        p1.cpu_time = 5_000_000;
        a.rebase(&snap(10.0, vec![p1.clone(), p2.clone()]));
        p1.cpu_time += 10_000_000; // one second
        p2.cpu_time += 10_000_000; // one second
        p1.read_bytes = 300;
        p2.write_bytes = 50;
        let s = a.step(&snap(12.0, vec![p1, p2])).unwrap();
        assert_eq!((s.t, s.dt), (2.0, 2.0));
        let v = &s.apps[0];
        // 2 s of work in 2 s on 4 processors.
        near(v.get(Metric::Cpu), 25.0);
        near(v.get(Metric::Mem), 200.0);
        near(v.get(Metric::Commit), 400.0);
        near(v.get(Metric::DiskRead), 150.0);
        near(v.get(Metric::DiskWrite), 25.0);
        near(v.get(Metric::Processes), 2.0);
        assert_eq!(v.get(Metric::Gpu), None);
        assert_eq!(v.get(Metric::NetRecv), None);
    }

    #[test]
    fn cycles_are_preferred_when_the_clock_is_known() {
        let mut a = acc(&["app"]);
        let mut p = proc(1, 0, "app.exe");
        let mut s0 = snap(0.0, vec![p.clone()]);
        s0.clock_cycles = Some(1000);
        a.rebase(&s0);
        // Too short for the time counter to notice, but visible in cycles.
        p.cycles = 40;
        let mut s1 = snap(1.0, vec![p]);
        s1.clock_cycles = Some(2000);
        let s = a.step(&s1).unwrap();
        near(s.apps[0].get(Metric::Cpu), 1.0);
        near(s.apps[0].get(Metric::CpuTime), 0.0);
    }

    #[test]
    fn a_program_that_is_not_running_has_no_values() {
        let mut a = acc(&["app"]);
        a.rebase(&snap(0.0, vec![]));
        let s = a.step(&snap(1.0, vec![proc(5, 0, "other.exe")])).unwrap();
        near(s.apps[0].get(Metric::Processes), 0.0);
        assert_eq!(s.apps[0].get(Metric::Cpu), None);
        assert!(!s.apps[0].is_running());
    }

    #[test]
    fn new_and_reused_processes_start_from_zero() {
        let mut a = acc(&["app"]);
        let mut old = proc(1, 0, "app.exe");
        old.read_bytes = 1_000_000;
        a.rebase(&snap(0.0, vec![old]));
        let mut new = proc(1, 0, "app.exe");
        new.created = 77;
        new.read_bytes = 10;
        let s = a.step(&snap(1.0, vec![new])).unwrap();
        near(s.apps[0].get(Metric::DiskRead), 10.0);
    }

    #[test]
    fn gpu_is_the_busiest_engine_of_the_whole_program() {
        let mut a = acc(&["app"]);
        let procs = vec![
            proc(1, 0, "app.exe"),
            proc(2, 1, "gpu.exe"),
            proc(3, 0, "x"),
        ];
        a.rebase(&snap(0.0, procs.clone()));
        let mut s1 = snap(1.0, procs);
        let load = |pid, engine, percent| GpuLoad {
            pid,
            engine,
            percent,
        };
        s1.gpu_load = Some(vec![
            load(1, 7, 10.0),
            load(2, 7, 15.0),
            load(2, 8, 20.0),
            load(3, 8, 30.0),
        ]);
        s1.gpu_memory = Some(vec![
            GpuMemory {
                pid: 1,
                dedicated: 5.0,
                shared: 1.0,
            },
            GpuMemory {
                pid: 2,
                dedicated: 6.0,
                shared: 1.0,
            },
        ]);
        let s = a.step(&s1).unwrap();
        near(s.apps[0].get(Metric::Gpu), 25.0);
        near(s.system.get(Metric::Gpu), 50.0);
        near(s.apps[0].get(Metric::Vram), 11.0);
        near(s.apps[0].get(Metric::VramShared), 2.0);
    }

    #[test]
    fn network_and_system_totals() {
        let mut a = acc(&["app"]);
        let procs = vec![proc(0, 0, ""), proc(1, 0, "app.exe"), proc(OWN, 0, "me")];
        let mut s0 = snap(0.0, procs.clone());
        s0.system.cpu = Some((100, 200));
        s0.system.net = Some((1000, 1000));
        a.rebase(&s0);
        let mut s1 = snap(2.0, procs);
        s1.system.cpu = Some((130, 300));
        s1.system.net = Some((5000, 1400));
        s1.net = Some(HashMap::from([(1, (400, 200)), (55, (9, 9))]));
        let s = a.step(&s1).unwrap();
        near(s.system.get(Metric::Cpu), 70.0);
        near(s.system.get(Metric::NetRecv), 2000.0);
        near(s.system.get(Metric::NetSend), 200.0);
        near(s.system.get(Metric::Processes), 2.0);
        near(s.apps[0].get(Metric::NetRecv), 200.0);
        near(s.apps[0].get(Metric::NetSend), 100.0);
        near(s.own.get(Metric::NetSend), 0.0);
        near(s.own.get(Metric::Processes), 1.0);
    }

    #[test]
    fn counters_going_backwards_do_not_produce_garbage() {
        let mut a = acc(&["app"]);
        let mut p = proc(1, 0, "app.exe");
        p.cpu_time = 100;
        let mut s0 = snap(0.0, vec![p.clone()]);
        s0.system.net = Some((1000, 1000));
        s0.clock_cycles = Some(50);
        a.rebase(&s0);
        p.cpu_time = 10;
        let mut s1 = snap(1.0, vec![p]);
        s1.system.net = Some((10, 10));
        s1.clock_cycles = Some(5);
        let s = a.step(&s1).unwrap();
        near(s.apps[0].get(Metric::Cpu), 0.0);
        assert_eq!(s.system.get(Metric::NetRecv), None);
    }

    #[test]
    fn executables_are_listed_with_their_largest_count() {
        let mut a = acc(&["app"]);
        a.rebase(&snap(0.0, vec![proc(1, 0, "app.exe"), proc(2, 1, "w.exe")]));
        a.step(&snap(
            1.0,
            vec![
                proc(1, 0, "app.exe"),
                proc(3, 1, "w.exe"),
                proc(4, 1, "w.exe"),
            ],
        ));
        a.step(&snap(2.0, vec![proc(1, 0, "app.exe")]));
        let got: Vec<_> = a.apps()[0]
            .images
            .iter()
            .map(|i| (i.name.as_str(), i.max))
            .collect();
        assert_eq!(got, [("w.exe", 2), ("app.exe", 1)]);
    }
}
