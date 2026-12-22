use crate::app::{App, MessageAgg};

/// Six decimals are enough for signal values; drop the trailing zeros so a
/// CSV cell reads `130.17`, not `130.17000000000002`.
fn csv_value(value: f64) -> String {
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

impl App {
    pub fn export_stats_csv(&mut self, win: usize, path: &str) {
        let Some(w) = self.stats_windows.get(win) else {
            return;
        };
        let scope = w.scope;
        let manual = &w.manual;
        let mut rows: Vec<&MessageAgg> = self
            .snap
            .aggs
            .iter()
            .filter(|a| Self::scope_match(scope, manual, a.channel, a.id))
            .collect();
        rows.sort_by_key(|a| (a.channel, a.id));
        let mut s =
            String::from("bus,id,name,count,cycle_min_ms,cycle_avg_ms,cycle_max_ms,len,flags\n");
        for a in &rows {
            let name = self.message_name(a.channel, a.id, a.extended);
            let name = name.as_deref().unwrap_or("-");
            let bus = self.channel_name(a.channel);
            let (cmin, cavg, cmax) = if a.count > 1 {
                (a.min_us / 1000.0, a.cycle_us / 1000.0, a.max_us / 1000.0)
            } else {
                (0.0, 0.0, 0.0)
            };
            s.push_str(&format!(
                "{bus},{},{},{},{cmin:.3},{cavg:.3},{cmax:.3},{},{}\n",
                a.id,
                name,
                a.count,
                a.len,
                a.flags.tag()
            ));
        }
        // FlexRay slots join the same table, after the CAN rows and under the
        // same scope rule the windows apply: a CAN scope is CAN-only, a
        // FlexRay cluster scope is that cluster only. `id` carries the slot
        // number, `flags` has no FlexRay meaning and reads as blank.
        for a in self
            .snap
            .fr_aggs
            .iter()
            .filter(|a| Self::scope_match_fr(scope, manual, a.bus, a.slot))
        {
            let name = Self::fr_frame_name(a);
            let (cmin, cavg, cmax) = if a.count > 1 {
                (a.min_us / 1000.0, a.cycle_us / 1000.0, a.max_us / 1000.0)
            } else {
                (0.0, 0.0, 0.0)
            };
            s.push_str(&format!(
                "{},{},{name},{},{cmin:.3},{cavg:.3},{cmax:.3},{},{}\n",
                self.fr_bus_name(a.bus),
                a.slot,
                a.count,
                a.payload.len(),
                crate::can::frame::FrameFlags::NONE.tag(),
            ));
        }
        // Ethernet flows follow the same scope rule as the other two kinds:
        // All buses includes them, a CAN or cluster scope does not, and an
        // Ethernet scope keeps its own. There is no address column in a flow,
        // so `id` carries the EtherType and the VLAN lives in the name.
        for a in self
            .snap
            .eth_aggs
            .iter()
            .filter(|a| Self::scope_match_eth(scope, manual, &a.key))
        {
            let (cmin, cavg, cmax) = if a.count > 1 {
                (a.min_us / 1000.0, a.cycle_us / 1000.0, a.max_us / 1000.0)
            } else {
                (0.0, 0.0, 0.0)
            };
            let name = format!(
                "VLAN {}  {}",
                a.key
                    .vlan
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".to_string()),
                self.eth_flow_name(&a.key)
            );
            s.push_str(&format!(
                "{},0x{:04X},{name},{},{cmin:.3},{cavg:.3},{cmax:.3},{},-\n",
                self.eth_bus_label(a.key.bus),
                a.key.ethertype,
                a.count,
                a.key.len,
            ));
        }
        self.write_export(path, s);
    }

    fn write_export(&mut self, path: &str, content: String) {
        match std::fs::write(path, content) {
            Ok(()) => self.status = format!("exported to {path}"),
            Err(e) => self.fail(format!("export failed: {e}")),
        }
    }

    pub fn export_signals_keys_csv(
        &mut self,
        keys: &[crate::observe::SigKey],
        path: &str,
        range: Option<(u64, u64)>,
    ) {
        if keys.is_empty() {
            self.status = "export: no visible chart signals".to_string();
            return;
        }
        let mut series: Vec<(String, Vec<(u64, f64)>)> = Vec::new();
        for key in keys {
            let Some(sub) = self.sub_view(key) else {
                continue;
            };
            let label = format!("{}:{}", self.sig_bus_label(key), key.name()).replace(',', "_");
            series.push((label, sub.history.iter().copied().collect()));
        }
        if series.is_empty() {
            self.status = "export: no signal history yet".to_string();
            return;
        }
        let (start, end) = match range {
            Some((from, to)) => (from, to),
            None => {
                let start = series
                    .iter()
                    .filter_map(|(_, points)| points.first().map(|p| p.0))
                    .min()
                    .unwrap_or(0);
                let end = series
                    .iter()
                    .filter_map(|(_, points)| points.last().map(|p| p.0))
                    .max()
                    .unwrap_or(0);
                (start, end)
            }
        };
        if start >= end {
            self.status = "export: no signal samples in that range".to_string();
            return;
        }
        // Cap the grid at twenty thousand rows; very long captures keep a
        // 10 ms floor so the CSV still opens quickly.
        let step = ((end - start) / 20_000).max(10_000);
        let mut out = String::from("time_s");
        for (label, _) in &series {
            out.push(',');
            out.push_str(label);
        }
        out.push('\n');
        let mut cursors = vec![0usize; series.len()];
        let mut last: Vec<Option<f64>> = vec![None; series.len()];
        let mut rows = 0usize;
        let mut t = start;
        while t <= end {
            out.push_str(&format!("{:.6}", t as f64 / 1e6));
            for (i, (_, points)) in series.iter().enumerate() {
                while cursors[i] < points.len() && points[cursors[i]].0 <= t {
                    last[i] = Some(points[cursors[i]].1);
                    cursors[i] += 1;
                }
                out.push(',');
                if let Some(value) = last[i] {
                    out.push_str(&csv_value(value));
                }
            }
            out.push('\n');
            rows += 1;
            t = t.saturating_add(step);
        }
        match std::fs::write(path, out) {
            Ok(()) => {
                self.status = format!(
                    "exported {rows} aligned rows × {} signals to {path}",
                    series.len()
                );
            }
            Err(e) => self.fail(format!("export failed: {e}")),
        }
    }
}
