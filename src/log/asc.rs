use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN, dlc2len};
use crate::log::backing::Backing;
use crate::log::error::LogError;
use crate::source::FrameStream;

pub struct AscWriter {
    w: BufWriter<File>,
}

impl AscWriter {
    pub fn new(path: &str) -> std::io::Result<Self> {
        let file = File::create(path)?;
        let mut w = BufWriter::new(file);
        // Vector/CANoe header. The date keeps the ASC shape (`am`/`pm`
        // before the year); some readers reject a bare 24-hour clock.
        // `base hex` + absolute timestamps; FD frames are marked per-line
        // (the `CANFD` token), so one header serves classic and FD traffic.
        let date = chrono::Local::now()
            .format("%a %b %d %I:%M:%S%.3f %p %Y")
            .to_string()
            .replace(" AM", " am")
            .replace(" PM", " pm");
        writeln!(w, "date {date}")?;
        writeln!(w, "base hex  timestamps absolute")?;
        writeln!(w, "internal events logged")?;
        writeln!(w, "Begin TriggerBlock {date}")?;
        writeln!(w, "0.000000 Start of measurement")?;
        Ok(AscWriter { w })
    }

    pub fn write(&mut self, f: &CanFrame) -> std::io::Result<()> {
        let t = f.t_us as f64 / 1e6;
        let dir = match f.dir {
            Direction::Rx => "Rx",
            Direction::Tx => "Tx",
        };
        if f.is_error() {
            // Vector emits error frames with a zero ID and no payload; the
            // trailing 0 is a placeholder DLC so naive splitters keep the
            // field count aligned with a data line.
            return writeln!(
                self.w,
                "{t:.6} {:>3} 000             {:<4} e 0",
                f.channel + 1,
                dir,
            );
        }
        let id = format!("{:X}{}", f.id, if f.extended { "x" } else { "" });
        if f.is_remote() {
            // Remote frames request a payload by ID; DLC records the
            // requested length and no data bytes follow.
            return writeln!(
                self.w,
                "{t:.6} {:>3} {:<15} {:<4} r {:x}",
                f.channel + 1,
                id,
                dir,
                f.dlc_code(),
            );
        }
        let data: String = f
            .payload()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        if f.is_fd() {
            // CANoe native FD layout (no symbolic name): trailing duration,
            // frame-length, flags, crc and four bit-timing fields are unknown
            // to us and written as zero placeholders.
            writeln!(
                self.w,
                "{t:.6} CANFD {:>3} {:<4} {:>8} {} {} {:x} {:>2} {data} \
                 {:>8} {:>4} {:>8X} {:>8} {:>8} {:>8} {:>8} {:>8}",
                f.channel + 1,
                dir,
                id,
                f.brs() as u8,
                f.esi() as u8,
                f.dlc_code(),
                f.len,
                0,
                0,
                0u32,
                0,
                0,
                0,
                0,
                0,
            )
        } else {
            // Classic data frame: `<t> <ch> <id>[x] <dir> d <dlc:x> <data>`.
            // For len <= 8 the DLC code equals the byte count, so files written
            // by older versions still parse.
            writeln!(
                self.w,
                "{t:.6} {:>3} {:<15} {:<4} d {:x} {data}",
                f.channel + 1,
                id,
                dir,
                f.dlc_code(),
            )
        }
    }

    /// CANoe's Ethernet line: `<t>  ETH <ch> <dir> <len:x>:<L2 hex>`. The
    /// length is the hex L2 byte count (MAC/VLAN/EtherType/payload, no FCS),
    /// matching the lines CANoe writes for automotive Ethernet.
    pub fn write_eth(&mut self, f: &crate::eth::EthFrame) -> std::io::Result<()> {
        let t = f.t_us as f64 / 1e6;
        let dir = match f.dir {
            Direction::Rx => "Rx",
            Direction::Tx => "Tx",
        };
        let l2 = super::pcap::eth_l2_bytes(f);
        let hex: String = l2.iter().map(|b| format!("{b:02X}")).collect();
        writeln!(
            self.w,
            "{t:.6}  ETH {:>3} {:<4} {:x}:{hex}",
            f.bus + 1,
            dir,
            l2.len()
        )
    }

    /// CANoe's FlexRay receive line: `<t> Fr RMSG <chIdx><?> <chA> <chB>
    /// <slot> <cycle> <dir> [name] <byteCount> <dataCount> <data...>`.
    /// Everything this tool stores is written. The version-specific register
    /// dump CANoe puts between the direction token and the frame name is left
    /// out -- the reader anchors on the two byte counts, so nothing depends on
    /// it -- and the two tokens CANoe puts between `RMSG` and the channel flags
    /// (a channel index and one value whose meaning the samples do not reveal)
    /// are written as zeros. Counts and data bytes follow the header's
    /// `base hex`.
    pub fn write_fr(&mut self, r: &crate::trace::FrRow) -> std::io::Result<()> {
        let t = r.t_us as f64 / 1e6;
        let (ch_a, ch_b) = match r.ab {
            2 => (1, 1),
            1 => (0, 1),
            _ => (1, 0),
        };
        // A frame name is one token in ASC; a name with spaces cannot be
        // written without inventing a quoting scheme CANoe would not read.
        let name = r
            .name
            .as_deref()
            .filter(|n| !n.chars().any(char::is_whitespace))
            .map(|n| format!("{n} "))
            .unwrap_or_default();
        let data: String = r
            .payload
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        let len = r.payload.len();
        writeln!(
            self.w,
            "{t:.6} Fr RMSG  0 0 {ch_a} {ch_b} {:>3} {:>3} Rx {name}{len_hex} {len_hex} {data}",
            r.slot,
            r.cycle,
            len_hex = format!("{len:X}"),
        )
    }

    /// Pushes what the buffer holds to disk. A recording should grow while the
    /// frames arrive, not only when it closes.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }

    pub fn finish(mut self) -> std::io::Result<()> {
        writeln!(self.w, "End TriggerBlock")?;
        self.w.flush()
    }
}

/// Parses a Vector/CANoe `.asc` log: classic frames (with the `d`/`r`
/// frame-type token), CAN FD frames (`CANFD` line marker), and FlexRay
/// receive rows. Remote and error frames are recognised and skipped
/// cleanly.
/// Parses an ASC log's CAN frames. The FlexRay-aware variant is
/// [`parse_asc_full`]; this wrapper keeps the plain-CAN entry point the
/// tests use. Non-test builds go through [`parse_asc_full`].
#[cfg(test)]
pub fn parse_asc(content: &str) -> Vec<CanFrame> {
    parse_asc_full(content).0
}

/// [`parse_asc`](Self::parse_asc) plus the FlexRay receive rows the same
/// file carries (`Fr RMSG` lines, CANoe's FlexRay logging shape).
pub fn parse_asc_full(content: &str) -> (Vec<CanFrame>, Vec<crate::trace::FrRow>) {
    let mut frames = Vec::new();
    let mut fr = Vec::new();
    let mut base: u32 = 16;
    for raw in content.lines() {
        match parse_asc_bytes(raw.as_bytes(), &mut base) {
            Some(AscRow::Can(f)) => frames.push(f),
            Some(AscRow::Fr(r)) => fr.push(r),
            None => {}
        }
    }
    (frames, fr)
}

/// One parsed ASC line: a CAN frame or a FlexRay receive row.
enum AscRow {
    Can(CanFrame),
    Fr(crate::trace::FrRow),
}

/// Parses one ASC line, mutating `base` when the header `base hex|dec`
/// token appears. Returns `None` for headers, comments, malformed rows, and
/// trailing fields. Shared with [`AscStream`] so the mmap path and the
/// string path can never drift on line semantics.
fn parse_asc_row(raw: &str, base: &mut u32) -> Option<AscRow> {
    let line = raw.trim();
    if line.is_empty() {
        return None;
    }
    if line.len() > 5 && line[..5].eq_ignore_ascii_case("base ") {
        *base = if line.to_ascii_lowercase().contains("dec") {
            10
        } else {
            16
        };
        return None;
    }
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 5 {
        return None;
    }
    let Ok(t) = toks[0].parse::<f64>() else {
        return None;
    };
    let t_us = (t * 1e6).round() as u64;
    if toks[1].eq_ignore_ascii_case("CANFD") {
        parse_fd(t_us, &toks, *base).map(AscRow::Can)
    } else if toks[1].eq_ignore_ascii_case("Fr") && toks[2].eq_ignore_ascii_case("RMSG") {
        // Receive-message lines only: `Fr PDU` rows re-describe the same
        // frames per-PDU, and `Fr SE`/`Fr SCE` are status events.
        parse_fr_rmsg(t_us, &toks, *base).map(AscRow::Fr)
    } else {
        parse_classic(t_us, &toks, *base).map(AscRow::Can)
    }
}

/// CANoe's FlexRay receive line:
/// `<t> Fr RMSG <..> <chA> <chB> <slot> <cycle> <dir> <nums..> [name]
///  <byteCount> <dataCount> <data bytes...> <trailing fields>`
/// The channel flags are separate 0/1 tokens for channel A and B. The payload
/// is found by its two byte counts -- the first pair of numbers in the file's
/// base that is followed by that many decodable tokens -- rather than by "the
/// first non-numeric token must be the name", so a line without a frame name
/// parses as correctly as one with it. That is also what lets this tool write
/// these lines itself. Data bytes use the file's declared base.
fn parse_fr_rmsg(t_us: u64, toks: &[&str], base: u32) -> Option<crate::trace::FrRow> {
    let ch_a = toks.get(5)?.parse::<u8>().ok()?;
    let ch_b = toks.get(6)?.parse::<u8>().ok()?;
    let slot = toks.get(7)?.parse::<u16>().ok()?;
    let cycle = toks.get(8)?.parse::<u8>().ok()?;
    // The direction token ends the fixed header; the register dump between it
    // and the payload has a layout that varies by CANoe version.
    let dir_pos = (9..toks.len()).find(|&i| {
        matches!(
            toks[i].to_ascii_lowercase().as_str(),
            "tx" | "rx" | "txrq" | "tx req"
        )
    })?;
    let mut counts = None;
    for j in dir_pos + 1..toks.len().saturating_sub(1) {
        // The counts are ordinary numbers of the file, so a `base hex` log
        // states them in hex -- which is also what this tool writes.
        let (Ok(byte_count), Ok(data_count)) = (
            usize::from_str_radix(toks[j], base),
            usize::from_str_radix(toks[j + 1], base),
        ) else {
            continue;
        };
        if data_count > 254 || byte_count > 254 || toks.len() < j + 2 + data_count {
            continue;
        }
        // An empty payload is stated as `0 0`; a lone zero is some other field.
        if data_count == 0 && byte_count != 0 {
            continue;
        }
        if toks[j + 2..j + 2 + data_count]
            .iter()
            .all(|t| u8::from_str_radix(t, base).is_ok())
        {
            counts = Some((j, byte_count.min(data_count)));
            break;
        }
    }
    let (count_pos, len) = counts?;
    let name = toks[dir_pos + 1..count_pos]
        .iter()
        .find(|t| t.parse::<u32>().is_err())
        .map(|t| t.to_string());
    let payload: Vec<u8> = toks[count_pos + 2..count_pos + 2 + len]
        .iter()
        .filter_map(|t| u8::from_str_radix(t, base).ok())
        .collect();
    let ab = match (ch_a > 0, ch_b > 0) {
        (true, true) => 2u8, // both channels
        (false, true) => 1,  // B
        _ => 0,              // A
    };
    Some(crate::trace::FrRow {
        // ASC's `Fr RMSG` line has no cluster field to read (BLF has one), so a
        // two-cluster ASC log reads back as one bus. See `AscWriter::write_fr`.
        bus: 0,
        t_us,
        ab,
        slot,
        cycle,
        payload,
        header_crc: 0,
        flags: 0,
        name,
    })
}

fn parse_id(s: &str, base: u32) -> Option<(u32, bool)> {
    match s.strip_suffix(['x', 'X']) {
        Some(h) => Some((u32::from_str_radix(h, base).ok()?, true)),
        None => Some((u32::from_str_radix(s, base).ok()?, false)),
    }
}

fn parse_dir(s: &str) -> Option<Direction> {
    if s.eq_ignore_ascii_case("tx") {
        Some(Direction::Tx)
    } else if s.eq_ignore_ascii_case("rx") {
        Some(Direction::Rx)
    } else {
        None
    }
}

fn read_data(toks: &[&str], base: u32, count: usize) -> ([u8; MAX_CAN_FD_LEN], usize) {
    let mut data = [0u8; MAX_CAN_FD_LEN];
    let mut n = 0;
    for tok in toks.iter().take(count.min(MAX_CAN_FD_LEN)) {
        match u8::from_str_radix(tok, base).ok() {
            Some(b) => {
                data[n] = b;
                n += 1;
            }
            None => break,
        }
    }
    (data, n)
}

// ---- zero-allocation row parsing ------------------------------------------
//
// A replay walks every line of a capture, so per-frame allocations (`Vec<&str>`,
// lowercase `String`s) and redundant token scans set the ceiling for the whole
// reader. `AscCursor` parses the common ASCII classic-CAN rows in one pass over
// the line; CAN FD, FlexRay, non-ASCII and unusual number forms still go
// through `parse_asc_row` so their exact rules stay in one place.

/// ASCII hex digit value, `0xFF` for anything else. A table turns the
/// per-byte branch tree of the hot payload loop into one indexed load.
const HEX_DIGITS: [u8; 256] = {
    let mut table = [0xFFu8; 256];
    let mut i = 0u8;
    while i < 10 {
        table[(b'0' + i) as usize] = i;
        i += 1;
    }
    let mut i = 0u8;
    while i < 6 {
        table[(b'a' + i) as usize] = 10 + i;
        table[(b'A' + i) as usize] = 10 + i;
        i += 1;
    }
    table
};

#[inline]
fn token_number_fast(token: &[u8], base: u32) -> Option<u32> {
    if token.is_empty() {
        return None;
    }
    let mut value = 0u32;
    let hex = base == 16;
    for &b in token {
        let digit = if hex {
            let digit = HEX_DIGITS[b as usize];
            if digit == 0xFF {
                return None;
            }
            u32::from(digit)
        } else {
            match b {
                b'0'..=b'9' => u32::from(b - b'0'),
                b'a'..=b'f' => u32::from(b - b'a') + 10,
                b'A'..=b'F' => u32::from(b - b'A') + 10,
                _ => return None,
            }
        };
        if digit >= base {
            return None;
        }
        value = value.checked_mul(base)?.checked_add(digit)?;
    }
    Some(value)
}

#[inline]
fn digit_value(b: u8, base: u32) -> Option<u32> {
    let digit = match b {
        b'0'..=b'9' => u32::from(b - b'0'),
        b'a'..=b'f' => u32::from(b - b'a') + 10,
        b'A'..=b'F' => u32::from(b - b'A') + 10,
        _ => return None,
    };
    (digit < base).then_some(digit)
}

#[inline]
fn parse_timestamp_us_slow(token: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(token).ok()?;
    let value = text.parse::<f64>().ok()?;
    Some((value * 1e6).round() as u64)
}

#[derive(Clone, Copy)]
struct AscCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> AscCursor<'a> {
    #[inline]
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    #[inline]
    fn skip_ws(&mut self) {
        let bytes = self.bytes;
        let mut pos = self.pos;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        self.pos = pos;
    }

    /// Next whitespace-delimited token, as a byte slice borrowed from the
    /// original line. Used by the allocation-free CAN FD / FlexRay paths.
    #[inline]
    fn token(&mut self) -> Option<&'a [u8]> {
        self.skip_ws();
        let bytes = self.bytes;
        let len = bytes.len();
        let start = self.pos;
        if start >= len {
            return None;
        }
        let mut i = start;
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        self.pos = i;
        Some(&bytes[start..i])
    }

    /// Parses one decimal (or base-16) token as `u32`, optionally accepting a
    /// trailing `x`/`X` extended-id suffix. Falls back to the standard parser
    /// for forms outside the plain-digit fast path.
    #[inline]
    fn radix(&mut self, base: u32, ext_suffix: bool) -> Option<(u32, bool)> {
        self.skip_ws();
        let bytes = self.bytes;
        let len = bytes.len();
        let start = self.pos;
        let mut i = start;
        if i >= len {
            return None;
        }
        let mut value = 0u32;
        let mut digits = 0usize;
        let mut extended = false;
        let hex = base == 16;
        while i < len && !bytes[i].is_ascii_whitespace() {
            let b = bytes[i];
            if ext_suffix
                && digits > 0
                && matches!(b, b'x' | b'X')
                && (i + 1 == len || bytes[i + 1].is_ascii_whitespace())
            {
                extended = true;
                i += 1;
                break;
            }
            let digit = if hex {
                let digit = HEX_DIGITS[b as usize];
                (digit != 0xFF).then_some(u32::from(digit))
            } else {
                digit_value(b, base)
            };
            let Some(digit) = digit else {
                // Slow path for signs or exotic radix spellings.
                let mut end = i;
                while end < len && !bytes[end].is_ascii_whitespace() {
                    end += 1;
                }
                let token = &bytes[start..end];
                let text = std::str::from_utf8(token).ok()?;
                let (body, ext) = if ext_suffix {
                    match text.strip_suffix(['x', 'X']) {
                        Some(body) => (body, true),
                        None => (text, false),
                    }
                } else {
                    (text, false)
                };
                let value = u32::from_str_radix(body, base).ok()?;
                self.pos = end;
                return Some((value, ext));
            };
            value = value.checked_mul(base)?.checked_add(digit)?;
            digits += 1;
            i += 1;
        }
        if digits == 0 {
            let mut end = start;
            while end < len && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            let token = &bytes[start..end];
            let text = std::str::from_utf8(token).ok()?;
            let (body, ext) = if ext_suffix {
                match text.strip_suffix(['x', 'X']) {
                    Some(body) => (body, true),
                    None => (text, false),
                }
            } else {
                (text, false)
            };
            let value = u32::from_str_radix(body, base).ok()?;
            self.pos = end;
            return Some((value, ext));
        }
        self.pos = i;
        Some((value, extended))
    }

    #[inline]
    fn timestamp(&mut self) -> Option<u64> {
        self.skip_ws();
        let bytes = self.bytes;
        let len = bytes.len();
        let start = self.pos;
        let mut i = start;
        let mut whole = 0u64;
        let mut whole_digits = 0usize;
        while let Some(&b) = bytes.get(i) {
            let digit = b.wrapping_sub(b'0');
            if digit > 9 {
                break;
            }
            whole = whole * 10 + u64::from(digit);
            whole_digits += 1;
            i += 1;
        }
        if whole_digits == 0 {
            return None;
        }
        let mut frac = 0u64;
        let mut frac_digits = 0usize;
        let mut simple = whole_digits <= 14;
        if i < len && bytes[i] == b'.' {
            i += 1;
            let frac_start = i;
            while i < len {
                let digit = bytes[i].wrapping_sub(b'0');
                if digit > 9 {
                    break;
                }
                i += 1;
            }
            frac_digits = i - frac_start;
            if frac_digits > 6 {
                simple = false;
                frac_digits = 0;
            } else if frac_digits > 0 && (i == len || bytes[i].is_ascii_whitespace()) {
                // Most captures use 4 (some 3/6) fractional digits. Compute
                // the common widths without a digit-index loop, then scale.
                let d = |k: usize| u64::from(bytes[frac_start + k] - b'0');
                let value = match frac_digits {
                    4 => d(0) * 1_000 + d(1) * 100 + d(2) * 10 + d(3),
                    6 => (((((d(0) * 10 + d(1)) * 10 + d(2)) * 10 + d(3)) * 10 + d(4)) * 10) + d(5),
                    n => {
                        let mut v = 0u64;
                        for k in 0..n {
                            v = v * 10 + d(k);
                        }
                        v
                    }
                };
                frac = value * 10u64.pow((6 - frac_digits) as u32);
                frac_digits = 6;
            } else if frac_digits > 0 {
                simple = false;
                frac_digits = 0;
            }
        }
        if i < len && !bytes[i].is_ascii_whitespace() {
            simple = false;
        }
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        self.pos = i;
        if !simple {
            return parse_timestamp_us_slow(&bytes[start..i]);
        }
        while frac_digits < 6 {
            frac *= 10;
            frac_digits += 1;
        }
        Some(whole * 1_000_000 + frac)
    }

    #[inline]
    fn direction(&mut self) -> Option<Direction> {
        self.skip_ws();
        let bytes = self.bytes;
        let i = self.pos;
        let a = *bytes.get(i)? | 0x20;
        let b = *bytes.get(i + 1)? | 0x20;
        let dir = match (a, b) {
            (b'r', b'x') => Direction::Rx,
            (b't', b'x') => Direction::Tx,
            _ => return None,
        };
        if i + 2 < bytes.len() && !bytes[i + 2].is_ascii_whitespace() {
            return None;
        }
        self.pos = i + 2;
        Some(dir)
    }

    #[inline]
    fn frame_kind(&mut self) -> Option<u8> {
        self.skip_ws();
        let bytes = self.bytes;
        let i = self.pos;
        let kind = *bytes.get(i)? | 0x20;
        if !matches!(kind, b'd' | b'r' | b'e') {
            return None;
        }
        if i + 1 < bytes.len() && !bytes[i + 1].is_ascii_whitespace() {
            return None;
        }
        self.pos = i + 1;
        Some(kind)
    }

    /// Fills the frame payload in the common hex representation. A token is
    /// normally two characters; one-character and longer forms fall back to
    /// the standard byte parser, and a malformed token leaves the remaining
    /// bytes zero exactly as `read_data` did.
    #[inline]
    fn payload_hex(&mut self, len: usize, data: &mut [u8; MAX_CAN_FD_LEN]) {
        let bytes = self.bytes;
        let blen = bytes.len();
        let mut pos = self.pos;
        let mut written = 0usize;
        let count = len.min(MAX_CAN_FD_LEN);
        while written < count {
            while pos < blen && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= blen {
                break;
            }
            // Fast path for the overwhelmingly common `AA BB CC` shape: two
            // hex digits followed by a separator, or ending the line. The
            // branchy token parser below stays for one-digit, malformed and
            // longer tokens.
            if pos + 1 < blen {
                let first = HEX_DIGITS[bytes[pos] as usize];
                let second = HEX_DIGITS[bytes[pos + 1] as usize];
                if first != 0xFF
                    && second != 0xFF
                    && (pos + 2 == blen || bytes[pos + 2].is_ascii_whitespace())
                {
                    data[written] = (first << 4) | second;
                    written += 1;
                    pos += if pos + 2 == blen { 2 } else { 3 };
                    continue;
                }
            }
            let start = pos;
            let first = HEX_DIGITS[bytes[pos] as usize];
            if first == 0xFF {
                break;
            }
            let mut value = u32::from(first);
            pos += 1;
            if pos < blen && !bytes[pos].is_ascii_whitespace() {
                let second = HEX_DIGITS[bytes[pos] as usize];
                if second == 0xFF {
                    break;
                }
                value = (value << 4) | u32::from(second);
                pos += 1;
                if pos < blen && !bytes[pos].is_ascii_whitespace() {
                    while pos < blen && !bytes[pos].is_ascii_whitespace() {
                        pos += 1;
                    }
                    let token = &bytes[start..pos];
                    let Ok(text) = std::str::from_utf8(token) else {
                        break;
                    };
                    let Ok(byte) = u8::from_str_radix(text, 16) else {
                        break;
                    };
                    data[written] = byte;
                    written += 1;
                    continue;
                }
            }
            data[written] = value as u8;
            written += 1;
        }
        self.pos = pos;
    }

    /// Parses one payload byte token; returns false without consuming on a
    /// malformed token so the caller leaves the remaining bytes zero, matching
    /// the old `read_data` break-on-first-failure rule.
    #[inline]
    fn payload_byte(&mut self, base: u32, out: &mut u8) -> bool {
        self.skip_ws();
        let bytes = self.bytes;
        let len = bytes.len();
        let start = self.pos;
        let mut i = start;
        if i >= len {
            return false;
        }
        let mut value = 0u32;
        let mut digits = 0usize;
        while i < len && !bytes[i].is_ascii_whitespace() {
            let Some(digit) = digit_value(bytes[i], base) else {
                // Fall back to the standard byte parser for leading `+` etc.
                let mut end = i;
                while end < len && !bytes[end].is_ascii_whitespace() {
                    end += 1;
                }
                let token = &bytes[start..end];
                let Some(text) = std::str::from_utf8(token).ok() else {
                    return false;
                };
                let Ok(byte) = u8::from_str_radix(text, base) else {
                    return false;
                };
                *out = byte;
                self.pos = end;
                return true;
            };
            let Some(next) = value.checked_mul(base).and_then(|v| v.checked_add(digit)) else {
                return false;
            };
            if next > 255 {
                return false;
            }
            value = next;
            digits += 1;
            i += 1;
        }
        if digits == 0 {
            return false;
        }
        *out = value as u8;
        self.pos = i;
        true
    }
}

/// Parses one ASC line from bytes. The fast path covers classic CAN rows;
/// headers, CAN FD, FlexRay, non-ASCII rows and unusual timestamps reuse
/// [`parse_asc_row`] so their semantics stay shared with the string path.
fn parse_asc_bytes(raw: &[u8], base: &mut u32) -> Option<AscRow> {
    if let Some(frame) = parse_classic_single_space(raw, *base) {
        return Some(AscRow::Can(frame));
    }
    let mut cursor = AscCursor::new(raw);
    cursor.skip_ws();
    let first = *raw.get(cursor.pos)?;
    if first.is_ascii_digit() {
        let t_us = cursor.timestamp()?;
        cursor.skip_ws();
        let second = *raw.get(cursor.pos)?;
        if !second.is_ascii_digit() {
            // Non-ASCII rows historically went through the UTF-8 string
            // parser (and were dropped when invalid); validate once here so
            // the byte fast paths keep that rule while the text is reused for
            // the fallback.
            let text = std::str::from_utf8(raw).ok()?;
            let mut probe = cursor;
            if let Some(kind) = probe.token() {
                if kind.eq_ignore_ascii_case(b"CANFD") {
                    if let Some(frame) = parse_fd_cursor(probe, t_us, *base) {
                        return Some(AscRow::Can(frame));
                    }
                    return parse_asc_row(text, base);
                }
                if kind.eq_ignore_ascii_case(b"Fr") {
                    let mut probe2 = probe;
                    if probe2
                        .token()
                        .is_some_and(|tok| tok.eq_ignore_ascii_case(b"RMSG"))
                        && let Some(row) = parse_fr_rmsg_bytes(raw, t_us, *base)
                    {
                        return Some(AscRow::Fr(row));
                    }
                }
            }
            return parse_asc_row(text, base);
        }
        return parse_classic_cursor(cursor, t_us, base).map(AscRow::Can);
    }
    if matches!(first, b'b' | b'B') {
        let text = std::str::from_utf8(raw).ok()?;
        let _ = parse_asc_row(text, base);
        return None;
    }
    if matches!(first, b'.' | b'+' | b'-') {
        let text = std::str::from_utf8(raw).ok()?;
        return parse_asc_row(text, base);
    }
    None
}

#[inline]
fn parse_classic_cursor(mut cursor: AscCursor<'_>, t_us: u64, base: &mut u32) -> Option<CanFrame> {
    let channel = cursor.radix(10, false)?.0;
    let (id, extended) = cursor.radix(*base, true)?;
    let dir = cursor.direction()?;
    let kind = cursor.frame_kind()?;
    let channel = channel.saturating_sub(1) as u8;
    if kind == b'e' {
        return Some(CanFrame {
            t_us,
            channel,
            id: 0,
            extended,
            len: 0,
            data: [0u8; MAX_CAN_FD_LEN],
            dir,
            flags: FrameFlags::ERROR,
        });
    }
    let code = cursor.radix(*base, false)?.0;
    let len = dlc2len(code as u8);
    if kind == b'r' {
        return Some(CanFrame {
            t_us,
            channel,
            id,
            extended,
            len,
            data: [0u8; MAX_CAN_FD_LEN],
            dir,
            flags: FrameFlags::RTR,
        });
    }
    let mut data = [0u8; MAX_CAN_FD_LEN];
    if *base == 16 {
        cursor.payload_hex(usize::from(len), &mut data);
    } else {
        for slot in data.iter_mut().take(usize::from(len).min(MAX_CAN_FD_LEN)) {
            if !cursor.payload_byte(*base, slot) {
                break;
            }
        }
    }
    Some(CanFrame {
        t_us,
        channel,
        id,
        extended,
        len,
        data,
        dir,
        flags: FrameFlags::NONE,
    })
}

#[inline]
fn dec_digit(b: u8) -> Option<u64> {
    let d = b.wrapping_sub(b'0');
    (d <= 9).then_some(u64::from(d))
}

#[inline]
fn parse_dec_small(token: &[u8]) -> Option<u64> {
    let d = |i: usize| dec_digit(token[i]);
    match token.len() {
        1 => d(0),
        2 => Some(d(0)? * 10 + d(1)?),
        3 => Some((d(0)? * 10 + d(1)?) * 10 + d(2)?),
        4 => Some(((d(0)? * 10 + d(1)?) * 10 + d(2)?) * 10 + d(3)?),
        5 => Some((((d(0)? * 10 + d(1)?) * 10 + d(2)?) * 10 + d(3)?) * 10 + d(4)?),
        6 => Some(((((d(0)? * 10 + d(1)?) * 10 + d(2)?) * 10 + d(3)?) * 10 + d(4)?) * 10 + d(5)?),
        _ => None,
    }
}

#[inline]
fn hex_digit(b: u8) -> Option<u32> {
    let d = HEX_DIGITS[b as usize];
    (d != 0xFF).then_some(u32::from(d))
}

#[inline]
fn parse_hex_small(token: &[u8]) -> Option<u32> {
    let d = |i: usize| hex_digit(token[i]);
    match token.len() {
        1 => d(0),
        2 => Some((d(0)? << 4) | d(1)?),
        3 => Some((((d(0)? << 4) | d(1)?) << 4) | d(2)?),
        4 => Some(((((d(0)? << 4) | d(1)?) << 4) | d(2)?) << 4 | d(3)?),
        5 => Some((((((d(0)? << 4) | d(1)?) << 4) | d(2)?) << 4 | d(3)?) << 4 | d(4)?),
        6 => {
            Some(((((((d(0)? << 4) | d(1)?) << 4) | d(2)?) << 4 | d(3)?) << 4 | d(4)?) << 4 | d(5)?)
        }
        7 => Some(
            (((((((d(0)? << 4) | d(1)?) << 4) | d(2)?) << 4 | d(3)?) << 4 | d(4)?) << 4 | d(5)?)
                << 4
                | d(6)?,
        ),
        8 => Some(
            ((((((((d(0)? << 4) | d(1)?) << 4) | d(2)?) << 4 | d(3)?) << 4 | d(4)?) << 4 | d(5)?)
                << 4
                | d(6)?)
                << 4
                | d(7)?,
        ),
        _ => None,
    }
}

/// First six space positions in the header (all classic header tokens fit in
/// the first 32 bytes). SSE2 extracts them in two loads on x86-64; short
/// lines scan scalar and anything with the sixth space past 32 bytes falls
/// back to the general token walker.
#[inline]
fn first_six_spaces(line: &[u8]) -> Option<[usize; 6]> {
    let mut out = [0usize; 6];
    #[cfg(target_arch = "x86_64")]
    {
        if line.len() >= 32 {
            use std::arch::x86_64::{
                __m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
            };
            let (m0, m1) = unsafe {
                let space = _mm_set1_epi8(b' ' as i8);
                let lo = _mm_loadu_si128(line.as_ptr() as *const __m128i);
                let hi = _mm_loadu_si128(line.as_ptr().add(16) as *const __m128i);
                (
                    _mm_movemask_epi8(_mm_cmpeq_epi8(lo, space)) as u32,
                    _mm_movemask_epi8(_mm_cmpeq_epi8(hi, space)) as u32,
                )
            };
            let mut mask = u64::from(m0) | (u64::from(m1) << 16);
            if mask.count_ones() >= 6 {
                for slot in &mut out {
                    let bit = mask.trailing_zeros() as usize;
                    *slot = bit;
                    mask &= mask - 1;
                }
                return Some(out);
            }
            return None;
        }
    }
    let limit = line.len().min(32);
    let mut p = 0usize;
    for slot in &mut out {
        while p < limit && line[p] != b' ' {
            p += 1;
        }
        if p >= limit {
            return None;
        }
        *slot = p;
        p += 1;
    }
    Some(out)
}

const EMPTY_FRAME: CanFrame = CanFrame {
    t_us: 0,
    channel: 0,
    id: 0,
    extended: false,
    len: 0,
    data: [0u8; MAX_CAN_FD_LEN],
    dir: Direction::Rx,
    flags: FrameFlags::NONE,
};

/// Fast path for the single-space classic CAN layout (one space between
/// tokens, hex base, 4- or 6-digit fractional timestamps, one-byte DLC code
/// 0..=8). Writes into a zeroed `frame` directly so streaming readers avoid
/// an intermediate stack copy. Returns false for any other spelling so the
/// general cursor parser takes over.
#[inline]
fn fill_classic_single_space(raw: &[u8], base: u32, frame: &mut CanFrame) -> bool {
    if base != 16 {
        return false;
    }
    let bytes = raw;
    let blen = bytes.len();
    let mut p = 0usize;
    while p < blen && bytes[p] == b' ' {
        p += 1;
    }
    if p >= blen {
        return false;
    }
    let whole_start = p;
    let mut whole = 0u64;
    while p < blen {
        let d = bytes[p].wrapping_sub(b'0');
        if d > 9 {
            break;
        }
        if p - whole_start >= 9 {
            return false;
        }
        whole = whole * 10 + u64::from(d);
        p += 1;
    }
    if p == whole_start || p >= blen || bytes[p] != b'.' {
        return false;
    }
    p += 1;
    let frac_start = p;
    let frac;
    if let Some(end) = p.checked_add(5).filter(|end| *end <= blen)
        && bytes.get(end - 1) == Some(&b' ')
    {
        let d0 = bytes[frac_start].wrapping_sub(b'0');
        let d1 = bytes[frac_start + 1].wrapping_sub(b'0');
        let d2 = bytes[frac_start + 2].wrapping_sub(b'0');
        let d3 = bytes[frac_start + 3].wrapping_sub(b'0');
        if d0 <= 9 && d1 <= 9 && d2 <= 9 && d3 <= 9 {
            frac = ((u64::from(d0) * 1_000 + u64::from(d1) * 100 + u64::from(d2) * 10)
                + u64::from(d3))
                * 100;
            p = end;
        } else {
            return false;
        }
    } else if p + 7 <= blen && bytes[p + 6] == b' ' {
        let d = |k: usize| bytes[p + k].wrapping_sub(b'0');
        let (d0, d1, d2, d3, d4, d5) = (d(0), d(1), d(2), d(3), d(4), d(5));
        if d0 > 9 || d1 > 9 || d2 > 9 || d3 > 9 || d4 > 9 || d5 > 9 {
            return false;
        }
        frac = (((((u64::from(d0) * 10 + u64::from(d1)) * 10 + u64::from(d2)) * 10
            + u64::from(d3))
            * 10
            + u64::from(d4))
            * 10)
            + u64::from(d5);
        p += 7;
    } else {
        return false;
    }
    let Some(t_us) = whole
        .checked_mul(1_000_000)
        .and_then(|v| v.checked_add(frac))
    else {
        return false;
    };

    let channel_start = p;
    let mut channel = 0u32;
    while p < blen {
        let d = bytes[p].wrapping_sub(b'0');
        if d > 9 {
            break;
        }
        if p - channel_start >= 9 {
            return false;
        }
        channel = channel * 10 + u32::from(d);
        p += 1;
    }
    if p == channel_start || p >= blen || bytes[p] != b' ' {
        return false;
    }
    p += 1;

    let id_start = p;
    let mut id = 0u32;
    let mut extended = false;
    while p < blen {
        let b = bytes[p];
        if b == b' ' {
            break;
        }
        if (b == b'x' || b == b'X') && p > id_start && p + 1 < blen && bytes[p + 1] == b' ' {
            extended = true;
            p += 1;
            break;
        }
        if p - id_start >= 8 {
            return false;
        }
        let digit = HEX_DIGITS[b as usize];
        if digit == 0xFF {
            return false;
        }
        id = (id << 4) | u32::from(digit);
        p += 1;
    }
    if p == id_start || p >= blen || bytes[p] != b' ' {
        return false;
    }
    p += 1;

    if p + 3 > blen {
        return false;
    }
    let a = bytes[p] | 0x20;
    let b = bytes[p + 1] | 0x20;
    let dir = match (a, b) {
        (b'r', b'x') => Direction::Rx,
        (b't', b'x') => Direction::Tx,
        _ => return false,
    };
    if bytes[p + 2] != b' ' {
        return false;
    }
    p += 3;

    if p + 2 > blen {
        return false;
    }
    let kind = bytes[p] | 0x20;
    if !matches!(kind, b'd' | b'r' | b'e') || bytes[p + 1] != b' ' {
        return false;
    }
    p += 2;
    let channel = channel.saturating_sub(1) as u8;

    frame.t_us = t_us;
    frame.channel = channel;
    frame.dir = dir;
    if kind == b'e' {
        frame.id = 0;
        frame.extended = extended;
        frame.len = 0;
        frame.flags = FrameFlags::ERROR;
        return true;
    }
    if p + 2 > blen {
        return false;
    }
    let code = bytes[p];
    if !(b'0'..=b'8').contains(&code) || bytes[p + 1] != b' ' {
        return false;
    }
    let frame_len = code - b'0';
    p += 2;
    frame.id = id;
    frame.extended = extended;
    frame.len = frame_len;
    if kind == b'r' {
        frame.flags = FrameFlags::RTR;
        return true;
    }
    frame.flags = FrameFlags::NONE;
    let count = usize::from(frame_len);
    if frame_len == 8 {
        if p + 23 > blen {
            return false;
        }
        for (i, slot) in frame.data.iter_mut().take(8).enumerate() {
            let q = p + i * 3;
            let d0 = HEX_DIGITS[bytes[q] as usize];
            let d1 = HEX_DIGITS[bytes[q + 1] as usize];
            if d0 == 0xFF || d1 == 0xFF || (i < 7 && bytes[q + 2] != b' ') {
                return false;
            }
            *slot = (d0 << 4) | d1;
        }
        return true;
    }
    let mut written = 0usize;
    while written < count {
        if p + 1 >= blen {
            break;
        }
        let d0 = HEX_DIGITS[bytes[p] as usize];
        let d1 = HEX_DIGITS[bytes[p + 1] as usize];
        if d0 == 0xFF || d1 == 0xFF {
            return false;
        }
        frame.data[written] = (d0 << 4) | d1;
        written += 1;
        p += 2;
        if written < count {
            if p >= blen || bytes[p] != b' ' {
                return false;
            }
            p += 1;
        }
    }
    true
}

#[inline]
fn parse_classic_single_space(raw: &[u8], base: u32) -> Option<CanFrame> {
    let mut frame = EMPTY_FRAME;
    if fill_classic_single_space(raw, base, &mut frame) {
        Some(frame)
    } else {
        None
    }
}

/// Parses one line and writes it straight to the caller's queues when it is
/// a classic CAN row. Returns true when a CAN frame was appended to `out`.
#[inline]
fn parse_asc_line_into(
    raw: &[u8],
    base: &mut u32,
    out: &mut Vec<CanFrame>,
    fr_pending: &mut std::collections::VecDeque<crate::trace::FrRow>,
) -> bool {
    if *base == 16 {
        let slot = out.len();
        out.push(EMPTY_FRAME);
        if fill_classic_single_space(raw, *base, &mut out[slot]) {
            return true;
        }
        out.truncate(slot);
    }
    match parse_asc_bytes(raw, base) {
        Some(AscRow::Can(frame)) => {
            out.push(frame);
            true
        }
        Some(AscRow::Fr(row)) => {
            fr_pending.push_back(row);
            false
        }
        None => false,
    }
}
fn parse_classic(t_us: u64, toks: &[&str], base: u32) -> Option<CanFrame> {
    let channel: u32 = toks[1].parse().ok()?;
    let (id, extended) = parse_id(toks[2], base)?;
    let dir = parse_dir(toks[3])?;
    // Vector inserts a frame-type token (`d` data / `r` remote / `e` error)
    // before the DLC. A line without it is not an ASC frame.
    let frametype = toks.get(4)?.to_ascii_lowercase();
    if !matches!(frametype.as_str(), "d" | "r" | "e") {
        return None;
    }
    let dlc_idx = 5;
    let (flags, len, data) = match frametype.as_str() {
        "e" => (FrameFlags::ERROR, 0u8, [0u8; MAX_CAN_FD_LEN]),
        "r" => {
            let code = u32::from_str_radix(toks.get(dlc_idx)?, base).ok()?;
            (FrameFlags::RTR, dlc2len(code as u8), [0u8; MAX_CAN_FD_LEN])
        }
        _ => {
            let code = u32::from_str_radix(toks.get(dlc_idx)?, base).ok()?;
            let n = dlc2len(code as u8);
            let (d, _m) = read_data(toks.get(dlc_idx + 1..)?, base, n as usize);
            (FrameFlags::NONE, n, d)
        }
    };
    // Error frames have no identifier on the wire; normalize to 0 so
    // downstream aggregation and DBC lookup stay well-defined.
    let id = if flags.contains(FrameFlags::ERROR) {
        0
    } else {
        id
    };
    Some(CanFrame {
        t_us,
        channel: channel.saturating_sub(1) as u8,
        id,
        extended,
        len,
        data,
        dir,
        flags,
    })
}

#[inline]
fn token_number_decimal(token: &[u8]) -> Option<u32> {
    if token.first().is_some_and(|b| matches!(b, b'+' | b'-')) {
        return None;
    }
    token_number_fast(token, 10)
}

#[inline]
fn token_number_any(token: &[u8], base: u32) -> Option<u32> {
    if token.first().is_some_and(|b| matches!(b, b'+' | b'-')) {
        return None;
    }
    token_number_fast(token, base)
}

/// Allocation-free byte-cursor counterpart of [`parse_fd`]. Called after the
/// `CANFD` token has been consumed; unusual signed tokens fall back to the
/// string parser via a `None` return.
fn parse_fd_cursor(mut cursor: AscCursor<'_>, t_us: u64, base: u32) -> Option<CanFrame> {
    let channel = token_number_decimal(cursor.token()?)?;
    let dir = cursor.direction()?;
    let (id, extended) = cursor.radix(base, true)?;
    let token = cursor.token()?;
    if token.first().is_some_and(|b| matches!(b, b'+' | b'-')) {
        return None;
    }
    let brs_token = if token_number_decimal(token).is_some() {
        token
    } else {
        cursor.token()?
    };
    let brs = token_number_decimal(brs_token)?;
    let esi = token_number_decimal(cursor.token()?)?;
    let code = token_number_any(cursor.token()?, base)?;
    let data_len = usize::try_from(token_number_decimal(cursor.token()?)?).ok()?;
    if data_len > MAX_CAN_FD_LEN {
        return None;
    }
    let len = dlc2len(code as u8)
        .max(data_len as u8)
        .min(MAX_CAN_FD_LEN as u8);
    let mut data = [0u8; MAX_CAN_FD_LEN];
    if base == 16 {
        cursor.payload_hex(data_len, &mut data);
    } else {
        for slot in data.iter_mut().take(data_len) {
            if !cursor.payload_byte(base, slot) {
                break;
            }
        }
    }
    let mut flags = FrameFlags::FD;
    if brs == 1 {
        flags = flags.union(FrameFlags::BRS);
    }
    if esi == 1 {
        flags = flags.union(FrameFlags::ESI);
    }
    Some(CanFrame {
        t_us,
        channel: channel.saturating_sub(1) as u8,
        id,
        extended,
        len,
        data,
        dir,
        flags,
    })
}

/// Byte counterpart of [`parse_fr_rmsg`]. The canonical shape is parsed
/// without materializing `Vec<&str>` or lowercasing every token; unusual
/// lines fall back to the string parser.
fn parse_fr_rmsg_bytes(raw: &[u8], t_us: u64, base: u32) -> Option<crate::trace::FrRow> {
    let mut toks = AscCursor::new(raw);
    let _timestamp = toks.token()?;
    let kind = toks.token()?;
    if !kind.eq_ignore_ascii_case(b"Fr") {
        return None;
    }
    let rmsg = toks.token()?;
    if !rmsg.eq_ignore_ascii_case(b"RMSG") {
        return None;
    }
    let _channel_index = toks.token()?;
    let _unknown = toks.token()?;
    let ch_a = u8::try_from(token_number_decimal(toks.token()?)?).ok()?;
    let ch_b = u8::try_from(token_number_decimal(toks.token()?)?).ok()?;
    let slot = u16::try_from(token_number_decimal(toks.token()?)?).ok()?;
    let cycle = u8::try_from(token_number_decimal(toks.token()?)?).ok()?;
    loop {
        let token = toks.token()?;
        if token.eq_ignore_ascii_case(b"tx")
            || token.eq_ignore_ascii_case(b"rx")
            || token.eq_ignore_ascii_case(b"txrq")
        {
            break;
        }
    }
    let mut scan = toks;
    let mut first_non_numeric: Option<&[u8]> = None;
    loop {
        let token = scan.token()?;
        let mut look = scan;
        let next_token = look.token()?;
        if token.first().is_some_and(|b| matches!(b, b'+' | b'-'))
            || next_token.first().is_some_and(|b| matches!(b, b'+' | b'-'))
        {
            return None;
        }
        let Some(byte_count) = token_number_fast(token, base) else {
            if first_non_numeric.is_none() && token_number_decimal(token).is_none() {
                first_non_numeric = Some(token);
            }
            continue;
        };
        let Some(data_count) = token_number_fast(next_token, base) else {
            if token_number_decimal(token).is_none() && first_non_numeric.is_none() {
                first_non_numeric = Some(token);
            }
            continue;
        };
        let byte_count = byte_count as usize;
        let data_count = data_count as usize;
        if byte_count > 254 || data_count > 254 {
            if token_number_decimal(token).is_none() && first_non_numeric.is_none() {
                first_non_numeric = Some(token);
            }
            continue;
        }
        if data_count == 0 && byte_count != 0 {
            if token_number_decimal(token).is_none() && first_non_numeric.is_none() {
                first_non_numeric = Some(token);
            }
            continue;
        }
        let mut probe = look;
        let mut valid = true;
        for _ in 0..data_count {
            let Some(item) = probe.token() else {
                valid = false;
                break;
            };
            if token_number_fast(item, base).is_none_or(|value| value > 255) {
                valid = false;
                break;
            }
        }
        if !valid {
            if token_number_decimal(token).is_none() && first_non_numeric.is_none() {
                first_non_numeric = Some(token);
            }
            continue;
        }
        let len = byte_count.min(data_count);
        let mut payload = Vec::with_capacity(len);
        for _ in 0..len {
            let item = look.token().expect("validated above");
            let value = token_number_fast(item, base)?;
            payload.push(u8::try_from(value).ok()?);
        }
        let name = match first_non_numeric {
            Some(token) => Some(std::str::from_utf8(token).ok()?.to_string()),
            None => None,
        };
        let ab = match (ch_a > 0, ch_b > 0) {
            (true, true) => 2,
            (false, true) => 1,
            _ => 0,
        };
        return Some(crate::trace::FrRow {
            bus: 0,
            t_us,
            ab,
            slot,
            cycle,
            payload,
            header_crc: 0,
            flags: 0,
            name,
        });
    }
}

fn parse_fd(t_us: u64, toks: &[&str], base: u32) -> Option<CanFrame> {
    let channel: u32 = toks[2].parse().ok()?;
    let dir = parse_dir(toks[3])?;
    let (id, extended) = parse_id(toks[4], base)?;
    // CANoe's native FD line has no symbolic-name column; python-can's may
    // insert one. A non-numeric token right after the id is that name.
    let mut p = 5;
    if p < toks.len() && toks[p].parse::<u32>().is_err() {
        p += 1;
    }
    let brs = toks.get(p)?.parse::<u32>().ok()?;
    let esi = toks.get(p + 1)?.parse::<u32>().ok()?;
    let code = u32::from_str_radix(toks.get(p + 2)?, base).ok()?;
    let data_len = toks.get(p + 3)?.parse::<usize>().ok()?;
    // The recorded data_length is authoritative over the DLC code.
    let len = dlc2len(code as u8)
        .max(data_len as u8)
        .min(MAX_CAN_FD_LEN as u8);
    let (data, _n) = read_data(toks.get(p + 4..)?, base, data_len);
    let mut flags = FrameFlags::FD;
    if brs == 1 {
        flags = flags.union(FrameFlags::BRS);
    }
    if esi == 1 {
        flags = flags.union(FrameFlags::ESI);
    }
    Some(CanFrame {
        t_us,
        channel: channel.saturating_sub(1) as u8,
        id,
        extended,
        len,
        data,
        dir,
        flags,
    })
}

/// Streaming ASC reader backed by `mmap`, so a 500 MB log costs no heap.
/// Reuses [`parse_asc_row`] to guarantee byte-identical semantics with the
/// in-memory [`parse_asc`] path.
pub struct AscStream {
    data: Backing,
    pos: usize,
    base: u32,
    front: Option<CanFrame>,
    eof: bool,
    /// FlexRay receive rows encountered while hunting for CAN frames.
    /// Delivered through [`FrameStream::poll_fr_rows`] in the order the
    /// cursor reads them.
    fr_pending: std::collections::VecDeque<crate::trace::FrRow>,
    duration: Option<u64>,
}

impl AscStream {
    pub fn open(path: &Path) -> Result<Self, LogError> {
        Ok(Self::from_backing(Backing::map_path(path)?))
    }

    /// Open a byte-cursor stream at a sparse-index checkpoint. `base` is the
    /// active `base hex`/`base dec` setting at that checkpoint; the caller
    /// filters frames before the requested time window.
    pub(crate) fn open_at(path: &Path, pos: usize, base: u32) -> Result<Self, LogError> {
        let data = Backing::map_path(path)?;
        let mut stream = Self::from_backing(data);
        stream.pos = pos.min(stream.data.len());
        stream.base = base;
        stream.front = None;
        stream.eof = false;
        stream.fr_pending.clear();
        Ok(stream)
    }

    /// Test seam: run the byte-cursor path over an in-memory log so the mmap
    /// reader stays covered even though `open_stream` only reaches it above
    /// the 100 MB threshold.
    #[cfg(test)]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::from_backing(Backing::owned(bytes))
    }

    fn from_backing(data: Backing) -> Self {
        let duration = asc_tail_duration_us(data.as_slice());
        AscStream {
            data,
            pos: 0,
            base: 16,
            front: None,
            eof: false,
            fr_pending: std::collections::VecDeque::new(),
            duration,
        }
    }

    /// Parses the next non-empty row from the byte cursor, or `None` at EOF.
    #[inline]
    fn next_row(&mut self) -> Option<AscRow> {
        loop {
            let bytes = self.data.as_slice();
            let len = bytes.len();
            if self.pos >= len {
                self.eof = true;
                return None;
            }
            let start = self.pos;
            let end = match memchr::memchr(b'\n', &bytes[start..]) {
                Some(rel) => start + rel,
                None => len,
            };
            self.pos = end.saturating_add(1).min(len);
            let raw = &bytes[start..end];
            // Non-UTF-8 bytes are rare (Vector writes ASCII), but a stray byte
            // must not abort a whole capture; drop the line and keep going.
            if let Some(row) = parse_asc_bytes(raw, &mut self.base) {
                return Some(row);
            }
            if self.pos >= len {
                self.eof = true;
                return None;
            }
        }
    }

    /// Reads forward until `front` holds a frame or the file is exhausted.
    /// Kept at one frame of lookahead so `peek_t` never over-consumes.
    /// FlexRay rows met on the way queue in `fr_pending`.
    fn fill(&mut self) {
        while self.front.is_none() && !self.eof {
            match self.next_row() {
                Some(AscRow::Can(frame)) => self.front = Some(frame),
                Some(AscRow::Fr(r)) => self.fr_pending.push_back(r),
                None => break,
            }
        }
    }
}

impl FrameStream for AscStream {
    fn peek_t(&mut self) -> Option<u64> {
        if self.front.is_none() {
            self.fill();
        }
        self.front.as_ref().map(|f| f.t_us)
    }

    fn next_frame(&mut self) -> Option<CanFrame> {
        if self.front.is_none() {
            self.fill();
        }
        let f = self.front.take()?;
        if self.front.is_none() && self.pos >= self.data.len() {
            self.eof = true;
        }
        Some(f)
    }

    fn poll_can_frames(&mut self, upto_t_us: u64, budget: usize, out: &mut Vec<CanFrame>) {
        while out.len() < budget {
            if let Some(frame) = self.front.take() {
                if frame.t_us > upto_t_us {
                    self.front = Some(frame);
                    break;
                }
                out.push(frame);
                continue;
            }
            if self.eof {
                break;
            }
            let bytes = self.data.as_slice();
            let len = bytes.len();
            if self.pos >= len {
                self.eof = true;
                break;
            }
            let start = self.pos;
            let end = match memchr::memchr(b'\n', &bytes[start..]) {
                Some(rel) => start + rel,
                None => len,
            };
            self.pos = end.saturating_add(1).min(len);
            let raw = &bytes[start..end];
            let appended = parse_asc_line_into(raw, &mut self.base, out, &mut self.fr_pending);
            if appended && out.last().is_some_and(|frame| frame.t_us > upto_t_us) {
                let frame = out.pop().expect("just appended");
                self.front = Some(frame);
                break;
            }
            if self.pos >= len {
                self.eof = true;
            }
        }
    }

    fn duration_us(&self) -> Option<u64> {
        self.duration
    }

    fn read_progress(&self) -> Option<(u64, u64)> {
        Some((self.pos as u64, self.data.len() as u64))
    }

    fn describe(&self) -> String {
        match self.duration {
            Some(d) => format!("ASC, {:.1} s", d as f64 / 1e6),
            None => "ASC".to_string(),
        }
    }

    fn peek_fr_t(&mut self) -> Option<u64> {
        // A FlexRay-only file never fills `front`, so keep reading here
        // until a row queues or the file ends.
        while self.fr_pending.is_empty() && !self.eof {
            self.fill();
            if self.front.is_some() {
                break; // more CAN first; FR rows re-queue on later fills
            }
        }
        self.fr_pending.front().map(|r| r.t_us)
    }

    fn poll_fr_rows(&mut self, upto_t_us: u64, out: &mut Vec<crate::trace::FrRow>) {
        while let Some(r) = self.fr_pending.front() {
            if r.t_us > upto_t_us {
                break;
            }
            let r = self.fr_pending.pop_front().expect("checked above");
            out.push(r);
        }
    }
}

/// Best-effort tail read: parse the last 8 KB and report the timestamp of
/// the final frame line. Avoids a full-file scan during open; the caller
/// gets a slightly-off duration only when the last 8 KB is entirely
/// comments or the file has fewer than one frame.
/// Analyze metadata without building a `CanFrame` per line. It still walks
/// the file once (the IDs live on every line), but skips timestamps, payloads,
/// directions and the full token vector; on a long ASC this is several times
/// faster than replay parsing.
pub(crate) struct AscIndex {
    pub duration_us: Option<u64>,
    pub frames: u64,
    pub can: [u64; 256],
    pub fr: [u64; 256],
    pub eth: [u64; 256],
    pub can_ids: std::collections::HashSet<(u8, u32)>,
    pub fr_ids: std::collections::HashSet<(u8, u16)>,
    /// Direct-mapped "already inserted" cache: busy logs repeat a few
    /// hundred identifiers, so most rows avoid a HashSet probe entirely.
    can_seen: [u64; 1024],
}

impl Default for AscIndex {
    fn default() -> Self {
        Self {
            duration_us: None,
            frames: 0,
            can: [0; 256],
            fr: [0; 256],
            eth: [0; 256],
            can_ids: std::collections::HashSet::new(),
            fr_ids: std::collections::HashSet::new(),
            can_seen: [u64::MAX; 1024],
        }
    }
}

#[inline]
fn next_token<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return None;
    }
    let start = *pos;
    while *pos < bytes.len() && !bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    Some(&bytes[start..*pos])
}

#[inline]
fn token_number(token: &[u8], base: u32) -> Option<u32> {
    let token = match token.last() {
        Some(b'x' | b'X') => &token[..token.len() - 1],
        _ => token,
    };
    token_number_fast(token, base)
}

#[inline]
fn token_is(token: &[u8], word: &[u8]) -> bool {
    token.eq_ignore_ascii_case(word)
}

#[inline]
fn bump_index_can(index: &mut AscIndex, channel: u32, id: u32) {
    let channel = channel.saturating_sub(1) as usize;
    if channel < 256 {
        index.can[channel] += 1;
        let key = ((channel as u64) << 32) | u64::from(id);
        let slot = (id as usize ^ channel.wrapping_mul(131)) & (index.can_seen.len() - 1);
        if index.can_seen[slot] != key {
            index.can_seen[slot] = key;
            index.can_ids.insert((channel as u8, id));
        }
        index.frames += 1;
    }
}

/// Fast index path for single-space hex classic rows. It extracts the header
/// spaces in one SIMD step, skips payload and DLC entirely, and fuses each
/// token's bounds with its value parse; anything with another layout falls
/// back to the general token walker.
#[inline]
fn scan_index_line_fast(line: &[u8], index: &mut AscIndex) -> bool {
    if line.is_empty() || !line[0].is_ascii_digit() {
        return false;
    }
    let Some(sp) = first_six_spaces(line) else {
        return false;
    };
    if sp[0] == 0 {
        return false;
    }
    let ch_start = sp[0] + 1;
    if ch_start >= sp[1] {
        return false;
    }
    let Some(channel) = parse_dec_small(&line[ch_start..sp[1]]) else {
        return false;
    };
    let Ok(channel) = u32::try_from(channel) else {
        return false;
    };

    let id_start = sp[1] + 1;
    if id_start >= sp[2] {
        return false;
    }
    let mut id_tok = &line[id_start..sp[2]];
    if let Some(&last) = id_tok.last()
        && matches!(last, b'x' | b'X')
    {
        id_tok = &id_tok[..id_tok.len() - 1];
        if id_tok.is_empty() {
            return false;
        }
    }
    let Some(id) = parse_hex_small(id_tok) else {
        return false;
    };

    let dir_start = sp[2] + 1;
    if sp[3] - dir_start != 2 {
        return false;
    }
    let a = line[dir_start] | 0x20;
    let b = line[dir_start + 1] | 0x20;
    if !matches!((a, b), (b'r', b'x') | (b't', b'x')) {
        return false;
    }

    let kind_start = sp[3] + 1;
    if sp[4] - kind_start != 1 {
        return false;
    }
    let kind = line[kind_start] | 0x20;
    if !matches!(kind, b'd' | b'r' | b'e') {
        return false;
    }
    bump_index_can(index, channel, if kind == b'e' { 0 } else { id });
    true
}

fn scan_index_line(line: &[u8], base: &mut u32, index: &mut AscIndex) {
    if *base == 16 && scan_index_line_fast(line, index) {
        return;
    }
    let len = line.len();
    let mut pos = 0;
    while pos < len && line[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos >= len {
        return;
    }
    let first_start = pos;
    while pos < len && !line[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let first = &line[first_start..pos];
    if token_is(first, b"base") {
        *base = if line.windows(3).any(|w| w.eq_ignore_ascii_case(b"dec")) {
            10
        } else {
            16
        };
        return;
    }
    // A data line starts with a timestamp. Headers and comments do not.
    if !first[0].is_ascii_digit() {
        return;
    }
    while pos < len && line[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos >= len {
        return;
    }
    let second_start = pos;
    while pos < len && !line[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let second = &line[second_start..pos];
    if token_is(second, b"CANFD") {
        let Some(channel) = next_token(line, &mut pos).and_then(|t| token_number(t, 10)) else {
            return;
        };
        if next_token(line, &mut pos).is_none() {
            return;
        }
        let Some(id) = next_token(line, &mut pos).and_then(|t| token_number(t, *base)) else {
            return;
        };
        bump_index_can(index, channel, id);
        return;
    }
    if token_is(second, b"Fr") {
        if next_token(line, &mut pos).is_none_or(|t| !token_is(t, b"RMSG")) {
            return;
        }
        // chA, chB sit before the slot; ASC has no cluster id for a row.
        let _ = next_token(line, &mut pos);
        let _ = next_token(line, &mut pos);
        let _ = next_token(line, &mut pos);
        let _ = next_token(line, &mut pos);
        let Some(slot) = next_token(line, &mut pos).and_then(|t| token_number(t, 10)) else {
            return;
        };
        if let Ok(slot) = u16::try_from(slot) {
            index.fr[0] += 1;
            index.fr_ids.insert((0, slot));
            index.frames += 1;
        }
        return;
    }
    // Classic CAN: channel, id, direction, frame type. The payload can stay
    // unread; the type token is enough to reject headers.
    let Some(channel) = token_number(second, 10) else {
        return;
    };
    let Some(id_token) = next_token(line, &mut pos) else {
        return;
    };
    let Some(dir) = next_token(line, &mut pos) else {
        return;
    };
    if !(dir.eq_ignore_ascii_case(b"Rx") || dir.eq_ignore_ascii_case(b"Tx")) {
        return;
    }
    let Some(kind) = next_token(line, &mut pos) else {
        return;
    };
    if !(kind.eq_ignore_ascii_case(b"d")
        || kind.eq_ignore_ascii_case(b"r")
        || kind.eq_ignore_ascii_case(b"e"))
    {
        return;
    }
    let mut id = token_number(id_token, *base).unwrap_or(0);
    if kind.eq_ignore_ascii_case(b"e") {
        id = 0;
    }
    bump_index_can(index, channel, id);
}

pub(crate) fn scan_index(path: &Path, mut progress: impl FnMut(u64, u64)) -> Option<AscIndex> {
    let data = Backing::map_path(path).ok()?;
    let bytes = data.as_slice();
    let total = bytes.len() as u64;
    let mut index = AscIndex::default();
    let mut base = 16u32;
    let mut pos = 0usize;
    let mut lines = 0u32;
    let mut last = std::time::Instant::now();
    progress(0, total);
    while pos < bytes.len() {
        let start = pos;
        let end = match memchr::memchr(b'\n', &bytes[pos..]) {
            Some(rel) => pos + rel,
            None => bytes.len(),
        };
        pos = end.saturating_add(1).min(bytes.len());
        scan_index_line(&bytes[start..end], &mut base, &mut index);
        lines += 1;
        if lines >= 1_024 {
            lines = 0;
            let now = std::time::Instant::now();
            if now.duration_since(last) >= std::time::Duration::from_millis(100) {
                progress(pos as u64, total);
                last = now;
            }
        }
    }
    index.duration_us = asc_tail_duration_us(bytes);
    progress(total, total);
    Some(index)
}

pub(crate) fn build_time_index(
    path: &Path,
) -> Result<
    (
        u64,
        Vec<crate::log::time_index::TimeCheckpoint>,
        Option<u64>,
    ),
    LogError,
> {
    use crate::log::time_index::TimeCheckpoint;
    let data = Backing::map_path(path)?;
    let bytes = data.as_slice();
    let mut base = 16u32;
    let mut pos = 0usize;
    let mut frames = 0u64;
    let mut last_t = None;
    let mut checkpoints = Vec::new();
    const CHECKPOINT_FRAMES: u64 = 1_024;
    while pos < bytes.len() {
        let start = pos;
        let end = match memchr::memchr(b'\n', &bytes[pos..]) {
            Some(rel) => pos + rel,
            None => bytes.len(),
        };
        pos = end.saturating_add(1).min(bytes.len());
        let raw = &bytes[start..end];
        let row = parse_asc_bytes(raw, &mut base);
        if let Some(row) = row {
            let t_us = match &row {
                AscRow::Can(frame) => frame.t_us,
                AscRow::Fr(row) => row.t_us,
            };
            if frames.is_multiple_of(CHECKPOINT_FRAMES) {
                checkpoints.push(TimeCheckpoint {
                    t_us,
                    pos: start,
                    aux: u64::from(base),
                });
            }
            frames += 1;
            last_t = Some(last_t.map_or(t_us, |last: u64| last.max(t_us)));
        }
    }
    Ok((
        0,
        checkpoints,
        last_t.or_else(|| asc_tail_duration_us(bytes)),
    ))
}

pub fn asc_tail_duration_us(bytes: &[u8]) -> Option<u64> {
    const WINDOW: usize = 8 * 1024;
    let start = bytes.len().saturating_sub(WINDOW);
    let tail = &bytes[start..];
    let Ok(s) = std::str::from_utf8(tail) else {
        return None;
    };
    let mut base = 16u32;
    let mut last: Option<u64> = None;
    for line in s.lines() {
        match parse_asc_row(line, &mut base) {
            Some(AscRow::Can(frame)) => last = Some(frame.t_us),
            Some(AscRow::Fr(row)) => last = Some(row.t_us),
            None => {}
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::FrRow;

    /// The user's real CANoe recording of the FlexRay demo cluster: a
    /// pure-FlexRay log (no CAN frames at all) whose `Fr RMSG` lines
    /// carry slot/cycle/name and the full payload. This is the
    /// ground-truth check for the ASC FlexRay reader.
    #[test]
    fn the_real_canoe_flexray_asc_parses() {
        let Ok(text) = std::fs::read_to_string(crate::test_assets::logging_asc()) else {
            panic!("the generated ASC fixture is missing");
        };
        let (frames, fr) = parse_asc_full(&text);
        assert!(
            frames.is_empty(),
            "the logging session carried no CAN traffic: {}",
            frames.len()
        );
        assert_eq!(fr.len(), 30_600, "every Fr RMSG line becomes a row");

        // The file's first receive: slot 13, cycle 0, named from the
        // logging configuration, 26-byte payload.
        let first = &fr[0];
        assert_eq!(first.t_us, 549);
        assert_eq!(first.slot, 13);
        assert_eq!(first.cycle, 0);
        assert_eq!(first.name.as_deref(), Some("Frame_13_0_2"));
        assert_eq!(first.payload.len(), 26);
        // The payload is read in the file's declared base (dec here):
        // this row is all zeros but one byte.
        assert_eq!(first.payload[0], 0);

        // Timestamps ascend over the whole 30-second capture.
        assert!(
            fr.windows(2).all(|w| w[1].t_us >= w[0].t_us),
            "log order is time order"
        );
    }

    fn fr_slot(
        t_us: u64,
        slot: u16,
        cycle: u8,
        ab: u8,
        payload: &[u8],
        name: Option<&str>,
    ) -> FrRow {
        FrRow {
            bus: 0,
            t_us,
            ab,
            slot,
            cycle,
            payload: payload.to_vec(),
            header_crc: 0,
            flags: 0,
            name: name.map(|s| s.to_string()),
        }
    }

    /// What the recorder writes, the reader must give back: a named line and a
    /// nameless one (the pair CANoe's own logs cannot be told apart from by
    /// "the token before the byte counts"), a payload whose byte count means
    /// something else in decimal than in the hex this writer declares, and an
    /// empty payload.
    #[test]
    fn flexray_rows_survive_an_asc_round_trip() {
        let rows = [
            fr_slot(549, 13, 0, 2, &[0xAA; 26], Some("Frame_13_0_2")),
            fr_slot(1_000_000, 16, 7, 0, &[1, 2, 3, 0xF4], None),
            fr_slot(2_000_000, 24, 63, 1, &[], None),
        ];
        let path = std::env::temp_dir().join("roxy_can_fr_roundtrip.asc");
        let mut w = AscWriter::new(&path.to_string_lossy()).unwrap();
        for r in &rows {
            w.write_fr(r).unwrap();
        }
        w.finish().unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).ok();

        let (can, fr) = parse_asc_full(&content);
        assert!(can.is_empty(), "no CAN frame was written");
        assert_eq!(fr.len(), 3, "every Fr RMSG line comes back: {content}");
        for (got, want) in fr.iter().zip(rows) {
            assert_eq!(got.t_us, want.t_us);
            assert_eq!(got.slot, want.slot);
            assert_eq!(got.cycle, want.cycle);
            assert_eq!(got.ab, want.ab, "channel A/B flags");
            assert_eq!(got.payload, want.payload);
            assert_eq!(got.name, want.name);
        }
    }

    /// A recording mixes the two bus kinds in one file. Each reader side gets
    /// its own list; the timestamps say which came first.
    #[test]
    fn can_and_flexray_share_one_asc_file() {
        let path = std::env::temp_dir().join("roxy_can_fr_mixed.asc");
        let mut w = AscWriter::new(&path.to_string_lossy()).unwrap();
        w.write(&classic(0x1A4, &[1, 2, 3])).unwrap();
        w.write_fr(&fr_slot(0, 13, 0, 0, &[0xA0], Some("Frame_13_0_2")))
            .unwrap();
        let mut late = classic(0x1A5, &[4, 5]);
        late.t_us = 5_000_000;
        w.write(&late).unwrap();
        w.write_fr(&fr_slot(6_000_000, 16, 1, 1, &[0xB0], None))
            .unwrap();
        w.finish().unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).ok();

        let (can, fr) = parse_asc_full(&content);
        assert_eq!(
            can.iter().map(|f| f.id).collect::<Vec<_>>(),
            vec![0x1A4, 0x1A5]
        );
        assert_eq!(fr.len(), 2);
        assert_eq!(fr[0].slot, 13);
        assert_eq!(fr[1].slot, 16);
        assert_eq!(fr[1].t_us, 6_000_000);
        // The name is the writer's to keep or drop; the slot it names is not.
        assert_eq!(fr[0].name.as_deref(), Some("Frame_13_0_2"));
        assert_eq!(fr[1].name, None);
    }

    fn classic(id: u32, bytes: &[u8]) -> CanFrame {
        let mut data = [0u8; MAX_CAN_FD_LEN];
        data[..bytes.len()].copy_from_slice(bytes);
        CanFrame {
            t_us: 0,
            channel: 0,
            id,
            extended: false,
            len: bytes.len() as u8,
            data,
            dir: Direction::Rx,
            flags: FrameFlags::NONE,
        }
    }

    #[test]
    fn classic_roundtrip() {
        let frames = vec![
            CanFrame {
                t_us: 1_234_567,
                channel: 0,
                id: 0x123,
                extended: false,
                len: 8,
                data: {
                    let mut d = [0u8; MAX_CAN_FD_LEN];
                    d[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
                    d
                },
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            },
            CanFrame {
                t_us: 2_000_000,
                channel: 1,
                id: 0x1FFFFFFF,
                extended: true,
                len: 3,
                data: {
                    let mut d = [0u8; MAX_CAN_FD_LEN];
                    d[..3].copy_from_slice(&[0xAA, 0xBB, 0xCC]);
                    d
                },
                dir: Direction::Tx,
                flags: FrameFlags::NONE,
            },
        ];
        let path = std::env::temp_dir().join("roxy_can_classic.asc");
        let path_str = path.to_string_lossy().to_string();
        let mut w = AscWriter::new(&path_str).unwrap();
        for f in &frames {
            w.write(f).unwrap();
        }
        w.finish().unwrap();
        let parsed = parse_asc(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(parsed.len(), 2);
        let a = &parsed[0];
        assert_eq!(a.t_us, 1_234_567);
        assert_eq!(a.id, 0x123);
        assert!(!a.extended);
        assert_eq!(a.len, 8);
        assert_eq!(a.payload(), &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(a.dir, Direction::Rx);
        assert_eq!(a.channel, 0);
        let b = &parsed[1];
        assert_eq!(b.id, 0x1FFFFFFF);
        assert!(b.extended);
        assert_eq!(b.dir, Direction::Tx);
        assert_eq!(b.channel, 1);
        assert_eq!(b.payload(), &[0xAA, 0xBB, 0xCC]);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn fd_roundtrip_preserves_length_flags_and_brs() {
        let mut data = [0u8; MAX_CAN_FD_LEN];
        for (i, b) in data.iter_mut().enumerate() {
            *b = i as u8;
        }
        let frame = CanFrame {
            t_us: 3_500_000,
            channel: 2,
            id: 0x1DB3_FF01,
            extended: true,
            len: 48,
            data,
            dir: Direction::Tx,
            flags: FrameFlags::FD.union(FrameFlags::BRS),
        };
        let path = std::env::temp_dir().join("roxy_can_fd.asc");
        let path_str = path.to_string_lossy().to_string();
        let mut w = AscWriter::new(&path_str).unwrap();
        w.write(&frame).unwrap();
        w.finish().unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("CANFD"), "FD frame must emit a CANFD line");
        let parsed = parse_asc(&content);
        assert_eq!(parsed.len(), 1);
        let a = &parsed[0];
        assert!(a.is_fd());
        assert!(a.brs());
        assert!(!a.esi());
        assert_eq!(a.len, 48);
        assert_eq!(a.dlc_code(), 14);
        assert_eq!(a.payload(), &data[..48]);
        assert_eq!(a.id, 0x1DB3_FF01);
        assert!(a.extended);
        assert_eq!(a.channel, 2);
        assert_eq!(a.dir, Direction::Tx);
        assert_eq!(a.t_us, 3_500_000);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn the_header_keeps_the_canoe_date_shape() {
        let path =
            std::env::temp_dir().join(format!("roxy_can_asc_header_{}.asc", std::process::id()));
        AscWriter::new(&path.to_string_lossy())
            .unwrap()
            .finish()
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let first = text.lines().next().expect("a date line");
        let tokens: Vec<&str> = first.split_whitespace().collect();
        assert_eq!(tokens[0], "date");
        assert!(
            matches!(tokens.get(5), Some(&"am") | Some(&"pm")),
            "CANoe's date carries am/pm before the year: {first}"
        );
        assert!(text.contains("Begin TriggerBlock "));
        assert!(text.contains("End TriggerBlock"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn ethernet_lines_follow_canoes_eth_shape() {
        let path =
            std::env::temp_dir().join(format!("roxy_can_asc_eth_{}.asc", std::process::id()));
        let frame = crate::eth::EthFrame::session(1_000, 0, Some(7), 0x0800, vec![0u8; 46]);
        let mut writer = AscWriter::new(&path.to_string_lossy()).unwrap();
        writer.write_eth(&frame).unwrap();
        writer.finish().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let line = text
            .lines()
            .find(|line| line.contains(" ETH "))
            .expect("an ETH line");
        assert!(
            line.contains(" ETH   1 Tx"),
            "channel and direction: {line}"
        );
        assert!(
            line.contains("40:"),
            "64-byte L2 frame uses the hex length and a colon: {line}"
        );
        assert!(
            line.contains("8100"),
            "the VLAN tag rides inside the L2 bytes: {line}"
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn parses_vector_classic_sample() {
        let s = "date Sat Jan 01 00:00:00.000 2022\n\
                 base hex  timestamps absolute\n\
                 internal events logged\n\
                 Begin Triggerblock Sat Jan 01 00:00:00.000 2022\n\
                 0.000000 Start of measurement\n\
                 0.000123   1  1A4            Rx       d 8  11 22 33 44 55 66 77 88\n\
                 0.000456   1  1DB3FFFDx      Tx       d 8  DE AD BE EF 00 11 22 33\n\
                 0.000789   2  100            Rx       r 8\n\
                 0.000800   2  000            Rx       e 0\n\
                 End TriggerBlock\n";
        let parsed = parse_asc(s);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].id, 0x1A4);
        assert_eq!(parsed[0].len, 8);
        assert_eq!(
            parsed[0].payload(),
            &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]
        );
        assert_eq!(parsed[1].id, 0x1DB3FFFD);
        assert!(parsed[1].extended);
        assert_eq!(parsed[1].dir, Direction::Tx);
        assert_eq!(parsed[1].channel, 0);
        // Row 3 is a remote frame: RTR set, DLC records the requested length,
        // payload() is empty.
        assert!(parsed[2].is_remote());
        assert_eq!(parsed[2].id, 0x100);
        assert_eq!(parsed[2].channel, 1);
        assert_eq!(parsed[2].len, 8);
        assert!(parsed[2].payload().is_empty());
        // Row 4 is an error frame: ERROR set, id forced to 0.
        assert!(parsed[3].is_error());
        assert_eq!(parsed[3].id, 0);
        assert!(parsed[3].payload().is_empty());
    }

    #[test]
    fn parses_vector_fd_sample_with_name() {
        // A CANoe/python-can FD export: 12 data bytes (DLC code 9), BRS on,
        // ESI off, symbolic name column present, and 8 trailing fields.
        let s = "base hex  timestamps absolute\n\
                 0.000000 Start of measurement\n\
                 0.005756 CANFD   1  Rx   1A4   EngineStatus 1 0 9 12 01 02 03 04 05 06 07 08 09 0A 0B 0C 0 0 00000000 0 0 0 0 0\n";
        let parsed = parse_asc(s);
        assert_eq!(parsed.len(), 1);
        let a = &parsed[0];
        assert!(a.is_fd());
        assert!(a.brs());
        assert!(!a.esi());
        assert_eq!(a.id, 0x1A4);
        assert_eq!(a.len, 12);
        assert_eq!(a.dlc_code(), 9);
        assert_eq!(a.payload(), &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(a.channel, 0);
        assert_eq!(a.dir, Direction::Rx);
    }

    #[test]
    fn parses_vector_fd_sample_without_name() {
        // CANoe native FD line (no symbolic name): brs=0 esi=0, DLC code 8,
        // 8 data bytes.
        let s = "base hex  timestamps absolute\n\
                 0.000000 Start of measurement\n\
                 0.001000 CANFD 2 Tx 321 0 0 8 8 AA BB CC DD EE FF 00 11 0 0 00000000 0 0 0 0 0\n";
        let parsed = parse_asc(s);
        assert_eq!(parsed.len(), 1);
        let a = &parsed[0];
        assert!(a.is_fd());
        assert!(!a.brs());
        assert_eq!(a.channel, 1);
        assert_eq!(a.id, 0x321);
        assert_eq!(a.len, 8);
        assert_eq!(
            a.payload(),
            &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0x11]
        );
    }

    #[test]
    fn skips_header_and_junk() {
        let s = "date Mon Jan 01\nbase hex  timestamps hex\ninternal events logged\n0.000000 Start of measurement\nfoo bar\n1.000000  1  200  Rx  d 8  11 22 33 44 55 66 77 88\n";
        let parsed = parse_asc(s);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 0x200);
        assert_eq!(parsed[0].len, 8);
    }

    #[test]
    fn a_line_without_the_frame_type_token_is_not_a_frame() {
        let s = "0.000000 Start of measurement\n1.000000  1  200  Rx  8  11 22 33 44 55 66 77 88\n";
        assert!(parse_asc(s).is_empty());
    }

    #[test]
    fn decimal_base_header_changes_radix() {
        let s = "base dec  timestamps absolute\n\
                 0.000000 Start of measurement\n\
                 1.0 1 416 Rx d 8 17 34 51 68 85 102 119 136\n";
        let parsed = parse_asc(s);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 416, "id 416 decimal == 0x1A4");
        assert_eq!(parsed[0].payload(), &[17, 34, 51, 68, 85, 102, 119, 136]);
    }

    #[test]
    fn classic_uses_dlc_code_not_byte_count() {
        // A hand-written classic line can carry a DLC code > 8 (an FD-only
        // length that classic frames never use), but roxy-can only ever writes
        // classic frames with len <= 8, so this guards the reader's mapping.
        let a = classic(0x100, &[1, 2, 3]);
        assert_eq!(a.dlc_code(), 3);
        let big = classic(0x100, &[0u8; 12]);
        assert_eq!(big.dlc_code(), 9);
    }

    #[test]
    fn error_remote_round_trip() {
        let err = CanFrame {
            t_us: 500_000,
            channel: 0,
            id: 0,
            extended: false,
            len: 0,
            data: [0u8; MAX_CAN_FD_LEN],
            dir: Direction::Rx,
            flags: FrameFlags::ERROR,
        };
        let rtr = CanFrame {
            t_us: 800_000,
            channel: 1,
            id: 0x100,
            extended: false,
            len: 8,
            data: [0u8; MAX_CAN_FD_LEN],
            dir: Direction::Tx,
            flags: FrameFlags::RTR,
        };
        let path = std::env::temp_dir().join("roxy_can_err_rtr.asc");
        let path_str = path.to_string_lossy().to_string();
        let mut w = AscWriter::new(&path_str).unwrap();
        w.write(&err).unwrap();
        w.write(&rtr).unwrap();
        w.finish().unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains(" e 0"), "error frame writes an `e` line");
        assert!(content.contains(" r 8"), "remote frame writes an `r` line");
        let parsed = parse_asc(&content);
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].is_error());
        assert_eq!(parsed[0].t_us, 500_000);
        assert_eq!(parsed[0].channel, 0);
        assert_eq!(parsed[0].id, 0);
        assert!(parsed[0].payload().is_empty());
        assert!(parsed[1].is_remote());
        assert_eq!(parsed[1].t_us, 800_000);
        assert_eq!(parsed[1].channel, 1);
        assert_eq!(parsed[1].id, 0x100);
        assert_eq!(parsed[1].dir, Direction::Tx);
        assert_eq!(parsed[1].len, 8);
        assert!(parsed[1].payload().is_empty());
        std::fs::remove_file(&path).ok();
    }

    // ---- mmap byte-cursor path ------------------------------------------

    // `CanFrame` deliberately has no `PartialEq` (the fixed `data` buffer is
    // padding-sensitive), so compare the observable fields instead.
    type FrameKey = (u64, u8, u32, bool, u8, Vec<u8>, Direction, FrameFlags);

    fn frame_key(f: &CanFrame) -> FrameKey {
        (
            f.t_us,
            f.channel,
            f.id,
            f.extended,
            f.len,
            f.payload().to_vec(),
            f.dir,
            f.flags,
        )
    }

    fn keys(frames: &[CanFrame]) -> Vec<FrameKey> {
        frames.iter().map(frame_key).collect()
    }

    fn drain(mut s: impl FrameStream) -> Vec<CanFrame> {
        let mut out = Vec::new();
        while let Some(f) = s.next_frame() {
            out.push(f);
        }
        out
    }

    /// One line per frame kind the reader claims to handle, wrapped in the
    /// header/footer junk Vector emits. Timestamps ascend so the ordering the
    /// replay clock relies on is also covered.
    fn mixed_log() -> String {
        "date Sat Jan 01 00:00:00.000 2022\n\
         base hex  timestamps absolute\n\
         internal events logged\n\
         Begin Triggerblock Sat Jan 01 00:00:00.000 2022\n\
         0.000000 Start of measurement\n\
         0.000123   1  1A4            Rx       d 8  11 22 33 44 55 66 77 88\n\
         0.000456   1  1DB3FFFDx      Tx       d 8  DE AD BE EF 00 11 22 33\n\
         0.000789   2  100            Rx       r 8\n\
         0.000800   2  000            Rx       e 0\n\
         0.005756 CANFD   1  Rx   1A4   EngineStatus 1 0 9 12 01 02 03 04 05 06 07 08 09 0A 0B 0C 0 0 00000000 0 0 0 0 0\n\
         End TriggerBlock\n"
            .to_string()
    }

    #[test]
    fn stream_matches_parse_asc_on_mixed_log() {
        let text = mixed_log();
        let want = parse_asc(&text);
        assert_eq!(want.len(), 5, "fixture should yield one frame per row");
        let got = drain(AscStream::from_bytes(text.as_bytes()));
        assert_eq!(
            keys(&got),
            keys(&want),
            "mmap path drifted from the string path"
        );
    }

    #[test]
    fn stream_survives_a_non_utf8_line() {
        let mut bytes = b"0.000100   1  1A4  Rx  d 2  AA BB\n".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x80, b'\n']);
        bytes.extend_from_slice(b"0.000200   1  1A5  Rx  d 1  CC\n");
        let got = drain(AscStream::from_bytes(&bytes));
        assert_eq!(got.len(), 2, "one corrupt row must not abort a capture");
        assert_eq!(got[0].id, 0x1A4);
        assert_eq!(got[1].id, 0x1A5);
        assert_eq!(got[1].t_us, 200);
    }

    #[test]
    fn stream_handles_crlf_and_a_final_unterminated_line() {
        let unix = keys(&parse_asc(&mixed_log()));
        let crlf = mixed_log().replace('\n', "\r\n");
        assert_eq!(keys(&drain(AscStream::from_bytes(crlf.as_bytes()))), unix);

        // Vector can be killed mid-write, leaving no trailing newline.
        let mut truncated = crlf.clone();
        truncated.truncate(truncated.len() - 2);
        assert!(
            !truncated.ends_with('\n'),
            "fixture must drop the terminator"
        );
        assert_eq!(
            keys(&drain(AscStream::from_bytes(truncated.as_bytes()))),
            unix
        );
    }

    #[test]
    fn stream_polls_can_frames_in_bounded_batches() {
        let text = "base hex  timestamps absolute\n\
                    0.000100   1  1A4  Rx  d 2  AA BB\n\
                    0.000200   1  1A5  Rx  d 2  CC DD\n\
                    0.000300   1  1A6  Rx  d 2  EE FF\n";
        let mut stream = AscStream::from_bytes(text.as_bytes());
        let mut out = Vec::new();
        stream.poll_can_frames(100, 1, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, 0x1A4, "budget one frame");
        out.clear();
        stream.poll_can_frames(200, 16, &mut out);
        assert_eq!(out.len(), 1, "frame 200 is the boundary, 300 is held back");
        assert_eq!(out[0].id, 0x1A5);
        out.clear();
        stream.poll_can_frames(300, 16, &mut out);
        assert_eq!(
            out.iter().map(|f| f.id).collect::<Vec<_>>(),
            vec![0x1A6],
            "the held-back frame resumes in order"
        );
        assert_eq!(stream.peek_t(), None);
    }

    #[test]
    fn stream_peek_does_not_consume() {
        let mut s = AscStream::from_bytes(mixed_log().as_bytes());
        let first = s.peek_t();
        assert_eq!(first, Some(123));
        assert_eq!(s.peek_t(), first, "repeated peek must be stable");
        assert_eq!(s.next_frame().map(|f| f.t_us), first);
        assert_eq!(s.peek_t(), Some(456));
    }

    #[test]
    fn stream_reports_no_frames_for_a_header_only_log() {
        let s = "date Sat Jan 01 00:00:00.000 2022\nbase hex  timestamps absolute\n";
        let mut stream = AscStream::from_bytes(s.as_bytes());
        assert_eq!(stream.peek_t(), None);
        assert!(stream.next_frame().is_none());
        assert_eq!(stream.duration_us(), None);
    }

    #[test]
    fn tail_duration_reports_the_last_frame_timestamp() {
        assert_eq!(asc_tail_duration_us(mixed_log().as_bytes()), Some(5_756));
    }

    #[test]
    fn tail_duration_is_none_without_frame_lines() {
        let s = "date Sat Jan 01 00:00:00.000 2022\nbase hex\ninternal events logged\n";
        assert_eq!(asc_tail_duration_us(s.as_bytes()), None);
    }

    #[test]
    fn tail_duration_window_may_start_mid_line() {
        // Longer than the 8 KB window, so the slice begins partway through a
        // comment row; the final frame still has to be found.
        let mut s = String::from("base hex  timestamps absolute\n");
        for i in 0..600 {
            s.push_str(&format!(
                " filler comment row {i} padded out so the window has to clip a line\n"
            ));
        }
        s.push_str("0.042000   1  321  Rx  d 1  A5\n");
        assert!(
            s.len() > 8 * 1024,
            "fixture must exceed the window: {}",
            s.len()
        );
        assert_eq!(asc_tail_duration_us(s.as_bytes()), Some(42_000));
    }

    #[test]
    fn stream_drains_a_many_thousand_frame_log() {
        const N: u32 = 20_000;
        let mut s = String::from("base hex  timestamps absolute\n");
        for i in 0..N {
            s.push_str(&format!(
                "{:.6}   1  {:03X}  Rx  d 2  AA BB\n",
                f64::from(i) / 1000.0,
                i % 0x400,
            ));
        }
        let want = parse_asc(&s);
        let got = drain(AscStream::from_bytes(s.as_bytes()));
        assert_eq!(got.len(), N as usize);
        assert_eq!(keys(&got), keys(&want));
        assert_eq!(
            AscStream::from_bytes(s.as_bytes()).duration_us(),
            want.last().map(|f| f.t_us),
            "tail scan must agree with the full parse"
        );
    }

    /// Manual smoke over a real >100 MB file through the production entry
    /// point, so the mmap threshold, `Backing::map_path` and the byte cursor
    /// are all covered together. Run with
    /// `cargo test large_asc_mmap_smoke -- --ignored --nocapture` and watch RSS
    /// in Task Manager — it should stay flat while the drain runs.
    #[test]
    #[ignore]
    fn large_asc_mmap_smoke() {
        const N: u32 = 4_000_000;
        let path = std::env::temp_dir().join("roxy_can_large.asc");
        {
            use std::io::Write as _;
            let mut f = std::io::BufWriter::with_capacity(1 << 20, File::create(&path).unwrap());
            writeln!(f, "base hex  timestamps absolute").unwrap();
            for i in 0..N {
                writeln!(
                    f,
                    "{:.6}   1  {:03X}  Rx  d 2  AA BB",
                    f64::from(i) / 1000.0,
                    i % 0x400,
                )
                .unwrap();
            }
            f.flush().unwrap();
        }
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(
            size > crate::log::ASC_MMAP_THRESHOLD,
            "fixture must clear the mmap threshold: {size} B"
        );

        let t0 = std::time::Instant::now();
        let mut stream = crate::log::open_stream(&path).unwrap();
        let describe = stream.describe();
        assert!(
            describe.starts_with("ASC, "),
            "production dispatch should reach the mmap reader, got {describe}"
        );
        let open_ms = t0.elapsed().as_millis();

        let t1 = std::time::Instant::now();
        let mut n = 0usize;
        while stream.next_frame().is_some() {
            n += 1;
        }
        let drain_ms = t1.elapsed().as_millis();

        assert_eq!(n, N as usize);
        assert_eq!(stream.duration_us(), Some((N as u64 - 1) * 1000));

        println!(
            "{size} B, open {open_ms} ms, drained {n} frames in {drain_ms} ms \
             ({:.0} frames/s)",
            n as f64 / (drain_ms as f64 / 1000.0)
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn the_fast_index_matches_the_full_parser() {
        let path =
            std::env::temp_dir().join(format!("roxy_can_fast_index_{}.asc", std::process::id()));
        let path_str = path.to_string_lossy().to_string();
        let mut writer = AscWriter::new(&path_str).unwrap();
        let mut data = [0u8; MAX_CAN_FD_LEN];
        data[0] = 0x2A;
        writer
            .write(&CanFrame {
                t_us: 1_000_000,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 2,
                data,
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            })
            .unwrap();
        writer
            .write(&CanFrame {
                t_us: 1_500_000,
                channel: 1,
                id: 0x1A4,
                extended: false,
                len: 12,
                data,
                dir: Direction::Tx,
                flags: FrameFlags::FD,
            })
            .unwrap();
        writer
            .write_fr(&crate::trace::FrRow {
                bus: 0,
                t_us: 2_000_000,
                ab: 0,
                slot: 13,
                cycle: 4,
                payload: vec![1, 2, 3],
                header_crc: 0,
                flags: 0,
                name: None,
            })
            .unwrap();
        writer.finish().unwrap();

        let index = scan_index(&path, |_, _| {}).expect("fast index");
        let (frames, fr_rows) = parse_asc_full(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(index.frames, (frames.len() + fr_rows.len()) as u64);
        assert_eq!(index.can[0], 1);
        assert_eq!(index.can[1], 1);
        assert!(index.can_ids.contains(&(0, 0x100)));
        assert!(index.can_ids.contains(&(1, 0x1A4)));
        assert!(index.fr_ids.contains(&(0, 13)));
        assert_eq!(index.fr[0], 1);
        assert_eq!(index.duration_us, Some(2_000_000));
        std::fs::remove_file(&path).ok();
    }

    /// The fast single-space path must accept the common layout but agree
    /// with the reference parser on every field, including malformed and
    /// short rows that fall back to the general cursor.
    #[test]
    fn single_space_fast_path_matches_the_general_parser() {
        let lines = [
            "0.0000 3 284 Rx d 8 b1 70 e2 e5 49 1a 18 24",
            "0.0020 1 cf00400x Rx d 8 00 7d 7d 00 00 00 40 7d",
            "4677.2900 12 18FEF700x Tx d 8 11 22 33 44 55 66 77 88",
            "12.3456 12 1A4 Tx d 3 aa bb cc",
            "0.5 1 1A4 Rx d 1 FF",
            "0.0000 1 1A4 Rx d 0 ",
            "1.000000 1 1A4 Rx r 8",
            "1.000100 1 000 Rx e 0",
            "  0.0000 1 1A4 Rx d 1 FF",
            "0.0000 1 1A4 Rx d 2 A B",
            "0.0000 1 1A4 Rx d 2 0G 11",
            "0.0000 1 1A4 Rx d 8 trailing",
        ];
        let frame_fields = |f: &CanFrame| {
            (
                f.t_us, f.channel, f.id, f.extended, f.len, f.data, f.dir, f.flags,
            )
        };
        for line in lines {
            let mut fast_base = 16;
            let fast = parse_asc_bytes(line.as_bytes(), &mut fast_base);
            let mut ref_base = 16;
            let reference = parse_asc_row(line, &mut ref_base);
            match (fast, reference) {
                (Some(AscRow::Can(a)), Some(AscRow::Can(b))) => {
                    assert_eq!(
                        frame_fields(&a),
                        frame_fields(&b),
                        "fast path drifted on {line:?}"
                    );
                }
                (None, None) => {}
                _ => panic!("row disagreement on {line:?}"),
            }
        }
        let mut frame = EMPTY_FRAME;
        assert!(fill_classic_single_space(
            lines[0].as_bytes(),
            16,
            &mut frame
        ));
        assert_eq!(frame.t_us, 0);
        assert_eq!(frame.id, 0x284);
        assert_eq!(frame.len, 8);
        assert_eq!(
            &frame.data[..8],
            &[0xb1, 0x70, 0xe2, 0xe5, 0x49, 0x1a, 0x18, 0x24]
        );
    }

    /// The allocation-free byte paths for CAN FD and FlexRay must agree with
    /// the string reference on both native and symbolic-name rows.
    #[test]
    fn canfd_and_flexray_fast_paths_match_the_general_parser() {
        let fd_named = "0.005756 CANFD   1  Rx   1A4   EngineStatus 1 0 9 12 01 02 03 04 05 06 07 08 09 0A 0B 0C 0 0 00000000 0 0 0 0 0";
        let fd_plain =
            "0.001000 CANFD 2 Tx 321 0 0 8 8 AA BB CC DD EE FF 00 11 0 0 00000000 0 0 0 0 0";
        let mut payload = String::new();
        for _ in 0..26 {
            payload.push_str("AA ");
        }
        let fr = format!(
            "0.000549 Fr RMSG  0 0 1 1  13   0 Rx Frame_13_0_2 1A 1A {}",
            payload.trim_end()
        );
        for line in [fd_named, fd_plain, fr.as_str()] {
            let mut fast_base = 16;
            let fast = parse_asc_bytes(line.as_bytes(), &mut fast_base);
            let mut ref_base = 16;
            let reference = parse_asc_row(line, &mut ref_base);
            match (fast, reference) {
                (Some(AscRow::Can(a)), Some(AscRow::Can(b))) => {
                    assert_eq!(
                        (
                            a.t_us, a.channel, a.id, a.extended, a.len, a.data, a.dir, a.flags
                        ),
                        (
                            b.t_us, b.channel, b.id, b.extended, b.len, b.data, b.dir, b.flags
                        ),
                        "CAN FD fast path drifted on {line:?}"
                    );
                }
                (Some(AscRow::Fr(a)), Some(AscRow::Fr(b))) => {
                    assert_eq!(
                        (a.bus, a.t_us, a.ab, a.slot, a.cycle, &a.payload, a.name),
                        (b.bus, b.t_us, b.ab, b.slot, b.cycle, &b.payload, b.name),
                        "FlexRay fast path drifted on {line:?}"
                    );
                }
                (None, None) => {}
                _ => panic!("row disagreement on {line:?}"),
            }
        }
    }

    /// The fast index walker must count single-space logs exactly like the
    /// full parser; mixed rows still fall back to the token walker.
    #[test]
    fn fast_index_counts_single_space_rows() {
        let path =
            std::env::temp_dir().join(format!("roxy_can_fast_single_{}.asc", std::process::id()));
        let text = "date Fri Dec 04 09:27:57 AM 2026\n\
                    base hex  timestamps absolute\n\
                    0.0000 3 284 Rx d 8 b1 70 e2 e5 49 1a 18 24\n\
                    0.0020 1 cf00400x Rx d 8 00 7d 7d 00 00 00 40 7d\n\
                    0.0030 4 621 Rx r 4\n\
                    0.0040 2 000 Rx e 0\n\
                    0.0050 1 18FEF700x Tx d 8 11 22 33 44 55 66 77 88\n\
                    0.006000   2  1DB3FFFDx  Tx  d 8  DE AD BE EF 00 11 22 33\n";
        std::fs::write(&path, text).unwrap();
        let index = scan_index(&path, |_, _| {}).expect("fast index");
        let (frames, fr_rows) = parse_asc_full(text);
        assert_eq!(fr_rows.len(), 0);
        assert_eq!(index.frames, frames.len() as u64);
        for (channel, actual) in index.can.iter().enumerate() {
            let expected = frames
                .iter()
                .filter(|f| f.channel as usize == channel)
                .count() as u64;
            assert_eq!(*actual, expected, "channel {channel}");
        }
        assert!(index.can_ids.contains(&(2, 0x284)));
        assert!(index.can_ids.contains(&(0, 0xCF00400)));
        assert!(index.can_ids.contains(&(0, 0x18FEF700)));
        assert!(index.can_ids.contains(&(1, 0x1DB3FFFD)));
        assert!(index.can_ids.contains(&(3, 0x621)));
        assert!(index.can_ids.contains(&(1, 0)));
        std::fs::remove_file(&path).ok();

        let mut single = AscIndex::default();
        assert!(scan_index_line_fast(
            b"0.1770 4 cf1020ax Rx d 8 49 43 38 84 bc 3f 41 70",
            &mut single
        ));
        assert_eq!(single.frames, 1);
        assert_eq!(single.can[3], 1);
        assert!(single.can_ids.contains(&(3, 0xCF1020A)));
    }
}
