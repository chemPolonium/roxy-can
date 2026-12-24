//! Pure chart arithmetic for the Graphic panel: smart value axes, cursor
//! helpers and value-at-time lookup. Kept free of rendering so the axis rules
//! are unit-testable.

/// Maximum zoom-out (30 days) and minimum zoom-in (100 ms) for the time axis.
pub(crate) const MAX_CHART_WINDOW_S: f64 = 30.0 * 24.0 * 3600.0;
pub(crate) const MIN_CHART_WINDOW_S: f64 = 0.1;

/// Predefined, round Graphic time ranges. Every range change (dropdown,
/// wheel zoom, Fit and project restore) snaps to one of these values so the
/// axis never lands on arbitrary numbers such as 9 s. The ladder is dense
/// (~1.5x between neighboring steps) so a single wheel notch zooms by a
/// comfortable amount instead of jumping from 10 s straight to 5 s.
pub(crate) const CHART_WINDOW_PRESETS: &[(f64, &str)] = &[
    (0.1, "100 ms"),
    (0.15, "150 ms"),
    (0.2, "200 ms"),
    (0.3, "300 ms"),
    (0.5, "500 ms"),
    (0.75, "750 ms"),
    (1.0, "1 s"),
    (1.5, "1.5 s"),
    (2.0, "2 s"),
    (3.0, "3 s"),
    (5.0, "5 s"),
    (7.5, "7.5 s"),
    (10.0, "10 s"),
    (15.0, "15 s"),
    (20.0, "20 s"),
    (30.0, "30 s"),
    (45.0, "45 s"),
    (60.0, "1 min"),
    (90.0, "90 s"),
    (120.0, "2 min"),
    (180.0, "3 min"),
    (300.0, "5 min"),
    (480.0, "8 min"),
    (600.0, "10 min"),
    (900.0, "15 min"),
    (1200.0, "20 min"),
    (1800.0, "30 min"),
    (2700.0, "45 min"),
    (3600.0, "1 h"),
    (5400.0, "1.5 h"),
    (7200.0, "2 h"),
    (10800.0, "3 h"),
    (14400.0, "4 h"),
    (21600.0, "6 h"),
    (28800.0, "8 h"),
    (43200.0, "12 h"),
    (64800.0, "18 h"),
    (86400.0, "1 day"),
    (129600.0, "1.5 days"),
    (172800.0, "2 days"),
    (259200.0, "3 days"),
    (432000.0, "5 days"),
    (604800.0, "7 days"),
    (864000.0, "10 days"),
    (1296000.0, "15 days"),
    (1728000.0, "20 days"),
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

/// Visible time window for a Graphic panel in microseconds.
///
/// The window always keeps the configured span. In live follow mode (no
/// held `end_s`) the right edge is the playhead; while the playhead is before
/// the end of the window the left edge stays clamped at zero instead of
/// shrinking the span, so a short replay grows from left to right with empty
/// space after the curve and only starts scrolling left once the window is
/// full. A held view (`Some(end_s)`) uses the stored right edge with the same
/// zero clamp.
pub(crate) fn graphic_window_us(now_s: f64, held_end_s: Option<f64>, window_s: f64) -> (u64, u64) {
    let window_s = if window_s.is_finite() {
        window_s.clamp(MIN_CHART_WINDOW_S, MAX_CHART_WINDOW_S)
    } else {
        10.0
    };
    let right_s = held_end_s.unwrap_or(now_s);
    let right_s = if right_s.is_finite() {
        right_s.max(0.0)
    } else {
        0.0
    };
    let window_us = (window_s * 1e6).round() as u64;
    let right_us = (right_s * 1e6).round() as u64;
    let from_us = right_us.saturating_sub(window_us);
    (from_us, from_us + window_us)
}

/// Vertical geometry of stacked Graphic lanes, measured in character cells.
/// Every lane height is a whole number of cells and at least 2 cells; when
/// all lanes fit, the available chart rows are distributed evenly (some
/// lanes may differ by one cell). When they do not fit, lanes stay at the
/// minimum 2-cell height and the view becomes vertically scrollable by lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StackedLaneLayout {
    pub heights: Vec<u16>,
    pub tops: Vec<u16>,
    pub lane_height: u16,
    pub viewport_lanes: usize,
    pub max_scroll: usize,
}

pub(crate) fn stacked_lane_layout(chart_h: u16, lanes: usize) -> StackedLaneLayout {
    if lanes == 0 {
        return StackedLaneLayout {
            heights: Vec::new(),
            tops: Vec::new(),
            lane_height: 2,
            viewport_lanes: 0,
            max_scroll: 0,
        };
    }
    let min_total = lanes.saturating_mul(2);
    let (heights, lane_height, viewport_lanes, max_scroll) = if usize::from(chart_h) >= min_total {
        let total = usize::from(chart_h);
        let base = total / lanes;
        let remainder = total % lanes;
        let heights: Vec<u16> = (0..lanes)
            .map(|index| (base + usize::from(index < remainder)) as u16)
            .collect();
        (heights, base as u16, lanes, 0)
    } else {
        let viewport_lanes = (usize::from(chart_h) / 2).max(1);
        (
            vec![2u16; lanes],
            2,
            viewport_lanes,
            lanes.saturating_sub(viewport_lanes),
        )
    };
    let mut tops = Vec::with_capacity(lanes);
    let mut top = 0u16;
    for &height in &heights {
        tops.push(top);
        top = top.saturating_add(height);
    }
    StackedLaneLayout {
        heights,
        tops,
        lane_height,
        viewport_lanes,
        max_scroll,
    }
}

/// Clamp a lane scroll position after a wheel delta. One wheel notch moves
/// one lane.
pub(crate) fn scroll_stacked_lane(current: usize, delta: i32, max_scroll: usize) -> usize {
    (current as i64 + i64::from(delta)).clamp(0, max_scroll as i64) as usize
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
    fn graphic_window_presets_snap_zoom_and_fit() {
        assert_eq!(nearest_chart_window(9.0), 10.0);
        assert_eq!(nearest_chart_window(0.15), 0.15);
        assert_eq!(nearest_chart_window(f64::NAN), 10.0);
        assert_eq!(chart_window_label(60.0), "1 min");
        assert_eq!(chart_window_label(1800.0), "30 min");
        assert_eq!(chart_window_label(2592000.0), "30 days");
        assert_eq!(step_chart_window(10.0, true), 7.5);
        assert_eq!(step_chart_window(10.0, false), 15.0);
        assert_eq!(
            step_chart_window(MIN_CHART_WINDOW_S, true),
            MIN_CHART_WINDOW_S
        );
        assert_eq!(
            step_chart_window(MAX_CHART_WINDOW_S, false),
            MAX_CHART_WINDOW_S
        );
        assert_eq!(fit_chart_window_span(9.0), 10.0);
        assert_eq!(fit_chart_window_span(0.11), 0.15);
        assert_eq!(fit_chart_window_span(61.0), 90.0);
        assert_eq!(
            fit_chart_window_span(MAX_CHART_WINDOW_S * 10.0),
            MAX_CHART_WINDOW_S
        );
    }

    #[test]
    fn graphic_window_keeps_span_and_never_starts_before_zero() {
        // Short replay: the axis stays 0..window instead of fitting the
        // partial curve across the whole width, leaving future space blank.
        assert_eq!(graphic_window_us(2.5, None, 10.0), (0, 10_000_000));
        assert_eq!(graphic_window_us(0.0, None, 0.5), (0, 500_000));
        assert_eq!(graphic_window_us(9.999, None, 10.0), (0, 10_000_000));
        // Full window: the left edge starts scrolling once the right edge
        // passes the configured span.
        assert_eq!(graphic_window_us(10.0, None, 10.0), (0, 10_000_000));
        assert_eq!(graphic_window_us(12.3, None, 10.0), (2_300_000, 12_300_000));
        // Held/pan views keep the same span and zero clamp.
        assert_eq!(graphic_window_us(99.0, Some(3.0), 10.0), (0, 10_000_000));
        assert_eq!(
            graphic_window_us(99.0, Some(8.0), 5.0),
            (3_000_000, 8_000_000)
        );
        assert_eq!(graphic_window_us(f64::NAN, None, 1.0), (0, 1_000_000));
    }

    #[test]
    fn stacked_lane_layout_is_integer_cells_min_two_and_scrolls_when_needed() {
        let two = stacked_lane_layout(10, 2);
        assert_eq!(two.heights, vec![5, 5]);
        assert_eq!(two.tops, vec![0, 5]);
        assert_eq!(
            (two.lane_height, two.viewport_lanes, two.max_scroll),
            (5, 2, 0)
        );

        let three = stacked_lane_layout(10, 3);
        assert_eq!(three.heights, vec![4, 3, 3]);
        assert_eq!(three.tops, vec![0, 4, 7]);
        assert!(three.heights.iter().all(|height| *height >= 2));
        assert_eq!(three.heights.iter().sum::<u16>(), 10);

        let one = stacked_lane_layout(2, 1);
        assert_eq!(one.heights, vec![2]);
        assert_eq!((one.viewport_lanes, one.max_scroll), (1, 0));

        let many = stacked_lane_layout(10, 6);
        assert_eq!(many.heights, vec![2; 6]);
        assert_eq!(many.tops, vec![0, 2, 4, 6, 8, 10]);
        assert_eq!(
            (many.lane_height, many.viewport_lanes, many.max_scroll),
            (2, 5, 1)
        );
        assert_eq!(scroll_stacked_lane(0, 1, many.max_scroll), 1);
        assert_eq!(scroll_stacked_lane(1, 1, many.max_scroll), 1);
        assert_eq!(scroll_stacked_lane(0, -1, many.max_scroll), 0);

        let tight = stacked_lane_layout(2, 4);
        assert_eq!((tight.viewport_lanes, tight.max_scroll), (1, 3));
    }

    #[test]
    fn reference_time_applies_offset_and_rejects_negative_or_nan() {
        assert_eq!(reference_time_us(1.5, 0.25), Some(1_750_000));
        assert_eq!(reference_time_us(1.5, -1.0), Some(500_000));
        assert_eq!(reference_time_us(1.5, -2.0), None);
        assert_eq!(reference_time_us(f64::NAN, 0.0), None);
        assert_eq!(reference_time_us(1.0, f64::INFINITY), None);
    }
}
