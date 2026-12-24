//! The recorder: the open file's lifetime plus the Record checkbox's
//! intent state. The backend follows the path's extension — `.blf`
//! writes Vector's binary container format, anything else writes ASC.

use crate::can::frame::CanFrame;
use crate::log::AscWriter;
use crate::log::blf::BlfWriter;
use crate::log::pcap::PcapWriter;

enum Backend {
    Asc(AscWriter),
    Blf(BlfWriter),
}

/// Which traffic the file is allowed to contain, in the two numbering spaces a
/// mixed session has. Empty on both sides records everything. A CAN entry is
/// `(id, extended)` -- the record filter has never distinguished channels, and
/// a FlexRay entry is `(bus, slot)`, because that is how every table in here
/// names a FlexRay arrival.
///
/// The two halves stay apart on purpose: `13` is a CAN id and a slot number at
/// once, so a filter that folded them would let a CAN entry admit a FlexRay row
/// (or drop one) with no way to tell the user which bus it decided on.
/// One Ethernet flow whitelist entry. Every field except the bus is optional;
/// unset means "any value" so `ETH0:0800` matches every IPv4 flow on bus 0 and
/// `ETH1:*:vlan=100` every tagged frame in VLAN 100 on bus 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EthFilterEntry {
    pub bus: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ethertype: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vlan: Option<EthVlanMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<[u8; 6]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst: Option<[u8; 6]>,
    /// Payload length as [`crate::eth::EthFrame::len`] reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<usize>,
}

/// VLAN comparison for an [`EthFilterEntry`]: a specific tag id or explicitly
/// untagged (`vlan=none`); absent on the entry means either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EthVlanMatch {
    Id(u16),
    Untagged,
}

impl EthFilterEntry {
    pub fn matches_frame(&self, f: &crate::eth::EthFrame) -> bool {
        self.matches_flow(f.bus, f.vlan, f.src, f.dst, f.ethertype, f.len())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn matches_flow(
        &self,
        bus: u8,
        vlan: Option<u16>,
        src: [u8; 6],
        dst: [u8; 6],
        ethertype: u16,
        len: usize,
    ) -> bool {
        self.bus == bus
            && self.ethertype.is_none_or(|want| want == ethertype)
            && self.vlan.is_none_or(|want| match want {
                EthVlanMatch::Id(id) => vlan == Some(id),
                EthVlanMatch::Untagged => vlan.is_none(),
            })
            && self.src.is_none_or(|want| want == src)
            && self.dst.is_none_or(|want| want == dst)
            && self.len.is_none_or(|want| want == len)
    }

    /// Narrows two Ethernet entries into one intersection; returns `None`
    /// when any field contradicts (for example bus 0 vs bus 1 or VLAN 10 vs
    /// VLAN 20).
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        if self.bus != other.bus {
            return None;
        }
        fn narrow<T: PartialEq + Copy>(a: Option<T>, b: Option<T>) -> Option<Option<T>> {
            match (a, b) {
                (Some(x), Some(y)) if x != y => None,
                (Some(x), _) => Some(Some(x)),
                (None, Some(y)) => Some(Some(y)),
                (None, None) => Some(None),
            }
        }
        Some(Self {
            bus: self.bus,
            ethertype: narrow(self.ethertype, other.ethertype)?,
            vlan: narrow(self.vlan, other.vlan)?,
            src: narrow(self.src, other.src)?,
            dst: narrow(self.dst, other.dst)?,
            len: narrow(self.len, other.len)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordFilter {
    /// `(channel, id, extended)`; `channel = None` means any CAN channel.
    pub can: Vec<(Option<u8>, u32, bool)>,
    pub fr: Vec<(u8, u16)>,
    /// An intersection of two non-empty CAN whitelists can be unsatisfiable;
    /// an empty `can` list alone means "any CAN", so the empty set needs its
    /// own flag. Absent (false) for filters that never intersected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deny_can: bool,
    /// Same as [`Self::deny_can`] for the FlexRay half.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deny_fr: bool,
    /// Ethernet flow whitelist; empty means every Ethernet frame is recorded
    /// (a CAN/FR-only filter must not silently drop the Ethernet sidecar).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eth: Vec<EthFilterEntry>,
    /// Same unsatisfiable-intersection flag for the Ethernet half.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deny_eth: bool,
}

impl RecordFilter {
    /// A CAN-only whitelist: the shape this filter had before it could name a
    /// FlexRay slot, and what a caller that only cares about CAN still wants.
    #[cfg(test)]
    pub fn can(ids: Vec<(u32, bool)>) -> Self {
        Self {
            can: ids.into_iter().map(|(id, ext)| (None, id, ext)).collect(),
            fr: Vec::new(),
            ..Self::default()
        }
    }

    pub fn admits_can(&self, channel: u8, id: u32, extended: bool) -> bool {
        if self.deny_can {
            return false;
        }
        // A filter that names only FlexRay slots says nothing about CAN frames:
        // it is a whitelist of what to record, not a switch that mutes the
        // other bus -- ticking "FR0:13" must not silently lose the CAN trace.
        self.can.is_empty()
            || self.can.iter().any(|(bus, id2, ext)| {
                id2 == &id && ext == &extended && bus.is_none_or(|bus| bus == channel)
            })
    }

    pub fn admits_fr(&self, bus: u8, slot: u16) -> bool {
        if self.deny_fr {
            return false;
        }
        self.fr.is_empty() || self.fr.contains(&(bus, slot))
    }

    pub fn admits_eth(&self, frame: &crate::eth::EthFrame) -> bool {
        if self.deny_eth {
            return false;
        }
        self.eth.is_empty() || self.eth.iter().any(|entry| entry.matches_frame(frame))
    }

    /// Narrows this whitelist by another one: a frame is admitted only when
    /// both filters admit it. An empty half on either side is the identity for
    /// that protocol; intersecting two disjoint non-empty halves yields the
    /// empty set (deny flag), not the identity.
    pub fn intersect(&self, other: &Self) -> Self {
        let (can, deny_can) = if self.deny_can || other.deny_can {
            (Vec::new(), true)
        } else {
            match (self.can.is_empty(), other.can.is_empty()) {
                (true, true) => (Vec::new(), false),
                (true, false) => (other.can.clone(), false),
                (false, true) => (self.can.clone(), false),
                (false, false) => {
                    let mut out = Vec::new();
                    for &(ca, ida, exta) in &self.can {
                        for &(cb, idb, extb) in &other.can {
                            if ida != idb || exta != extb {
                                continue;
                            }
                            let channel = match (ca, cb) {
                                (Some(a), Some(b)) if a != b => continue,
                                (Some(a), _) => Some(a),
                                (_, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            let entry = (channel, ida, exta);
                            if !out.contains(&entry) {
                                out.push(entry);
                            }
                        }
                    }
                    let deny = out.is_empty();
                    (out, deny)
                }
            }
        };
        let (fr, deny_fr) = if self.deny_fr || other.deny_fr {
            (Vec::new(), true)
        } else if self.fr.is_empty() {
            (other.fr.clone(), false)
        } else if other.fr.is_empty() {
            (self.fr.clone(), false)
        } else {
            let common: Vec<(u8, u16)> = self
                .fr
                .iter()
                .copied()
                .filter(|entry| other.fr.contains(entry))
                .collect();
            let deny = common.is_empty();
            (common, deny)
        };
        let (eth, deny_eth) = if self.deny_eth || other.deny_eth {
            (Vec::new(), true)
        } else if self.eth.is_empty() {
            (other.eth.clone(), false)
        } else if other.eth.is_empty() {
            (self.eth.clone(), false)
        } else {
            let mut out: Vec<EthFilterEntry> = Vec::new();
            for a in &self.eth {
                for b in &other.eth {
                    if let Some(entry) = a.intersect(b)
                        && !out.contains(&entry)
                    {
                        out.push(entry);
                    }
                }
            }
            let deny = out.is_empty();
            (out, deny)
        };
        Self {
            can,
            fr,
            deny_can,
            deny_fr,
            eth,
            deny_eth,
        }
    }
}

/// Owns the open file while recording. The checkbox intent
/// (`recording`) is deliberately separate from the open file (`writer`):
/// ticking Record while stopped only arms the intent -- the file itself is
/// created by the next measurement start, so an armed checkbox never leaves
/// an empty record behind.
/// Persisted recorder module settings.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecorderSpec {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default = "true_default")]
    pub enabled: bool,
    #[serde(default)]
    pub record_path: String,
    #[serde(default)]
    pub filter: RecordFilter,
    #[serde(default)]
    pub filter_text: String,
}

fn true_default() -> bool {
    true
}

pub struct Recorder {
    /// Stable module id; ids are not ordered by importance.
    pub id: u32,
    /// User-facing module name.
    pub name: String,
    /// A disconnected module keeps its settings but writes nothing.
    pub enabled: bool,
    writer: Option<Backend>,
    /// Ethernet sidecar (or the main `.pcap` when that extension is chosen).
    eth: Option<PcapWriter>,
    /// Path the sidecar gets when the first Ethernet frame arrives. Empty until
    /// then, so a pure CAN/FR run does not leave an empty `.eth.pcap` behind.
    eth_path: Option<String>,
    pub recording: bool,
    /// Base path as typed; the actual file gets a date-time suffix.
    pub record_path: String,
    /// The dated path of the most recent CAN/FR recording.
    pub last_record: String,
    /// The dated path of the matching Ethernet PCAP.
    pub last_eth_record: String,
    /// Monotonic per-session counter for `{index}` field codes.
    record_counter: u64,
    /// Optional whitelist for the file. The filter gates the file's contents
    /// only -- trace, aggregates, and the spec always see the whole bus.
    pub filter: RecordFilter,
    /// Source text for the filter editor, kept with the module.
    pub filter_text: String,
    /// Runtime diagnostics for the current recording: wire events written,
    /// events rejected by the filter, failed writes and the most recent error.
    pub frames_written: u64,
    pub frames_filtered: u64,
    pub write_errors: u64,
    pub last_error: String,
}

impl Recorder {
    pub fn new() -> Self {
        Self::module(1, "Record 1")
    }

    pub fn module(id: u32, name: &str) -> Self {
        Recorder {
            id,
            name: name.to_string(),
            enabled: true,
            writer: None,
            eth: None,
            eth_path: None,
            recording: false,
            record_path: String::new(),
            last_record: String::new(),
            last_eth_record: String::new(),
            record_counter: 0,
            filter: RecordFilter::default(),
            filter_text: String::new(),
            frames_written: 0,
            frames_filtered: 0,
            write_errors: 0,
            last_error: String::new(),
        }
    }

    fn note_write_error(&mut self, message: String) {
        self.write_errors = self.write_errors.saturating_add(1);
        self.last_error = message;
    }

    /// Whether a frame belongs in the file under the current filter.
    pub fn admits(&self, f: &CanFrame) -> bool {
        self.filter.admits_can(f.channel, f.id, f.extended)
    }

    /// Writes one frame if a recording is open and the frame passes the
    /// record filter; a no-op otherwise.
    pub fn write(&mut self, f: &CanFrame) {
        if !self.enabled {
            return;
        }
        if !self.admits(f) {
            self.frames_filtered = self.frames_filtered.saturating_add(1);
            return;
        }
        let result = match &mut self.writer {
            Some(Backend::Asc(w)) => w.write(f),
            Some(Backend::Blf(w)) => {
                w.write(f);
                Ok(())
            }
            None => return,
        };
        match result {
            Ok(()) => self.frames_written = self.frames_written.saturating_add(1),
            Err(error) => self.note_write_error(format!("ASC write failed: {error}")),
        }
    }

    /// FlexRay rows for the open recording, gated by the same filter as the CAN
    /// frames -- which it now can be, since a filter entry names its bus
    /// ([`RecordFilter`]). A row that has no frame name loses it in ASC, and
    /// every row comes back on bus 0 -- the log has no place for either, exactly
    /// as in BLF.
    pub fn write_fr(&mut self, r: &crate::trace::FrRow) {
        if !self.enabled {
            return;
        }
        if !self.filter.admits_fr(r.bus, r.slot) {
            self.frames_filtered = self.frames_filtered.saturating_add(1);
            return;
        }
        let result = match &mut self.writer {
            Some(Backend::Asc(w)) => w.write_fr(r),
            Some(Backend::Blf(w)) => {
                w.write_fr(r);
                Ok(())
            }
            None => return,
        };
        match result {
            Ok(()) => self.frames_written = self.frames_written.saturating_add(1),
            Err(error) => self.note_write_error(format!("ASC write failed: {error}")),
        }
    }

    /// Writes one Ethernet frame to the PCAP sidecar and the ASC/BLF main
    /// file, gated by the filter's Ethernet flow whitelist. A CAN/FR-only
    /// filter leaves `eth` empty and records every Ethernet frame as before;
    /// a rejected frame does not create an empty sidecar.
    /// One entry point for every protocol's wire event.
    pub fn write_event(&mut self, event: &crate::bus::BusEvent<'_>) {
        match event {
            crate::bus::BusEvent::Can(frame) => self.write(frame),
            crate::bus::BusEvent::Fr(row) => self.write_fr(row),
            crate::bus::BusEvent::Eth(frame) => self.write_eth(frame),
        }
    }

    pub fn write_eth(&mut self, f: &crate::eth::EthFrame) {
        if !self.enabled {
            return;
        }
        if !self.filter.admits_eth(f) {
            self.frames_filtered = self.frames_filtered.saturating_add(1);
            return;
        }
        let mut wrote = false;
        match &mut self.writer {
            Some(Backend::Blf(writer)) => {
                writer.write_eth(f);
                wrote = true;
            }
            Some(Backend::Asc(writer)) => match writer.write_eth(f) {
                Ok(()) => wrote = true,
                Err(error) => self.note_write_error(format!("ASC Ethernet write failed: {error}")),
            },
            None => {}
        }
        if self.eth.is_none()
            && let Some(path) = self.eth_path.clone()
        {
            match PcapWriter::create(&path) {
                Ok(writer) => {
                    self.eth = Some(writer);
                    self.last_eth_record = path;
                }
                Err(error) => {
                    self.note_write_error(format!("PCAP create failed: {error}"));
                    if wrote {
                        self.frames_written = self.frames_written.saturating_add(1);
                    }
                    return;
                }
            }
        }
        if let Some(writer) = &mut self.eth {
            match writer.write(f) {
                Ok(()) => wrote = true,
                Err(error) => self.note_write_error(format!("PCAP write failed: {error}")),
            }
        }
        if wrote {
            self.frames_written = self.frames_written.saturating_add(1);
        }
    }

    /// Pushes the open file's buffer to disk. Called at the end of every
    /// measurement step, so the file grows while the recording runs: a person
    /// watching it (or a process that dies before Stop) should see the frames
    /// that were already on the bus, not a 144-byte stub.
    pub fn flush(&mut self) {
        if let Some(writer) = &mut self.eth {
            writer.flush();
        }
        match &mut self.writer {
            Some(Backend::Asc(w)) => {
                w.flush().ok();
            }
            Some(Backend::Blf(w)) => w.flush(),
            None => {}
        }
    }

    /// Closes the file, if any. Recorded data stays; only the handle goes.
    pub fn close(&mut self) {
        self.eth_path = None;
        if let Some(writer) = self.eth.take() {
            writer.finish();
        }
        if let Some(w) = self.writer.take() {
            match w {
                Backend::Asc(w) => w.finish().ok(),
                Backend::Blf(w) => w.finish().ok(),
            };
        }
    }

    /// Opens the dated file derived from `record_path`. `.blf`/`.asc` write
    /// the CAN/FR container and create an Ethernet PCAP sidecar on the first
    /// Ethernet frame; `.pcap` writes Ethernet only. Returns the opened main
    /// path, or the error text.
    pub fn open(&mut self) -> Result<String, String> {
        self.close();
        self.frames_written = 0;
        self.frames_filtered = 0;
        self.write_errors = 0;
        self.last_error.clear();
        self.eth_path = None;
        self.last_eth_record.clear();
        let b = self.record_path.trim();
        let lower = b.to_ascii_lowercase();
        if lower.ends_with(".pcapng") {
            return Err("Ethernet recording writes classic .pcap, not .pcapng".to_string());
        }
        let (blf, pcap, cut) = if lower.ends_with(".blf") {
            (true, false, 4)
        } else if lower.ends_with(".asc") {
            (false, false, 4)
        } else if lower.ends_with(".pcap") {
            (false, true, 5)
        } else {
            (false, false, 0)
        };
        let base_raw = &b[..b.len() - cut];
        let has_codes = base_raw.contains("{date}")
            || base_raw.contains("{time}")
            || base_raw.contains("{index}");
        self.record_counter = self.record_counter.saturating_add(1);
        let now = chrono::Local::now();
        let index = self.record_counter;
        let expanded = base_raw
            .replace("{date}", &now.format("%Y%m%d").to_string())
            .replace("{time}", &now.format("%H%M%S").to_string())
            .replace("{index}", &format!("{index:03}"));
        let base = if expanded.is_empty() {
            "record".to_string()
        } else {
            expanded
        };
        let ext = if pcap {
            "pcap"
        } else if blf {
            "blf"
        } else {
            "asc"
        };
        let stem = if has_codes {
            base
        } else {
            format!("{base}_{}", now.format("%Y%m%d_%H%M%S"))
        };
        let mut path = format!("{stem}.{ext}");
        let mut seq = 2;
        while std::path::Path::new(&path).exists() {
            path = format!("{stem}_{seq}.{ext}");
            seq += 1;
        }
        if let Some(parent) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("record folder unavailable: {e}"))?;
        }
        if pcap {
            self.eth = Some(PcapWriter::create(&path).map_err(|e| e.to_string())?);
            self.last_eth_record = path.clone();
            self.last_record = path.clone();
            return Ok(path);
        }
        let mut eth_path = format!("{stem}.eth.pcap");
        let mut eth_seq = 2;
        while std::path::Path::new(&eth_path).exists() {
            eth_path = format!("{stem}.eth_{eth_seq}.pcap");
            eth_seq += 1;
        }
        // The file itself is created by write_eth; a CAN-only run leaves no
        // empty sidecar behind.
        self.eth_path = Some(eth_path);
        self.writer = Some(if blf {
            Backend::Blf(BlfWriter::create(&path).map_err(|e| e.to_string())?)
        } else {
            Backend::Asc(AscWriter::new(&path).map_err(|e| e.to_string())?)
        });
        self.last_record = path.clone();
        Ok(path)
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("roxy-can-recorder-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn field_codes_expand_in_record_names() {
        let dir = temp_dir("codes");
        let mut rec = Recorder::new();
        rec.record_path = dir
            .join("drive_{date}_{time}_{index}.blf")
            .to_string_lossy()
            .into_owned();
        let path = rec.open().unwrap();
        rec.close();
        assert!(!path.contains('{'), "field codes were left literal: {path}");
        assert!(path.ends_with("_001.blf"), "index code: {path}");
        assert!(std::path::Path::new(&path).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn repeated_starts_never_reuse_a_path() {
        let dir = temp_dir("unique");
        let mut rec = Recorder::new();
        rec.record_path = dir.join("same.asc").to_string_lossy().into_owned();
        let first = rec.open().unwrap();
        rec.close();
        let second = rec.open().unwrap();
        rec.close();
        assert_ne!(first, second, "each start opens a fresh file");
        assert!(std::path::Path::new(&first).exists());
        assert!(std::path::Path::new(&second).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pcap_recording_writes_ethernet_frames() {
        let dir = temp_dir("eth-pcap");
        let mut rec = Recorder::new();
        rec.recording = true;
        rec.record_path = dir.join("eth.pcap").to_string_lossy().into_owned();
        let path = rec.open().unwrap();
        assert!(path.ends_with(".pcap"));
        let frame = crate::eth::EthFrame::session(1_000, 0, Some(7), 0x0800, [1, 2, 3, 4]);
        rec.write_eth(&frame);
        rec.close();
        assert!(std::path::Path::new(&path).exists());
        let data = std::fs::read(&path).unwrap();
        assert!(data.len() > 24, "PCAP header + one record");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn asc_recording_writes_the_ethernet_sidecar_only_when_needed() {
        let dir = temp_dir("eth-sidecar");
        let mut rec = Recorder::new();
        rec.recording = true;
        rec.record_path = dir.join("mixed.asc").to_string_lossy().into_owned();
        let path = rec.open().unwrap();
        assert!(path.ends_with(".asc"));
        assert!(
            rec.last_eth_record.is_empty(),
            "a CAN/FR-only run must not leave an empty sidecar"
        );
        assert!(
            !std::fs::read_dir(&dir).unwrap().any(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "pcap")),
            "no pcap before the first Ethernet frame"
        );

        let frame = crate::eth::EthFrame::session(1_000, 0, Some(7), 0x0800, [1, 2, 3, 4]);
        rec.write_eth(&frame);
        assert!(rec.last_eth_record.ends_with(".eth.pcap"));
        assert!(std::path::Path::new(&rec.last_eth_record).exists());
        rec.close();
        let main = std::fs::read_to_string(&path).unwrap();
        assert!(
            main.contains(" ETH "),
            "the ASC main file carries the Ethernet line too"
        );
        let data = std::fs::read(&rec.last_eth_record).unwrap();
        assert!(data.len() > 24, "PCAP header + one record");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recorder_tracks_written_filtered_and_reset_diagnostics() {
        let dir = temp_dir("diagnostics");
        let mut rec = Recorder::new();
        rec.record_path = dir.join("count.asc").to_string_lossy().into_owned();
        let path = rec.open().unwrap();
        rec.filter = RecordFilter::can(vec![(0x100, false)]);
        let frame = |id: u32| crate::can::frame::CanFrame {
            t_us: 0,
            channel: 0,
            id,
            extended: false,
            len: 0,
            data: [0; crate::can::frame::MAX_CAN_FD_LEN],
            dir: crate::can::frame::Direction::Rx,
            flags: crate::can::frame::FrameFlags::NONE,
        };
        rec.write(&frame(0x100));
        rec.write(&frame(0x100));
        rec.write(&frame(0x200));
        rec.close();
        assert_eq!(rec.frames_written, 2);
        assert_eq!(rec.frames_filtered, 1);
        assert_eq!(rec.write_errors, 0);
        assert!(std::fs::metadata(&path).is_ok());

        rec.record_path = dir.join("next.asc").to_string_lossy().into_owned();
        rec.open().unwrap();
        assert_eq!(rec.frames_written, 0);
        assert_eq!(rec.frames_filtered, 0);
        assert!(rec.last_error.is_empty());
        rec.close();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn eth_record_filter_gates_sidecar_creation_and_intersects_flows() {
        use crate::eth::EthFrame;
        let dir = temp_dir("eth-filter");
        let mut rec = Recorder::new();
        rec.recording = true;
        rec.record_path = dir.join("filtered.asc").to_string_lossy().into_owned();
        rec.filter = RecordFilter {
            eth: vec![EthFilterEntry {
                bus: 1,
                ethertype: Some(0x0800),
                vlan: Some(EthVlanMatch::Id(100)),
                src: None,
                dst: None,
                len: None,
            }],
            ..RecordFilter::default()
        };
        let main_path = rec.open().unwrap();
        let rejected = EthFrame::session(1_000, 0, Some(7), 0x0800, [1, 2, 3, 4]);
        rec.write_eth(&rejected);
        assert_eq!(rec.frames_filtered, 1);
        assert_eq!(rec.frames_written, 0);
        assert!(
            rec.last_eth_record.is_empty(),
            "a filtered-out Ethernet frame must not create an empty sidecar"
        );
        let admitted = EthFrame::session(2_000, 1, Some(100), 0x0800, [1, 2, 3, 4]);
        rec.write_eth(&admitted);
        assert_eq!(rec.frames_written, 1);
        assert!(rec.last_eth_record.ends_with(".eth.pcap"));
        assert!(std::path::Path::new(&rec.last_eth_record).exists());
        rec.close();
        assert!(std::path::Path::new(&main_path).exists());
        std::fs::remove_dir_all(&dir).ok();

        let broad = RecordFilter {
            eth: vec![EthFilterEntry {
                bus: 1,
                ethertype: Some(0x0800),
                vlan: None,
                src: None,
                dst: None,
                len: None,
            }],
            ..RecordFilter::default()
        };
        let narrow = RecordFilter {
            eth: vec![EthFilterEntry {
                bus: 1,
                ethertype: None,
                vlan: Some(EthVlanMatch::Id(100)),
                src: None,
                dst: None,
                len: Some(4),
            }],
            ..RecordFilter::default()
        };
        let both = broad.intersect(&narrow);
        assert_eq!(
            both.eth,
            vec![EthFilterEntry {
                bus: 1,
                ethertype: Some(0x0800),
                vlan: Some(EthVlanMatch::Id(100)),
                src: None,
                dst: None,
                len: Some(4),
            }]
        );
        assert!(both.admits_eth(&EthFrame::session(
            1_000,
            1,
            Some(100),
            0x0800,
            [1, 2, 3, 4]
        )));
        assert!(
            !both.admits_eth(&EthFrame::session(
                1_000,
                1,
                Some(100),
                0x86DD,
                [1, 2, 3, 4]
            )),
            "the narrow ethertype still filters the intersection"
        );
        let conflict = RecordFilter {
            eth: vec![EthFilterEntry {
                bus: 1,
                ethertype: Some(0x0800),
                vlan: Some(EthVlanMatch::Id(200)),
                src: None,
                dst: None,
                len: None,
            }],
            ..RecordFilter::default()
        };
        let disjoint = narrow.intersect(&conflict);
        assert!(disjoint.deny_eth);
        assert!(!disjoint.admits_eth(&admitted));
        assert!(
            disjoint.admits_can(0, 0x100, false),
            "an empty CAN half still records all CAN"
        );
    }

    #[test]
    fn record_filter_intersection_keeps_only_frames_both_halves_admit() {
        let id_only = RecordFilter {
            can: vec![(None, 0x100, false), (None, 0x200, false)],
            fr: vec![],
            ..RecordFilter::default()
        };
        let bus_only = RecordFilter {
            can: vec![(Some(0), 0x100, false)],
            fr: vec![(0, 13)],
            ..RecordFilter::default()
        };
        let both = id_only.intersect(&bus_only);
        assert_eq!(both.can, vec![(Some(0), 0x100, false)]);
        assert_eq!(both.fr, vec![(0, 13)]);
        assert!(both.admits_can(0, 0x100, false));
        assert!(!both.admits_can(1, 0x100, false));
        assert!(!both.admits_can(0, 0x200, false));
        assert!(both.admits_fr(0, 13));
        assert!(!both.admits_fr(0, 14));

        let ids_100 = RecordFilter::can(vec![(0x100, false)]);
        let ids_200 = RecordFilter::can(vec![(0x200, false)]);
        let disjoint = ids_100.intersect(&ids_200);
        assert!(disjoint.deny_can);
        assert!(!disjoint.admits_can(0, 0x100, false));
        assert!(!disjoint.admits_can(0, 0x200, false));
        assert!(disjoint.admits_fr(0, 13), "an empty FR side records all FR");
        let still_denied = disjoint.intersect(&ids_100);
        assert!(still_denied.deny_can);
        assert!(!still_denied.admits_can(0, 0x100, false));
    }
}
