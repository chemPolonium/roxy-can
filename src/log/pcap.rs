//! Classic PCAP and PCAPNG readers for Ethernet captures. Only link type 1
//! (Ethernet) is consumed; other interfaces are counted and skipped, so a
//! multi-interface capture still opens instead of failing wholesale.
//!
//! The replay clock wants microseconds rebased to the first frame, exactly
//! like the BLF reader: capture epochs are not meaningful on the bench
//! timeline.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use crate::can::frame::Direction;
use crate::eth::EthFrame;
use crate::source::FrameStream;

use super::backing::Backing;
use super::error::LogError;

pub struct PcapStream {
    frames: VecDeque<EthFrame>,
    duration_us: u64,
    summary: String,
}

impl PcapStream {
    pub fn open(path: &Path) -> Result<Self, LogError> {
        if std::fs::metadata(path)?.len() < 4 {
            return Err(LogError::Truncated);
        }
        let data = Backing::map_path(path)?;
        let data = data.as_slice();
        let (mut raw, iface_count) = if data.starts_with(&[0x0a, 0x0d, 0x0d, 0x0a]) {
            parse_pcapng(data)?
        } else if is_classic_magic(&data[..4]) {
            (parse_classic(data)?, 1)
        } else {
            return Err(LogError::BadSignature);
        };
        let base = raw.iter().map(|frame| frame.t_us).min().unwrap_or(0);
        for frame in &mut raw {
            frame.t_us = frame.t_us.saturating_sub(base);
        }
        let duration_us = raw.iter().map(|frame| frame.t_us).max().unwrap_or(0);
        let summary = format!(
            "PCAP, {} frames, {:.1} s, {iface_count} interface{}",
            raw.len(),
            duration_us as f64 / 1e6,
            if iface_count == 1 { "" } else { "s" }
        );
        Ok(Self {
            frames: raw.into(),
            duration_us,
            summary,
        })
    }
}

impl FrameStream for PcapStream {
    fn peek_t(&mut self) -> Option<u64> {
        None
    }

    fn next_frame(&mut self) -> Option<crate::can::frame::CanFrame> {
        None
    }

    fn read_progress(&self) -> Option<(u64, u64)> {
        Some((1, 1))
    }

    fn duration_us(&self) -> Option<u64> {
        Some(self.duration_us)
    }

    fn describe(&self) -> String {
        self.summary.clone()
    }

    fn poll_eth_frames(&mut self, upto_t_us: u64, out: &mut Vec<EthFrame>) {
        while let Some(frame) = self.frames.front() {
            if frame.t_us > upto_t_us {
                break;
            }
            if let Some(frame) = self.frames.pop_front() {
                out.push(frame);
            }
        }
    }

    fn peek_eth_t(&mut self) -> Option<u64> {
        self.frames.front().map(|frame| frame.t_us)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PcapIndexState {
    Classic {
        little: bool,
        nanos: bool,
        link_type: u32,
    },
    Ng {
        little: bool,
        interfaces: Vec<Option<(u64, bool)>>,
    },
}

fn idb_state(body: &[u8], little: bool) -> Option<(u64, bool)> {
    let link = read_u16(body, 0, little)?;
    let mut units = 1_000_000u64;
    let mut option = 8usize;
    while option + 4 <= body.len() {
        let code = read_u16(body, option, little)?;
        let length = read_u16(body, option + 2, little)? as usize;
        if code == 0 {
            break;
        }
        if code == 9 && length >= 1 && option + 4 < body.len() {
            let value = body[option + 4];
            units = if value & 0x80 != 0 {
                1u64.checked_shl(u32::from(value & 0x7f))
                    .unwrap_or(1_000_000)
            } else {
                10u64.checked_pow(u32::from(value)).unwrap_or(1_000_000)
            }
            .max(1);
        }
        option += 4 + ((length + 3) & !3);
    }
    Some((units, link == 1))
}

fn block_timestamp(body: &[u8], units: u64, little: bool) -> Option<(u64, usize, usize, usize)> {
    let interface = read_u32(body, 0, little)? as usize;
    let high = read_u32(body, 4, little)?;
    let low = read_u32(body, 8, little)?;
    let cap = read_u32(body, 12, little)? as usize;
    let orig = read_u32(body, 16, little)? as usize;
    let _ = interface;
    let stamp = (u64::from(high) << 32) | u64::from(low);
    let t_us = (u128::from(stamp) * 1_000_000 / u128::from(units.max(1))) as u64;
    Some((t_us, interface, cap, orig))
}

type PcapIndexBuild = (
    u64,
    Vec<crate::log::time_index::TimeCheckpoint>,
    Vec<PcapIndexState>,
    Option<u64>,
);

/// Builds sparse PCAP/PCAPNG checkpoints together with the interface/section
/// parser state needed to resume at each one.
pub(crate) fn build_time_index(path: &Path) -> Result<PcapIndexBuild, LogError> {
    use crate::log::time_index::TimeCheckpoint;
    const CHECKPOINT_FRAMES: u64 = 4_096;
    let data = Backing::map_path(path)?;
    let bytes = data.as_slice();
    if bytes.len() < 12 {
        return Err(LogError::Truncated);
    }
    let mut checkpoints = Vec::new();
    let mut states: Vec<PcapIndexState> = Vec::new();
    let mut base_raw: Option<u64> = None;
    let mut last_raw = 0u64;
    let mut frames = 0u64;
    let mut push_checkpoint = |raw_us: u64, pos: usize, state: PcapIndexState| {
        if frames.is_multiple_of(CHECKPOINT_FRAMES) {
            let aux = states.len() as u64;
            states.push(state);
            checkpoints.push(TimeCheckpoint {
                t_us: raw_us,
                pos,
                aux,
            });
        }
        base_raw = Some(base_raw.map_or(raw_us, |base| base.min(raw_us)));
        last_raw = last_raw.max(raw_us);
        frames += 1;
    };
    if bytes.starts_with(&[0x0a, 0x0d, 0x0d, 0x0a]) {
        let mut interfaces: Vec<Option<(u64, bool)>> = Vec::new();
        let mut little = true;
        let mut at = 0usize;
        while at + 12 <= bytes.len() {
            let block_type_le = read_u32(bytes, at, true).ok_or(LogError::Truncated)?;
            let section_header = block_type_le == 0x0a0d0d0a;
            if section_header {
                let bom = bytes.get(at + 8..at + 12).ok_or(LogError::Truncated)?;
                little = matches!(bom, [0x4d, 0x3c, 0x2b, 0x1a]);
                interfaces.clear();
            }
            let total = read_u32(bytes, at + 4, little).ok_or(LogError::Truncated)? as usize;
            if total < 12 || at + total > bytes.len() {
                return Err(LogError::Truncated);
            }
            let body = &bytes[at + 8..at + total - 4];
            let block_type = read_u32(bytes, at, little).ok_or(LogError::Truncated)?;
            if block_type == 0x0000_0001 {
                interfaces.push(idb_state(body, little));
            } else if block_type == 0x0000_0006 {
                let interface = read_u32(body, 0, little).ok_or(LogError::Truncated)? as usize;
                if let Some((units, true)) = interfaces.get(interface).copied().flatten()
                    && let Some((raw_us, _, cap, orig)) = block_timestamp(body, units, little)
                    && let Some(packet) = body.get(20..20 + cap)
                    && ethernet_frame(packet, 0, 0, 0, orig > cap).is_some()
                {
                    push_checkpoint(
                        raw_us,
                        at,
                        PcapIndexState::Ng {
                            little,
                            interfaces: interfaces.clone(),
                        },
                    );
                }
            }
            at += total;
        }
    } else if is_classic_magic(&bytes[..4]) {
        let header = bytes.get(..24).ok_or(LogError::Truncated)?;
        let (little, nanos) = match &header[..4] {
            [0xa1, 0xb2, 0xc3, 0xd4] => (false, false),
            [0xd4, 0xc3, 0xb2, 0xa1] => (true, false),
            [0xa1, 0xb2, 0x3c, 0x4d] => (false, true),
            [0x4d, 0x3c, 0xb2, 0xa1] => (true, true),
            _ => return Err(LogError::BadSignature),
        };
        let link_type = read_u32(bytes, 20, little).ok_or(LogError::Truncated)?;
        if link_type == 1 {
            let mut at = 24usize;
            while at + 16 <= bytes.len() {
                let record_start = at;
                let ts_sec = read_u32(bytes, at, little).ok_or(LogError::Truncated)?;
                let ts_frac = read_u32(bytes, at + 4, little).ok_or(LogError::Truncated)?;
                let incl = read_u32(bytes, at + 8, little).ok_or(LogError::Truncated)? as usize;
                let orig = read_u32(bytes, at + 12, little).ok_or(LogError::Truncated)? as usize;
                at += 16;
                let Some(body) = bytes.get(at..at + incl) else {
                    return Err(LogError::Truncated);
                };
                at += incl;
                let frac_us = if nanos { ts_frac / 1_000 } else { ts_frac };
                let raw_us = u64::from(ts_sec) * 1_000_000 + u64::from(frac_us);
                if ethernet_frame(body, 0, 0, 0, orig > incl).is_some() {
                    push_checkpoint(
                        raw_us,
                        record_start,
                        PcapIndexState::Classic {
                            little,
                            nanos,
                            link_type,
                        },
                    );
                }
            }
        }
    } else {
        return Err(LogError::BadSignature);
    }
    let base = base_raw.unwrap_or(0);
    if base_raw.is_some() {
        for checkpoint in &mut checkpoints {
            checkpoint.t_us = checkpoint.t_us.saturating_sub(base);
        }
    }
    let duration = base_raw.map(|_| last_raw.saturating_sub(base));
    Ok((base, checkpoints, states, duration))
}

/// Seekable PCAP/PCAPNG stream used by exact-window queries and slicing. It
/// parses one packet at a time from the checkpoint's byte offset instead of
/// materialising the whole capture.
pub struct PcapWindowStream {
    data: Backing,
    pos: usize,
    base_raw_us: u64,
    state: PcapIndexState,
    pending: Option<EthFrame>,
    seq: u64,
}

impl PcapWindowStream {
    pub(crate) fn open_at(
        path: &Path,
        pos: usize,
        base_raw_us: u64,
        state: PcapIndexState,
    ) -> Result<Self, LogError> {
        let data = Backing::map_path(path)?;
        let len = data.len();
        Ok(Self {
            data,
            pos: pos.min(len),
            base_raw_us,
            state,
            pending: None,
            seq: 0,
        })
    }

    fn fill_next(&mut self) -> bool {
        if self.pending.is_some() {
            return true;
        }
        let bytes = self.data.as_slice();
        match self.state.clone() {
            PcapIndexState::Classic {
                little,
                nanos,
                link_type,
            } => {
                if link_type != 1 {
                    self.pos = bytes.len();
                    return false;
                }
                while self.pos + 16 <= bytes.len() {
                    let at = self.pos;
                    let Some(ts_sec) = read_u32(bytes, at, little) else {
                        break;
                    };
                    let Some(ts_frac) = read_u32(bytes, at + 4, little) else {
                        break;
                    };
                    let Some(incl) = read_u32(bytes, at + 8, little).map(|v| v as usize) else {
                        break;
                    };
                    let Some(orig) = read_u32(bytes, at + 12, little).map(|v| v as usize) else {
                        break;
                    };
                    let start = at + 16;
                    let Some(body) = bytes.get(start..start + incl) else {
                        break;
                    };
                    self.pos = start + incl;
                    let frac_us = if nanos { ts_frac / 1_000 } else { ts_frac };
                    let raw_us = u64::from(ts_sec) * 1_000_000 + u64::from(frac_us);
                    let t_us = raw_us.saturating_sub(self.base_raw_us);
                    let seq = self.seq;
                    if let Some(frame) = ethernet_frame(body, t_us, 0, seq, orig > incl) {
                        self.seq = self.seq.saturating_add(1);
                        self.pending = Some(frame);
                        return true;
                    }
                }
                self.pos = bytes.len();
                false
            }
            PcapIndexState::Ng {
                mut little,
                mut interfaces,
            } => {
                while self.pos + 12 <= bytes.len() {
                    let at = self.pos;
                    let Some(block_type_le) = read_u32(bytes, at, true) else {
                        break;
                    };
                    let section_header = block_type_le == 0x0a0d0d0a;
                    if section_header {
                        let Some(bom) = bytes.get(at + 8..at + 12) else {
                            break;
                        };
                        little = matches!(bom, [0x4d, 0x3c, 0x2b, 0x1a]);
                        interfaces.clear();
                    }
                    let Some(total) = read_u32(bytes, at + 4, little).map(|v| v as usize) else {
                        break;
                    };
                    if total < 12 || at + total > bytes.len() {
                        break;
                    }
                    let body = &bytes[at + 8..at + total - 4];
                    let Some(block_type) = read_u32(bytes, at, little) else {
                        break;
                    };
                    self.pos = at + total;
                    if block_type == 0x0000_0001 {
                        interfaces.push(idb_state(body, little));
                    } else if block_type == 0x0000_0006 {
                        let Some(interface) = read_u32(body, 0, little).map(|value| value as usize)
                        else {
                            break;
                        };
                        let Some((units, true)) = interfaces.get(interface).copied().flatten()
                        else {
                            continue;
                        };
                        let Some((raw_us, _, cap, orig)) = block_timestamp(body, units, little)
                        else {
                            break;
                        };
                        let Some(packet) = body.get(20..20 + cap) else {
                            break;
                        };
                        let bus = interface.min(u8::MAX as usize) as u8;
                        let t_us = raw_us.saturating_sub(self.base_raw_us);
                        let seq = self.seq;
                        if let Some(frame) = ethernet_frame(packet, t_us, bus, seq, orig > cap) {
                            self.seq = self.seq.saturating_add(1);
                            self.state = PcapIndexState::Ng { little, interfaces };
                            self.pending = Some(frame);
                            return true;
                        }
                    }
                }
                self.state = PcapIndexState::Ng { little, interfaces };
                self.pos = bytes.len();
                false
            }
        }
    }
}

impl FrameStream for PcapWindowStream {
    fn peek_t(&mut self) -> Option<u64> {
        None
    }

    fn next_frame(&mut self) -> Option<crate::can::frame::CanFrame> {
        None
    }

    fn read_progress(&self) -> Option<(u64, u64)> {
        Some((self.pos as u64, self.data.len() as u64))
    }

    fn describe(&self) -> String {
        "PCAP (indexed window)".to_string()
    }

    fn poll_eth_frames(&mut self, upto_t_us: u64, out: &mut Vec<EthFrame>) {
        const BUDGET: usize = 32_768;
        let mut added = 0usize;
        while added < BUDGET {
            if self.pending.is_none() && !self.fill_next() {
                break;
            }
            let Some(frame) = self.pending.as_ref() else {
                break;
            };
            if frame.t_us > upto_t_us {
                break;
            }
            if let Some(frame) = self.pending.take() {
                out.push(frame);
                added += 1;
            }
        }
    }

    fn peek_eth_t(&mut self) -> Option<u64> {
        if self.pending.is_none() {
            self.fill_next();
        }
        self.pending.as_ref().map(|frame| frame.t_us)
    }
}

fn is_classic_magic(bytes: &[u8]) -> bool {
    matches!(
        bytes,
        &[0xa1, 0xb2, 0xc3, 0xd4]
            | &[0xd4, 0xc3, 0xb2, 0xa1]
            | &[0xa1, 0xb2, 0x3c, 0x4d]
            | &[0x4d, 0x3c, 0xb2, 0xa1]
    )
}

fn read_u16(data: &[u8], at: usize, little: bool) -> Option<u16> {
    let bytes = data.get(at..at + 2)?;
    Some(if little {
        u16::from_le_bytes([bytes[0], bytes[1]])
    } else {
        u16::from_be_bytes([bytes[0], bytes[1]])
    })
}

fn read_u32(data: &[u8], at: usize, little: bool) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(if little {
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    })
}

fn parse_classic(data: &[u8]) -> Result<Vec<EthFrame>, LogError> {
    let header = data.get(..24).ok_or(LogError::Truncated)?;
    let (little, nanos) = match &header[..4] {
        [0xa1, 0xb2, 0xc3, 0xd4] => (false, false),
        [0xd4, 0xc3, 0xb2, 0xa1] => (true, false),
        [0xa1, 0xb2, 0x3c, 0x4d] => (false, true),
        [0x4d, 0x3c, 0xb2, 0xa1] => (true, true),
        _ => return Err(LogError::BadSignature),
    };
    let link_type = read_u32(data, 20, little).ok_or(LogError::Truncated)?;
    let mut frames = Vec::new();
    if link_type == 1 {
        let mut at = 24usize;
        let mut seq = 0u64;
        while at + 16 <= data.len() {
            let ts_sec = read_u32(data, at, little).ok_or(LogError::Truncated)?;
            let ts_frac = read_u32(data, at + 4, little).ok_or(LogError::Truncated)?;
            let incl = read_u32(data, at + 8, little).ok_or(LogError::Truncated)? as usize;
            let orig = read_u32(data, at + 12, little).ok_or(LogError::Truncated)? as usize;
            at += 16;
            let Some(body) = data.get(at..at + incl) else {
                return Err(LogError::Truncated);
            };
            at += incl;
            let frac_us = if nanos { ts_frac / 1_000 } else { ts_frac };
            let t_us = u64::from(ts_sec) * 1_000_000 + u64::from(frac_us);
            if let Some(frame) = ethernet_frame(body, t_us, 0, seq, orig > incl) {
                frames.push(frame);
            }
            seq += 1;
        }
    }
    Ok(frames)
}

fn parse_pcapng(data: &[u8]) -> Result<(Vec<EthFrame>, usize), LogError> {
    let mut frames = Vec::new();
    let mut interfaces: Vec<Option<(u64, bool)>> = Vec::new(); // (units/s, ethernet)
    let mut at = 0usize;
    let mut little = true;
    let mut seq = 0u64;
    while at + 12 <= data.len() {
        let block_type_le = read_u32(data, at, true).ok_or(LogError::Truncated)?;
        let section_header = block_type_le == 0x0a0d0d0a;
        if section_header {
            let bom = data.get(at + 8..at + 12).ok_or(LogError::Truncated)?;
            little = matches!(bom, [0x4d, 0x3c, 0x2b, 0x1a]);
            interfaces.clear();
        }
        let total = read_u32(data, at + 4, little).ok_or(LogError::Truncated)? as usize;
        if total < 12 || at + total > data.len() {
            return Err(LogError::Truncated);
        }
        let body = &data[at + 8..at + total - 4];
        let block_type = read_u32(data, at, little).ok_or(LogError::Truncated)?;
        match block_type {
            0x00000001 => {
                // Interface Description Block: link type, reserved, snaplen.
                let link = read_u16(body, 0, little).ok_or(LogError::Truncated)?;
                let mut units = 1_000_000u64;
                let mut option = 8usize;
                while option + 4 <= body.len() {
                    let code = read_u16(body, option, little).ok_or(LogError::Truncated)?;
                    let length =
                        read_u16(body, option + 2, little).ok_or(LogError::Truncated)? as usize;
                    if code == 0 {
                        break;
                    }
                    if code == 9 && length >= 1 {
                        let value = body[option + 4];
                        units = if value & 0x80 != 0 {
                            1u64.checked_shl(u32::from(value & 0x7f))
                                .unwrap_or(1_000_000)
                        } else {
                            10u64.checked_pow(u32::from(value)).unwrap_or(1_000_000)
                        }
                        .max(1);
                    }
                    option += 4 + ((length + 3) & !3);
                }
                interfaces.push(Some((units, link == 1)));
            }
            0x00000006 => {
                // Enhanced Packet Block.
                let interface = read_u32(body, 0, little).ok_or(LogError::Truncated)? as usize;
                let high = read_u32(body, 4, little).ok_or(LogError::Truncated)?;
                let low = read_u32(body, 8, little).ok_or(LogError::Truncated)?;
                let cap = read_u32(body, 12, little).ok_or(LogError::Truncated)? as usize;
                let orig = read_u32(body, 16, little).ok_or(LogError::Truncated)? as usize;
                let Some(packet) = body.get(20..20 + cap) else {
                    return Err(LogError::Truncated);
                };
                let Some((units, ethernet)) = interfaces.get(interface).copied().flatten() else {
                    at += total;
                    continue;
                };
                if !ethernet {
                    at += total;
                    continue;
                }
                let stamp = (u64::from(high) << 32) | u64::from(low);
                let t_us = (u128::from(stamp) * 1_000_000 / u128::from(units)) as u64;
                let bus = interface.min(u8::MAX as usize) as u8;
                if let Some(frame) = ethernet_frame(packet, t_us, bus, seq, orig > cap) {
                    frames.push(frame);
                    seq += 1;
                }
            }
            _ => {}
        }
        at += total;
    }
    Ok((frames, interfaces.len()))
}

fn ethernet_frame(data: &[u8], t_us: u64, bus: u8, seq: u64, truncated: bool) -> Option<EthFrame> {
    if data.len() < 14 {
        return None;
    }
    let mut dst = [0u8; 6];
    let mut src = [0u8; 6];
    dst.copy_from_slice(&data[..6]);
    src.copy_from_slice(&data[6..12]);
    let mut ethertype = u16::from_be_bytes([data[12], data[13]]);
    let mut vlan = None;
    let mut vlan_tpid = None;
    let mut at = 14usize;
    while matches!(ethertype, 0x8100 | 0x88a8 | 0x9100) {
        if data.len() < at + 4 {
            return None;
        }
        if vlan.is_none() {
            vlan = Some(u16::from_be_bytes([data[at], data[at + 1]]) & 0x0fff);
            vlan_tpid = Some(ethertype);
        }
        ethertype = u16::from_be_bytes([data[at + 2], data[at + 3]]);
        at += 4;
    }
    Some(EthFrame {
        t_us,
        bus,
        dir: Direction::Rx,
        dst,
        src,
        vlan,
        vlan_tpid,
        ethertype,
        payload: Arc::from(&data[at..]),
        seq,
        truncated,
    })
}

/// Classic PCAP writer for Ethernet recording (link type 1). One file carries
/// MAC/VLAN/EtherType/payload; timestamps are rebased from the first frame so
/// a session's relative time stays readable in Wireshark.
pub struct PcapWriter {
    file: std::io::BufWriter<std::fs::File>,
    base_wall_us: u64,
    first_t_us: Option<u64>,
}

impl PcapWriter {
    pub fn create(path: &str) -> std::io::Result<Self> {
        use std::io::Write;
        let file = std::fs::File::create(path)?;
        let mut file = std::io::BufWriter::new(file);
        file.write_all(&0xa1b2_c3d4u32.to_le_bytes())?;
        file.write_all(&2u16.to_le_bytes())?;
        file.write_all(&4u16.to_le_bytes())?;
        file.write_all(&0i32.to_le_bytes())?;
        file.write_all(&0u32.to_le_bytes())?;
        file.write_all(&262_144u32.to_le_bytes())?;
        file.write_all(&1u32.to_le_bytes())?;
        let now_us = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0);
        Ok(Self {
            file,
            base_wall_us: now_us,
            first_t_us: None,
        })
    }

    pub fn write(&mut self, frame: &EthFrame) -> std::io::Result<()> {
        use std::io::Write;
        let first = *self.first_t_us.get_or_insert(frame.t_us);
        let t_us = self
            .base_wall_us
            .saturating_add(frame.t_us.saturating_sub(first));
        let l2 = eth_l2_bytes(frame);
        let len = l2.len() as u32;
        self.file
            .write_all(&((t_us / 1_000_000) as u32).to_le_bytes())?;
        self.file
            .write_all(&((t_us % 1_000_000) as u32).to_le_bytes())?;
        self.file.write_all(&len.to_le_bytes())?;
        self.file.write_all(&len.to_le_bytes())?;
        self.file.write_all(&l2)?;
        Ok(())
    }

    pub fn flush(&mut self) {
        use std::io::Write;
        self.file.flush().ok();
    }

    pub fn finish(mut self) {
        use std::io::Write;
        self.file.flush().ok();
    }
}

pub(crate) fn eth_l2_bytes(frame: &EthFrame) -> Vec<u8> {
    let mut out = Vec::with_capacity(18 + frame.payload.len());
    out.extend_from_slice(&frame.dst);
    out.extend_from_slice(&frame.src);
    if let Some(vlan) = frame.vlan {
        out.extend_from_slice(&frame.vlan_tpid.unwrap_or(0x8100).to_be_bytes());
        out.extend_from_slice(&vlan.to_be_bytes());
    }
    out.extend_from_slice(&frame.ethertype.to_be_bytes());
    out.extend_from_slice(&frame.payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classic_packet() -> Vec<u8> {
        let mut file = Vec::new();
        file.extend_from_slice(&0xa1b2c3d4u32.to_le_bytes());
        file.extend_from_slice(&2u16.to_le_bytes());
        file.extend_from_slice(&4u16.to_le_bytes());
        file.extend_from_slice(&0i32.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&65535u32.to_le_bytes());
        file.extend_from_slice(&1u32.to_le_bytes());
        // 10.5 s, 22-byte frame: 14 L2 + VLAN 4 + 4 payload.
        file.extend_from_slice(&10u32.to_le_bytes());
        file.extend_from_slice(&500_000u32.to_le_bytes());
        file.extend_from_slice(&22u32.to_le_bytes());
        file.extend_from_slice(&22u32.to_le_bytes());
        let body = [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x81, 0x00, 0x00, 0x64, 0x08, 0x00, 0xaa, 0xbb,
            0xcc, 0xdd,
        ];
        file.extend_from_slice(&body);
        file
    }

    #[test]
    fn a_classic_pcap_opens_with_vlan_and_payload() {
        let path = std::env::temp_dir().join("roxy_can_one.pcap");
        std::fs::write(&path, classic_packet()).unwrap();
        let mut stream = PcapStream::open(&path).unwrap();
        let mut out = Vec::new();
        stream.poll_eth_frames(u64::MAX, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].t_us, 0, "timestamps are rebased");
        assert_eq!(out[0].vlan, Some(100));
        assert_eq!(out[0].vlan_tpid, Some(0x8100));
        assert_eq!(out[0].ethertype, 0x0800);
        assert_eq!(out[0].payload.as_ref(), [0xaa, 0xbb, 0xcc, 0xdd]);
        assert_eq!(stream.duration_us(), Some(0));
        std::fs::remove_file(&path).ok();
    }

    fn block(kind: u32, body: &[u8]) -> Vec<u8> {
        let pad = (4 - body.len() % 4) % 4;
        let total = (12 + body.len() + pad) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(body);
        out.extend(std::iter::repeat_n(0u8, pad));
        out.extend_from_slice(&total.to_le_bytes());
        out
    }

    fn pcapng_packet() -> Vec<u8> {
        let mut file = Vec::new();
        let mut shb = Vec::new();
        shb.extend_from_slice(&0x1a2b3c4du32.to_le_bytes());
        shb.extend_from_slice(&1u16.to_le_bytes());
        shb.extend_from_slice(&0u16.to_le_bytes());
        shb.extend_from_slice(&(-1i64).to_le_bytes());
        file.extend(block(0x0a0d0d0a, &shb));

        let mut idb = Vec::new();
        idb.extend_from_slice(&1u16.to_le_bytes());
        idb.extend_from_slice(&0u16.to_le_bytes());
        idb.extend_from_slice(&65535u32.to_le_bytes());
        idb.extend_from_slice(&9u16.to_le_bytes());
        idb.extend_from_slice(&1u16.to_le_bytes());
        idb.extend_from_slice(&[9, 0, 0, 0]);
        idb.extend_from_slice(&[0, 0, 0, 0]);
        file.extend(block(0x00000001, &idb));

        let stamp = 10_500_000_000u64; // 10.5 s at 10^-9 resolution
        let mut epb = Vec::new();
        epb.extend_from_slice(&0u32.to_le_bytes());
        epb.extend_from_slice(&((stamp >> 32) as u32).to_le_bytes());
        epb.extend_from_slice(&(stamp as u32).to_le_bytes());
        epb.extend_from_slice(&14u32.to_le_bytes());
        epb.extend_from_slice(&14u32.to_le_bytes());
        epb.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x08, 0x00]);
        file.extend(block(0x00000006, &epb));
        file
    }

    #[test]
    fn a_pcapng_enhanced_packet_uses_its_timestamp() {
        let path = std::env::temp_dir().join("roxy_can_one.pcapng");
        std::fs::write(&path, pcapng_packet()).unwrap();
        let mut stream = PcapStream::open(&path).unwrap();
        let mut out = Vec::new();
        stream.poll_eth_frames(u64::MAX, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].t_us, 0, "the first packet defines zero");
        assert_eq!(out[0].ethertype, 0x0800);
        assert_eq!(out[0].payload.len(), 0);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_written_pcap_replays_with_vlan_and_payload() {
        let path = std::env::temp_dir().join("roxy_can_write_one.pcap");
        let mut writer = PcapWriter::create(path.to_str().unwrap()).unwrap();
        let mut frame = EthFrame::new(
            1_000,
            0,
            Direction::Rx,
            [1, 2, 3, 4, 5, 6],
            [7, 8, 9, 10, 11, 12],
            Some(100),
            0x0800,
            &[0xaa, 0xbb, 0xcc, 0xdd][..],
        );
        frame.vlan_tpid = Some(0x8100);
        writer.write(&frame).unwrap();
        writer.finish();
        let mut stream = PcapStream::open(&path).unwrap();
        let mut out = Vec::new();
        stream.poll_eth_frames(u64::MAX, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].vlan, Some(100));
        assert_eq!(out[0].ethertype, 0x0800);
        assert_eq!(out[0].payload.as_ref(), [0xaa, 0xbb, 0xcc, 0xdd]);
        std::fs::remove_file(&path).ok();
    }
    #[test]
    fn pcap_sparse_index_resumes_classic_and_pcapng_captures() {
        use super::super::time_index::{LogTimeIndex, open_stream_near};
        let path = std::env::temp_dir().join("roxy_can_indexed_many.pcap");
        {
            let mut writer = PcapWriter::create(path.to_str().unwrap()).unwrap();
            for i in 0..5_000u32 {
                let mut frame = EthFrame::new(
                    1_000 + u64::from(i) * 1_000,
                    0,
                    Direction::Rx,
                    [1, 2, 3, 4, 5, 6],
                    [7, 8, 9, 10, 11, 12],
                    Some(100),
                    0x0800,
                    &i.to_be_bytes()[..],
                );
                frame.vlan_tpid = Some(0x8100);
                writer.write(&frame).unwrap();
            }
            writer.finish();
        }
        let index = LogTimeIndex::build(path.to_str().unwrap()).expect("PCAP index");
        assert!(index.checkpoints.len() >= 2, "sparse checkpoints");
        assert_eq!(
            index.checkpoints[1].t_us, 4_096_000,
            "checkpoint timestamps are rebased like replay"
        );
        let mut stream = open_stream_near(&index, 4_500_000).unwrap();
        let mut out = Vec::new();
        stream.poll_eth_frames(4_600_000, &mut out);
        assert!(
            out.len() >= 100 && out.iter().all(|frame| frame.t_us >= 4_096_000),
            "resumed after the checkpoint, got {} frames",
            out.len()
        );
        assert_eq!(out[0].t_us, 4_096_000);
        assert_eq!(out[0].payload.as_ref(), &4_096u32.to_be_bytes());
        let _ = std::fs::remove_file(&path);

        let ng = std::env::temp_dir().join("roxy_can_indexed_one.pcapng");
        std::fs::write(&ng, pcapng_packet()).unwrap();
        let index = LogTimeIndex::build(ng.to_str().unwrap()).expect("PCAPNG index");
        let mut stream = open_stream_near(&index, 0).unwrap();
        let mut out = Vec::new();
        stream.poll_eth_frames(u64::MAX, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].t_us, 0,
            "open_at rebases with the file's global base"
        );
        assert_eq!(out[0].ethertype, 0x0800);
        let _ = std::fs::remove_file(&ng);
    }
}
