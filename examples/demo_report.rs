//! Writes a report with generated numbers, to work on its looks without Windows:
//! `cargo run --example demo_report -- demo.html [en|uk]`

use plux_bench::lang::Lang;
use plux_bench::model::*;

/// A small deterministic pseudo-random generator: the demo is always the same.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / f64::from(u32::MAX)
    }
}

const MB: f64 = 1024.0 * 1024.0;

fn values(n: &mut Noise, size: f64, busy: f64) -> Values {
    let mut wave = |base: f64| base * (0.7 + 0.6 * n.next());
    let cpu = wave(size * (0.6 + 5.0 * busy));
    let spike = if wave(1.0) > 1.25 { 4.0 } else { 0.1 };
    Values::default()
        .with(Metric::Cpu, cpu)
        .with(Metric::CpuTime, cpu * 0.97)
        .with(
            Metric::Mem,
            (180.0 + 160.0 * size + 90.0 * busy) * MB + wave(2.0 * MB),
        )
        .with(Metric::Commit, (300.0 + 280.0 * size + 120.0 * busy) * MB)
        .with(Metric::Gpu, wave(size * (0.5 + 9.0 * busy)))
        .with(Metric::Vram, (60.0 + 50.0 * size + 140.0 * busy) * MB)
        .with(Metric::VramShared, (20.0 + 5.0 * size) * MB)
        .with(Metric::DiskRead, wave(0.05 * MB) * spike)
        .with(Metric::DiskWrite, wave(0.12 * MB) * spike)
        .with(Metric::NetRecv, wave((0.002 + 0.09 * busy) * MB))
        .with(Metric::NetSend, wave((0.001 + 0.45 * busy * busy) * MB))
        .with(Metric::Processes, (3.0 + 2.0 * size).round())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "demo.html".into());
    let lang = args
        .next()
        .and_then(|l| Lang::parse(&l))
        .unwrap_or(Lang::En);
    let marks = [
        (60.0, "Joined voice"),
        (150.0, "Screen sharing on"),
        (240.0, "Screen sharing off"),
    ];

    let mut n = Noise(2463534242);
    let samples = (1..=300)
        .map(|i| {
            let t = f64::from(i);
            let busy = match t {
                t if t < 60.0 => 0.05,
                t if t < 150.0 => 0.4,
                t if t < 240.0 => 1.0,
                _ => 0.35,
            };
            let mut third = values(&mut n, 0.8, busy * 0.4);
            if t < 40.0 {
                // The third program is started later.
                third = Values::default().with(Metric::Processes, 0.0);
            }
            Sample {
                t,
                dt: 1.0,
                system: values(&mut n, 5.0, busy)
                    .with(Metric::Mem, 9200.0 * MB + n.next() * 60.0 * MB)
                    .with(Metric::Commit, 14100.0 * MB)
                    .with(Metric::Vram, 1100.0 * MB)
                    .with(Metric::Processes, 212.0),
                own: Values::default()
                    .with(Metric::Cpu, 0.08 + 0.05 * n.next())
                    .with(Metric::CpuTime, 0.0)
                    .with(Metric::Mem, 5.2 * MB)
                    .with(Metric::Commit, 7.9 * MB)
                    .with(Metric::Gpu, 0.0)
                    .with(Metric::Vram, 0.0)
                    .with(Metric::DiskRead, 0.0)
                    .with(Metric::DiskWrite, 900.0)
                    .with(Metric::NetRecv, 0.0)
                    .with(Metric::NetSend, 0.0)
                    .with(Metric::Processes, 1.0),
                apps: vec![values(&mut n, 1.0, busy), values(&mut n, 2.1, busy), third],
            }
        })
        .collect();

    let app = |label: &str, images: &[(&str, u32)]| AppRecord {
        label: label.into(),
        images: images
            .iter()
            .map(|(n, max)| ImageCount {
                name: n.to_string(),
                max: *max,
            })
            .collect(),
    };
    let rec = Recording {
        started: "2026-01-31 18:05:00 +02:00".into(),
        interval: 1.0,
        system: SystemInfo {
            os: "Windows 11 Pro 25H2 (build 26200.1)".into(),
            cpu: "Example CPU 8-Core".into(),
            cores: 8,
            threads: 16,
            ram_bytes: 32 << 30,
            gpus: vec![GpuInfo {
                name: "Example GPU".into(),
                vram_bytes: 8 << 30,
                driver: "1.2.3.4".into(),
            }],
        },
        caps: Capabilities {
            elevated: true,
            cpu: CpuSource::Cycles,
            disk: DiskSource::Physical,
            app_network: true,
            network_gaps: false,
            gpu: true,
        },
        apps: vec![
            app("alpha", &[("webview.exe", 4), ("alpha.exe", 1)]),
            app("beta", &[("beta.exe", 7)]),
            app("gamma", &[("gamma.exe", 2), ("gamma-helper.exe", 3)]),
        ],
        samples,
        marks: marks
            .iter()
            .map(|(t, l)| Mark {
                t: *t,
                label: l.to_string(),
            })
            .collect(),
        simulated: true,
    };
    std::fs::write(&path, plux_bench::report::render(&rec, lang)).expect("write the report");
    println!("{path}");
}
