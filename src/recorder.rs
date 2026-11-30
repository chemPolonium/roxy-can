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
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordFilter {
    /// `(channel, id, extended)`; `channel = None` means any CAN channel.
    pub can: Vec<(Option<u8>, u32, bool)>,
    pub fr: Vec<(u8, u16)>,
}

impl RecordFilter {
    /// A CAN-only whitelist: the shape this filter had before it could name a
    /// FlexRay slot, and what a caller that only cares about CAN still wants.
    #[cfg(test)]
    pub fn can(ids: Vec<(u32, bool)>) -> Self {
        Self {
            can: ids.into_iter().map(|(id, ext)| (None, id, ext)).collect(),
            fr: Vec::new(),
        }
    }

    pub fn admits_can(&self, channel: u8, id: u32, extended: bool) -> bool {
        // A filter that names only FlexRay slots says nothing about CAN frames:
        // it is a whitelist of what to record, not a switch that mutes the
        // other bus -- ticking "FR0:13" must not silently lose the CAN trace.
        self.can.is_empty()
            || self.can.iter().any(|(bus, id2, ext)| {
                id2 == &id && ext == &extended && bus.is_none_or(|bus| bus == channel)
            })
    }

    pub fn admits_fr(&self, bus: u8, slot: u16) -> bool {
        self.fr.is_empty() || self.fr.contains(&(bus, slot))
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
        }
    }

    /// Whether a frame belongs in the file under the current filter.
    pub fn admits(&self, f: &CanFrame) -> bool {
        self.filter.admits_can(f.channel, f.id, f.extended)
    }

    /// Writes one frame if a recording is open and the frame passes the
    /// record filter; a no-op otherwise.
    pub fn write(&mut self, f: &CanFrame) {
        if !self.enabled || !self.admits(f) {
            return;
        }
        match &mut self.writer {
            Some(Backend::Asc(w)) => w.write(f).ok(),
            Some(Backend::Blf(w)) => {
                w.write(f);
                None
            }
            None => None,
        };
    }

    /// FlexRay rows for the open recording, gated by the same filter as the CAN
    /// frames -- which it now can be, since a filter entry names its bus
    /// ([`RecordFilter`]). A row that has no frame name loses it in ASC, and
    /// every row comes back on bus 0 -- the log has no place for either, exactly
    /// as in BLF.
    pub fn write_fr(&mut self, r: &crate::trace::FrRow) {
        if !self.enabled || !self.filter.admits_fr(r.bus, r.slot) {
            return;
        }
        match &mut self.writer {
            Some(Backend::Asc(w)) => {
                w.write_fr(r).ok();
            }
            Some(Backend::Blf(w)) => w.write_fr(r),
            None => {}
        }
    }

    /// Writes one Ethernet frame to the PCAP sidecar. The record filter is
    /// CAN/FR-only, so Ethernet always records what the session sees; the
    /// sidecar exists to keep the pcap replay path complete.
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
        match &mut self.writer {
            Some(Backend::Blf(writer)) => writer.write_eth(f),
            Some(Backend::Asc(writer)) => {
                writer.write_eth(f).ok();
            }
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
                Err(_) => return,
            }
        }
        if let Some(writer) = &mut self.eth {
            writer.write(f).ok();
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
}
