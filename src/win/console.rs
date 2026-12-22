//! The command line interface.

use super::collector::{running, WinSource};
use super::hotkeys::MarkKey;
use super::{gui, hotkeys, util};
use crate::cli::{self, Command, RecordArgs, WindowArgs};
use crate::lang::Lang;
use crate::matcher::normalize;
use crate::model::{Capabilities, DiskSource, Metric, Recording};
use crate::recorder::{Config, Live, Output, Recorder};
use crate::stats::{summarize_all, SummarySet};
use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Console::{
    FreeConsole, GetConsoleProcessList, GetStdHandle, SetConsoleCtrlHandler, SetConsoleTitleW,
    CTRL_C_EVENT, STD_ERROR_HANDLE,
};

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let system_lang = util::system_language();
    // A failed command must not wait for a click: it may run unattended.
    let wants_window = args.is_empty() || args.iter().any(|a| a == "window");
    let show_errors = wants_window && !errors_are_seen();
    let result = cli::parse(&args, system_lang).and_then(|a| {
        let lang = a.lang.unwrap_or(system_lang);
        match a.command {
            Command::Window(args) => window(args, lang)?,
            Command::Help => say(cli::help(lang)),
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
            if show_errors {
                gui::show_error(&e);
            }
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

fn window(args: WindowArgs, lang: Lang) -> Result<(), String> {
    leave_own_console();
    let result = gui::run(lang, args);
    DONE.store(true, Ordering::Relaxed);
    result
}

/// After a double click older versions of Windows open a console just for
/// this process; the window does not need it. A terminal the program was
/// started from has other processes too and is left alone.
fn leave_own_console() {
    if has_own_console() {
        unsafe { FreeConsole() };
    }
}

fn has_own_console() -> bool {
    let mut pids = [0u32; 2];
    unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) == 1 }
}

/// `false` without a console (a shortcut, a restart as administrator) and
/// with one that disappears together with this process.
fn errors_are_seen() -> bool {
    let errors = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    let missing = errors.is_null() || errors == INVALID_HANDLE_VALUE;
    !missing && !(std::io::stderr().is_terminal() && has_own_console())
}

enum Event {
    /// A line typed in the console.
    Line(String),
    /// The mark hotkey: the moment it was pressed and the label.
    Mark(f64, String),
    Stop,
}

type StopAction = Box<dyn Fn() + Send + Sync>;
static STOP: OnceLock<StopAction> = OnceLock::new();
static DONE: AtomicBool = AtomicBool::new(false);

/// `action` runs on Ctrl+C and when the console is being closed. It has to
/// lead to the end of `main` or at least to `DONE`.
pub fn on_console_stop(action: impl Fn() + Send + Sync + 'static) {
    let _ = STOP.set(Box::new(action));
    unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };
}

unsafe extern "system" fn on_console_event(kind: u32) -> BOOL {
    if kind == CTRL_C_EVENT {
        request_stop();
    } else {
        // The console is being closed, and Windows ends the process as soon
        // as this returns.
        stop_and_wait();
    }
    1
}

fn request_stop() {
    if let Some(stop) = STOP.get() {
        stop();
    }
}

/// Stops the recording and waits for the report, but not longer than Windows
/// lets a program take.
pub fn stop_and_wait() {
    request_stop();
    for _ in 0..100 {
        if DONE.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(45));
    }
}

fn record(args: RecordArgs, lang: Lang) -> Result<(), String> {
    let (tx, events) = mpsc::channel();
    let stop: Sender<Event> = tx.clone();
    on_console_stop(move || {
        let _ = stop.send(Event::Stop);
    });

    let specs = args.apps.clone();
    let out_dir = args.out_dir.unwrap_or_else(util::console_report_dir);
    let config = Config {
        apps: args.apps,
        interval: args.interval,
        spare_dir: util::spare_report_dir(&out_dir),
        out_dir,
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

    let origin = Instant::now() - Duration::from_secs_f64(recorder.elapsed());
    let key_events = tx.clone();
    let marks = Arc::new(AtomicUsize::new(0));
    let mark_key = MarkKey::listen(lang, origin, marks.clone(), move |t, label| {
        let _ = key_events.send(Event::Mark(t, label));
    });
    say(&if mark_key.as_ref().is_some_and(|key| key.works) {
        let what = lang.pick(
            "puts a mark from any window",
            "ставить мітку з будь-якого вікна",
        );
        format!("{} {what}.\n", hotkeys::MARK.name)
    } else {
        format!("{}\n", hotkeys::MARK.unavailable(lang))
    });

    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(Event::Line(line)).is_err() {
                break;
            }
        }
    });

    let deadline = args.duration.map(|d| Instant::now() + d);
    let put_mark = |t: f64, label: &str| {
        marks.fetch_add(1, Ordering::Relaxed);
        recorder.mark(t, label);
        say(&format!("  [{}] {label}\n", clock(t)));
    };
    loop {
        let wait = deadline.map_or(Duration::from_secs(3600), |d| {
            d.saturating_duration_since(Instant::now())
        });
        match events.recv_timeout(wait) {
            Ok(Event::Line(text)) => {
                let label = match text.trim() {
                    "" => default_label(marks.load(Ordering::Relaxed) + 1, lang),
                    t => t.to_string(),
                };
                put_mark(recorder.elapsed(), &label);
            }
            Ok(Event::Mark(t, label)) => put_mark(t, &label),
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if deadline.is_some() => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    // A label that is being typed right now still belongs to the recording.
    if let Some(key) = mark_key {
        key.finish();
    }
    for event in events.try_iter() {
        if let Event::Mark(t, label) = event {
            put_mark(t, &label);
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

pub fn default_label(number: usize, lang: Lang) -> String {
    format!("{} {number}", lang.pick("Mark", "Мітка"))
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
