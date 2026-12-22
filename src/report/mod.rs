//! The HTML report: one file with the data, the styles and the script inside.
//! It makes no network requests (a Content-Security-Policy enforces that).

use crate::json::{array, number, seconds, string, Object};
use crate::lang::Lang;
use crate::model::{CpuSource, DiskSource, Metric, Recording, Sample, Values};
use crate::stats::{segments, summarize_all, SummarySet};

const TEMPLATE: &str = include_str!("template.html");
const STYLE: &str = include_str!("style.css");
const SCRIPT: &str = include_str!("script.js");

pub fn render(rec: &Recording, lang: Lang) -> String {
    let data = data_json(rec, lang);
    let mut out = String::with_capacity(TEMPLATE.len() + STYLE.len() + SCRIPT.len() + data.len());
    // Each placeholder is replaced exactly once, and the inserted text is
    // never scanned again, so labels cannot act as placeholders.
    let mut rest = TEMPLATE;
    for (mark, text) in [
        ("{{LANG}}", lang.code()),
        ("{{STYLE}}", STYLE),
        ("{{DATA}}", data.as_str()),
        ("{{SCRIPT}}", SCRIPT),
    ] {
        let (before, after) = rest
            .split_once(mark)
            .expect("the template has every placeholder, in this order");
        out.push_str(before);
        out.push_str(text);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The data block of the report.
pub fn data_json(rec: &Recording, lang: Lang) -> String {
    let mut out = String::new();
    let mut o = Object::new(&mut out);
    o.str("version", env!("CARGO_PKG_VERSION"))
        .str("lang", lang.code())
        .str("started", &rec.started)
        .num("interval", rec.interval)
        .bool("simulated", rec.simulated);
    seconds(o.key("duration"), rec.duration());

    let mut s = Object::new(o.key("system"));
    s.str("os", &rec.system.os)
        .str("cpu", &rec.system.cpu)
        .num("cores", f64::from(rec.system.cores))
        .num("threads", f64::from(rec.system.threads));
    // Written in full: rounding would show 31.9 GB as 32.0 GB and the like.
    s.key("ram").push_str(&rec.system.ram_bytes.to_string());
    array(s.key("gpus"), &rec.system.gpus, |o, g| {
        let mut g_obj = Object::new(o);
        g_obj.str("name", &g.name).str("driver", &g.driver);
        g_obj.key("vram").push_str(&g.vram_bytes.to_string());
        g_obj.end();
    });
    s.end();

    let mut c = Object::new(o.key("caps"));
    c.bool("elevated", rec.caps.elevated)
        .bool("gpu", rec.caps.gpu)
        .bool("app_network", rec.caps.app_network)
        .bool("network_gaps", rec.caps.network_gaps)
        .str(
            "cpu",
            match rec.caps.cpu {
                CpuSource::Cycles => "cycles",
                CpuSource::Time => "time",
            },
        )
        .str(
            "disk",
            match rec.caps.disk {
                DiskSource::Physical => "physical",
                DiskSource::AllIo => "all_io",
            },
        );
    c.end();

    array(o.key("apps"), &rec.apps, |o, a| {
        let mut app = Object::new(o);
        app.str("label", &a.label);
        array(app.key("images"), &a.images, |o, i| {
            let mut image = Object::new(o);
            image.str("name", &i.name).num("max", f64::from(i.max));
            image.end();
        });
        app.end();
    });

    array(o.key("marks"), &rec.marks, |o, m| {
        let mut mark = Object::new(o);
        seconds(mark.key("t"), m.t);
        mark.str("label", &m.label);
        mark.end();
    });

    let samples: Vec<&Sample> = rec.samples.iter().collect();
    array(o.key("t"), &samples, |o, s| seconds(o, s.t));
    array(o.key("dt"), &samples, |o, s| seconds(o, s.dt));

    let mut series = Object::new(o.key("series"));
    write_series(series.key("system"), &samples, |s| Some(&s.system));
    write_series(series.key("own"), &samples, |s| Some(&s.own));
    array(series.key("apps"), 0..rec.apps.len(), |o, i| {
        write_series(o, &samples, |s| s.apps.get(i))
    });
    series.end();

    write_stats(o.key("stats"), rec, &samples);
    let segs = segments(&rec.marks, rec.duration());
    array(o.key("segments"), &segs, |o, seg| {
        let inside: Vec<&Sample> = samples
            .iter()
            .copied()
            .filter(|s| seg.contains(s))
            .collect();
        let mut sg = Object::new(o);
        seconds(sg.key("start"), seg.start);
        seconds(sg.key("end"), seg.end);
        match &seg.label {
            Some(l) => string(sg.key("label"), l),
            None => sg.key("label").push_str("null"),
        }
        write_stats(sg.key("stats"), rec, &inside);
        sg.end();
    });
    o.end();
    out
}

/// `{"cpu":[..],"mem":[..],...}`; a metric without a single value is `null`.
fn write_series(out: &mut String, samples: &[&Sample], pick: impl Fn(&Sample) -> Option<&Values>) {
    let mut o = Object::new(out);
    for m in Metric::ALL {
        let value = |s: &Sample| pick(s).and_then(|v| v.get(m));
        let out = o.key(m.key());
        if samples.iter().any(|s| value(s).is_some()) {
            array(out, samples, |o, s| number(o, value(s)));
        } else {
            out.push_str("null");
        }
    }
    o.end();
}

/// `{"samples":n,"system":{..},"own":{..},"apps":[{..}]}`
fn write_stats(out: &mut String, rec: &Recording, samples: &[&Sample]) {
    let of = |out: &mut String, pick: &dyn Fn(&Sample) -> Option<&Values>| {
        write_summary(out, &summarize_all(samples.iter().copied(), pick));
    };
    let mut o = Object::new(out);
    o.num("samples", samples.len() as f64);
    of(o.key("system"), &|s| Some(&s.system));
    of(o.key("own"), &|s| Some(&s.own));
    array(o.key("apps"), 0..rec.apps.len(), |out, i| {
        of(out, &|s| s.apps.get(i))
    });
    o.end();
}

/// `{"cpu":{"avg":1,"max":2,"p95":2,"n":10},...}`; `null` = not measured.
fn write_summary(out: &mut String, set: &SummarySet) {
    let mut o = Object::new(out);
    for m in Metric::ALL {
        match &set[m as usize] {
            None => o.key(m.key()).push_str("null"),
            Some(s) => {
                let mut x = Object::new(o.key(m.key()));
                x.num("avg", s.avg)
                    .num("max", s.max)
                    .num("p95", s.p95)
                    .num("n", s.count as f64);
                x.end();
            }
        }
    }
    o.end();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppRecord, Capabilities, Mark, SystemInfo};

    fn recording(label: &str) -> Recording {
        Recording {
            started: "2026-01-02 03:04:05 +00:00".into(),
            interval: 1.0,
            system: SystemInfo::default(),
            caps: Capabilities {
                elevated: false,
                cpu: CpuSource::Cycles,
                disk: DiskSource::AllIo,
                app_network: false,
                network_gaps: false,
                gpu: true,
            },
            apps: vec![AppRecord {
                label: label.into(),
                images: vec![],
            }],
            samples: (1..=4)
                .map(|i| Sample {
                    t: i as f64,
                    dt: 1.0,
                    apps: vec![Values::default().with(Metric::Cpu, i as f64)],
                    ..Default::default()
                })
                .collect(),
            marks: vec![Mark {
                t: 2.0,
                label: label.into(),
            }],
            simulated: false,
        }
    }

    #[test]
    fn labels_cannot_break_out_of_the_data_block() {
        let evil = "</script><script>alert(1)</script>{{SCRIPT}}{{DATA}}";
        let html = render(&recording(evil), Lang::En);
        assert!(!html.contains("alert(1)</script>"));
        assert_eq!(
            html.matches("<script").count(),
            TEMPLATE.matches("<script").count()
        );
        assert!(html.ends_with("</html>\n"));
    }

    #[test]
    fn report_is_self_contained() {
        let html = render(&recording("a"), Lang::Uk);
        assert!(html.contains("default-src 'none'"));
        assert!(html.contains("<html lang=\"uk\""));
        for bad in [
            "src=\"http",
            "href=\"http",
            "url(",
            "@import",
            "fetch(",
            "XMLHttp",
        ] {
            assert!(!html.contains(bad), "{bad}");
        }
    }

    #[test]
    fn data_has_statistics_per_segment() {
        let json = data_json(&recording("a"), Lang::En);
        assert!(json.contains(r#""stats":{"samples":4,"#));
        assert_eq!(json.matches(r#""stats":{"samples":2,"#).count(), 2);
        assert!(json.contains(r#""cpu":{"avg":1.5,"max":2,"p95":2,"n":2}"#));
        assert!(json.contains(r#""cpu":{"avg":3.5,"max":4,"p95":4,"n":2}"#));
        assert!(json.contains(r#""gpu":null"#));
    }
}
