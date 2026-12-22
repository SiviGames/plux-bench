//! The command line interface.

use super::collector::{running, WinSource};
use super::util;
use crate::cli::{self, Command, RecordArgs};
use crate::lang::Lang;
use crate::matcher::normalize;
use crate::model::{Capabilities, DiskSource, Metric, Recording};
use crate::recorder::{Config, Live, Output, Recorder};
use crate::stats::{summarize_all, SummarySet};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, SetConsoleTitleW, CTRL_C_EVENT};

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let system_lang = util::system_language();
    let result = cli::parse(&args, system_lang).and_then(|a| {
        let lang = a.lang.unwrap_or(system_lang);
        match a.command {
            Command::Window | Command::Help => say(cli::help(lang)),
            Command::Version => say(concat!("plux-bench ", env!("CARGO_PKG_VERSION"), "\n")),
            Command::List => list(lang)?,
            Command::Record(r) => record(r, lang)?,
        }
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "plux-bench: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Unlike `print!`, does not panic when the output is closed (`... | more`).
fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

fn list(lang: Lang) -> Result<(), String> {
    let mut programs: BTreeMap<String, (String, u32, u64)> = BTreeMap::new();
    for p in running()? {
        if p.pid <= 4 || p.name.is_empty() {
            continue;
        }
        let e = programs
            .entry(normalize(&p.name))
            .or_insert_with(|| (p.name.clone(), 0, 0));
        e.1 += 1;
        e.2 += p.private_working_set;
    }
    let mut text = format!(
        "{:<40} {:>9} {:>10}\n",
        lang.pick("Program", "Програма"),
        lang.pick("Processes", "Процесів"),
        lang.pick("Memory", "Пам'ять"),
    );
    for (name, count, mem) in programs.values() {
        text += &format!("{name:<40} {count:>9} {:>10}\n", megabytes(*mem as f64));
    }
    say(&text);
    Ok(())
}

fn megabytes(bytes: f64) -> String {
    format!("{:.0} MB", bytes / 1024.0 / 1024.0)
}

enum Event {
    /// A line typed in the console.
    Line(String),
    Stop,
}

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();
static DONE: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_console_event(kind: u32) -> BOOL {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(Event::Stop);
    }
    // When the console is being closed, Windows ends the process as soon as
    // this returns, so the report has to be written first.
    if kind != CTRL_C_EVENT {
        for _ in 0..100 {
            if DONE.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(45));
        }
    }
    1
}

fn record(args: RecordArgs, lang: Lang) -> Result<(), String> {
    let (tx, events) = mpsc::channel();
    let _ = EVENTS.set(tx.clone());
    unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };

    let specs = args.apps.clone();
    let config = Config {
        apps: args.apps,
        interval: args.interval,
        out_dir: args.out_dir.unwrap_or_else(util::console_report_dir),
        lang,
        started: util::local_time(),
        own_pid: std::process::id(),
    };
    let mut first = true;
    let recorder = Recorder::start(config, WinSource::open, move |live| {
        if std::mem::take(&mut first) {
            say(&found(live, lang));
        }
        let title = util::wide(status_line(live));
        unsafe { SetConsoleTitleW(title.as_ptr()) };
    })?;

    let names: Vec<&str> = specs.iter().map(|s| s.label.as_str()).collect();
    say(&format!(
        "{}: {}\n{}",
        lang.pick("Recording", "Записую"),
        names.join(", "),
        limits(recorder.capabilities(), lang)
    ));
    say(lang.pick(
        "Type a text and press Enter to put a mark. Press Ctrl+C to stop.\n",
        "Напиши текст і натисни Enter, щоб поставити мітку. Ctrl+C - зупинити.\n",
    ));

    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(Event::Line(line)).is_err() {
                break;
            }
        }
    });

    let deadline = args.duration.map(|d| Instant::now() + d);
    let mut marks = 0;
    loop {
        let wait = deadline.map_or(Duration::from_secs(3600), |d| {
            d.saturating_duration_since(Instant::now())
        });
        match events.recv_timeout(wait) {
            Ok(Event::Line(text)) => {
                marks += 1;
                let label = match text.trim() {
                    "" => format!("{} {marks}", lang.pick("Mark", "Мітка")),
                    t => t.to_string(),
                };
                let t = recorder.elapsed();
                recorder.mark(t, &label);
                say(&format!("  [{}] {label}\n", clock(t)));
            }
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if deadline.is_some() => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    say(lang.pick("\nWriting the report...\n", "\nРоблю звіт...\n"));
    let result = recorder.stop();
    DONE.store(true, Ordering::Relaxed);
    let out = result?;
    say(&results(&out, lang));
    if args.open && !util::open_path(&out.html) {
        say(lang.pick(
            "Could not open the browser; open the file yourself.\n",
            "Не вдалося відкрити браузер; відкрий файл вручну.\n",
        ));
    }
    Ok(())
}

/// Says plainly what cannot be measured this time.
fn limits(caps: Capabilities, lang: Lang) -> String {
    let mut s = String::new();
    if !caps.app_network {
        s += lang.pick(
            "Note: network per program needs administrator rights.\n",
            "Увага: для мережі по програмах потрібні права адміністратора.\n",
        );
    }
    if caps.disk != DiskSource::Physical {
        s += lang.pick(
            "Note: this Windows does not count disk bytes per program; the disk numbers\n\
             will include cached files and pipes.\n",
            "Увага: ця Windows не рахує диск по програмах; у цифрах диска будуть також\n\
             кеш і обмін між процесами.\n",
        );
    }
    if !caps.gpu {
        s += lang.pick(
            "Note: Windows gives no GPU counters on this computer.\n",
            "Увага: на цьому комп'ютері Windows не дає лічильників відеокарти.\n",
        );
    }
    s
}

/// Which executables have been found for every program.
fn found(live: &Live, lang: Lang) -> String {
    let mut s = String::new();
    for app in live.apps {
        let images: Vec<String> = app
            .images
            .iter()
            .map(|i| format!("{} x{}", i.name, i.max))
            .collect();
        let text = if images.is_empty() {
            lang.pick(
                "not running yet, will be counted once it starts",
                "ще не запущено, рахуватиму щойно з'явиться",
            )
            .to_string()
        } else {
            images.join(", ")
        };
        s += &format!("  {}: {text}\n", app.label);
    }
    s
}

pub fn clock(t: f64) -> String {
    let t = t as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}

fn status_line(live: &Live) -> String {
    let mut s = format!("[{}]", clock(live.sample.t));
    for (app, v) in live.apps.iter().zip(&live.sample.apps) {
        s += &match (v.get(Metric::Cpu), v.get(Metric::Mem)) {
            (Some(cpu), Some(mem)) => format!("  {} {cpu:.1}% {}", app.label, megabytes(mem)),
            _ => format!("  {} -", app.label),
        };
    }
    s
}

fn results(out: &Output, lang: Lang) -> String {
    let rec: &Recording = &out.recording;
    let mut s = format!(
        "{:<24} {:>9} {:>9} {:>10} {:>9}\n",
        lang.pick("Average", "Середнє"),
        "CPU",
        lang.pick("CPU max", "CPU макс"),
        lang.pick("Memory", "Пам'ять"),
        "GPU",
    );
    let mut row = |name: &str, set: &SummarySet| {
        let cell = |m: Metric, f: &dyn Fn(crate::stats::Summary) -> String| {
            set[m as usize].map_or("-".to_string(), f)
        };
        s += &format!(
            "{name:<24} {:>9} {:>9} {:>10} {:>9}\n",
            cell(Metric::Cpu, &|x| format!("{:.2}%", x.avg)),
            cell(Metric::Cpu, &|x| format!("{:.2}%", x.max)),
            cell(Metric::Mem, &|x| megabytes(x.avg)),
            cell(Metric::Gpu, &|x| format!("{:.1}%", x.avg)),
        );
    };
    for (i, app) in rec.apps.iter().enumerate() {
        let set = summarize_all(rec.samples.iter(), |s| s.apps.get(i));
        row(&app.label, &set);
    }
    row(
        lang.pick("whole system", "вся система"),
        &summarize_all(rec.samples.iter(), |s| Some(&s.system)),
    );
    row(
        lang.pick("plux-bench itself", "сам plux-bench"),
        &summarize_all(rec.samples.iter(), |s| Some(&s.own)),
    );
    for w in &out.warnings {
        s += &format!("{}: {w}\n", lang.pick("Warning", "Попередження"));
    }
    let full = |p: &std::path::Path| {
        std::path::absolute(p)
            .unwrap_or(p.into())
            .display()
            .to_string()
    };
    s += &format!(
        "\n{}: {}\nCSV: {}\n",
        lang.pick("Report", "Звіт"),
        full(&out.html),
        full(&out.csv)
    );
    s
}
