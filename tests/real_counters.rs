//! Checks the numbers against known loads on a real Windows.
//!
//! The test starts copies of itself that do a known amount of work (one busy
//! thread, 200 MB of memory, 64 MB written to disk, 2 MB sent) and compares
//! the recording with it. The parts that need administrator rights are
//! skipped with a message when there are none.
#![cfg(windows)]

use plux_bench::lang::Lang;
use plux_bench::matcher::AppSpec;
use plux_bench::model::{CpuSource, DiskSource, Metric, Recording};
use plux_bench::recorder::{Config, Recorder};
use plux_bench::stats::{summarize_all, Summary};
use plux_bench::win::{collector::WinSource, util};
use std::hint::black_box;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MB: usize = 1024 * 1024;
const LOAD: &str = "PLUX_BENCH_TEST_LOAD";
const RUN: Duration = Duration::from_secs(9);

/// Not a test: the entry point of the copies.
#[test]
#[ignore = "started by known_loads_are_measured"]
fn load() {
    let Ok(kind) = std::env::var(LOAD) else {
        return;
    };
    let end = Instant::now() + RUN;
    match kind.as_str() {
        "cpu" => {
            let mut x = 1u64;
            while Instant::now() < end {
                for _ in 0..10_000 {
                    x = black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            }
        }
        "memory" => {
            let mut block = vec![0u8; 200 * MB];
            for page in block.chunks_mut(4096) {
                page[0] = 1;
            }
            std::thread::sleep(end - Instant::now());
            black_box(&block);
        }
        "disk" => {
            // Let the recording take its first snapshot before the writing.
            std::thread::sleep(Duration::from_secs(2));
            let path = std::env::temp_dir().join(format!("plux-bench-{}.bin", std::process::id()));
            let mut f = std::fs::File::create(&path).unwrap();
            for i in 0..64u8 {
                f.write_all(&vec![i; MB]).unwrap();
                f.sync_all().unwrap();
            }
            drop(f);
            std::thread::sleep(end - Instant::now());
            std::fs::remove_file(&path).unwrap();
        }
        "network" => {
            std::thread::sleep(Duration::from_secs(2));
            // 192.0.2.1 is reserved for documentation: the packets leave the
            // computer and nobody receives them.
            let udp = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
            for i in 0..2000 {
                udp.send_to(&[0; 1000], "192.0.2.1:9").unwrap();
                if i % 100 == 0 {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            std::thread::sleep(end - Instant::now());
        }
        "parent" => {
            // The child outlives the parent and has an unrelated name.
            let child = std::env::var("PLUX_BENCH_TEST_CHILD").unwrap();
            #[allow(clippy::zombie_processes)] // the orphan is the point
            start(Path::new(&child), "idle");
            std::thread::sleep(Duration::from_secs(5));
        }
        "idle" => std::thread::sleep(RUN),
        other => panic!("{other}"),
    }
}

fn start(exe: &Path, kind: &str) -> Child {
    Command::new(exe)
        .args(["load", "--exact", "--ignored"])
        .env(LOAD, kind)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn copy_of_this_test(dir: &Path, name: &str) -> PathBuf {
    let to = dir.join(format!("{name}.exe"));
    std::fs::copy(std::env::current_exe().unwrap(), &to).unwrap();
    to
}

fn summary(rec: &Recording, app: usize, m: Metric) -> Summary {
    summarize_all(rec.samples.iter(), |s| s.apps.get(app))[m as usize]
        .unwrap_or_else(|| panic!("{}: {m:?} was not measured", rec.apps[app].label))
}

/// Everything the program did during the recording.
fn total(rec: &Recording, app: usize, m: Metric) -> f64 {
    rec.samples
        .iter()
        .map(|s| s.apps[app].get(m).unwrap_or(0.0) * s.dt)
        .sum()
}

#[track_caller]
fn between(what: &str, v: f64, low: f64, high: f64) {
    println!("{what}: {v:.2} (expected {low:.2}..{high:.2})");
    assert!(
        (low..=high).contains(&v),
        "{what}: {v} is not in {low}..{high}"
    );
}

#[test]
fn known_loads_are_measured() {
    let dir = std::env::temp_dir().join(format!("plux-bench-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let kinds = ["cpu", "memory", "disk", "network", "parent"];
    std::env::set_var(
        "PLUX_BENCH_TEST_CHILD",
        copy_of_this_test(&dir, "unrelated-name"),
    );
    let mut children: Vec<Child> = kinds
        .iter()
        .map(|k| start(&copy_of_this_test(&dir, &format!("pbtest-{k}")), k))
        .collect();
    std::thread::sleep(Duration::from_millis(700));

    let config = Config {
        apps: kinds
            .iter()
            .map(|k| AppSpec::parse(&format!("pbtest-{k}")).unwrap())
            .chain([AppSpec::parse("pbtest-not-running").unwrap()])
            .collect(),
        interval: Duration::from_secs(1),
        out_dir: dir.join("out"),
        spare_dir: dir.join("spare"),
        lang: Lang::En,
        started: util::local_time(),
        own_pid: std::process::id(),
    };
    let recorder = Recorder::start(config, WinSource::open, |_| {}).unwrap();
    // A second recording at the same time must not disturb the first one.
    let second = WinSource::open().unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    drop(second);
    std::thread::sleep(Duration::from_millis(6000));
    let out = recorder.stop().unwrap();
    for c in &mut children {
        assert!(c.wait().unwrap().success());
    }
    let rec = &out.recording;
    println!("{:?}\n{:?}\n{:?}", rec.system, rec.caps, rec.apps);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(rec.samples.len(), 7);

    // One busy thread is 100 % / number of logical processors. Both CPU
    // clocks have to agree, which also proves that the cycle counter and the
    // reference clock run at the same rate.
    let one_core = 100.0 / f64::from(rec.system.threads);
    let cpu = summary(rec, 0, Metric::Cpu);
    let cpu_time = summary(rec, 0, Metric::CpuTime);
    between("cpu, cycles", cpu.avg, one_core * 0.8, one_core * 1.05);
    between("cpu, time", cpu_time.avg, one_core * 0.8, one_core * 1.05);
    if rec.caps.cpu == CpuSource::Cycles {
        between("cycles / time", cpu.avg / cpu_time.avg, 0.93, 1.07);
    }

    let mb = MB as f64;
    let memory = summary(rec, 1, Metric::Mem).avg / mb;
    between("private working set, MB", memory, 199.0, 215.0);
    let commit = summary(rec, 1, Metric::Commit).avg / mb;
    between("commit, MB", commit, 199.0, 220.0);

    // Exactly what was written: with cached and other I/O it would be more or
    // less the same here, so the source is checked too. Windows Server does
    // not count disk bytes per process.
    let written = total(rec, 2, Metric::DiskWrite) / mb;
    between("written to disk, MB", written, 64.0, 68.0);
    if !rec.system.os.contains("Server") {
        assert_eq!(rec.caps.disk, DiskSource::Physical);
    }
    assert!(!rec.caps.network_gaps);
    if rec.caps.app_network {
        let counted = |s: &plux_bench::model::Sample| s.apps[3].get(Metric::NetSend).is_some();
        assert!(counted(&rec.samples[5]) || !rec.samples[5].apps[3].is_running());
        let sent = total(rec, 3, Metric::NetSend) / 1e6;
        between("sent, million bytes", sent, 1.98, 2.02);
        between("others sent", total(rec, 0, Metric::NetSend), 0.0, 0.0);
    } else {
        assert!(!rec.caps.elevated, "network is available to administrators");
        println!("no administrator rights: network is not checked");
    }

    let tree = summary(rec, 4, Metric::Processes);
    between("process tree, most processes", tree.max, 2.0, 2.0);
    let last = rec.samples.last().unwrap();
    // The parent has exited, its child is still counted.
    assert_eq!(last.apps[4].get(Metric::Processes), Some(1.0));
    assert!(rec.apps[4]
        .images
        .iter()
        .any(|i| i.name == "unrelated-name.exe"));

    assert!(!last.apps[5].is_running());
    assert_eq!(last.apps[5].get(Metric::Cpu), None);

    let system = |m: Metric| summarize_all(rec.samples.iter(), |s| Some(&s.system))[m as usize];
    let whole = system(Metric::Cpu).unwrap().avg;
    between("whole system cpu", whole, cpu_time.avg * 0.9, 100.0);
    assert!(system(Metric::Mem).unwrap().avg > 200.0 * mb);
    assert!(system(Metric::DiskWrite).is_some());
    assert!(system(Metric::NetSend).is_some());
    let _ = std::fs::remove_dir_all(dir);
}

/// Received bytes need somebody who answers, so this one uses the internet
/// and is only run on request: `cargo test -- --ignored received`.
#[test]
#[ignore = "needs the internet and administrator rights"]
fn received_bytes_are_measured() {
    let mut source = WinSource::open().unwrap();
    use plux_bench::recorder::Source;
    if !source.capabilities().app_network {
        println!("no administrator rights: skipped");
        return;
    }
    source.snapshot().unwrap();
    let mut answer = Vec::new();
    let mut tcp = std::net::TcpStream::connect("example.com:80").unwrap();
    tcp.write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
        .unwrap();
    tcp.read_to_end(&mut answer).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let net = source.snapshot().unwrap().net.unwrap();
    let (received, sent) = net[&std::process::id()];
    println!(
        "answer {} bytes, counted {received} received, {sent} sent",
        answer.len()
    );
    assert_eq!(received, answer.len() as u64);
}
