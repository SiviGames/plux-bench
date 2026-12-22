//! CSV with the raw samples: one row per program per sample, one per mark.

use crate::model::{AppRecord, Mark, Metric, Recording, Sample, Values};
use std::fmt::Write;

/// Quotes a field when needed. A leading `=`, `+`, `-` or `@` gets an
/// apostrophe, so that a spreadsheet never runs a label as a formula.
fn field(out: &mut String, s: &str) {
    let guard = s.starts_with(['=', '+', '-', '@', '\t', '\r']);
    if guard || s.contains([',', '"', '\n', '\r']) {
        out.push('"');
        if guard {
            out.push('\'');
        }
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(s);
    }
}

/// Header line. Starts with a byte-order mark so that Excel reads UTF-8.
pub fn header() -> String {
    let mut s = String::from("\u{feff}time_s,interval_s,kind,name");
    for m in Metric::ALL {
        s.push(',');
        s.push_str(m.column());
    }
    s.push_str("\r\n");
    s
}

fn row(out: &mut String, sample: &Sample, kind: &str, name: &str, v: &Values) {
    let _ = write!(out, "{:.3},{:.3},{kind},", sample.t, sample.dt);
    field(out, name);
    for m in Metric::ALL {
        out.push(',');
        if let Some(x) = v.get(m) {
            let _ = match m {
                Metric::Cpu | Metric::CpuTime | Metric::Gpu => write!(out, "{x:.4}"),
                _ => write!(out, "{x:.0}"),
            };
        }
    }
    out.push_str("\r\n");
}

pub fn sample_rows(sample: &Sample, apps: &[AppRecord]) -> String {
    let mut s = String::new();
    row(&mut s, sample, "system", "system", &sample.system);
    for (app, v) in apps.iter().zip(&sample.apps) {
        row(&mut s, sample, "program", &app.label, v);
    }
    row(&mut s, sample, "self", "plux-bench", &sample.own);
    s
}

pub fn mark_row(mark: &Mark) -> String {
    let mut s = format!("{:.3},,mark,", mark.t);
    field(&mut s, &mark.label);
    for _ in Metric::ALL {
        s.push(',');
    }
    s.push_str("\r\n");
    s
}

/// The complete file, for when it could not be written during the recording.
pub fn whole(rec: &Recording) -> String {
    let mut s = header();
    let mut marks = rec.marks.iter().peekable();
    for sample in &rec.samples {
        while let Some(m) = marks.next_if(|m| m.t <= sample.t) {
            s += &mark_row(m);
        }
        s += &sample_rows(sample, &rec.apps);
    }
    s.extend(marks.map(mark_row));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_the_same_number_of_columns() {
        let apps = [AppRecord {
            label: "app".into(),
            images: vec![],
        }];
        let sample = Sample {
            t: 1.0,
            dt: 1.0,
            apps: vec![Values::default()
                .with(Metric::Cpu, 1.23456)
                .with(Metric::Mem, 1048576.0)],
            ..Default::default()
        };
        let text = header()
            + &sample_rows(&sample, &apps)
            + &mark_row(&Mark {
                t: 0.5,
                label: "voice".into(),
            });
        let lines: Vec<&str> = text.trim_end().split("\r\n").collect();
        assert_eq!(lines.len(), 5);
        let n = lines[0].matches(',').count();
        assert!(lines.iter().all(|l| l.matches(',').count() == n));
        assert_eq!(lines[2], "1.000,1.000,program,app,1.2346,,1048576,,,,,,,,,");
        assert_eq!(lines[4], "0.500,,mark,voice,,,,,,,,,,,,");
    }

    #[test]
    fn labels_are_quoted_and_never_formulas() {
        let mut s = String::new();
        field(&mut s, "a,\"b\"");
        assert_eq!(s, "\"a,\"\"b\"\"\"");
        s.clear();
        field(&mut s, "=1+1");
        assert_eq!(s, "\"'=1+1\"");
        s.clear();
        field(&mut s, "зайшов у голос");
        assert_eq!(s, "зайшов у голос");
    }
}
