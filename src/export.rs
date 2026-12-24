use crate::app::{App, MessageAgg};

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
}
