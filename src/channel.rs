//! CAN bus helpers: the node-role model and the App-side per-bus actions.
//! A bus itself is a model cluster; its configuration lives in `Comm` and in
//! core maps keyed by `ClusterId`, not in a parallel struct here.

#[cfg(test)]
use crate::dbc::SymbolTable;

/// Who plays a DBC node on this bus -- and there are exactly two
/// answers, like CANoe's simulated bus: the tool transmits as the node
/// (its generator entries and bound scripts drive), or the node is off
/// the simulated bus entirely (nothing is transmitted for it; its real
/// traffic arrives through attached hardware in Real bus mode, or from
/// replay blocks). The declaration can only name nodes the DBC already
/// declares; anything else is a mismatch the UI never offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    /// This tool transmits as the node: its DBC-scheduled TX frames come
    /// from the generator, and bound scripts may drive.
    Simulated,
    /// The node is not simulated: nothing is transmitted for it. This is
    /// also the default for every node without an entry, so restbus needs
    /// no configuration -- off is what you get.
    Absent,
}

impl NodeRole {
    /// The two roles in display order (increasing presence).
    pub const ALL: [NodeRole; 2] = [NodeRole::Absent, NodeRole::Simulated];

    /// The project-file spelling (the Rust variant name, like the other
    /// persisted enums).
    pub fn tag(self) -> &'static str {
        match self {
            NodeRole::Absent => "Absent",
            NodeRole::Simulated => "Simulated",
        }
    }

    /// Parses the project-file spelling; `None` for anything else, which
    /// the loader drops rather than guessing.
    pub fn parse(s: &str) -> Option<NodeRole> {
        NodeRole::ALL.iter().copied().find(|r| r.tag() == s)
    }
}

use std::collections::HashSet;

use crate::app::App;
use crate::observe::{GfxSignal, SigKey};
use crate::workspace::SigScope;

/// The row button that closes a bus's hardware without touching the bus
/// itself, spelled in one place because both tables use it -- a CAN adapter and
/// a FlexRay watch detach the same way. The refusals in this file tell the user
/// to press it by name, so a message must not drift away from the label on
/// screen.
pub const DETACH_LABEL: &str = "Detach";

/// The clusters found in one uploaded ARXML, as `(kind, name)` pairs with
/// `kind` spelled the way the UI state and commands spell it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArxmlScan {
    pub path: String,
    pub clusters: Vec<(String, String)>,
}

/// Whether `path` is a FIBEX document. Vector tools also export FIBEX with a
/// plain `.xml` extension, so the root element decides for those files; `.fibex`
/// stays the fast unambiguous case.
pub(crate) fn is_fibex_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".fibex") {
        return true;
    }
    if !lower.ends_with(".xml") {
        return false;
    }
    std::fs::read(path)
        .map(crate::dbc::text_from_bytes)
        .is_ok_and(|text| crate::fr_db::is_fibex_text(&text))
}

/// One description file bound to a bus: an ARXML cluster or a FIBEX file.
/// Extensions are the common case; a plain `.xml` is classified by content,
/// because Vector exports FIBEX under that name too.
pub(crate) fn description_source(path: &str, cluster: Option<&str>) -> crate::model::ClusterSource {
    let lower = path.to_ascii_lowercase();
    let arxml = lower.ends_with(".arxml") || (lower.ends_with(".xml") && !is_fibex_file(path));
    if arxml {
        crate::model::ClusterSource::Arxml {
            path: path.to_string(),
            cluster: cluster.unwrap_or_default().to_string(),
        }
    } else {
        crate::model::ClusterSource::Fibex {
            path: path.to_string(),
        }
    }
}

fn file_label(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn source_label(source: &crate::model::ClusterSource) -> String {
    match source {
        crate::model::ClusterSource::Arxml { path, cluster } if !cluster.is_empty() => {
            format!("{path}#{cluster}")
        }
        _ => source.path().unwrap_or("manual").to_string(),
    }
}

/// The first named cluster among a bus's descriptions, used as its label.
fn description_cluster(sources: &[crate::model::ClusterSource]) -> Option<String> {
    sources.iter().find_map(|source| match source {
        crate::model::ClusterSource::Arxml { cluster, .. } if !cluster.is_empty() => {
            Some(cluster.clone())
        }
        _ => None,
    })
}

impl App {
    /// The bus's database, from this frame's snapshot. Test-only: production
    /// reads go through the model.
    #[cfg(test)]
    pub fn channel_dbc(&self, ch: u8) -> Option<&SymbolTable> {
        self.snap
            .channels
            .get(ch as usize)
            .and_then(|c| c.dbc.as_deref())
    }

    /// What the database declares for this message: `Some(0)` for an
    /// event-triggered one, `None` when it says nothing at all. Snapshot
    /// read (shadows the `BusCore` lookup).
    #[cfg(test)]
    pub fn dbc_cycle_us(&self, ch: u8, id: u32) -> Option<u64> {
        self.channel_dbc(ch)
            .and_then(|db| db.message_of(id))
            .and_then(|m| m.cycle_us)
    }

    pub fn message_name(&self, ch: u8, id: u32, ext: bool) -> Option<String> {
        self.model_can_name(ch, id, ext)
    }

    fn snapshot_key_bus(snap: &crate::bus::Snapshot, key: &SigKey) -> Option<u8> {
        let cluster = key.cluster()?;
        match key {
            SigKey::Can { .. } => snap
                .cluster_ids
                .can
                .iter()
                .position(|id| *id == cluster.0)
                .map(|index| index as u8),
            SigKey::Fr { .. } => snap
                .cluster_ids
                .fr
                .iter()
                .find(|(_, id)| **id == cluster.0)
                .map(|(bus, _)| *bus),
            SigKey::Eth { .. } => snap
                .cluster_ids
                .eth
                .iter()
                .find(|(_, id)| **id == cluster.0)
                .map(|(bus, _)| *bus),
            SigKey::Derived { .. } => None,
        }
    }

    pub(crate) fn key_bus(&self, key: &SigKey) -> Option<u8> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.key_bus(key),
            crate::app::CoreDrive::Threaded => self
                .snap
                .exact_context
                .as_ref()
                .and_then(|context| context.key_bus(key))
                .or_else(|| Self::snapshot_key_bus(&self.snap, key)),
        }
    }

    pub(crate) fn resolve_key_text(&self, text: &str) -> Option<SigKey> {
        let key = SigKey::from_text(text.trim())?;
        if matches!(key, SigKey::Derived { .. }) {
            return Some(key);
        }
        self.key_bus(&key).map(|_| key)
    }

    pub(crate) fn can_key(&self, ch: u8, id: u32, ext: bool, name: String) -> SigKey {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.can_key(ch, id, ext, name),
            crate::app::CoreDrive::Threaded => {
                if let Some(context) = self.snap.exact_context.as_ref() {
                    return context.can_key(ch, id, ext, name);
                }
                let cluster = self
                    .snap
                    .cluster_ids
                    .can
                    .get(ch as usize)
                    .copied()
                    .unwrap_or(0);
                SigKey::can_in(crate::model::ClusterId(cluster), id, ext, name)
            }
        }
    }

    pub(crate) fn fr_key(&self, bus: u8, slot: u16, frame: String, name: String) -> SigKey {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.fr_key(bus, slot, frame, name),
            crate::app::CoreDrive::Threaded => {
                if let Some(context) = self.snap.exact_context.as_ref() {
                    return context.fr_key(bus, slot, frame, name);
                }
                let cluster = self.snap.cluster_ids.fr.get(&bus).copied().unwrap_or(0);
                SigKey::fr_in(crate::model::ClusterId(cluster), slot, frame, name)
            }
        }
    }

    pub(crate) fn eth_key(&self, bus: u8, frame: String, name: String) -> SigKey {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.eth_key(bus, frame, name),
            crate::app::CoreDrive::Threaded => {
                if let Some(context) = self.snap.exact_context.as_ref() {
                    return context.eth_key(bus, frame, name);
                }
                let cluster = self.snap.cluster_ids.eth.get(&bus).copied().unwrap_or(0);
                SigKey::eth_in(crate::model::ClusterId(cluster), frame, name)
            }
        }
    }

    pub(crate) fn can_comm(&self, ch: usize) -> Option<&std::sync::Arc<crate::model::Comm>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.model_comms.get(ch)?.as_ref(),
            crate::app::CoreDrive::Threaded => self.snap.exact_context.as_ref()?.can_comm(ch),
        }
    }

    pub(crate) fn fr_comm(&self, bus: u8) -> Option<&std::sync::Arc<crate::model::Comm>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => {
                lane.core.fr_models.get(&bus).map(|runtime| &runtime.comm)
            }
            crate::app::CoreDrive::Threaded => self.snap.exact_context.as_ref()?.fr_comm(bus),
        }
    }

    pub(crate) fn eth_comm(&self, bus: u8) -> Option<&std::sync::Arc<crate::model::Comm>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => {
                lane.core.eth_models.get(&bus).map(|runtime| &runtime.comm)
            }
            crate::app::CoreDrive::Threaded => self.snap.exact_context.as_ref()?.eth_comm(bus),
        }
    }

    pub(crate) fn model_can_name(&self, ch: u8, id: u32, ext: bool) -> Option<String> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.model_can_name(ch, id, ext),
            crate::app::CoreDrive::Threaded => self
                .snap
                .model_frames
                .get(&(ch, id, ext))
                .map(|frame| frame.name.clone()),
        }
    }

    pub(crate) fn model_can_all_values(
        &self,
        frame: &crate::can::frame::CanFrame,
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.model_can_all_values(frame),
            crate::app::CoreDrive::Threaded => self
                .snap
                .exact_context
                .as_ref()?
                .decode_can_all_values(frame),
        }
    }

    pub(crate) fn model_fr_all_values(
        &self,
        row: &crate::trace::FrRow,
        frame_ix: usize,
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.model_fr_all_values(row, frame_ix),
            crate::app::CoreDrive::Threaded => self
                .snap
                .exact_context
                .as_ref()?
                .decode_fr_all_values(row, frame_ix),
        }
    }

    pub(crate) fn model_eth_all_values(
        &self,
        bus: u8,
        frame_name: &str,
        payload: &[u8],
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => {
                lane.core.model_eth_all_values(bus, frame_name, payload)
            }
            crate::app::CoreDrive::Threaded => self
                .snap
                .exact_context
                .as_ref()?
                .decode_eth_all_values(bus, frame_name, payload),
        }
    }

    pub(crate) fn can_paths(&self, ch: usize) -> Vec<String> {
        match &self.drive {
            crate::app::CoreDrive::Manual(lane) => lane.core.can_paths(ch),
            crate::app::CoreDrive::Threaded => self
                .snap
                .channels
                .get(ch)
                .map(|channel| channel.dbc_paths.clone())
                .unwrap_or_default(),
        }
    }

    pub(crate) fn fr_description_path(&self, bus: u8) -> Option<String> {
        self.fr_sources
            .get(&bus)
            .and_then(|sources| sources.first())
            .and_then(|source| source.path())
            .map(str::to_string)
            .or_else(|| match &self.drive {
                crate::app::CoreDrive::Manual(lane) => lane.core.fr_description_path(bus),
                crate::app::CoreDrive::Threaded => None,
            })
    }

    pub(crate) fn eth_description_path(&self, bus: u8) -> Option<String> {
        self.eth_sources
            .get(&bus)
            .and_then(|sources| sources.first())
            .and_then(|source| source.path())
            .map(str::to_string)
            .or_else(|| match &self.drive {
                crate::app::CoreDrive::Manual(lane) => lane.core.eth_description_path(bus),
                crate::app::CoreDrive::Threaded => None,
            })
    }

    pub fn channel_name(&self, ch: u8) -> String {
        self.snap
            .channels
            .get(ch as usize)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| format!("CAN{}", ch + 1))
    }

    /// Like [`Self::fr_bus_name`], but keeps the index visible when the two
    /// differ. Use it wherever the user has to *type* that number -- a script's
    /// `fr_sig(0, 13, "Speed")`, `on fr 0 slot 13`, the record filter's
    /// `FR0:13` -- because a renamed bus whose number is nowhere on screen
    /// leaves them guessing which cluster they mean.
    pub fn fr_bus_label(&self, bus: u8) -> String {
        let name = self.fr_bus_name(bus);
        let index = format!("FR{bus}");
        if name == index {
            name
        } else {
            format!("{name} ({index})")
        }
    }

    /// Names one FlexRay 路. Blank clears the name back to the `FR{n}` default
    /// rather than storing an empty string, so the project file carries only
    /// the names the user actually chose.
    pub fn set_flexray_name(&mut self, bus: u8, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == format!("FR{bus}") {
            self.fr_names.remove(&bus);
        } else {
            self.fr_names.insert(bus, name.to_string());
        }
    }

    /// What a FlexRay 路 is called: the user's name if they gave one, else the
    /// index spelled the way every table has always spelled it. The index stays
    /// available in the Buses row (`#n`) because the places where a *number* is
    /// typed -- the record filter's `FR0:13`, a script's `fr_sig(0, ..)` -- are
    /// numbered by cluster index, not by name.
    pub fn fr_bus_name(&self, bus: u8) -> String {
        self.fr_names
            .get(&bus)
            .filter(|n| !n.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("FR{bus}"))
    }

    /// The bus a signal key lives on, spelled the way the tables and legends
    /// name it. A FlexRay key's index is not a CAN channel, so it must not be
    /// looked up in the channel list.
    pub fn sig_bus_label(&self, key: &SigKey) -> String {
        match key {
            SigKey::Can { .. } => self
                .key_bus(key)
                .map(|ch| self.channel_name(ch))
                .unwrap_or_else(|| "CAN".to_string()),
            SigKey::Fr { .. } => self
                .key_bus(key)
                .map(|bus| self.fr_bus_name(bus))
                .unwrap_or_else(|| "FR".to_string()),
            SigKey::Eth { .. } => self
                .key_bus(key)
                .map(|bus| self.eth_bus_label(bus))
                .unwrap_or_else(|| "ETH".to_string()),
            SigKey::Derived { .. } => "Derived".to_string(),
        }
    }

    /// Adds a new bus, loads its default DBC, and pre-populates the
    /// generator. All on the bus via the command.
    pub fn add_channel(&mut self) {
        self.send(crate::bus::BusCommand::AddChannel);
    }

    /// Adds a CAN bus without a database, for raw monitoring.
    pub fn add_empty_channel(&mut self) {
        self.send(crate::bus::BusCommand::AddEmptyChannel);
    }

    /// Removes a bus and remaps every channel-indexed reference one step
    /// down. The bus remaps its own state (command `RemoveChannel`); this
    /// wrapper afterwards remaps the UI's window state, so both
    /// sides agree on the new indexing.
    pub fn remove_channel(&mut self, ch: usize) {
        // Mirror the command's refusal so the UI never remaps when
        // the bus did not.
        if self.snap.channel_count <= 1 {
            self.status = "at least one bus is required".to_string();
            return;
        }
        if ch >= self.snap.channel_count {
            return;
        }
        // The key names the cluster, so the removed channel is identified once
        // and every window drops exactly those rows; survivors keep their keys
        // and there is no renumbering to rewrite.
        let removed = self
            .snap
            .cluster_ids
            .can
            .get(ch)
            .copied()
            .map(crate::model::ClusterId);
        self.send(crate::bus::BusCommand::RemoveChannel { ch });
        // Window state that stores a bus index (hardware picks, replay maps,
        // Trace picks) still follows the shortened channel list.
        let remap = |c: u8| -> Option<u8> {
            if (c as usize) < ch {
                Some(c)
            } else if (c as usize) == ch {
                None
            } else {
                Some(c - 1)
            }
        };
        // The picker's remembered port travels with the bus it belongs to:
        // dropping the entry would send a surviving row back to showing the
        // list's first channel, which is the thing this map exists to avoid.
        self.hw_pick = self
            .hw_pick
            .iter()
            .filter_map(|(&b, &v)| remap(b).map(|nb| (nb, v)))
            .collect();
        // An ARXML-sourced CAN bus follows the same renumbering as its
        // channel: the source map is keyed by the channel index.
        self.can_arxml = std::mem::take(&mut self.can_arxml)
            .into_iter()
            .filter_map(|(bus, src)| remap(bus).map(|nb| (nb, src)))
            .collect();
        // Only a CAN pick carries a CAN channel number. A FlexRay pick names a
        // cluster, which adding or removing a CAN channel does not renumber --
        // it is kept as it is, exactly like a FlexRay curve's key.
        let remap_set = |set: &mut HashSet<crate::workspace::Pick>| {
            *set = set
                .drain()
                .filter_map(|p| match p {
                    crate::workspace::Pick::Can { ch, id } => {
                        remap(ch).map(|nc| crate::workspace::Pick::Can { ch: nc, id })
                    }
                    fr @ crate::workspace::Pick::Fr { .. } => Some(fr),
                    eth @ crate::workspace::Pick::Eth(_) => Some(eth),
                })
                .collect();
        };
        for w in &mut self.trace_windows {
            remap_set(&mut w.manual);
        }
        for w in &mut self.msg_windows {
            remap_set(&mut w.manual);
        }
        for w in &mut self.stats_windows {
            remap_set(&mut w.manual);
        }
        let gone = |key: &SigKey| matches!((removed, key.cluster()), (Some(r), Some(c)) if r == c);
        let remap_keys = |signals: &mut Vec<GfxSignal>| {
            // The removed cluster takes its curves; the channels that stay
            // keep their keys, so no surviving curve moves.
            signals.retain(|s| !gone(&s.key));
        };
        for g in &mut self.graphics {
            remap_keys(&mut g.signals);
        }
        for w in &mut self.values_windows {
            w.rows.retain(|row| !gone(&row.key));
        }
        // State Tracker rows carry signal keys too -- plus per-key state
        // maps (color memory, rules, overrides) that drop with the cluster.
        fn drop_key_map<V>(
            m: std::collections::HashMap<crate::observe::SigKey, V>,
            gone: &impl Fn(&crate::observe::SigKey) -> bool,
        ) -> std::collections::HashMap<crate::observe::SigKey, V> {
            m.into_iter().filter(|(k, _)| !gone(k)).collect()
        }
        for w in &mut self.state_trackers {
            remap_keys(&mut w.signals);
            w.color_slots = drop_key_map(std::mem::take(&mut w.color_slots), &gone);
            w.rules = drop_key_map(std::mem::take(&mut w.rules), &gone);
            w.overrides = drop_key_map(std::mem::take(&mut w.overrides), &gone);
        }

        let fix_scope = |s: &mut SigScope| {
            if let SigScope::Bus(b) = *s {
                *s = match (b as usize).cmp(&ch) {
                    std::cmp::Ordering::Equal => SigScope::All,
                    std::cmp::Ordering::Greater => SigScope::Bus(b - 1),
                    std::cmp::Ordering::Less => *s,
                };
            }
        };
        for w in &mut self.trace_windows {
            fix_scope(&mut w.scope);
        }
        for w in &mut self.msg_windows {
            fix_scope(&mut w.scope);
        }
        for w in &mut self.stats_windows {
            fix_scope(&mut w.scope);
        }
        // The status line ("bus CANx removed") came from the command.
    }

    /// Binds one Ethernet description to `bus`, merging frames with the files
    /// already bound there. Duplicates keep the first declaration and are
    /// reported to the Write log.
    pub fn add_eth_description(
        &mut self,
        bus: u8,
        source: crate::model::ClusterSource,
    ) -> Result<u8, String> {
        let bound = self
            .eth_sources
            .get(&bus)
            .is_some_and(|list| !list.is_empty());
        if self
            .eth_sources
            .get(&bus)
            .is_some_and(|list| list.contains(&source))
        {
            return Err(format!("{} is already bound", source_label(&source)));
        }
        let parsed = Self::parse_eth_source(&source)?;
        let frames = parsed.frames.len();
        let vlans: usize = parsed.clusters.iter().map(|c| c.vlans.len()).sum();
        let mut warnings = Vec::new();
        let db = match self.eth_buses.get(&bus).filter(|_| bound) {
            Some(existing) => {
                let mut base = (**existing).clone();
                warnings = base.merge(parsed);
                base
            }
            None => parsed,
        };
        let label = db
            .clusters
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| format!("ETH{bus}"));
        self.report_merge_warnings(&format!("ETH{bus}"), warnings);
        let pdus = db.pdus.len();
        let endpoints = db.endpoints.len();
        self.eth_sources.entry(bus).or_default().push(source);
        self.rebuild_someip_services();
        self.eth_buses.insert(bus, std::sync::Arc::new(db));
        self.push_eth_db_to_core();
        let count = self.eth_sources.get(&bus).map_or(0, Vec::len);
        self.status = format!(
            "ETH{bus}: bound `{label}` ({vlans} VLANs, {frames} frames, {pdus} PDUs, {endpoints} endpoints) from {count} description{}",
            if count == 1 { "" } else { "s" }
        );
        Ok(bus)
    }

    /// Drops one Ethernet description and rebuilds the bus from the rest.
    pub fn remove_eth_description(&mut self, bus: u8, path: &str, cluster: &str) {
        let source = description_source(path, (!cluster.is_empty()).then_some(cluster));
        let Some(list) = self.eth_sources.get_mut(&bus) else {
            return;
        };
        let before = list.len();
        list.retain(|item| item != &source);
        if list.len() == before {
            return;
        }
        if list.is_empty() {
            self.eth_buses
                .insert(bus, std::sync::Arc::new(crate::eth::db::EthDb::default()));
            self.push_eth_db_to_core();
            self.rebuild_someip_services();
            self.status = format!("ETH{bus}: removed {}", source_label(&source));
            return;
        }
        self.rebuild_eth_from_sources(bus);
        self.rebuild_someip_services();
        self.status = format!("ETH{bus}: removed {}", source_label(&source));
    }

    /// Rebuilds the SOME/IP catalog from every bound ARXML source, so
    /// removing or replacing one description cannot leave stale services.
    fn rebuild_someip_services(&mut self) {
        let mut services = std::collections::BTreeMap::new();
        for (bus, sources) in &self.eth_sources {
            for source in sources {
                let crate::model::ClusterSource::Arxml { path, .. } = source else {
                    continue;
                };
                let Ok(text) = std::fs::read_to_string(path) else {
                    continue;
                };
                let Ok(catalog) = crate::eth::arxml_service::scan(&text) else {
                    continue;
                };
                for mut service in catalog.services {
                    service.buses.push(*bus);
                    services
                        .entry(service.id)
                        .and_modify(|existing: &mut crate::eth::arxml_service::ServiceDef| {
                            if !existing.buses.contains(bus) {
                                existing.buses.push(*bus);
                            }
                        })
                        .or_insert(service);
                }
            }
        }
        self.someip_services.services = services.into_values().collect();
        self.send(crate::bus::BusCommand::SetSomeIpServices(
            self.someip_services.clone(),
        ));
    }

    fn rebuild_eth_from_sources(&mut self, bus: u8) {
        let sources = self.eth_sources.get(&bus).cloned().unwrap_or_default();
        let mut merged: Option<crate::eth::db::EthDb> = None;
        let mut warnings = Vec::new();
        for source in &sources {
            match Self::parse_eth_source(source) {
                Ok(parsed) => match &mut merged {
                    Some(base) => warnings.extend(base.merge(parsed)),
                    None => merged = Some(parsed),
                },
                Err(e) => self.log_status(
                    crate::bus::WriteKind::Error,
                    format!("ETH{bus}: {}: {e}", source_label(source)),
                ),
            }
        }
        self.report_merge_warnings(&format!("ETH{bus}"), warnings);
        match merged {
            Some(db) => {
                self.eth_buses.insert(bus, std::sync::Arc::new(db));
                self.push_eth_db_to_core();
            }
            None => self.remove_eth_bus(bus),
        }
    }

    /// The next free Ethernet bus index, the same "first gap" rule FlexRay uses.
    pub fn next_eth_bus(&self) -> Option<u8> {
        (0..=u8::MAX).find(|b| !self.eth_buses.contains_key(b))
    }

    /// Adds an empty FlexRay bus. It has no hardware and no frames until a
    /// description is bound to it, which is what makes bus-first binding work
    /// for the protocols whose bus index is not a CAN channel.
    pub fn add_flexray_bus(&mut self) -> Option<u8> {
        let bus = self.next_flexray_bus()?;
        self.ensure_flexray_bus(bus);
        self.status = format!("Added FlexRay bus FR{bus}");
        Some(bus)
    }

    /// Creates the empty bus at a specific index, preserving a project's
    /// sparse FlexRay numbering.
    pub fn ensure_flexray_bus(&mut self, bus: u8) {
        if self.fr_buses.contains_key(&bus) {
            return;
        }
        self.fr_buses
            .insert(bus, std::sync::Arc::new(crate::fr_db::FrDb::default()));
        self.fr_sources.entry(bus).or_default();
        self.push_fr_db_to_core();
    }

    /// Adds an empty Ethernet bus, the Ethernet twin of [`Self::add_flexray_bus`].
    pub fn add_eth_bus(&mut self) -> Option<u8> {
        let bus = self.next_eth_bus()?;
        self.ensure_eth_bus(bus);
        self.status = format!("Added Ethernet bus ETH{bus}");
        Some(bus)
    }

    /// Creates the empty bus at a specific index.
    pub fn ensure_eth_bus(&mut self, bus: u8) {
        if self.eth_buses.contains_key(&bus) {
            return;
        }
        self.eth_buses
            .insert(bus, std::sync::Arc::new(crate::eth::db::EthDb::default()));
        self.eth_sources.entry(bus).or_default();
        self.push_eth_db_to_core();
    }

    /// Reads an uploaded ARXML and lists its clusters for the binding chooser.
    pub fn scan_arxml(&mut self, path: &str) {
        let result = std::fs::read(path)
            .map_err(|e| format!("{path}: {e}"))
            .map(crate::dbc::text_from_bytes)
            .and_then(|text| crate::model::scan_clusters(&text));
        match result {
            Ok(clusters) if clusters.is_empty() => {
                self.arxml_scan = None;
                self.status = format!("{path}: no CAN, FlexRay or Ethernet cluster");
            }
            Ok(clusters) => {
                let count = clusters.len();
                self.arxml_scan = Some(ArxmlScan {
                    path: path.to_string(),
                    clusters: clusters
                        .into_iter()
                        .map(|cluster| {
                            let kind = match cluster.kind {
                                crate::model::ClusterKind::Can => "can",
                                crate::model::ClusterKind::FlexRay => "flexray",
                                crate::model::ClusterKind::Ethernet => "ethernet",
                            };
                            (kind.to_string(), cluster.name)
                        })
                        .collect(),
                });
                self.status = format!("{path}: {count} cluster(s) found");
            }
            Err(e) => {
                self.arxml_scan = None;
                self.fail(format!("ARXML scan failed: {e}"));
            }
        }
    }

    /// Appends a DBC to a CAN bus. Dropping it on the same bus twice is a
    /// no-op, mirroring the drop handler.
    pub fn add_can_dbc(&mut self, bus: u8, path: &str) {
        self.settle();
        let mut paths = self.can_paths(bus as usize);
        if paths.iter().any(|known| known == path) {
            self.status = format!("{path} is already bound");
            return;
        }
        paths.retain(|known| !known.trim().is_empty());
        paths.push(path.to_string());
        self.send(crate::bus::BusCommand::LoadDbc { ch: bus, paths });
        self.push_recent_dbc(path.to_string());
        self.status = format!("CAN{}: bound {}", bus + 1, file_label(path));
    }

    /// Drops one DBC from a CAN bus; the last one leaves a raw-monitoring bus.
    pub fn remove_can_dbc(&mut self, bus: u8, path: &str) {
        self.settle();
        let mut paths = self.can_paths(bus as usize);
        let before = paths.len();
        paths.retain(|known| known != path);
        if paths.len() == before {
            return;
        }
        self.send(crate::bus::BusCommand::LoadDbc { ch: bus, paths });
        self.status = format!("CAN{}: removed {}", bus + 1, file_label(path));
    }

    /// Binds one named CAN cluster to a bus. A bus may carry any number of
    /// ARXML descriptions: the merged document model is rebuilt from the
    /// whole ordered list each time, so removing one source never leaves the
    /// other files' structure behind by accident.
    pub fn load_can_arxml_on_bus(
        &mut self,
        path: &str,
        cluster: &str,
        bus: u8,
    ) -> Result<(), String> {
        if bus as usize >= self.snap.channel_count {
            return Err(format!("CAN bus {} does not exist", bus + 1));
        }
        let entry = (path.to_string(), cluster.to_string());
        let list = self.can_arxml.entry(bus).or_default();
        if list.contains(&entry) {
            return Err(format!("{path}: cluster `{cluster}` is already bound"));
        }
        list.push(entry);
        match self.rebuild_can_xml(bus) {
            Ok(()) => {
                self.status = format!("CAN{}: bound cluster `{cluster}`", bus + 1);
                Ok(())
            }
            Err(e) => {
                if let Some(list) = self.can_arxml.get_mut(&bus) {
                    list.retain(|item| item != &(path.to_string(), cluster.to_string()));
                }
                Err(e)
            }
        }
    }

    /// Drops one ARXML description from a bus and rebuilds the merged model.
    pub fn remove_can_arxml(&mut self, bus: u8, path: &str, cluster: &str) {
        let entry = (path.to_string(), cluster.to_string());
        let Some(list) = self.can_arxml.get_mut(&bus) else {
            return;
        };
        let before = list.len();
        list.retain(|item| item != &entry);
        if list.len() == before {
            return;
        }
        if list.is_empty() {
            self.can_arxml.remove(&bus);
        }
        match self.rebuild_can_xml(bus) {
            Ok(()) => self.status = format!("CAN{}: removed cluster `{cluster}`", bus + 1),
            Err(e) => self.status = format!("CAN{}: {e}", bus + 1),
        }
    }

    /// Re-imports every ARXML source bound to `bus` and hands the merged
    /// model plus the full source list to the core.
    fn rebuild_can_xml(&mut self, bus: u8) -> Result<(), String> {
        let list = self.can_arxml.get(&bus).cloned().unwrap_or_default();
        if list.is_empty() {
            self.send(crate::bus::BusCommand::SetChannelModel {
                ch: bus,
                comm: None,
                sources: Vec::new(),
            });
            return Ok(());
        }
        let mut merged: Option<crate::model::Comm> = None;
        for (path, cluster) in &list {
            let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            let text = crate::dbc::text_from_bytes(bytes);
            let comm = Self::can_arxml_comm(&text, path, cluster)
                .ok_or_else(|| format!("{path}: cluster `{cluster}` has no frames"))?;
            match &mut merged {
                Some(base) => base.merge_from(comm, crate::model::ClusterId(0)),
                None => merged = Some(comm),
            }
        }
        let sources: Vec<crate::model::ClusterSource> = list
            .iter()
            .map(|(path, cluster)| crate::model::ClusterSource::Arxml {
                path: path.clone(),
                cluster: cluster.clone(),
            })
            .collect();
        self.send(crate::bus::BusCommand::SetChannelModel {
            ch: bus,
            comm: merged.map(std::sync::Arc::new),
            sources,
        });
        Ok(())
    }

    /// Reads one CAN cluster into the unified model. The model is the only
    /// runtime source; there is no DBC-shaped intermediate table.
    fn can_arxml_comm(text: &str, path: &str, cluster: &str) -> Option<crate::model::Comm> {
        let source = crate::model::ClusterSource::Arxml {
            path: path.to_string(),
            cluster: cluster.to_string(),
        };
        let mut ids = crate::model::ElementIds::new();
        let outcome = crate::model::import_cluster(
            text,
            cluster,
            crate::model::ClusterId(0),
            &source,
            &mut ids,
        );
        (!outcome.comm.clusters.is_empty()).then_some(outcome.comm)
    }

    /// Reads one bound FlexRay description. An ARXML entry names its cluster;
    /// a FIBEX entry covers the whole file.
    fn parse_fr_source(source: &crate::model::ClusterSource) -> Result<crate::fr_db::FrDb, String> {
        let path = source
            .path()
            .ok_or_else(|| "a manual source has no file".to_string())?;
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let text = crate::dbc::text_from_bytes(bytes);
        match source {
            crate::model::ClusterSource::Arxml { cluster, .. } if !cluster.is_empty() => {
                crate::fr_db::FrDb::parse_cluster(&text, cluster)
            }
            _ => crate::fr_db::FrDb::parse(&text),
        }
    }

    /// Reads one bound Ethernet matrix.
    fn parse_eth_source(
        source: &crate::model::ClusterSource,
    ) -> Result<crate::eth::db::EthDb, String> {
        let path = source
            .path()
            .ok_or_else(|| "a manual source has no file".to_string())?;
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let text = crate::dbc::text_from_bytes(bytes);
        match source {
            crate::model::ClusterSource::Arxml { cluster, .. } if !cluster.is_empty() => {
                crate::eth::db::EthDb::parse_cluster(&text, cluster)
            }
            _ => crate::eth::db::EthDb::parse(&text),
        }
    }

    fn report_merge_warnings(&mut self, label: &str, warnings: Vec<String>) {
        for warning in warnings {
            self.log_status(
                crate::bus::WriteKind::Warning,
                format!("{label}: {warning}"),
            );
        }
    }

    /// Re-reads every ARXML cluster's model, for paths where the cluster ids
    /// were replaced after the load (project open restores persisted ids and
    /// rebuilds the adapter models, which drops the document's structure).
    pub(crate) fn reload_arxml_models(&mut self) {
        let buses: Vec<u8> = self.can_arxml.keys().copied().collect();
        for bus in buses {
            if let Err(e) = self.rebuild_can_xml(bus) {
                self.fail(format!("CAN{}: {e}", bus + 1));
            }
        }
    }

    pub fn remove_eth_bus(&mut self, bus: u8) {
        self.eth_sources.remove(&bus);
        self.rebuild_someip_services();
        if self.eth_buses.remove(&bus).is_some() {
            self.push_eth_db_to_core();
            self.status = format!("Removed Ethernet bus ETH{bus}");
        }
    }

    /// Copies the UI's parsed Ethernet matrices into the bus core,
    /// which decodes each arriving frame against the one for its own bus.
    pub(crate) fn push_eth_db_to_core(&mut self) {
        let dbs: std::collections::BTreeMap<u8, _> = self
            .eth_buses
            .iter()
            .map(|(b, c)| (*b, std::sync::Arc::clone(c)))
            .collect();
        let sources = self
            .eth_buses
            .keys()
            .map(|bus| {
                let list = self
                    .eth_sources
                    .get(bus)
                    .cloned()
                    .filter(|list| !list.is_empty())
                    .unwrap_or_else(|| {
                        let path = self.eth_description_path(*bus).unwrap_or_default();
                        let cluster = self.eth_cluster_label(*bus);
                        if path.trim().is_empty() {
                            vec![crate::model::ClusterSource::Manual]
                        } else {
                            vec![crate::model::ClusterSource::Arxml { path, cluster }]
                        }
                    });
                (*bus, list)
            })
            .collect();
        self.send(crate::bus::BusCommand::SetEthDbs { dbs, sources });
    }

    /// Sets the project's `FRAME-LENGTH` convention and tells the core, which
    /// matches arriving flows against it.
    pub fn set_eth_length_includes_header(&mut self, on: bool) {
        if self.eth_length_includes_header != on {
            self.eth_length_includes_header = on;
            self.send(crate::bus::BusCommand::SetEthLengthIncludesHeader(on));
        }
    }

    pub fn eth_bus_label(&self, bus: u8) -> String {
        format!("ETH{bus}")
    }

    /// The cluster name a FlexRay bus's descriptions give it: the first named
    /// ARXML cluster, else the merged schedule's own name.
    pub fn fr_cluster_label(&self, bus: u8) -> String {
        self.fr_sources
            .get(&bus)
            .and_then(|sources| description_cluster(sources))
            .filter(|name| !name.is_empty())
            .or_else(|| {
                self.fr_buses
                    .get(&bus)
                    .map(|db| db.params.name.clone())
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_default()
    }

    /// The same label rule for an Ethernet bus.
    pub fn eth_cluster_label(&self, bus: u8) -> String {
        self.eth_sources
            .get(&bus)
            .and_then(|sources| description_cluster(sources))
            .filter(|name| !name.is_empty())
            .or_else(|| {
                self.eth_buses
                    .get(&bus)
                    .and_then(|db| db.clusters.first())
                    .map(|cluster| cluster.name.clone())
            })
            .unwrap_or_default()
    }

    pub fn eth_db(&self, bus: u8) -> Option<&crate::eth::db::EthDb> {
        self.eth_buses.get(&bus).map(|cfg| cfg.as_ref())
    }

    /// The index a new FlexRay 路 takes: the first one with no description on
    /// it.
    pub fn next_flexray_bus(&self) -> Option<u8> {
        (0..=u8::MAX).find(|b| !self.fr_buses.contains_key(b))
    }

    /// The rows the Buses table lists: every 路 that exists as state --
    /// described, watched, or carrying traffic in the log being replayed. No
    /// speculative row: an index with nothing on it is not a bus, and a
    /// placeholder made the table look like it had buses the user never added.
    /// A cluster that only the log names is different -- it is real traffic that
    /// cannot be named yet, and giving it a description is what its row's
    /// `加载描述…` is for.
    #[cfg(test)]
    pub fn fr_bus_rows(&self) -> Vec<u8> {
        let mut buses: Vec<u8> = self
            .fr_buses
            .keys()
            .copied()
            .chain(self.snap.fr_watches.iter().map(|w| w.bus))
            .chain(self.snap.fr_loads.keys().copied())
            .collect();
        buses.sort_unstable();
        buses.dedup();
        buses
    }

    /// Binds one FlexRay description to `bus`, merging it with the files
    /// already there. The cluster timing must agree across every file -- two
    /// suppliers describing different schedules are two networks, not one.
    pub fn add_fr_description(
        &mut self,
        bus: u8,
        source: crate::model::ClusterSource,
    ) -> Result<u8, String> {
        if self.snap.fr_watches.iter().any(|w| w.bus == bus) {
            return Err(format!(
                "{} is attached: click {DETACH_LABEL} on its row before changing its descriptions",
                self.fr_bus_label(bus)
            ));
        }
        if self
            .fr_sources
            .get(&bus)
            .is_some_and(|list| list.contains(&source))
        {
            return Err(format!("{} is already bound", source_label(&source)));
        }
        let parsed = Self::parse_fr_source(&source)?;
        let mut warnings = Vec::new();
        let bound = self
            .fr_sources
            .get(&bus)
            .is_some_and(|list| !list.is_empty());
        let db = match self.fr_buses.get(&bus).filter(|_| bound) {
            Some(existing) => {
                let mut base = (**existing).clone();
                warnings = base.merge(parsed)?;
                base
            }
            None => parsed,
        };
        self.report_merge_warnings(&format!("FR{bus}"), warnings);
        self.fr_sources.entry(bus).or_default().push(source);
        self.fr_buses.insert(bus, std::sync::Arc::new(db));
        self.push_fr_db_to_core();
        let count = self.fr_sources.get(&bus).map_or(0, Vec::len);
        self.status = format!(
            "{}: {count} description{} bound",
            self.fr_bus_label(bus),
            if count == 1 { "" } else { "s" }
        );
        Ok(bus)
    }

    /// Drops one FlexRay description and rebuilds the bus from the rest.
    pub fn remove_fr_description(&mut self, bus: u8, path: &str, cluster: &str) {
        if self.snap.fr_watches.iter().any(|w| w.bus == bus) {
            self.status = format!(
                "{} is attached: click {DETACH_LABEL} before removing a description",
                self.fr_bus_label(bus)
            );
            return;
        }
        let source = description_source(path, (!cluster.is_empty()).then_some(cluster));
        let Some(list) = self.fr_sources.get_mut(&bus) else {
            return;
        };
        let before = list.len();
        list.retain(|item| item != &source);
        if list.len() == before {
            return;
        }
        if list.is_empty() {
            self.fr_buses
                .insert(bus, std::sync::Arc::new(crate::fr_db::FrDb::default()));
            self.push_fr_db_to_core();
            self.status = format!(
                "{}: removed {}",
                self.fr_bus_label(bus),
                source_label(&source)
            );
            return;
        }
        self.rebuild_fr_from_sources(bus);
        self.status = format!(
            "{}: removed {}",
            self.fr_bus_label(bus),
            source_label(&source)
        );
    }

    fn rebuild_fr_from_sources(&mut self, bus: u8) {
        let sources = self.fr_sources.get(&bus).cloned().unwrap_or_default();
        let mut merged: Option<crate::fr_db::FrDb> = None;
        let mut warnings = Vec::new();
        let mut failed = false;
        for source in &sources {
            match Self::parse_fr_source(source) {
                Ok(parsed) => match &mut merged {
                    Some(base) => match base.merge(parsed) {
                        Ok(items) => warnings.extend(items),
                        Err(e) => {
                            self.log_status(crate::bus::WriteKind::Error, format!("FR{bus}: {e}"));
                            failed = true;
                            break;
                        }
                    },
                    None => merged = Some(parsed),
                },
                Err(e) => {
                    self.log_status(
                        crate::bus::WriteKind::Error,
                        format!("FR{bus}: {}: {e}", source_label(source)),
                    );
                }
            }
        }
        self.report_merge_warnings(&format!("FR{bus}"), warnings);
        match merged {
            Some(db) if !failed => {
                self.fr_buses.insert(bus, std::sync::Arc::new(db));
                self.push_fr_db_to_core();
            }
            _ => self.remove_fr_bus(bus),
        }
    }

    /// Copies the UI's parsed FlexRay databases into the bus core, which
    /// decodes arriving FlexRay frames against the one for their own bus.
    pub(crate) fn push_fr_db_to_core(&mut self) {
        let dbs: std::collections::BTreeMap<u8, _> = self
            .fr_buses
            .iter()
            .map(|(b, c)| (*b, std::sync::Arc::clone(c)))
            .collect();
        let sources = self
            .fr_buses
            .keys()
            .map(|bus| {
                let list = self
                    .fr_sources
                    .get(bus)
                    .cloned()
                    .filter(|list| !list.is_empty())
                    .unwrap_or_else(|| {
                        let path = self.fr_description_path(*bus).unwrap_or_default();
                        if path.trim().is_empty() {
                            vec![crate::model::ClusterSource::Manual]
                        } else {
                            let cluster = self.fr_cluster_label(*bus);
                            vec![description_source(&path, Some(&cluster))]
                        }
                    });
                (*bus, list)
            })
            .collect();
        self.send(crate::bus::BusCommand::SetFrDbs { dbs, sources });
    }

    /// Closes one FlexRay 路's receive port and leaves the 路 alone: its
    /// description, its name, its send entries and every curve pointed at it
    /// stay where they are. The FR twin of a CAN row's `断开` -- and the step to
    /// take before loading a different description onto a watched 路, because
    /// its port was configured from the file already there.
    pub fn detach_flexray_watch(&mut self, bus: u8) {
        self.set_fr_watch(bus, None, "");
    }

    /// Deletes one FlexRay 路: its port, its cluster description, and every
    /// reference to it on either side of the core. The other 路 keep their
    /// indexes -- a cluster number is an identity, not a list position (see
    /// [`crate::bus::BusCore::remove_fr_bus`]) -- so this is a pure drop, with
    /// no renumbering to get wrong anywhere.
    ///
    /// Two things deliberately survive, because both are *typed* references to
    /// an index rather than a table keyed by it, and silently editing what the
    /// user typed is the worse answer: a script's `on fr 1 slot 5` /
    /// `fr_sig(1, ..)` source text, and the record filter's `FR1:5`. Each names
    /// a cluster that now has no description and no port, so it matches nothing
    /// -- and if a new 路 later takes the freed index, they apply to it, which
    /// is what the (visible) text says.
    pub fn remove_fr_bus(&mut self, bus: u8) {
        // Resolved before the maps go, because the status line names the 路 the
        // way the user did.
        let label = self.fr_bus_label(bus);
        let removed = self
            .snap
            .cluster_ids
            .fr
            .get(&bus)
            .copied()
            .map(crate::model::ClusterId);
        self.fr_buses.remove(&bus);
        self.fr_sources.remove(&bus);
        self.fr_names.remove(&bus);
        // The picker's remembered port goes with the row: it echoes a choice
        // about a 路 that no longer exists, and a later 路 on the freed index
        // should not open showing this one's port.
        self.fr_pick.remove(&bus);
        // Descriptions move as one map, so the core forgets this 路 here; the
        // command below carries everything keyed by its index that the core
        // holds. Its status line is the bar's final word -- a message written
        // here instead would be overwritten by it a frame later once the core
        // runs on its own thread.
        self.push_fr_db_to_core();
        self.reset_fr_scope(bus);
        let on_bus = |k: &SigKey| matches!(removed, Some(cluster) if k.cluster() == Some(cluster));
        let on_bus_pick = |p: &crate::workspace::Pick| matches!(p, crate::workspace::Pick::Fr { bus: b, .. } if *b == bus);
        for w in &mut self.trace_windows {
            w.manual.retain(|p| !on_bus_pick(p));
        }
        for w in &mut self.msg_windows {
            w.manual.retain(|p| !on_bus_pick(p));
        }
        for w in &mut self.stats_windows {
            w.manual.retain(|p| !on_bus_pick(p));
        }
        for g in &mut self.graphics {
            g.signals.retain(|s| !on_bus(&s.key));
        }
        for w in &mut self.values_windows {
            w.rows.retain(|row| !on_bus(&row.key));
        }
        // State Tracker rows carry the key plus per-key memory that means
        // nothing once the signal it describes is gone.
        for w in &mut self.state_trackers {
            w.signals.retain(|s| !on_bus(&s.key));
            w.color_slots.retain(|k, _| !on_bus(k));
            w.rules.retain(|k, _| !on_bus(k));
            w.overrides.retain(|k, _| !on_bus(k));
        }
        self.send(crate::bus::BusCommand::RemoveFrBus { bus, label });
    }

    /// A window left pointing at a cluster that no longer exists would show an
    /// unexplained empty table, so its scope goes back to All buses -- what
    /// `remove_bus` does for a CAN channel. Only called when the whole 路 goes
    /// away: [`Self::detach_flexray_watch`] deliberately leaves scopes alone,
    /// because the 路 and its description are still there to be looked at.
    fn reset_fr_scope(&mut self, bus: u8) {
        let drop_bus = |s: &mut SigScope| {
            if matches!(*s, SigScope::FrBus(b) if b == bus) {
                *s = SigScope::All;
            }
        };
        for w in &mut self.trace_windows {
            drop_bus(&mut w.scope);
        }
        for w in &mut self.msg_windows {
            drop_bus(&mut w.scope);
        }
        for w in &mut self.stats_windows {
            drop_bus(&mut w.scope);
        }
    }

    /// Opens a watch for a bus whose description is already loaded, taking the
    /// cluster configuration from that bus's own file -- the route that needs
    /// no second file picker.
    pub fn attach_fr_watch_on(&mut self, bus: u8, channel_index: i32) {
        let Some(path) = self.fr_description_path(bus) else {
            self.status = format!(
                "{} has no cluster description; cannot attach",
                self.fr_bus_label(bus)
            );
            return;
        };
        self.set_fr_watch(bus, Some(channel_index), &path);
    }

    /// Opens a file dropped onto the window: a DBC goes into the first
    /// bus, an ASC becomes the replay log.
    #[cfg(test)]
    pub fn open_dropped(&mut self, path: &std::path::Path) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("dbc") => {
                // Dropping a DBC onto the window **attaches** it to the
                // first bus as an extra database (the primary stays).
                // Replacing the primary goes through "Open..." instead.
                let mut paths = self
                    .snap
                    .channels
                    .first()
                    .map(|c| c.dbc_paths.clone())
                    .unwrap_or_default();
                let p = path.to_string_lossy().into_owned();
                if !paths.contains(&p) {
                    paths.push(p.clone());
                }
                self.send(crate::bus::BusCommand::LoadDbc { ch: 0, paths });
                if self.snap.channels.first().is_some_and(|c| c.dbc.is_some()) {
                    self.push_recent_dbc(p);
                }
            }
            Some("asc") | Some("blf") | Some("mf4") => {
                self.load_log(&path.to_string_lossy());
            }
            Some("arxml") => {
                self.status =
                    "open an ARXML from a bus row so its cluster can be chosen".to_string();
            }
            _ => {
                let name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.status = format!("unsupported file: {name}");
            }
        }
    }

    pub fn set_bus_counter(&mut self, n: usize) {
        self.send(crate::bus::BusCommand::SetBusCounter(n));
    }
}
