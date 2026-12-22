//! Command line parsing.

use crate::lang::Lang;
use crate::matcher::AppSpec;
use crate::model::MAX_APPS;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Command {
    /// Open the window (also without any arguments) with these programs
    /// already selected.
    Window(WindowArgs),
    Record(RecordArgs),
    List,
    Help,
    Version,
}

#[derive(Debug, Default, PartialEq)]
pub struct WindowArgs {
    /// Names to select, one for each program.
    pub programs: Vec<String>,
    pub out_dir: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct RecordArgs {
    pub apps: Vec<AppSpec>,
    pub interval: Duration,
    /// Stop by itself after this time.
    pub duration: Option<Duration>,
    pub out_dir: Option<PathBuf>,
    /// Open the report in the browser when done.
    pub open: bool,
}

#[derive(Debug, PartialEq)]
pub struct Args {
    pub command: Command,
    pub lang: Option<Lang>,
}

pub fn help(lang: Lang) -> &'static str {
    lang.pick(
        "plux-bench - records what Task Manager shows and makes a report.

Usage:
  plux-bench                              open the window
  plux-bench window [--out <folder>] <program>...
                                          open it with these programs selected
  plux-bench record <program>... [options]
                                          record until Ctrl+C, then write the report
  plux-bench list                         show the names of running programs

Programs:
  discord                 Discord.exe with everything it has started
  \"disc*\"                 any name that starts with \"disc\"
  \"Chat=discord,slack\"    several names counted together as \"Chat\"

Options for record:
  -d, --duration <time>   stop by itself: 90, 90s, 10m, 1h
  -i, --interval <sec>    seconds between samples, 1 to 60 (default 1)
  -o, --out <folder>      where to put the files (default: current folder;
                          Documents\\plux-bench if that is the Windows folder)
      --no-open           do not open the report in the browser
      --lang <en|uk>      language (default: that of Windows)

While recording:
  type a text and press Enter   put a mark with this text on the graphs
  Ctrl+Shift+F10                put a mark from any window
  Ctrl+C                        stop and write the report

Run as administrator to also get the network of every program.
",
        "plux-bench - записує те, що показує Диспетчер завдань, і робить звіт.

Використання:
  plux-bench                              відкрити вікно
  plux-bench window [--out <тека>] <програма>...
                                          відкрити з уже вибраними програмами
  plux-bench record <програма>... [параметри]
                                          записувати до Ctrl+C, потім зробити звіт
  plux-bench list                         показати назви запущених програм

Програми:
  discord                 Discord.exe разом з усім, що він запустив
  \"disc*\"                 будь-яка назва, що починається з \"disc\"
  \"Чат=discord,slack\"     кілька назв, порахованих разом як \"Чат\"

Параметри для record:
  -d, --duration <час>    зупинитися самостійно: 90, 90s, 10m, 1h
  -i, --interval <сек>    секунд між замірами, від 1 до 60 (типово 1)
  -o, --out <тека>        куди покласти файли (типово: поточна тека;
                          Документи\\plux-bench, якщо це тека Windows)
      --no-open           не відкривати звіт у браузері
      --lang <en|uk>      мова (типово: мова Windows)

Під час запису:
  напиши текст і натисни Enter  поставити на графіках мітку з цим текстом
  Ctrl+Shift+F10                поставити мітку з будь-якого вікна
  Ctrl+C                        зупинити й зробити звіт

Запусти від імені адміністратора, щоб мати також мережу кожної програми.
",
    )
}

/// Parses the arguments (without the program name). The error text is ready
/// to be shown.
pub fn parse(args: &[String], system_lang: Lang) -> Result<Args, String> {
    // The language decides how the errors read, so it is looked up first.
    let mut lang = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            // No options from here on, only names.
            break;
        }
        let value = if a == "--lang" {
            it.next().map(String::as_str)
        } else if let Some(v) = a.strip_prefix("--lang=") {
            Some(v)
        } else {
            rest.push(a.as_str());
            continue;
        };
        lang = Some(value.and_then(Lang::parse).ok_or("--lang: en | uk")?);
    }
    let l = lang.unwrap_or(system_lang);
    let names: Vec<&str> = it.map(String::as_str).collect();
    let command = parse_command(&rest, &names, l)?;
    Ok(Args { command, lang })
}

/// `names` are the arguments after `--`.
fn parse_command(args: &[&str], names: &[&str], l: Lang) -> Result<Command, String> {
    if args.iter().any(|a| matches!(*a, "-h" | "--help" | "/?")) {
        return Ok(Command::Help);
    }
    match args {
        [] => Ok(Command::Window(WindowArgs::default())),
        ["help"] => Ok(Command::Help),
        ["-V" | "--version" | "version"] => Ok(Command::Version),
        ["list"] => Ok(Command::List),
        ["window", rest @ ..] => parse_window(rest, names, l).map(Command::Window),
        ["record", rest @ ..] => parse_record(rest, names, l).map(Command::Record),
        [other, ..] => Err(format!(
            "{}: {other}\n{}",
            l.pick("Unknown command", "Невідома команда"),
            l.pick(
                "Example: plux-bench record discord",
                "Приклад: plux-bench record discord"
            )
        )),
    }
}

/// The window separates programs with commas, so it takes one name for each.
fn parse_window(args: &[&str], more: &[&str], l: Lang) -> Result<WindowArgs, String> {
    let (out_dir, args) = match args {
        ["-o" | "--out", dir, rest @ ..] => (Some(PathBuf::from(dir)), rest),
        _ => (None, args),
    };
    if let Some(option) = args.iter().find(|a| a.starts_with('-')) {
        return Err(unknown_option(option, l));
    }
    let mut names: Vec<String> = Vec::new();
    for &arg in args.iter().chain(more) {
        let spec = AppSpec::parse(arg).ok_or_else(|| bad_name(arg, l))?;
        if arg.contains(',') {
            return Err(format!(
                "\"{arg}\": {} plux-bench record \"{arg}\"",
                l.pick(
                    "the window takes one name per program; to count several names together use",
                    "у вікні одна програма - одна назва; щоб рахувати кілька назв разом:"
                )
            ));
        }
        let same = |n: &String| AppSpec::parse(n).is_some_and(|s| s.patterns == spec.patterns);
        if !names.iter().any(same) {
            names.push(arg.to_string());
        }
    }
    if names.len() > MAX_APPS {
        return Err(too_many(l));
    }
    Ok(WindowArgs {
        programs: names,
        out_dir,
    })
}

fn unknown_option(name: &str, l: Lang) -> String {
    format!("{}: {name}", l.pick("Unknown option", "Невідомий параметр"))
}

fn bad_name(name: &str, l: Lang) -> String {
    format!("{}: \"{name}\"", l.pick("Bad name", "Хибна назва"))
}

fn too_many(l: Lang) -> String {
    format!(
        "{} {MAX_APPS}",
        l.pick("Too many programs, at most", "Забагато програм, найбільше")
    )
}

fn parse_record(args: &[&str], names: &[&str], l: Lang) -> Result<RecordArgs, String> {
    let mut out = RecordArgs {
        apps: Vec::new(),
        interval: Duration::from_secs(1),
        duration: None,
        out_dir: None,
        open: true,
    };
    let mut programs = Vec::new();
    let mut it = args.iter();
    while let Some(&arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (arg, None),
        };
        let mut value = || {
            inline.or_else(|| it.next().copied()).ok_or_else(|| {
                format!(
                    "{name}: {}",
                    l.pick("a value is missing", "бракує значення")
                )
            })
        };
        let bad = |v: &str| format!("{name}: {} \"{v}\"", l.pick("bad value", "хибне значення"));
        match name {
            "-d" | "--duration" => {
                let v = value()?;
                out.duration = Some(parse_time(v).ok_or_else(|| bad(v))?);
            }
            "-i" | "--interval" => {
                let v = value()?;
                out.interval = parse_time(v)
                    .filter(|d| (1..=60).contains(&d.as_secs()))
                    .ok_or_else(|| bad(v))?;
            }
            "-o" | "--out" => out.out_dir = Some(PathBuf::from(value()?)),
            "--no-open" => out.open = false,
            _ if name.starts_with('-') => {
                return Err(unknown_option(name, l));
            }
            _ => programs.push(arg),
        }
    }
    for arg in programs.into_iter().chain(names.iter().copied()) {
        let spec = AppSpec::parse(arg).ok_or_else(|| bad_name(arg, l))?;
        spec.add_to(&mut out.apps);
    }
    if out.apps.is_empty() {
        return Err(l
            .pick(
                "Name at least one program, for example: plux-bench record discord",
                "Вкажи хоча б одну програму, наприклад: plux-bench record discord",
            )
            .into());
    }
    if out.apps.len() > MAX_APPS {
        return Err(too_many(l));
    }
    Ok(out)
}

/// `90`, `90s`, `10m`, `1h`
fn parse_time(s: &str) -> Option<Duration> {
    let (digits, unit) = match s.char_indices().last()? {
        (i, 's') => (&s[..i], 1),
        (i, 'm') => (&s[..i], 60),
        (i, 'h') => (&s[..i], 3600),
        _ => (s, 1),
    };
    let n: u64 = digits.parse().ok()?;
    let secs = n.checked_mul(unit)?;
    (1..=7 * 24 * 3600)
        .contains(&secs)
        .then(|| Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Args, String> {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        parse(&args, Lang::En)
    }

    fn record(line: &str) -> RecordArgs {
        match run(line).unwrap().command {
            Command::Record(r) => r,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plain_commands() {
        assert_eq!(
            run("").unwrap().command,
            Command::Window(WindowArgs::default())
        );
        assert_eq!(run("list").unwrap().command, Command::List);
        assert_eq!(run("--version").unwrap().command, Command::Version);
        assert_eq!(run("record --help").unwrap().command, Command::Help);
        assert_eq!(run("--lang uk list").unwrap().lang, Some(Lang::Uk));
        assert!(run("recrod x").is_err());
        assert!(run("--lang fr").is_err());
        assert!(run("--lang").is_err());
    }

    #[test]
    fn window_with_selected_programs() {
        let window = |line: &str| match run(line).unwrap().command {
            Command::Window(w) => w.programs,
            other => panic!("{other:?}"),
        };
        assert!(window("window").is_empty());
        assert_eq!(
            window("--lang uk window discord disc*"),
            ["discord", "disc*"]
        );
        // The label makes no second program out of the same name.
        assert_eq!(window("window a a Chat=a A.exe b"), ["a", "b"]);
        assert_eq!(
            window("window a -- -x --lang --help"),
            ["a", "-x", "--lang", "--help"]
        );
        match run(r"window --out D:\x -- a").unwrap().command {
            Command::Window(w) => assert_eq!(w.out_dir, Some(r"D:\x".into())),
            other => panic!("{other:?}"),
        }
        for bad in [
            "window --no-open",
            "window -- *",
            "window *",
            "window Chat=a,b",
            "window 1 2 3 4 5 6 7 8 9",
        ] {
            assert!(run(bad).is_err(), "{bad}");
        }
        assert_eq!(run("window --help").unwrap().command, Command::Help);
    }

    #[test]
    fn record_options() {
        let r = record("record plux discord");
        assert_eq!(r.apps.len(), 2);
        assert_eq!(r.interval, Duration::from_secs(1));
        assert!(r.duration.is_none() && r.open && r.out_dir.is_none());

        let r = record("record -d 10m --interval=2 -o out --no-open Chat=a,b a a");
        assert_eq!(r.duration, Some(Duration::from_secs(600)));
        assert_eq!(r.interval, Duration::from_secs(2));
        assert_eq!(r.out_dir, Some(PathBuf::from("out")));
        assert!(!r.open);
        assert_eq!(r.apps.len(), 2);
        assert_eq!(r.apps[0].label, "Chat");

        assert_eq!(record("record a -- -d").apps[1].label, "-d");
    }

    #[test]
    fn record_mistakes_are_reported() {
        for bad in [
            "record",
            "record x -d",
            "record x -d 0",
            "record x -d ten",
            "record x -d 99999999999999999999h",
            "record x -i 61",
            "record x --what",
            "record *",
            "record 1 2 3 4 5 6 7 8 9",
        ] {
            assert!(run(bad).is_err(), "{bad}");
        }
        let args: Vec<String> = ["record".into()].into();
        assert!(parse(&args, Lang::Uk).unwrap_err().starts_with("Вкажи"));
    }
}
