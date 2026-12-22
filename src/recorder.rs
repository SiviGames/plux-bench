//! The recording loop: takes a snapshot every interval on its own thread,
//! streams the CSV and writes the report at the end. The window and the
//! command line both use it.

use crate::accounting::{Accountant, RawSnapshot};
use crate::lang::Lang;
use crate::matcher::AppSpec;
use crate::model::{AppRecord, Capabilities, Mark, Recording, Sample, SystemInfo};
use crate::{csv, report};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Reads the counters. Implemented by the Windows collector and by test fakes.
pub trait Source {
    fn snapshot(&mut self) -> Result<RawSnapshot, String>;
    fn capabilities(&self) -> Capabilities;
    fn system_info(&self) -> SystemInfo;
}

/// Local date and time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub utc_offset_minutes: i32,
}

impl LocalTime {
    /// `2026-01-31 18:05:00 +02:00`
    pub fn display(&self) -> String {
        let o = self.utc_offset_minutes;
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}{:02}:{:02}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            if o < 0 { '-' } else { '+' },
            o.abs() / 60,
            o.abs() % 60
        )
    }

    /// `2026-01-31_18-05-00`, safe for file names.
    pub fn stamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub apps: Vec<AppSpec>,
    pub interval: Duration,
    pub out_dir: PathBuf,
    /// Where the files go if `out_dir` fails at the end: a full disk, a
    /// removed USB stick.
    pub spare_dir: PathBuf,
    pub lang: Lang,
    pub started: LocalTime,
    /// Process id of plux-bench itself.
    pub own_pid: u32,
}

/// What is shown while recording.
pub struct Live<'a> {
    pub sample: &'a Sample,
    pub apps: &'a [AppRecord],
}

#[derive(Debug)]
pub struct Output {
    pub html: PathBuf,
    pub csv: PathBuf,
    pub recording: Recording,
    /// Problems that did not stop the recording.
    pub warnings: Vec<String>,
}

enum Command {
    Mark(Mark),
    Stop,
}

/// A running recording.
pub struct Recorder {
    commands: Sender<Command>,
    origin: Instant,
    capabilities: Capabilities,
    thread: JoinHandle<Result<Output, String>>,
}

impl Recorder {
    /// Starts recording. Returns after the first snapshot has been taken, so
    /// an unavailable counter source or folder is reported right here.
    /// `on_sample` is called on the recording thread after every sample.
    pub fn start<S, F, C>(config: Config, open_source: F, on_sample: C) -> Result<Recorder, String>
    where
        S: Source,
        F: FnOnce() -> Result<S, String> + Send + 'static,
        C: FnMut(&Live) + Send + 'static,
    {
        let (commands, inbox) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let mut session = match open_source().and_then(|s| Session::open(config, s)) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.clone()));
                        return Err(e);
                    }
                };
                let _ = ready_tx.send(Ok((session.origin, session.source.capabilities())));
                session.run(&inbox, on_sample);
                session.finish()
            })
            .map_err(|e| e.to_string())?;
        match ready.recv() {
            Ok(Ok((origin, capabilities))) => Ok(Recorder {
                commands,
                origin,
                capabilities,
                thread,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the recording thread stopped unexpectedly".into()),
        }
    }

    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// Seconds since the start. Take it at the key press, before asking for
    /// the label, so that typing does not move the mark.
    pub fn elapsed(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }

    pub fn mark(&self, t: f64, label: impl Into<String>) {
        let _ = self.commands.send(Command::Mark(Mark {
            t,
            label: label.into(),
        }));
    }

    /// Stops and writes the report.
    pub fn stop(self) -> Result<Output, String> {
        let _ = self.commands.send(Command::Stop);
        self.thread
            .join()
            .unwrap_or_else(|_| Err("the recording thread crashed".into()))
    }
}

struct Session<S> {
    config: Config,
    source: S,
    accountant: Accountant,
    origin: Instant,
    csv_path: PathBuf,
    csv: Option<File>,
    samples: Vec<Sample>,
    marks: Vec<Mark>,
    warnings: Vec<String>,
}

/// After a pause this long (a sleeping computer) the interval is dropped
/// instead of being averaged into one misleading sample.
const LONGEST_GAP: f64 = 10.0;

impl<S: Source> Session<S> {
    fn open(config: Config, mut source: S) -> Result<Self, String> {
        std::fs::create_dir_all(&config.out_dir)
            .map_err(|e| format!("{}: {e}", config.out_dir.display()))?;
        let (csv_path, mut csv) = create_new(&config.out_dir, &config.started.stamp())?;
        csv.write_all(csv::header().as_bytes())
            .map_err(|e| format!("{}: {e}", csv_path.display()))?;

        let mut accountant = Accountant::new(config.apps.clone(), config.own_pid);
        let first = match source.snapshot() {
            Ok(s) => s,
            Err(e) => {
                drop(csv);
                let _ = std::fs::remove_file(&csv_path);
                return Err(e);
            }
        };
        let origin = Instant::now();
        accountant.rebase(&first);
        Ok(Session {
            config,
            source,
            accountant,
            origin,
            csv_path,
            csv: Some(csv),
            samples: Vec::new(),
            marks: Vec::new(),
            warnings: Vec::new(),
        })
    }

    fn run(&mut self, inbox: &mpsc::Receiver<Command>, mut on_sample: impl FnMut(&Live)) {
        let interval = self.config.interval;
        let mut next = self.origin + interval;
        loop {
            match inbox.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Command::Mark(m)) => {
                    self.write_csv(&csv::mark_row(&m));
                    self.marks.push(m);
                    continue;
                }
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    // The unfinished interval is kept only if it is long
                    // enough to be measured properly.
                    let last = next - interval;
                    let part = Instant::now().saturating_duration_since(last);
                    let enough = (interval / 2).min(Duration::from_millis(500));
                    if part >= enough || self.samples.is_empty() {
                        self.sample(&mut on_sample);
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.sample(&mut on_sample);
            next += interval;
            let now = Instant::now();
            if next < now {
                next = now + interval;
            }
        }
    }

    fn sample(&mut self, on_sample: &mut impl FnMut(&Live)) {
        let raw = match self.source.snapshot() {
            Ok(r) => r,
            Err(e) => return self.warn(e),
        };
        let longest = LONGEST_GAP.max(self.config.interval.as_secs_f64() * 5.0);
        if self
            .accountant
            .last_time()
            .is_some_and(|t| raw.time - t > longest)
        {
            self.accountant.rebase(&raw);
            return;
        }
        if let Some(s) = self.accountant.step(&raw) {
            self.write_csv(&csv::sample_rows(&s, self.accountant.apps()));
            on_sample(&Live {
                sample: &s,
                apps: self.accountant.apps(),
            });
            self.samples.push(s);
        }
    }

    fn write_csv(&mut self, text: &str) {
        let Some(f) = &mut self.csv else { return };
        if let Err(e) = f.write_all(text.as_bytes()) {
            self.csv = None;
            self.warn(format!("{}: {e}", self.csv_path.display()));
        }
    }

    fn warn(&mut self, text: String) {
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }

    fn finish(self) -> Result<Output, String> {
        if self.samples.is_empty() {
            drop(self.csv);
            let _ = std::fs::remove_file(&self.csv_path);
            let why = self.warnings.into_iter().next();
            return Err(why.unwrap_or_else(|| "the recording was too short".into()));
        }
        let mut marks = self.marks;
        marks.sort_by(|a, b| a.t.total_cmp(&b.t));
        let recording = Recording {
            started: self.config.started.display(),
            interval: self.config.interval.as_secs_f64(),
            system: self.source.system_info(),
            caps: self.source.capabilities(),
            apps: self.accountant.into_apps(),
            samples: self.samples,
            marks,
            simulated: false,
        };
        let (lang, spare, mut warnings) = (self.config.lang, self.config.spare_dir, self.warnings);
        let mut save = |path: &Path, text: &str| match write_whole(path, text) {
            Ok(()) => Ok(path.to_path_buf()),
            Err(e) => {
                let e = format!("{}: {e}", path.display());
                let other = spare.join(path.file_name().unwrap_or_default());
                let saved =
                    std::fs::create_dir_all(&spare).and_then(|()| write_whole(&other, text));
                if saved.is_err() {
                    return Err(e);
                }
                let instead = lang.pick("saved here instead", "тому збережено тут");
                warnings.push(format!("{e}\n{instead}: {}", other.display()));
                Ok(other)
            }
        };
        let csv_is_whole = self.csv.is_some() && self.csv_path.exists();
        drop(self.csv);
        let csv = if csv_is_whole {
            Ok(self.csv_path.clone())
        } else {
            save(&self.csv_path, &csv::whole(&recording))
        };
        let html = save(
            &self.csv_path.with_extension("html"),
            &report::render(&recording, lang),
        );
        match (html, csv) {
            (Ok(html), csv) => {
                let csv = csv.unwrap_or_else(|e| {
                    warnings.push(e);
                    self.csv_path
                });
                Ok(Output {
                    html,
                    csv,
                    recording,
                    warnings,
                })
            }
            (Err(e), Ok(csv)) => Err(format!(
                "{e}\n{}: {}",
                lang.pick("The raw numbers are here", "Сирі цифри тут"),
                csv.display()
            )),
            (Err(e), Err(_)) => Err(e),
        }
    }
}

/// Writes the whole file or leaves nothing, never a half of it.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let part = path.with_extension("part");
    let result = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Creates `plux-bench_<stamp>.csv` without overwriting an existing file.
fn create_new(dir: &Path, stamp: &str) -> Result<(PathBuf, File), String> {
    for n in 1..100 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("_{n}")
        };
        let path = dir.join(format!("plux-bench_{stamp}{suffix}.csv"));
        match File::create_new(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("{}: too many reports", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CpuSource, DiskSource, Metric};
    use crate::spi::RawProc;

    struct Fake {
        start: Instant,
        jump: f64,
        calls: u32,
        fail_at: Option<u32>,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                start: Instant::now(),
                jump: 0.0,
                calls: 0,
                fail_at: None,
            }
        }
    }

    impl Source for Fake {
        fn snapshot(&mut self) -> Result<RawSnapshot, String> {
            self.calls += 1;
            if Some(self.calls) == self.fail_at {
                return Err("no counters".into());
            }
            let gap = if self.calls >= 3 { self.jump } else { 0.0 };
            Ok(RawSnapshot {
                time: self.start.elapsed().as_secs_f64() + gap,
                processors: 1,
                procs: vec![RawProc {
                    pid: 1,
                    created: 1,
                    name: "app.exe".into(),
                    commit: 5,
                    ..Default::default()
                }],
                ..Default::default()
            })
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                elevated: false,
                cpu: CpuSource::Time,
                disk: DiskSource::AllIo,
                app_network: false,
                network_gaps: false,
                gpu: false,
            }
        }
        fn system_info(&self) -> SystemInfo {
            SystemInfo::default()
        }
    }

    fn config(test: &str) -> Config {
        let out_dir =
            std::env::temp_dir().join(format!("plux-bench-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out_dir);
        Config {
            apps: vec![AppSpec::parse("app").unwrap()],
            interval: Duration::from_millis(40),
            spare_dir: out_dir.with_extension("spare"),
            out_dir,
            lang: Lang::En,
            started: LocalTime::default(),
            own_pid: 99,
        }
    }

    #[test]
    fn records_marks_and_writes_both_files() {
        let cfg = config("ok");
        let dir = cfg.out_dir.clone();
        let (tx, rx) = mpsc::channel();
        let r = Recorder::start(
            cfg,
            || Ok(Fake::new()),
            move |l| {
                let _ = tx.send(l.sample.t);
            },
        )
        .unwrap();
        rx.recv().unwrap();
        let t = r.elapsed();
        r.mark(t, "voice <b>");
        rx.recv().unwrap();
        rx.recv().unwrap();
        let out = r.stop().unwrap();
        assert!(out.recording.samples.len() >= 3);
        assert_eq!(out.recording.marks[0].label, "voice <b>");
        assert!(out.recording.marks[0].t > 0.0);
        assert_eq!(
            out.recording.samples[0].apps[0].get(Metric::Commit),
            Some(5.0)
        );
        let csv = std::fs::read_to_string(&out.csv).unwrap();
        assert_eq!(
            csv.matches(",program,app,").count(),
            out.recording.samples.len()
        );
        assert_eq!(csv.matches(",mark,voice <b>,").count(), 1);
        let html = std::fs::read_to_string(&out.html).unwrap();
        assert!(html.contains("voice \\u003cb\\u003e"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Windows does not let anybody delete the folder of an open file.
    #[cfg(unix)]
    #[test]
    fn a_lost_folder_does_not_lose_the_recording() {
        let cfg = config("lost");
        let (dir, spare) = (cfg.out_dir.clone(), cfg.spare_dir.clone());
        let (tx, rx) = mpsc::channel();
        let r = Recorder::start(
            cfg,
            || Ok(Fake::new()),
            move |_| {
                let _ = tx.send(());
            },
        )
        .unwrap();
        r.mark(0.01, "first");
        rx.recv().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        rx.recv().unwrap();
        let out = r.stop().unwrap();
        assert!(out.html.starts_with(&spare) && out.csv.starts_with(&spare));
        assert_eq!(out.warnings.len(), 2, "{:?}", out.warnings);
        let csv = std::fs::read_to_string(&out.csv).unwrap();
        let rows = csv.matches(",program,app,").count();
        assert_eq!(rows, out.recording.samples.len());
        assert!(csv.contains(",mark,first,"));
        assert_eq!(std::fs::read_dir(&spare).unwrap().count(), 2);
        std::fs::remove_dir_all(spare).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_no_half_file() {
        let cfg = config("half");
        std::fs::create_dir_all(cfg.out_dir.join("x.html/in")).unwrap();
        assert!(write_whole(&cfg.out_dir.join("x.html"), "text").is_err());
        assert_eq!(std::fs::read_dir(&cfg.out_dir).unwrap().count(), 1);
        std::fs::remove_dir_all(cfg.out_dir).unwrap();
    }

    #[test]
    fn stopping_at_once_still_gives_a_report() {
        let cfg = config("short");
        let dir = cfg.out_dir.clone();
        let r = Recorder::start(cfg, || Ok(Fake::new()), |_| {}).unwrap();
        assert_eq!(r.stop().unwrap().recording.samples.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failure_to_start_is_reported_and_leaves_no_files() {
        let cfg = config("fail");
        let dir = cfg.out_dir.clone();
        let open = || {
            Ok(Fake {
                fail_at: Some(1),
                ..Fake::new()
            })
        };
        let e = Recorder::start(cfg, open, |_| {}).err().unwrap();
        assert_eq!(e, "no counters");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_long_gap_is_skipped_not_averaged() {
        let cfg = config("gap");
        let dir = cfg.out_dir.clone();
        let (tx, rx) = mpsc::channel();
        let open = || {
            Ok(Fake {
                jump: 3600.0,
                ..Fake::new()
            })
        };
        let r = Recorder::start(cfg, open, move |l| {
            let _ = tx.send(l.sample.t);
        })
        .unwrap();
        for _ in 0..3 {
            rx.recv().unwrap();
        }
        let out = r.stop().unwrap();
        assert!(out.recording.samples.iter().all(|s| s.dt < 10.0));
        assert!(out.recording.duration() > 3600.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_reports_are_not_overwritten() {
        let cfg = config("exists");
        std::fs::create_dir_all(&cfg.out_dir).unwrap();
        let (a, _) = create_new(&cfg.out_dir, "x").unwrap();
        let (b, _) = create_new(&cfg.out_dir, "x").unwrap();
        assert_ne!(a, b);
        std::fs::remove_dir_all(cfg.out_dir).unwrap();
    }

    #[test]
    fn local_time_formats() {
        let t = LocalTime {
            year: 2026,
            month: 1,
            day: 2,
            hour: 3,
            minute: 4,
            second: 5,
            utc_offset_minutes: -210,
        };
        assert_eq!(t.display(), "2026-01-02 03:04:05 -03:30");
        assert_eq!(t.stamp(), "2026-01-02_03-04-05");
    }
}
