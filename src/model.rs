//! Data shared by the collector, the statistics and the report.

/// One measured quantity. The order defines the CSV column order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Metric {
    /// CPU, percent of the whole machine (100 % = every logical processor busy).
    Cpu,
    /// The same, but from the coarser kernel/user time counters.
    CpuTime,
    /// Private working set in bytes ("Memory" in Task Manager). System: RAM in use.
    Mem,
    /// Commit charge in bytes.
    Commit,
    /// GPU, percent of the busiest engine.
    Gpu,
    /// Dedicated video memory in bytes.
    Vram,
    /// Shared (system RAM) video memory in bytes.
    VramShared,
    /// Disk read, bytes per second.
    DiskRead,
    /// Disk write, bytes per second.
    DiskWrite,
    /// Network received, bytes per second.
    NetRecv,
    /// Network sent, bytes per second.
    NetSend,
    /// Number of processes.
    Processes,
}

pub const METRIC_COUNT: usize = 12;

impl Metric {
    pub const ALL: [Metric; METRIC_COUNT] = [
        Metric::Cpu,
        Metric::CpuTime,
        Metric::Mem,
        Metric::Commit,
        Metric::Gpu,
        Metric::Vram,
        Metric::VramShared,
        Metric::DiskRead,
        Metric::DiskWrite,
        Metric::NetRecv,
        Metric::NetSend,
        Metric::Processes,
    ];

    /// Stable machine name, used as the key in the report data.
    pub fn key(self) -> &'static str {
        match self {
            Metric::Cpu => "cpu",
            Metric::CpuTime => "cpu_time",
            Metric::Mem => "mem",
            Metric::Commit => "commit",
            Metric::Gpu => "gpu",
            Metric::Vram => "vram",
            Metric::VramShared => "vram_shared",
            Metric::DiskRead => "disk_read",
            Metric::DiskWrite => "disk_write",
            Metric::NetRecv => "net_recv",
            Metric::NetSend => "net_send",
            Metric::Processes => "processes",
        }
    }

    /// CSV column header, including the unit.
    pub fn column(self) -> &'static str {
        match self {
            Metric::Cpu => "cpu_pct",
            Metric::CpuTime => "cpu_time_pct",
            Metric::Mem => "memory_bytes",
            Metric::Commit => "commit_bytes",
            Metric::Gpu => "gpu_pct",
            Metric::Vram => "vram_dedicated_bytes",
            Metric::VramShared => "vram_shared_bytes",
            Metric::DiskRead => "disk_read_bytes_per_s",
            Metric::DiskWrite => "disk_write_bytes_per_s",
            Metric::NetRecv => "net_recv_bytes_per_s",
            Metric::NetSend => "net_send_bytes_per_s",
            Metric::Processes => "processes",
        }
    }
}

/// Values of every metric at one moment. `None` means "not measured":
/// the program is not running or the counter is unavailable. It is never
/// silently replaced by zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Values([Option<f64>; METRIC_COUNT]);

impl Values {
    pub fn get(&self, m: Metric) -> Option<f64> {
        self.0[m as usize]
    }

    pub fn set(&mut self, m: Metric, v: Option<f64>) {
        self.0[m as usize] = v.filter(|x| x.is_finite());
    }

    pub fn with(mut self, m: Metric, v: f64) -> Self {
        self.set(m, Some(v));
        self
    }

    pub fn is_running(&self) -> bool {
        self.get(Metric::Processes).is_some_and(|n| n > 0.0)
    }
}

/// One sample. It describes the interval `(t - dt, t]`, in seconds from the
/// start of the recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub t: f64,
    pub dt: f64,
    pub system: Values,
    pub own: Values,
    pub apps: Vec<Values>,
}

/// A labelled moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub t: f64,
    pub label: String,
}

/// Where the per-program disk numbers come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskSource {
    /// Bytes that really went to or came from a disk (Windows 10 1709 and later;
    /// Windows Server does not count them).
    Physical,
    /// Every read/write call of the process: files, cache, pipes, devices.
    AllIo,
}

/// Where the CPU numbers come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuSource {
    Cycles,
    Time,
}

/// Which counters were available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub elevated: bool,
    pub cpu: CpuSource,
    pub disk: DiskSource,
    /// Per-program network (needs administrator rights).
    pub app_network: bool,
    /// Windows has dropped some network events. The samples concerned have no
    /// network per program.
    pub network_gaps: bool,
    pub gpu: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuInfo {
    pub name: String,
    pub vram_bytes: u64,
    pub driver: String,
}

/// Machine description for the footer of the report. Deliberately has no
/// computer name, user name or path, so that a report is safe to share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemInfo {
    pub os: String,
    pub cpu: String,
    pub cores: u32,
    pub threads: u32,
    pub ram_bytes: u64,
    pub gpus: Vec<GpuInfo>,
}

/// An executable that was counted as a part of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCount {
    pub name: String,
    /// The largest number of its processes seen at the same time.
    pub max: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppRecord {
    pub label: String,
    pub images: Vec<ImageCount>,
}

/// A finished recording: everything the report needs.
#[derive(Clone, Debug)]
pub struct Recording {
    /// Local date and time with the UTC offset, e.g. `2026-01-31 18:05:00 +02:00`.
    pub started: String,
    pub interval: f64,
    pub system: SystemInfo,
    pub caps: Capabilities,
    pub apps: Vec<AppRecord>,
    pub samples: Vec<Sample>,
    pub marks: Vec<Mark>,
    /// Set for generated example data; the report then says so prominently.
    pub simulated: bool,
}

impl Recording {
    pub fn duration(&self) -> f64 {
        self.samples.last().map_or(0.0, |s| s.t)
    }
}

/// Most programs per recording: the report palette has eight distinguishable colours.
pub const MAX_APPS: usize = 8;
