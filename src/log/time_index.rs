//! Sparse time index over a recording file.
//!
//! The replay/graphic exact-window query needs to open a stream near a
//! requested log time instead of rescanning hundreds of megabytes from the
//! start. ASC checkpoints point at a line offset and record the active number
//! base; BLF checkpoints point at a LOG_CONTAINER offset and share the file's
//! rebase timestamp; classic PCAP and PCAPNG checkpoints point at a packet
//! block offset together with the interface/section parser state needed to
//! resume without materialising the capture.

use std::path::Path;

use super::error::LogError;
use super::{LogFormat, open_stream};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeIndexKind {
    Asc,
    Blf,
    Pcap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TimeCheckpoint {
    /// Timestamp of the first frame at or after this position, in the same
    /// rebased microseconds the replay stream exposes.
    pub t_us: u64,
    /// Byte position to start parsing from.
    pub pos: usize,
    /// ASC number base (16 or 10); BLF/PCAP leave it at zero.
    pub aux: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct LogTimeIndex {
    pub path: String,
    pub kind: TimeIndexKind,
    /// BLF/PCAP global rebase timestamp (raw microseconds of the first frame).
    pub base_raw_us: u64,
    pub checkpoints: Vec<TimeCheckpoint>,
    /// Parser state snapshots referenced by `TimeCheckpoint::aux` for PCAP.
    pub pcap_states: Vec<super::pcap::PcapIndexState>,
}

impl LogTimeIndex {
    pub fn build(path: &str) -> Result<Self, LogError> {
        let p = Path::new(path);
        let kind = match LogFormat::detect(p) {
            Some(LogFormat::Asc) => TimeIndexKind::Asc,
            Some(LogFormat::Blf) => TimeIndexKind::Blf,
            Some(LogFormat::Pcap) => TimeIndexKind::Pcap,
            Some(LogFormat::Mf4) => return Err(LogError::UnsupportedFormat("MF4")),
            None => return Err(LogError::BadSignature),
        };
        let mut pcap_states = Vec::new();
        let (base_raw_us, checkpoints, _duration_us) = match kind {
            TimeIndexKind::Asc => super::asc::build_time_index(p)?,
            TimeIndexKind::Blf => super::blf::build_time_index(p)?,
            TimeIndexKind::Pcap => {
                let (base, checkpoints, states, duration) = super::pcap::build_time_index(p)?;
                pcap_states = states;
                (base, checkpoints, duration)
            }
        };
        Ok(Self {
            path: path.to_string(),
            kind,
            base_raw_us,
            checkpoints,
            pcap_states,
        })
    }

    /// The last checkpoint whose first frame is at or before `from_us`.
    /// Returns the first checkpoint (or a zero-position fallback) for times
    /// before the log begins.
    pub fn checkpoint_for(&self, from_us: u64) -> Option<TimeCheckpoint> {
        if self.checkpoints.is_empty() {
            return None;
        }
        let index = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.t_us <= from_us)
            .saturating_sub(1);
        Some(self.checkpoints[index])
    }
}

/// Opens a stream at one exact sparse checkpoint (used by derived-prefix
/// snapshot resumes so the byte position and parser state are unambiguous).
pub(crate) fn open_stream_at(
    index: &LogTimeIndex,
    checkpoint: TimeCheckpoint,
) -> Result<Box<dyn crate::source::FrameStream>, LogError> {
    let path = Path::new(&index.path);
    match index.kind {
        TimeIndexKind::Asc => Ok(Box::new(super::asc::AscStream::open_at(
            path,
            checkpoint.pos,
            checkpoint.aux as u32,
        )?)),
        TimeIndexKind::Blf => Ok(Box::new(super::blf::BlfStream::open_at(
            path,
            checkpoint.pos,
            index.base_raw_us,
        )?)),
        TimeIndexKind::Pcap => {
            if let Some(state) = index.pcap_states.get(checkpoint.aux as usize) {
                Ok(Box::new(super::pcap::PcapWindowStream::open_at(
                    path,
                    checkpoint.pos,
                    index.base_raw_us,
                    state.clone(),
                )?))
            } else {
                open_stream(path)
            }
        }
    }
}

/// Opens a stream positioned near `from_us`. The caller still filters frames
/// before `from_us`, because a checkpoint may contain early frames in the
/// same ASC block or BLF container.
pub(crate) fn open_stream_near(
    index: &LogTimeIndex,
    from_us: u64,
) -> Result<Box<dyn crate::source::FrameStream>, LogError> {
    let checkpoint = index.checkpoint_for(from_us);
    match (index.kind, checkpoint) {
        (TimeIndexKind::Asc, checkpoint) => open_stream_at(
            index,
            checkpoint.unwrap_or(TimeCheckpoint {
                t_us: 0,
                pos: 0,
                aux: 16,
            }),
        ),
        (TimeIndexKind::Blf, checkpoint) => open_stream_at(
            index,
            checkpoint.unwrap_or(TimeCheckpoint {
                t_us: 0,
                pos: 0,
                aux: 0,
            }),
        ),
        (TimeIndexKind::Pcap, Some(checkpoint)) => open_stream_at(index, checkpoint),
        (TimeIndexKind::Pcap, None) => open_stream(Path::new(&index.path)),
    }
}

/// Writes the raw frames in `[from_us, to_us]` to a new ASC/BLF/PCAP file.
/// This streams through the sparse index and preserves frame class, payload
/// and timestamps; it is the same source reader the exact Graphic window and
/// range CSV use, not a resampled display path.
pub(crate) fn slice_log_window(
    index: &LogTimeIndex,
    from_us: u64,
    to_us: u64,
    out_path: &str,
) -> Result<u64, String> {
    enum Out {
        Asc(super::AscWriter),
        Blf(super::blf::BlfWriter),
        Pcap(super::pcap::PcapWriter),
    }
    impl Out {
        fn can(&mut self, frame: &crate::can::frame::CanFrame) -> Result<(), String> {
            match self {
                Out::Asc(writer) => writer
                    .write(frame)
                    .map_err(|e| format!("slice write failed: {e}")),
                Out::Blf(writer) => {
                    writer.write(frame);
                    Ok(())
                }
                Out::Pcap(_) => Err("PCAP slice output only supports Ethernet frames".to_string()),
            }
        }
        fn fr(&mut self, row: &crate::trace::FrRow) -> Result<(), String> {
            match self {
                Out::Asc(writer) => writer
                    .write_fr(row)
                    .map_err(|e| format!("slice write failed: {e}")),
                Out::Blf(writer) => {
                    writer.write_fr(row);
                    Ok(())
                }
                Out::Pcap(_) => Err("PCAP slice output only supports Ethernet frames".to_string()),
            }
        }
        fn eth(&mut self, frame: &crate::eth::EthFrame) -> Result<(), String> {
            match self {
                Out::Asc(writer) => writer
                    .write_eth(frame)
                    .map_err(|e| format!("slice write failed: {e}")),
                Out::Blf(writer) => {
                    writer.write_eth(frame);
                    Ok(())
                }
                Out::Pcap(writer) => writer
                    .write(frame)
                    .map_err(|e| format!("slice write failed: {e}")),
            }
        }
        fn finish(self) -> Result<(), String> {
            match self {
                Out::Asc(writer) => writer
                    .finish()
                    .map_err(|e| format!("slice finish failed: {e}")),
                Out::Blf(writer) => writer
                    .finish()
                    .map_err(|e| format!("slice finish failed: {e}")),
                Out::Pcap(writer) => {
                    writer.finish();
                    Ok(())
                }
            }
        }
    }
    if to_us < from_us {
        return Err("slice range end precedes start".to_string());
    }
    let lower = out_path.to_ascii_lowercase();
    let mut writer = if lower.ends_with(".blf") {
        Out::Blf(
            super::blf::BlfWriter::create(out_path)
                .map_err(|e| format!("slice create failed: {e}"))?,
        )
    } else if lower.ends_with(".pcap") {
        Out::Pcap(
            super::pcap::PcapWriter::create(out_path)
                .map_err(|e| format!("slice create failed: {e}"))?,
        )
    } else if lower.ends_with(".asc") {
        Out::Asc(super::AscWriter::new(out_path).map_err(|e| format!("slice create failed: {e}"))?)
    } else {
        return Err("slice output must be .asc, .blf or .pcap".to_string());
    };
    let result = (|| -> Result<u64, String> {
        let mut stream = open_stream_near(index, from_us).map_err(|e| e.to_string())?;
        let mut written = 0u64;
        let mut fr_batch = Vec::new();
        let mut eth_batch = Vec::new();
        loop {
            let can_t = stream.peek_t();
            let fr_t = stream.peek_fr_t();
            let eth_t = stream.peek_eth_t();
            let Some(next_t) = [can_t, fr_t, eth_t].into_iter().flatten().min() else {
                break;
            };
            if next_t > to_us {
                break;
            }
            if can_t == Some(next_t) {
                let Some(frame) = stream.next_frame() else {
                    break;
                };
                if frame.t_us >= from_us && frame.t_us <= to_us {
                    writer.can(&frame)?;
                    written += 1;
                }
            } else if fr_t == Some(next_t) {
                fr_batch.clear();
                stream.poll_fr_rows(next_t, &mut fr_batch);
                for row in fr_batch.drain(..) {
                    if row.t_us >= from_us && row.t_us <= to_us {
                        writer.fr(&row)?;
                        written += 1;
                    }
                }
            } else if eth_t == Some(next_t) {
                eth_batch.clear();
                stream.poll_eth_frames(next_t, &mut eth_batch);
                for frame in eth_batch.drain(..) {
                    if frame.t_us >= from_us && frame.t_us <= to_us {
                        writer.eth(&frame)?;
                        written += 1;
                    }
                }
            } else {
                break;
            }
        }
        writer.finish()?;
        Ok(written)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(out_path);
    }
    result
}
