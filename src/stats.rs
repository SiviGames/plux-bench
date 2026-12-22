//! Average, maximum and 95th percentile, for the whole recording and for the
//! stretches between marks.

use crate::model::{Mark, Metric, Sample, Values, METRIC_COUNT};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// Time-weighted mean over the samples that have a value.
    pub avg: f64,
    pub max: f64,
    /// Nearest-rank 95th percentile: 95 % of the samples are not above it.
    pub p95: f64,
    /// Number of samples that have a value.
    pub count: usize,
}

/// Summary per metric; `None` where nothing was measured.
pub type SummarySet = [Option<Summary>; METRIC_COUNT];

pub fn summarize(points: impl Iterator<Item = (f64, Option<f64>)>) -> Option<Summary> {
    let mut values = Vec::new();
    let (mut weighted, mut weight) = (0.0, 0.0);
    for (dt, v) in points {
        if let Some(v) = v {
            values.push(v);
            weighted += v * dt;
            weight += dt;
        }
    }
    if values.is_empty() || weight <= 0.0 {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let rank = (values.len() * 95).div_ceil(100);
    Some(Summary {
        avg: weighted / weight,
        max: values[values.len() - 1],
        p95: values[rank - 1],
        count: values.len(),
    })
}

pub fn summarize_all<'a>(
    samples: impl Iterator<Item = &'a Sample> + Clone,
    pick: impl Fn(&Sample) -> Option<&Values>,
) -> SummarySet {
    Metric::ALL.map(|m| {
        summarize(
            samples
                .clone()
                .map(|s| (s.dt, pick(s).and_then(|v| v.get(m)))),
        )
    })
}

/// A stretch between two neighbouring marks (or the ends of the recording).
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    /// The mark that opens the stretch; `None` for the one before the first mark.
    pub label: Option<String>,
}

impl Segment {
    /// A sample belongs to the segment that contains the middle of its interval,
    /// so each sample is counted exactly once.
    pub fn contains(&self, s: &Sample) -> bool {
        let mid = s.t - s.dt / 2.0;
        mid >= self.start && mid < self.end
    }
}

/// Splits `[0, duration]` at the marks. Without marks there are no segments:
/// the overall statistics already say everything.
pub fn segments(marks: &[Mark], duration: f64) -> Vec<Segment> {
    if marks.is_empty() || duration <= 0.0 {
        return Vec::new();
    }
    let mut marks: Vec<&Mark> = marks.iter().collect();
    marks.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut out = Vec::with_capacity(marks.len() + 1);
    let first = marks[0].t.clamp(0.0, duration);
    if first > 0.0 {
        out.push(Segment {
            start: 0.0,
            end: first,
            label: None,
        });
    }
    for (i, m) in marks.iter().enumerate() {
        out.push(Segment {
            start: m.t.clamp(0.0, duration),
            end: marks
                .get(i + 1)
                .map_or(duration, |n| n.t)
                .clamp(0.0, duration),
            label: Some(m.label.clone()),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(t: f64, l: &str) -> Mark {
        Mark { t, label: l.into() }
    }

    #[test]
    fn percentile_is_nearest_rank() {
        let s = summarize((1..=100).map(|v| (1.0, Some(v as f64)))).unwrap();
        assert_eq!((s.avg, s.max, s.p95, s.count), (50.5, 100.0, 95.0, 100));
        let s = summarize([(1.0, Some(7.0))].into_iter()).unwrap();
        assert_eq!((s.avg, s.max, s.p95), (7.0, 7.0, 7.0));
        let s = summarize((1..=20).map(|v| (1.0, Some(v as f64)))).unwrap();
        assert_eq!(s.p95, 19.0);
    }

    #[test]
    fn missing_values_are_skipped_not_zero() {
        let s = summarize([(1.0, None), (1.0, Some(4.0)), (1.0, None)].into_iter()).unwrap();
        assert_eq!((s.avg, s.count), (4.0, 1));
        assert!(summarize([(1.0, None)].into_iter()).is_none());
        assert!(summarize(std::iter::empty()).is_none());
    }

    #[test]
    fn mean_is_weighted_by_interval() {
        let s = summarize([(1.0, Some(10.0)), (3.0, Some(2.0))].into_iter()).unwrap();
        assert_eq!(s.avg, 4.0);
    }

    #[test]
    fn segments_cover_the_recording_without_overlap() {
        assert!(segments(&[], 10.0).is_empty());
        let segs = segments(&[mark(6.0, "b"), mark(2.5, "a")], 10.0);
        let got: Vec<_> = segs
            .iter()
            .map(|s| (s.start, s.end, s.label.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                (0.0, 2.5, None),
                (2.5, 6.0, Some("a")),
                (6.0, 10.0, Some("b"))
            ]
        );
        for i in 1..=10 {
            let s = Sample {
                t: i as f64,
                dt: 1.0,
                ..Default::default()
            };
            assert_eq!(segs.iter().filter(|g| g.contains(&s)).count(), 1, "{i}");
        }
    }

    #[test]
    fn mark_at_the_very_start_has_no_empty_first_segment() {
        let segs = segments(&[mark(0.0, "a")], 5.0);
        assert_eq!(segs.len(), 1);
        assert_eq!((segs[0].start, segs[0].end), (0.0, 5.0));
    }

    #[test]
    fn mark_after_the_last_sample_is_clamped() {
        let segs = segments(&[mark(9.7, "late")], 9.0);
        assert_eq!(segs.len(), 2);
        assert_eq!((segs[1].start, segs[1].end), (9.0, 9.0));
    }
}
