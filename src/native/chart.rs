//! Pure chart arithmetic for the Graphic panel: smart value axes, cursor
//! helpers and value-at-time lookup. Kept free of rendering so the axis rules
//! are unit-testable.

/// Maximum zoom-out (30 days) and minimum zoom-in (100 ms) for the time axis.
pub(crate) const MAX_CHART_WINDOW_S: f64 = 30.0 * 24.0 * 3600.0;
pub(crate) const MIN_CHART_WINDOW_S: f64 = 0.1;

/// Predefined, round Graphic time ranges. Every range change (dropdown,
/// wheel zoom, Fit and project restore) snaps to one of these values so the
/// axis never lands on arbitrary numbers such as 9 s.
pub(crate) const CHART_WINDOW_PRESETS: &[(f64, &str)] = &[
    (0.1, "100 ms"),
    (0.2, "200 ms"),
    (0.5, "500 ms"),
    (1.0, "1 s"),
    (2.0, "2 s"),
    (5.0, "5 s"),
    (10.0, "10 s"),
    (20.0, "20 s"),
    (30.0, "30 s"),
    (60.0, "1 min"),
    (120.0, "2 min"),
    (300.0, "5 min"),
    (600.0, "10 min"),
    (900.0, "15 min"),
    (1800.0, "30 min"),
    (3600.0, "1 h"),
    (7200.0, "2 h"),
    (21600.0, "6 h"),
    (43200.0, "12 h"),
    (86400.0, "1 day"),
    (604800.0, "7 days"),
    (2592000.0, "30 days"),
];

pub(crate) fn nearest_chart_window(seconds: f64) -> f64 {
    let seconds = if seconds.is_finite() { seconds } else { 10.0 };
    CHART_WINDOW_PRESETS
        .iter()
        .map(|(value, _)| *value)
        .min_by(|a, b| (a - seconds).abs().total_cmp(&(b - seconds).abs()))
        .unwrap_or(10.0)
}

pub(crate) fn chart_window_label(seconds: f64) -> &'static str {
    let snapped = nearest_chart_window(seconds);
    CHART_WINDOW_PRESETS
        .iter()
        .find(|(value, _)| (*value - snapped).abs() < 1e-9)
        .map(|(_, label)| *label)
        .unwrap_or("10 s")
}

pub(crate) fn step_chart_window(seconds: f64, zoom_in: bool) -> f64 {
    let current = nearest_chart_window(seconds);
    let index = CHART_WINDOW_PRESETS
        .iter()
        .position(|(value, _)| (*value - current).abs() < 1e-9)
        .unwrap_or(0);
    if zoom_in {
        CHART_WINDOW_PRESETS
            .get(index.saturating_sub(1))
            .map(|(value, _)| *value)
            .unwrap_or(CHART_WINDOW_PRESETS[0].0)
    } else {
        CHART_WINDOW_PRESETS
            .get(index + 1)
            .map(|(value, _)| *value)
            .unwrap_or(MAX_CHART_WINDOW_S)
    }
}

/// Smallest preset that covers `span`, for Fit-to-data.
pub(crate) fn fit_chart_window_span(span: f64) -> f64 {
    if !span.is_finite() {
        return 10.0;
    }
    CHART_WINDOW_PRESETS
        .iter()
        .map(|(value, _)| *value)
        .find(|value| *value + 1e-9 >= span)
        .unwrap_or(MAX_CHART_WINDOW_S)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChartCursor {
    pub id: u64,
    pub t_us: u64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct NiceAxis {
    pub low: f64,
    pub high: f64,
    pub ticks: Vec<f64>,
    pub step: f64,
}

impl NiceAxis {
    pub(crate) fn fallback() -> Self {
        Self {
            low: 0.0,
            high: 1.0,
            ticks: vec![0.0, 0.5, 1.0],
            step: 0.5,
        }
    }
}

fn clean_num(value: f64) -> f64 {
    let rounded = (value * 1e10).round() / 1e10;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Chooses neat value-axis bounds and ticks.
///
/// The input range gets a small visual margin first, then snaps outward to a
/// 1 / 2 / 2.5 / 4 / 5 / 10 × 10^n tick step. The resulting bounds always
/// contain the input range with margin, so curves do not touch the top or
/// bottom of a lane. `max_ticks` caps the number of labels the caller can draw.
pub(crate) fn nice_axis(low: f64, high: f64, max_ticks: usize) -> NiceAxis {
    if !low.is_finite() || !high.is_finite() {
        return NiceAxis::fallback();
    }
    let (mut lo, mut hi) = if low <= high {
        (low, high)
    } else {
        (high, low)
    };
    let raw_span = hi - lo;
    if raw_span <= f64::EPSILON * lo.abs().max(hi.abs()).max(1.0) {
        if lo == 0.0 {
            lo = -1.0;
            hi = 1.0;
        } else {
            // Constant signal: give it a readable band around the value.
            let pad = (lo.abs() * 0.1).max(0.5);
            lo -= pad;
            hi += pad;
        }
    }
    let span = hi - lo;
    let pad = span * 0.08;
    let data_lo = lo - pad;
    let data_hi = hi + pad;
    let max_ticks = max_ticks.max(2);
    let rough = (data_hi - data_lo) / (max_ticks.saturating_sub(1).max(1) as f64);
    let base = 10f64.powf(rough.max(1e-12).log10().floor());
    let mut best: Option<(f64, NiceAxis)> = None;
    for mult in [1.0, 2.0, 2.5, 4.0, 5.0, 10.0] {
        let step = base * mult;
        if !step.is_finite() || step <= 0.0 {
            continue;
        }
        let low_b = (data_lo / step).floor() * step;
        let high_b = (data_hi / step).ceil() * step;
        let intervals = ((high_b - low_b) / step).round() as i64;
        if intervals < 1 || intervals as usize + 1 > max_ticks {
            continue;
        }
        let count = intervals as f64 + 1.0;
        let fill = span / (high_b - low_b).max(f64::MIN_POSITIVE);
        // Score: prefer filling the lane, then using the tick budget, with a
        // tiny penalty for the unusual 2.5 step so 0/2/4/6 wins where equal.
        let mut score = (1.0 - fill) * 8.0 + (max_ticks as f64 - count) * 1.2;
        if mult == 2.5 {
            score += 0.2;
        }
        let ticks: Vec<f64> = (0..=intervals)
            .map(|i| clean_num(low_b + i as f64 * step))
            .collect();
        let candidate = NiceAxis {
            low: clean_num(low_b),
            high: clean_num(high_b),
            ticks,
            step: clean_num(step),
        };
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, axis)| axis).unwrap_or_else(|| {
        // Very tight tick budgets can reject every interval; keep the padded
        // range instead of letting a curve clip at the edge.
        let step = (data_hi - data_lo) / 2.0;
        NiceAxis {
            low: clean_num(data_lo),
            high: clean_num(data_hi),
            ticks: vec![
                clean_num(data_lo),
                clean_num(data_lo + step),
                clean_num(data_hi),
            ],
            step: clean_num(step),
        }
    })
}

/// Rebuilds ticks for an already-nice frozen Lock range without expanding it.
pub(crate) fn frozen_axis(low: f64, high: f64, max_ticks: usize) -> NiceAxis {
    let mut axis = nice_axis(low, high, max_ticks.max(3));
    axis.low = low;
    axis.high = high;
    let span = (high - low).max(f64::MIN_POSITIVE);
    let step = if axis.step > 0.0 {
        axis.step
    } else {
        span / 4.0
    };
    let start = (low / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut value = start;
    while value <= high + step * 1e-6 && ticks.len() < max_ticks.max(3) + 2 {
        ticks.push(clean_num(value));
        value += step;
    }
    if ticks.len() < 2 {
        ticks = vec![low, high];
    }
    axis.ticks = ticks;
    axis
}

fn decimal_digits(step: f64) -> usize {
    let step = step.abs();
    if !step.is_finite() || step == 0.0 {
        return 0;
    }
    for digits in 0..=4usize {
        let scale = 10f64.powi(digits as i32);
        if ((step * scale).round() / scale - step).abs() <= step.abs() * 1e-7 + 1e-12 {
            return digits;
        }
    }
    4
}

/// Formats one axis tick compactly, using enough decimals for its step.
pub(crate) fn axis_tick_label(value: f64, step: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let abs = value.abs();
    let (divisor, suffix) = if abs >= 1e9 {
        (1e9, "G")
    } else if abs >= 1e6 {
        (1e6, "M")
    } else if abs >= 1e4 {
        (1e3, "k")
    } else {
        (1.0, "")
    };
    let digits = decimal_digits(step / divisor);
    let mut text = format!("{:.*}{}", digits, value / divisor, suffix);
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" { "0".to_string() } else { text }
}

/// A/B/C... labels for the cursor list.
pub(crate) fn cursor_label(index: usize) -> String {
    let mut n = index;
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.iter().rev().collect()
}

/// Latest sample at or before `t_us`, matching the bus's sample-and-hold
/// semantics (the line between samples is only a visual join).
pub(crate) fn sample_at(points: &[(u64, f64)], t_us: u64) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    let index = points.partition_point(|&(t, _)| t <= t_us);
    if index == 0 {
        return points.first().map(|p| p.1);
    }
    points.get(index - 1).map(|p| p.1)
}

/// Summary statistics over samples inside an inclusive time range. Used by
/// the Graphic panel's maximized A/B cursor analysis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RangeStats {
    pub min: f64,
    pub max: f64,
    pub avg: f64,
    pub std: f64,
    pub count: usize,
}

pub(crate) fn range_stats<I>(points: I, from_us: u64, to_us: u64) -> Option<RangeStats>
where
    I: IntoIterator<Item = (u64, f64)>,
{
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut sum = 0.0;
    let mut squares = 0.0;
    let mut count = 0usize;
    for (t, value) in points {
        if t < from_us || t > to_us || !value.is_finite() {
            continue;
        }
        min = min.min(value);
        max = max.max(value);
        sum += value;
        squares += value * value;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let avg = sum / count as f64;
    let variance = (squares / count as f64 - avg * avg).max(0.0);
    Some(RangeStats {
        min,
        max,
        avg,
        std: variance.sqrt(),
        count,
    })
}

/// Applies the reference run's time offset and converts to microseconds.
/// Negative or non-finite shifted times are outside the living chart and
/// therefore skipped.
pub(crate) fn reference_time_us(time_s: f64, offset_s: f64) -> Option<u64> {
    let shifted = time_s + offset_s;
    if !shifted.is_finite() || shifted < 0.0 {
        return None;
    }
    let micros = (shifted * 1e6).round();
    micros.is_finite().then_some(micros as u64)
}

pub(crate) fn nearest_sample(points: &[(u64, f64)], t_us: u64, tolerance: u64) -> Option<u64> {
    if points.is_empty() {
        return None;
    }
    let index = points.partition_point(|&(t, _)| t < t_us);
    let mut best: Option<(u64, u64)> = None;
    for candidate in [
        index.checked_sub(1).and_then(|i| points.get(i)),
        points.get(index),
    ]
    .into_iter()
    .flatten()
    {
        let distance = candidate.0.abs_diff(t_us);
        if distance <= tolerance && best.is_none_or(|(_, d)| distance < d) {
            best = Some((candidate.0, distance));
        }
    }
    best.map(|(t, _)| t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_axis_pads_and_snaps_bounds_to_round_numbers() {
        let axis = nice_axis(0.0, 100.0, 7);
        assert!(axis.low < 0.0, "lower bound gets visual padding: {axis:?}");
        assert!(
            axis.high > 100.0,
            "upper bound gets visual padding: {axis:?}"
        );
        assert!(axis.ticks.len() >= 3 && axis.ticks.len() <= 7, "{axis:?}");
        assert_eq!(axis.low, axis.ticks[0]);
        assert_eq!(axis.high, *axis.ticks.last().unwrap());
        let step = axis.step;
        assert!(step > 0.0);
        for pair in axis.ticks.windows(2) {
            assert!((pair[1] - pair[0] - step).abs() < step * 1e-6);
        }
        // Bounds are clipped to nice tick-grid multiples.
        assert!((axis.low / step - (axis.low / step).round()).abs() < 1e-9);
        assert!((axis.high / step - (axis.high / step).round()).abs() < 1e-9);
    }

    #[test]
    fn nice_axis_handles_constant_negative_and_tiny_ranges() {
        let flat = nice_axis(42.0, 42.0, 5);
        assert!(flat.low < 42.0 && flat.high > 42.0, "{flat:?}");
        let zero = nice_axis(0.0, 0.0, 5);
        assert!(zero.low < 0.0 && zero.high > 0.0, "{zero:?}");
        let negative = nice_axis(-12.0, -3.0, 5);
        assert!(negative.low < -12.0 && negative.high > -3.0, "{negative:?}");
        let tiny = nice_axis(0.001, 0.003, 5);
        assert!(tiny.low < 0.001 && tiny.high > 0.003, "{tiny:?}");
        assert_eq!(axis_tick_label(0.002, tiny.step), "0.002");
        let missing = nice_axis(f64::NAN, 1.0, 5);
        assert_eq!(missing, NiceAxis::fallback());
    }

    #[test]
    fn axis_labels_use_compact_suffixes_and_trim_zeros() {
        assert_eq!(axis_tick_label(0.0, 0.5), "0");
        assert_eq!(axis_tick_label(12.5, 2.5), "12.5");
        assert_eq!(axis_tick_label(1_000.0, 250.0), "1000");
        assert_eq!(axis_tick_label(20_000.0, 5_000.0), "20k");
        assert_eq!(axis_tick_label(1_500_000.0, 500_000.0), "1.5M");
        assert_eq!(axis_tick_label(-0.0000001, 0.5), "0");
    }

    #[test]
    fn cursors_are_labelled_a_b_c_and_beyond_z() {
        assert_eq!(cursor_label(0), "A");
        assert_eq!(cursor_label(1), "B");
        assert_eq!(cursor_label(25), "Z");
        assert_eq!(cursor_label(26), "AA");
    }

    #[test]
    fn range_stats_cover_only_points_inside_the_interval() {
        let points = [
            (100, 1.0),
            (200, 2.0),
            (300, 3.0),
            (400, 100.0),
            (500, f64::NAN),
        ];
        let stats = range_stats(points, 150, 450).expect("points in range");
        assert_eq!(stats.count, 3);
        assert_eq!(stats.min, 2.0);
        assert_eq!(stats.max, 100.0);
        assert!((stats.avg - 35.0).abs() < 1e-9);
        assert!(stats.std > 0.0);
        assert!(range_stats([], 0, 10).is_none());
        assert!(range_stats([(10, 1.0)], 20, 30).is_none());
    }

    #[test]
    fn graphic_window_presets_snap_zoom_and_fit() {
        assert_eq!(nearest_chart_window(9.0), 10.0);
        assert_eq!(nearest_chart_window(0.15), 0.1);
        assert_eq!(nearest_chart_window(f64::NAN), 10.0);
        assert_eq!(chart_window_label(60.0), "1 min");
        assert_eq!(chart_window_label(1800.0), "30 min");
        assert_eq!(chart_window_label(2592000.0), "30 days");
        assert_eq!(step_chart_window(10.0, true), 5.0);
        assert_eq!(step_chart_window(10.0, false), 20.0);
        assert_eq!(
            step_chart_window(MIN_CHART_WINDOW_S, true),
            MIN_CHART_WINDOW_S
        );
        assert_eq!(
            step_chart_window(MAX_CHART_WINDOW_S, false),
            MAX_CHART_WINDOW_S
        );
        assert_eq!(fit_chart_window_span(9.0), 10.0);
        assert_eq!(fit_chart_window_span(0.11), 0.2);
        assert_eq!(fit_chart_window_span(61.0), 120.0);
        assert_eq!(
            fit_chart_window_span(MAX_CHART_WINDOW_S * 10.0),
            MAX_CHART_WINDOW_S
        );
    }

    #[test]
    fn reference_time_applies_offset_and_rejects_negative_or_nan() {
        assert_eq!(reference_time_us(1.5, 0.25), Some(1_750_000));
        assert_eq!(reference_time_us(1.5, -1.0), Some(500_000));
        assert_eq!(reference_time_us(1.5, -2.0), None);
        assert_eq!(reference_time_us(f64::NAN, 0.0), None);
        assert_eq!(reference_time_us(1.0, f64::INFINITY), None);
    }

    #[test]
    fn sample_at_holds_the_previous_sample() {
        let points = [(100, 1.0), (200, 2.0), (300, 3.0)];
        assert_eq!(sample_at(&points, 50), Some(1.0));
        assert_eq!(sample_at(&points, 100), Some(1.0));
        assert_eq!(sample_at(&points, 199), Some(1.0));
        assert_eq!(sample_at(&points, 200), Some(2.0));
        assert_eq!(sample_at(&points, 999), Some(3.0));
        assert_eq!(sample_at(&[], 0), None);
        assert_eq!(nearest_sample(&points, 196, 10), Some(200));
        assert_eq!(nearest_sample(&points, 150, 10), None);
    }
}
