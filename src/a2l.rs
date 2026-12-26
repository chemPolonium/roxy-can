//! Minimal ASAP2 (A2L) reader for calibration VALUE characteristics.
//!
//! Only scalar `VALUE` characteristics that can be represented by the manual
//! [`CalibrationValueDef`] model are imported: a scalar `RECORD_LAYOUT`
//! (`FNC_VALUES` position 1, direct addressing), module or layout byte order,
//! and linear `COMPU_METHOD` conversions (`IDENTICAL`, linear `RAT_FUNC`,
//! `LINEAR`). Unsupported characteristics are reported as diagnostics instead
//! of being silently dropped or approximated.

use std::collections::HashMap;
use std::path::Path;

use crate::ccp::{ByteOrder, CalibrationValueDef, CalibrationValueType};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2lSkip {
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct A2lImport {
    /// Parsed definitions with `id == 0`; the caller assigns persisted ids.
    pub values: Vec<CalibrationValueDef>,
    pub skipped: Vec<A2lSkip>,
}

impl A2lImport {
    /// Compact single-line summary of the first skipped characteristic.
    pub fn skipped_summary(&self) -> Option<String> {
        let first = self.skipped.first()?;
        if self.skipped.len() == 1 {
            Some(format!("{} ({})", first.name, first.reason))
        } else {
            Some(format!(
                "{} ({}) +{} more",
                first.name,
                first.reason,
                self.skipped.len() - 1
            ))
        }
    }
}

#[derive(Clone, Debug)]
struct LayoutScalar {
    value_type: CalibrationValueType,
    endian: Option<ByteOrder>,
}

#[derive(Clone, Debug)]
enum LayoutResult {
    Supported(LayoutScalar),
    Unsupported(String),
}

#[derive(Clone, Debug)]
struct CompuMethod {
    factor: f64,
    offset: f64,
    unit: String,
}

#[derive(Clone, Debug)]
enum CompuResult {
    Supported(CompuMethod),
    Unsupported(String),
}

pub fn parse_a2l_file(path: &Path) -> Result<A2lImport, String> {
    let raw = std::fs::read(path).map_err(|error| format!("cannot read A2L file: {error}"))?;
    let text = String::from_utf8_lossy(&raw);
    parse_a2l(&text)
}

pub fn parse_a2l(text: &str) -> Result<A2lImport, String> {
    let tokens = tokenize(text)?;
    let default_endian = parse_module_byte_order(&tokens)?;
    let layouts = parse_record_layouts(&tokens)?;
    let compu_methods = parse_compu_methods(&tokens)?;
    let mut imported = A2lImport::default();
    for (begin, end) in collect_blocks(&tokens, "CHARACTERISTIC")? {
        match parse_characteristic(
            &tokens,
            begin,
            end,
            default_endian,
            &layouts,
            &compu_methods,
        ) {
            Ok(def) => imported.values.push(def),
            Err((name, reason)) => imported.skipped.push(A2lSkip { name, reason }),
        }
    }
    Ok(imported)
}

fn kw_eq(token: &str, keyword: &str) -> bool {
    token.eq_ignore_ascii_case(keyword)
}

fn tokenize(text: &str) -> Result<Vec<String>, String> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < len {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if byte == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let Some(end) = text[i + 2..].find("*/") else {
                return Err("unterminated /* comment in A2L".to_string());
            };
            i += 2 + end + 2;
            continue;
        }
        if byte == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i = text[i..].find('\n').map_or(len, |offset| i + offset + 1);
            continue;
        }
        if byte == b'"' {
            let start = i;
            i += 1;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("unterminated string in A2L".to_string());
            }
            out.push(text[start..i].to_string());
            continue;
        }
        let start = i;
        while i < len {
            let current = bytes[i];
            if current.is_ascii_whitespace() {
                break;
            }
            if current == b'"' {
                break;
            }
            if current == b'/' && i + 1 < len && (bytes[i + 1] == b'*' || bytes[i + 1] == b'/') {
                break;
            }
            i += 1;
        }
        if i == start {
            i += 1;
        }
        out.push(text[start..i].to_string());
    }
    Ok(out)
}

fn unquote(token: &str) -> String {
    let Some(inner) = token
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return token.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn parse_u32(token: &str) -> Option<u32> {
    let token = token.trim();
    if let Some(hex) = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        token.parse::<u32>().ok()
    }
}

fn parse_f64(token: &str) -> Option<f64> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let (negative, unsigned) = if let Some(rest) = token.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = token.strip_prefix('+') {
        (false, rest)
    } else {
        (false, token)
    };
    let value = if let Some(hex) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok().map(|value| value as f64)
    } else {
        unsigned.parse::<f64>().ok()
    }?;
    let value = if negative { -value } else { value };
    value.is_finite().then_some(value)
}

fn find_block_end(tokens: &[String], begin: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = begin + 2;
    while i < tokens.len() {
        if kw_eq(&tokens[i], "/begin") {
            depth += 1;
        } else if kw_eq(&tokens[i], "/end") {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
        i += 1;
    }
    None
}

fn collect_blocks(tokens: &[String], keyword: &str) -> Result<Vec<(usize, usize)>, String> {
    let mut blocks = Vec::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        if kw_eq(&tokens[i], "/begin") && kw_eq(&tokens[i + 1], keyword) {
            let end = find_block_end(tokens, i)
                .ok_or_else(|| format!("unterminated /begin {keyword} block in A2L"))?;
            blocks.push((i, end));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    Ok(blocks)
}

fn parse_module_byte_order(tokens: &[String]) -> Result<ByteOrder, String> {
    // ASAP2 defaults to MSB_LAST (little-endian) when BYTE_ORDER is omitted.
    let mut order = ByteOrder::Little;
    for (begin, end) in collect_blocks(tokens, "MOD_COMMON")? {
        let mut depth = 0usize;
        let mut i = begin + 2;
        while i < end {
            if kw_eq(&tokens[i], "/begin") {
                depth += 1;
                i += 2;
                continue;
            }
            if kw_eq(&tokens[i], "/end") {
                depth = depth.saturating_sub(1);
                i += 1;
                continue;
            }
            if depth == 0 && kw_eq(&tokens[i], "BYTE_ORDER") {
                let Some(value) = tokens.get(i + 1) else {
                    return Err("MOD_COMMON BYTE_ORDER has no value".to_string());
                };
                order = parse_byte_order(value)?;
                i += 2;
                continue;
            }
            i += 1;
        }
    }
    Ok(order)
}

fn parse_byte_order(token: &str) -> Result<ByteOrder, String> {
    match token.to_ascii_uppercase().as_str() {
        "MSB_FIRST" => Ok(ByteOrder::Big),
        "MSB_LAST" => Ok(ByteOrder::Little),
        _ => Err(format!("unsupported A2L BYTE_ORDER '{token}'")),
    }
}

fn parse_record_layouts(tokens: &[String]) -> Result<HashMap<String, LayoutResult>, String> {
    let mut layouts = HashMap::new();
    for (begin, end) in collect_blocks(tokens, "RECORD_LAYOUT")? {
        let Some(name_token) = tokens.get(begin + 2).filter(|_| begin + 2 < end) else {
            continue;
        };
        let name = unquote(name_token);
        let mut values: Option<(String, String, String, String)> = None;
        let mut layout_endian = None;
        let mut depth = 0usize;
        let mut i = begin + 3;
        while i < end {
            if kw_eq(&tokens[i], "/begin") {
                depth += 1;
                i += 2;
                continue;
            }
            if kw_eq(&tokens[i], "/end") {
                depth = depth.saturating_sub(1);
                i += 1;
                continue;
            }
            if depth == 0 && kw_eq(&tokens[i], "FNC_VALUES") {
                let position = tokens.get(i + 1).map(|token| token.as_str());
                let datatype = tokens.get(i + 2).map(|token| token.as_str());
                let index_mode = tokens.get(i + 3).map(|token| token.as_str());
                let addressing = tokens.get(i + 4).map(|token| token.as_str());
                if let (Some(position), Some(datatype), Some(index_mode), Some(addressing)) =
                    (position, datatype, index_mode, addressing)
                {
                    values = Some((
                        position.to_string(),
                        datatype.to_string(),
                        index_mode.to_string(),
                        addressing.to_string(),
                    ));
                } else {
                    values = Some((String::new(), String::new(), String::new(), String::new()));
                }
                i += 5;
                continue;
            }
            if depth == 0 && kw_eq(&tokens[i], "BYTE_ORDER") {
                match tokens.get(i + 1).map(|value| parse_byte_order(value)) {
                    Some(Ok(order)) => layout_endian = Some(order),
                    Some(Err(error)) => {
                        layouts.insert(name.clone(), LayoutResult::Unsupported(error));
                        values = None;
                        break;
                    }
                    None => {
                        layouts.insert(
                            name.clone(),
                            LayoutResult::Unsupported("BYTE_ORDER has no value".to_string()),
                        );
                        values = None;
                        break;
                    }
                }
                i += 2;
                continue;
            }
            i += 1;
        }
        if values.is_none() && !layouts.contains_key(&name) {
            layouts.insert(
                name.clone(),
                LayoutResult::Unsupported("missing FNC_VALUES field".to_string()),
            );
            continue;
        }
        let Some((position, datatype, _index_mode, addressing)) = values else {
            continue;
        };
        let result = match (
            parse_u32(&position),
            datatype.to_ascii_uppercase().as_str(),
            addressing.to_ascii_uppercase().as_str(),
        ) {
            (Some(1), datatype, "DIRECT") => match datatype {
                "UBYTE" => Ok(CalibrationValueType::U8),
                "SBYTE" => Ok(CalibrationValueType::I8),
                "UWORD" => Ok(CalibrationValueType::U16),
                "SWORD" => Ok(CalibrationValueType::I16),
                "ULONG" => Ok(CalibrationValueType::U32),
                "SLONG" => Ok(CalibrationValueType::I32),
                "FLOAT32_IEEE" => Ok(CalibrationValueType::F32),
                "FLOAT64_IEEE" => Ok(CalibrationValueType::F64),
                other => Err(format!("datatype {other} not supported")),
            }
            .map(|value_type| LayoutScalar {
                value_type,
                endian: layout_endian,
            })
            .map(LayoutResult::Supported)
            .unwrap_or_else(LayoutResult::Unsupported),
            (Some(position), _, _addressing) if position != 1 => {
                LayoutResult::Unsupported(format!("FNC_VALUES position {position} not supported"))
            }
            (None, _, _) => {
                LayoutResult::Unsupported(format!("invalid FNC_VALUES position '{position}'"))
            }
            (_, _, addressing) => LayoutResult::Unsupported(format!(
                "FNC_VALUES addressing {addressing} not supported"
            )),
        };
        layouts.insert(name, result);
    }
    Ok(layouts)
}

fn parse_compu_methods(tokens: &[String]) -> Result<HashMap<String, CompuResult>, String> {
    let mut methods = HashMap::new();
    for (begin, end) in collect_blocks(tokens, "COMPU_METHOD")? {
        let Some(name_token) = tokens.get(begin + 2).filter(|_| begin + 2 < end) else {
            continue;
        };
        let name = unquote(name_token);
        let base = begin + 2;
        let conversion = tokens
            .get(base + 2)
            .filter(|_| base + 2 < end)
            .map(|token| token.to_ascii_uppercase());
        let unit = tokens
            .get(base + 4)
            .filter(|_| base + 4 < end)
            .map(|token| unquote(token).trim().to_string())
            .unwrap_or_default();
        let Some(conversion) = conversion else {
            methods.insert(
                name,
                CompuResult::Unsupported("malformed COMPU_METHOD".to_string()),
            );
            continue;
        };
        let mut coeffs: Option<[f64; 6]> = None;
        let mut linear_coeffs: Option<(f64, f64)> = None;
        let mut coeffs_malformed = false;
        let mut i = base + 5;
        while i < end {
            if kw_eq(&tokens[i], "COEFFS") {
                let values = (0..6)
                    .map(|offset| {
                        tokens
                            .get(i + 1 + offset)
                            .and_then(|token| parse_f64(token))
                    })
                    .collect::<Option<Vec<_>>>();
                match values {
                    Some(values) if values.len() == 6 => {
                        let mut array = [0.0; 6];
                        array.copy_from_slice(&values);
                        coeffs = Some(array);
                        i += 7;
                        continue;
                    }
                    _ => coeffs_malformed = true,
                }
            } else if kw_eq(&tokens[i], "COEFFS_LINEAR") {
                let a = tokens.get(i + 1).and_then(|token| parse_f64(token));
                let b = tokens.get(i + 2).and_then(|token| parse_f64(token));
                match (a, b) {
                    (Some(a), Some(b)) => {
                        linear_coeffs = Some((a, b));
                        i += 3;
                        continue;
                    }
                    _ => coeffs_malformed = true,
                }
            }
            i += 1;
        }
        let result = match conversion.as_str() {
            "IDENTICAL" => Ok(CompuMethod {
                factor: 1.0,
                offset: 0.0,
                unit,
            }),
            "LINEAR" => {
                if linear_coeffs.is_none() && coeffs.is_none() && coeffs_malformed {
                    Err("malformed LINEAR coefficients".to_string())
                } else if let Some((factor, offset)) = linear_coeffs {
                    Ok(CompuMethod {
                        factor,
                        offset,
                        unit,
                    })
                } else if let Some(values) = coeffs {
                    linear_from_coeffs(values).map(|(factor, offset)| CompuMethod {
                        factor,
                        offset,
                        unit,
                    })
                } else {
                    Err("missing LINEAR coefficients".to_string())
                }
            }
            "RAT_FUNC" => {
                if coeffs_malformed {
                    Err("malformed RAT_FUNC coefficients".to_string())
                } else if let Some(values) = coeffs {
                    linear_from_coeffs(values).map(|(factor, offset)| CompuMethod {
                        factor,
                        offset,
                        unit,
                    })
                } else {
                    Err("missing RAT_FUNC coefficients".to_string())
                }
            }
            other => Err(format!("conversion type {other} not supported")),
        };
        let stored = match result {
            Ok(method) => CompuResult::Supported(method),
            Err(reason) => CompuResult::Unsupported(reason),
        };
        methods.insert(name, stored);
    }
    Ok(methods)
}

fn linear_from_coeffs(values: [f64; 6]) -> Result<(f64, f64), String> {
    let [a, b, c, d, e, f] = values;
    if a != 0.0 || d != 0.0 || e != 0.0 {
        return Err("nonlinear RAT_FUNC conversion not supported".to_string());
    }
    if f == 0.0 {
        return Err("RAT_FUNC denominator coefficient is zero".to_string());
    }
    let factor = b / f;
    let offset = c / f;
    if !factor.is_finite() || !offset.is_finite() {
        return Err("RAT_FUNC coefficients are not finite".to_string());
    }
    Ok((factor, offset))
}

fn parse_characteristic(
    tokens: &[String],
    begin: usize,
    end: usize,
    default_endian: ByteOrder,
    layouts: &HashMap<String, LayoutResult>,
    compu_methods: &HashMap<String, CompuResult>,
) -> Result<CalibrationValueDef, (String, String)> {
    let base = begin + 2;
    if base >= end {
        return Err(("?".to_string(), "malformed CHARACTERISTIC".to_string()));
    }
    let name = unquote(&tokens[base]).trim().to_string();
    let fail = |reason: String| {
        (
            if name.is_empty() {
                "?".to_string()
            } else {
                name.clone()
            },
            reason,
        )
    };
    if name.is_empty() {
        return Err(fail("CHARACTERISTIC name is empty".to_string()));
    }
    if base + 6 >= end {
        return Err(fail(
            "malformed CHARACTERISTIC (missing fields)".to_string(),
        ));
    }
    let value_type_token = tokens[base + 2].to_ascii_uppercase();
    if value_type_token != "VALUE" {
        return Err(fail(format!(
            "{value_type_token} characteristic not supported"
        )));
    }
    let address_token = &tokens[base + 3];
    let address = parse_u32(address_token)
        .ok_or_else(|| fail(format!("invalid ECU address '{address_token}'")))?;
    let layout_name = unquote(&tokens[base + 4]);
    let max_diff_token = &tokens[base + 5];
    parse_f64(max_diff_token)
        .ok_or_else(|| fail(format!("invalid MAX_DIFF '{max_diff_token}'")))?;
    let conversion_name = unquote(&tokens[base + 6]);

    let positional_min = tokens.get(base + 7).and_then(|token| parse_f64(token));
    let positional_max = tokens.get(base + 8).and_then(|token| parse_f64(token));
    let mut min = positional_min;
    let mut max = if positional_min.is_some() {
        positional_max
    } else {
        None
    };
    let mut read_only = false;
    let mut unit_override = None;
    let mut unsupported_modifier = None;

    let scan_start = (begin + 9).min(end);
    let mut depth = 0usize;
    let mut i = scan_start;
    while i < end {
        let token = &tokens[i];
        if kw_eq(token, "/begin") {
            let keyword = tokens
                .get(i + 1)
                .filter(|_| i + 1 < end)
                .map(String::as_str)
                .unwrap_or("");
            if depth == 0 {
                if kw_eq(keyword, "BIT_OPERATION") {
                    unsupported_modifier = Some("BIT_OPERATION");
                }
                if kw_eq(keyword, "AXIS_DESCR") {
                    unsupported_modifier.get_or_insert("AXIS_DESCR");
                }
            }
            depth += 1;
            i += 2;
            continue;
        }
        if kw_eq(token, "/end") {
            depth = depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if depth == 0 {
            if kw_eq(token, "BIT_OPERATION") || kw_eq(token, "BIT_MASK") {
                unsupported_modifier = Some(if kw_eq(token, "BIT_MASK") {
                    "BIT_MASK"
                } else {
                    "BIT_OPERATION"
                });
            } else if kw_eq(token, "AXIS_DESCR") {
                unsupported_modifier.get_or_insert("AXIS_DESCR");
            } else if kw_eq(token, "READ_ONLY") {
                let next = tokens
                    .get(i + 1)
                    .filter(|_| i + 1 < end)
                    .map(|value| value.to_ascii_lowercase());
                read_only = !matches!(next.as_deref(), Some("false") | Some("0"));
            } else if kw_eq(token, "LOWER_LIMIT") || kw_eq(token, "UPPER_LIMIT") {
                let Some(value) = tokens
                    .get(i + 1)
                    .filter(|_| i + 1 < end)
                    .and_then(|value| parse_f64(value))
                else {
                    return Err(fail(format!(
                        "invalid {} value",
                        token.to_ascii_uppercase()
                    )));
                };
                if kw_eq(token, "LOWER_LIMIT") {
                    min = Some(value);
                } else {
                    max = Some(value);
                }
                i += 2;
                continue;
            } else if kw_eq(token, "ECU_ADDRESS_EXTENSION") {
                let extension = tokens
                    .get(i + 1)
                    .filter(|_| i + 1 < end)
                    .and_then(|value| parse_f64(value));
                match extension {
                    Some(0.0) => {}
                    _ => unsupported_modifier = Some("ECU_ADDRESS_EXTENSION"),
                }
            } else if kw_eq(token, "PHYS_UNIT")
                && let Some(unit) = tokens.get(i + 1).filter(|_| i + 1 < end)
            {
                unit_override = Some(unquote(unit).trim().to_string());
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    if let Some(modifier) = unsupported_modifier {
        return Err(fail(format!("{modifier} not supported")));
    }

    let layout = layouts
        .get(&layout_name)
        .ok_or_else(|| fail(format!("unknown RECORD_LAYOUT '{layout_name}'")))?;
    let scalar = match layout {
        LayoutResult::Supported(scalar) => scalar,
        LayoutResult::Unsupported(reason) => {
            return Err(fail(format!("RECORD_LAYOUT {layout_name}: {reason}")));
        }
    };
    let method = if conversion_name.eq_ignore_ascii_case("NO_COMPU_METHOD") {
        CompuMethod {
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
        }
    } else {
        let method = compu_methods
            .get(&conversion_name)
            .ok_or_else(|| fail(format!("unknown COMPU_METHOD '{conversion_name}'")))?;
        match method {
            CompuResult::Supported(method) => method.clone(),
            CompuResult::Unsupported(reason) => {
                return Err(fail(format!("COMPU_METHOD {conversion_name}: {reason}")));
            }
        }
    };
    let def = CalibrationValueDef {
        id: 0,
        name: name.clone(),
        address,
        value_type: scalar.value_type,
        endian: scalar.endian.unwrap_or(default_endian),
        factor: method.factor,
        offset: method.offset,
        unit: unit_override.unwrap_or(method.unit),
        min,
        max,
        read_only,
    };
    def.validate().map_err(fail)?;
    Ok(def)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
        ASAP2_VERSION 1 31
        /begin PROJECT Sample "sample project"
          /begin MODULE Ecu "sample module"
            /begin MOD_COMMON ""
              BYTE_ORDER MSB_FIRST
            /end MOD_COMMON
            /begin COMPU_METHOD CM_Lin "linear" RAT_FUNC "%6.2" "rpm"
              COEFFS 0 2 10 0 0 4
            /end COMPU_METHOD
            /begin COMPU_METHOD CM_Ident "identity" IDENTICAL "%6.0" "bit"
            /end COMPU_METHOD
            /begin COMPU_METHOD CM_LinearKw "linear keyword" LINEAR "%8.3" "deg"
              COEFFS_LINEAR 0.5 -10
            /end COMPU_METHOD
            /begin COMPU_METHOD CM_Nonlinear "nonlinear" RAT_FUNC "%6.0" ""
              COEFFS 1 2 3 0 0 4
            /end COMPU_METHOD
            /begin COMPU_METHOD CM_Formula "formula" FORMULA "%6.0" ""
              FORMULA "x*2"
            /end COMPU_METHOD
            /begin RECORD_LAYOUT Scalar_FLOAT32_IEEE
              FNC_VALUES 1 FLOAT32_IEEE COLUMN_DIR DIRECT
            /end RECORD_LAYOUT
            /begin RECORD_LAYOUT Scalar_UWORD
              FNC_VALUES 1 UWORD COLUMN_DIR DIRECT
            /end RECORD_LAYOUT
            /begin RECORD_LAYOUT Scalar_UINT64
              FNC_VALUES 1 A_UINT64 COLUMN_DIR DIRECT
            /end RECORD_LAYOUT
            /begin CHARACTERISTIC Speed "engine speed" VALUE 0x00001000 Scalar_FLOAT32_IEEE 0 CM_Lin -100 500
              FORMAT "%6.2"
              READ_ONLY
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Mode "mode" VALUE 0x20 Scalar_UWORD 0 CM_Ident 0 65535
              PHYS_UNIT "state"
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Angle "angle" VALUE 0x30 Scalar_UWORD 0 CM_LinearKw -90 90
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Torque "torque" VALUE 0x40 Scalar_FLOAT32_IEEE 0 CM_Lin
              LOWER_LIMIT -50
              UPPER_LIMIT 50.5
              READ_ONLY false
            /end CHARACTERISTIC
            /begin CHARACTERISTIC RawUnit "raw unit" VALUE 0x44 Scalar_FLOAT32_IEEE 0 NO_COMPU_METHOD -5 5
              PHYS_UNIT "V"
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Curve "curve" CURVE 0x50 Scalar_UWORD 0 CM_Ident 0 10
            /end CHARACTERISTIC
            /begin CHARACTERISTIC BadCompu "bad compu" VALUE 0x60 Scalar_FLOAT32_IEEE 0 CM_Nonlinear 0 10
            /end CHARACTERISTIC
            /begin CHARACTERISTIC BadLayout "bad layout" VALUE 0x70 Scalar_UINT64 0 CM_Ident 0 10
            /end CHARACTERISTIC
            /begin CHARACTERISTIC MissingCompu "missing compu" VALUE 0x80 Scalar_UWORD 0 CM_Missing 0 10
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Masked "masked" VALUE 0x90 Scalar_UWORD 0 CM_Ident 0 10
              BIT_MASK 0x00FF
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Formula "formula" VALUE 0xA0 Scalar_UWORD 0 CM_Formula 0 10
            /end CHARACTERISTIC
          /end MODULE
        /end PROJECT
    "#;

    #[test]
    fn parses_linear_value_characteristics_and_reports_unsupported_ones() {
        let imported = parse_a2l(SAMPLE).expect("sample parses");
        assert_eq!(imported.values.len(), 5);
        let speed = &imported.values[0];
        assert_eq!(speed.id, 0);
        assert_eq!(speed.name, "Speed");
        assert_eq!(speed.address, 0x1000);
        assert_eq!(speed.value_type, CalibrationValueType::F32);
        assert_eq!(speed.endian, ByteOrder::Big);
        assert_eq!(speed.factor, 0.5);
        assert_eq!(speed.offset, 2.5);
        assert_eq!(speed.unit, "rpm");
        assert_eq!(speed.min, Some(-100.0));
        assert_eq!(speed.max, Some(500.0));
        assert!(speed.read_only);

        let mode = &imported.values[1];
        assert_eq!(mode.name, "Mode");
        assert_eq!(mode.value_type, CalibrationValueType::U16);
        assert_eq!(mode.factor, 1.0);
        assert_eq!(mode.offset, 0.0);
        assert_eq!(mode.unit, "state");
        assert_eq!(mode.min, Some(0.0));
        assert_eq!(mode.max, Some(65535.0));
        assert!(!mode.read_only);

        let angle = &imported.values[2];
        assert_eq!(angle.name, "Angle");
        assert_eq!(angle.factor, 0.5);
        assert_eq!(angle.offset, -10.0);
        assert_eq!(angle.unit, "deg");

        let torque = &imported.values[3];
        assert_eq!(torque.name, "Torque");
        assert_eq!(torque.min, Some(-50.0));
        assert_eq!(torque.max, Some(50.5));
        assert!(!torque.read_only);

        assert_eq!(imported.skipped.len(), 6);
        let reasons: Vec<(&str, &str)> = imported
            .skipped
            .iter()
            .map(|skip| (skip.name.as_str(), skip.reason.as_str()))
            .collect();
        assert_eq!(reasons[0], ("Curve", "CURVE characteristic not supported"));
        assert!(reasons[1].0 == "BadCompu");
        assert!(reasons[1].1.contains("nonlinear RAT_FUNC"));
        assert_eq!(
            reasons[2],
            (
                "BadLayout",
                "RECORD_LAYOUT Scalar_UINT64: datatype A_UINT64 not supported"
            )
        );
        assert_eq!(
            reasons[3],
            ("MissingCompu", "unknown COMPU_METHOD 'CM_Missing'")
        );
        assert_eq!(reasons[4], ("Masked", "BIT_MASK not supported"));
        assert_eq!(
            reasons[5],
            (
                "Formula",
                "COMPU_METHOD CM_Formula: conversion type FORMULA not supported"
            )
        );
        let raw = &imported.values[4];
        assert_eq!(raw.name, "RawUnit");
        assert_eq!(raw.factor, 1.0);
        assert_eq!(raw.offset, 0.0);
        assert_eq!(raw.unit, "V");
        let summary = imported.skipped_summary().expect("summary");
        assert!(summary.contains("Curve (CURVE characteristic not supported)"));
        assert!(summary.contains("+5 more"));
    }

    #[test]
    fn byte_order_defaults_and_layout_overrides_and_hex_values() {
        let text = r#"
            /begin MODULE Ecu ""
              /begin COMPU_METHOD CM_One "one" IDENTICAL "%6.0" "V"
              /end COMPU_METHOD
              /begin RECORD_LAYOUT Scalar_SWORD
                FNC_VALUES 1 SWORD COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin RECORD_LAYOUT Scalar_UBYTE
                BYTE_ORDER MSB_FIRST
                FNC_VALUES 1 UBYTE COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin CHARACTERISTIC DefaultOrder "default" VALUE 0x10 Scalar_SWORD 0 CM_One -0x10 0x20
              /end CHARACTERISTIC
              /begin CHARACTERISTIC OverrideOrder "override" VALUE 0x20 Scalar_UBYTE 0 CM_One 0 255
              /end CHARACTERISTIC
              /begin CHARACTERISTIC KeywordLimits "keyword limits" VALUE 0x30 Scalar_UBYTE 0 CM_One
                LOWER_LIMIT 1
                UPPER_LIMIT 9
              /end CHARACTERISTIC
            /end MODULE
        "#;
        let imported = parse_a2l(text).expect("parses");
        assert_eq!(imported.values.len(), 3);
        assert_eq!(imported.values[0].endian, ByteOrder::Little);
        assert_eq!(imported.values[0].value_type, CalibrationValueType::I16);
        assert_eq!(imported.values[0].min, Some(-16.0));
        assert_eq!(imported.values[0].max, Some(32.0));
        assert_eq!(imported.values[1].endian, ByteOrder::Big);
        assert_eq!(imported.values[1].value_type, CalibrationValueType::U8);
        assert_eq!(imported.values[2].min, Some(1.0));
        assert_eq!(imported.values[2].max, Some(9.0));
    }

    #[test]
    fn comments_and_strings_do_not_confuse_the_tokenizer() {
        let text = r#"
            /* /begin CHARACTERISTIC Fake ... /end CHARACTERISTIC */
            // /begin FAKE
            /begin MODULE Ecu "a \"quoted\" module"
              /begin COMPU_METHOD CM "comment /* not nested */" IDENTICAL "%6.0" "unit"
              /end COMPU_METHOD
              /begin RECORD_LAYOUT Scalar_U8
                FNC_VALUES 1 UBYTE COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin CHARACTERISTIC Real "a // string /* here */" VALUE 0x1234 Scalar_U8 0 CM 0 255
              /end CHARACTERISTIC
            /end MODULE
        "#;
        let imported = parse_a2l(text).expect("parses");
        assert_eq!(imported.values.len(), 1);
        assert_eq!(imported.values[0].name, "Real");
        assert_eq!(imported.values[0].address, 0x1234);

        let unterminated = "/begin MODULE X /* no end";
        assert!(
            parse_a2l(unterminated)
                .unwrap_err()
                .contains("unterminated")
        );
        let truncated = "/begin MODULE X /begin CHARACTERISTIC A";
        assert!(parse_a2l(truncated).unwrap_err().contains("unterminated"));
    }

    #[test]
    fn unsupported_layout_shapes_and_bad_definitions_become_diagnostics() {
        let text = r#"
            /begin MODULE Ecu ""
              /begin COMPU_METHOD CM_Zero "zero" IDENTICAL "%6.0" ""
              /end COMPU_METHOD
              /begin COMPU_METHOD CM_Line "line" RAT_FUNC "%6.0" ""
                COEFFS 0 0 0 0 0 1
              /end COMPU_METHOD
              /begin COMPU_METHOD CM_Den "denominator zero" RAT_FUNC "%6.0" ""
                COEFFS 0 1 0 0 0 0
              /end COMPU_METHOD
              /begin RECORD_LAYOUT NotDirect
                FNC_VALUES 1 UWORD COLUMN_DIR INDIRECT
              /end RECORD_LAYOUT
              /begin RECORD_LAYOUT NotPositionOne
                FNC_VALUES 2 UWORD COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin RECORD_LAYOUT Scalar_UWORD
                FNC_VALUES 1 UWORD COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin CHARACTERISTIC Indirect "indirect" VALUE 0x10 NotDirect 0 CM_Zero 0 10
              /end CHARACTERISTIC
              /begin CHARACTERISTIC Second "second" VALUE 0x10 NotPositionOne 0 CM_Zero 0 10
              /end CHARACTERISTIC
              /begin CHARACTERISTIC ZeroFactor "zero factor" VALUE 0x10 Scalar_UWORD 0 CM_Line 0 10
              /end CHARACTERISTIC
              /begin CHARACTERISTIC ZeroDen "zero denominator" VALUE 0x10 Scalar_UWORD 0 CM_Den 0 10
              /end CHARACTERISTIC
              /begin CHARACTERISTIC BadRange "bad range" VALUE 0x10 Scalar_UWORD 0 CM_Zero 10 0
              /end CHARACTERISTIC
              /begin CHARACTERISTIC Malformed "malformed" VALUE
              /end CHARACTERISTIC
              /begin CHARACTERISTIC ExtendedAddress "extended address" VALUE 0x10 Scalar_UWORD 0 CM_Zero 0 10
                ECU_ADDRESS_EXTENSION 1
              /end CHARACTERISTIC
            /end MODULE
        "#;
        let imported = parse_a2l(text).expect("parses");
        assert!(imported.values.is_empty());
        assert_eq!(imported.skipped.len(), 7);
        assert!(imported.skipped[0].reason.contains("INDIRECT"));
        assert!(imported.skipped[1].reason.contains("position 2"));
        assert!(imported.skipped[2].reason.contains("factor"));
        assert!(imported.skipped[3].reason.contains("denominator"));
        assert!(
            imported.skipped[4]
                .reason
                .contains("minimum exceeds maximum")
        );
        assert!(imported.skipped[5].reason.contains("missing fields"));
        assert!(imported.skipped[6].reason.contains("ECU_ADDRESS_EXTENSION"));
    }
}
