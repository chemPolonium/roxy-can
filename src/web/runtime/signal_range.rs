/// One request for the Web core thread. Commands and range queries share
/// one inbox so the host can block on a single channel while idle and still
/// answer either kind without a polling tick.
enum HostRequest {
    Command(Box<WebCommand>),
    Range(RangeRequest),
    /// The browser's visible panel set changed; rebuild the published state
    /// without touching the App or its configuration revision.
    Refresh,
}

/// A Graphics window's request for one visible time range. The HTTP handler
/// sends it to the core thread and waits for the thinned reply; the chart
/// uses that to restore detail after the global display cache has thinned.
pub(super) struct RangeRequest {
    pub keys: Vec<String>,
    pub from_us: u64,
    pub to_us: u64,
    pub max_points: usize,
    pub reply: std::sync::mpsc::Sender<Vec<RangeSeries>>,
}

#[derive(serde::Serialize)]
pub(super) struct RangeSeries {
    pub key: String,
    pub points: Vec<[f64; 2]>,
}

/// Answers one range request from the live core history. Keys that no longer
/// resolve are omitted; empty ranges still return a series with no points so
/// the frontend can distinguish "nothing in this window" from "not queried".
pub(super) fn answer_range(app: &crate::app::App, req: RangeRequest) {
    let mut series = Vec::with_capacity(req.keys.len());
    for text in &req.keys {
        let Some(key) = SigKey::from_text(text).and_then(|key| app.bind_key(key)) else {
            continue;
        };
        let points = app.signal_range(
            std::slice::from_ref(&key),
            req.from_us,
            req.to_us,
            req.max_points,
        );
        series.push(RangeSeries {
            key: key.text(),
            points: points
                .first()
                .map(|(_, points)| {
                    points
                        .iter()
                        .map(|(t_us, value)| [*t_us as f64 / 1e6, *value])
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    let _ = req.reply.send(series);
}
