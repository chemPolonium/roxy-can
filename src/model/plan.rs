//! Flattened decode plans.
//!
//! A plan is built once after import and then used per frame: the hot path
//! never walks the model tree. Container and multiplexed PDUs are expanded
//! here too, so their versioned cache is the only thing Phase 6 has to touch.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::*;
use crate::fast_hash::FastMap;

/// One immutable plan set for a communication model.
#[derive(Clone, Debug, Default)]
pub struct PlanCache {
    pub version: u32,
    plans: BTreeMap<FrameId, Arc<DecodePlan>>,
    /// Address -> frame id for CAN frames. The per-frame decode path runs on
    /// every arrival, so it must not walk the whole frame table to find the
    /// one it already addressed by id.
    by_can_id: FastMap<(ClusterId, u32, bool), FrameId>,
    /// FlexRay slot and case-insensitive frame name lookups. Generators and
    /// replay decoders resolve a frame on every emitted row.
    by_fr_slot: BTreeMap<(ClusterId, u16), FrameId>,
    by_name: BTreeMap<(ClusterId, String), FrameId>,
    /// Whether any frame carries E2E protection: lets the per-frame ingest
    /// skip the plan lookup entirely on the common unprotected bus.
    has_e2e: bool,
}

impl PlanCache {
    pub fn build(comm: &Comm, version: u32) -> (Self, Vec<Issue>) {
        let mut plans = BTreeMap::new();
        let mut by_can_id = FastMap::default();
        let mut by_fr_slot = BTreeMap::new();
        let mut by_name = BTreeMap::new();
        let mut has_e2e = false;
        let mut issues = Vec::new();
        for frame in comm.frames.values() {
            // The first frame in id order wins, matching the linear scan the
            // indexes replace.
            by_name
                .entry((frame.cluster, frame.name.to_ascii_lowercase()))
                .or_insert(frame.id);
            match frame.address {
                FrameAddress::Can { id, extended, .. } => {
                    by_can_id
                        .entry((frame.cluster, id, extended))
                        .or_insert(frame.id);
                }
                FrameAddress::FlexRay { slot, .. } => {
                    by_fr_slot.entry((frame.cluster, slot)).or_insert(frame.id);
                }
                _ => {}
            }
            let (plan, mut frame_issues) = build_decode_plan(comm, frame, version);
            if !plan.e2e.is_empty() {
                has_e2e = true;
            }
            issues.append(&mut frame_issues);
            plans.insert(frame.id, Arc::new(plan));
        }
        (
            Self {
                version,
                plans,
                by_can_id,
                by_fr_slot,
                by_name,
                has_e2e,
            },
            issues,
        )
    }

    pub fn get(&self, frame: FrameId) -> Option<&Arc<DecodePlan>> {
        self.plans.get(&frame)
    }

    /// Whether any plan in this cache carries E2E protection.
    pub fn has_e2e(&self) -> bool {
        self.has_e2e
    }

    /// The frame one CAN address names in a cluster, if the model declares it.
    pub fn frame_for_can(&self, cluster: ClusterId, id: u32, extended: bool) -> Option<FrameId> {
        self.by_can_id.get(&(cluster, id, extended)).copied()
    }

    /// The frame scheduled in one FlexRay slot.
    pub fn frame_for_slot(&self, cluster: ClusterId, slot: u16) -> Option<FrameId> {
        self.by_fr_slot.get(&(cluster, slot)).copied()
    }

    /// The frame one name declares in a cluster; names compare ASCII-case-
    /// insensitively, as [`Comm::frame_by_name`] does.
    pub fn frame_for_name(&self, cluster: ClusterId, name: &str) -> Option<FrameId> {
        self.by_name
            .get(&(cluster, name.to_ascii_lowercase()))
            .copied()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.plans.len()
    }
}

pub fn build_decode_plan(comm: &Comm, frame: &Frame, version: u32) -> (DecodePlan, Vec<Issue>) {
    let mut reads = Vec::new();
    let mut e2e = Vec::new();
    let mut issues = Vec::new();
    // A logged FlexRay payload begins at the frame's first PDU, while AUTOSAR
    // START-POSITIONs are measured from the frame head. Rebase once here so
    // the plan's offsets are payload offsets, matching the FIBEX decoder.
    let frame_base = if matches!(frame.address, FrameAddress::FlexRay { .. }) {
        frame
            .pdu_mappings
            .iter()
            .filter_map(|id| comm.frame_pdu_mappings.get(id))
            .map(|mapping| mapping.start_bit)
            .min()
            .unwrap_or(0)
    } else {
        0
    };
    for mapping_id in &frame.pdu_mappings {
        let Some(mapping) = comm.frame_pdu_mappings.get(mapping_id) else {
            issues.push(Issue::error(
                IssueKind::DanglingRef,
                format!("frame {} refers to a missing PDU mapping", frame.name),
            ));
            continue;
        };
        let Some(pdu) = comm.pdus.get(&mapping.pdu) else {
            issues.push(Issue::error(
                IssueKind::DanglingRef,
                format!("frame {} refers to a missing PDU", frame.name),
            ));
            continue;
        };
        // E2E authentication itself is out of scope (no CRC/keys), but a
        // protection that cannot be interpreted has to be said out loud
        // rather than silently decoding unprotected-looking data.
        if let Some(e2e_id) = pdu.e2e {
            match comm.e2e.get(&e2e_id) {
                None => issues.push(Issue::error(
                    IssueKind::DanglingRef,
                    format!("PDU {} refers to a missing E2E protection", pdu.name),
                )),
                Some(protection) => {
                    if protection.profile.is_none() && protection.profile_name.trim().is_empty() {
                        issues.push(Issue::warning(
                            IssueKind::Unsupported,
                            format!(
                                "E2E protection {} states no profile; its layout is not checked",
                                protection.name
                            ),
                        ));
                    }
                    if matches!(protection.profile, Some(4 | 5 | 7 | 44))
                        && protection.data_id.is_none()
                    {
                        issues.push(Issue::warning(
                            IssueKind::Unsupported,
                            format!(
                                "E2E protection {} ({}) carries a data ID but states none",
                                protection.name, protection.profile_name
                            ),
                        ));
                    }
                }
            }
        }
        let base = mapping.start_bit.saturating_sub(frame_base);
        // Profile 1/2 keep the counter in the low nibble of the second
        // header byte; the CRC above it is not verified (no keys in scope).
        if let Some(protection) = pdu.e2e.and_then(|id| comm.e2e.get(&id)) {
            // A document that states the counter position wins; Profiles 1/2
            // fall back to their fixed low nibble of the second header byte.
            let counter = match (protection.counter_offset, protection.counter_length) {
                (Some(offset), Some(length)) if (1..=8).contains(&length) => Some((offset, length)),
                _ if matches!(protection.profile, Some(1 | 2)) => Some((8, 4)),
                _ => None,
            };
            let crc = match (protection.crc_offset, protection.crc_length) {
                (Some(offset), Some(length)) if (8..=32).contains(&length) => {
                    Some((offset, length))
                }
                _ if matches!(protection.profile, Some(1 | 2)) => Some((0, 8)),
                _ => None,
            };
            if let Some((offset, length)) = counter {
                e2e.push(E2ePlan {
                    profile: protection.profile.unwrap_or(0),
                    counter_bit_offset: base.saturating_add(offset),
                    counter_bits: length,
                    data_id: protection.data_id,
                    crc_bit_offset: crc.map(|(offset, _)| base.saturating_add(offset)),
                    crc_bits: crc.map(|(_, length)| length),
                });
            }
        }
        match pdu.kind {
            PduKind::Signal => {
                expand_pdu(comm, pdu.id, base, None, None, &mut issues, &mut reads);
            }
            PduKind::Container => {
                for contained in comm
                    .contained_pdu_mappings
                    .values()
                    .filter(|m| m.container == pdu.id)
                {
                    // The header names which contained PDU travels in this
                    // frame; an unassigned id keeps the old "read wherever it
                    // sits" behaviour rather than guessing.
                    let gate = (pdu.header_type != ContainerHeaderType::None
                        && contained.header_id != 0)
                        .then_some(ContainerGate {
                            header_start_bit: base,
                            header_type: pdu.header_type,
                            header_id: contained.header_id,
                        });
                    let offset = base + contained.offset.saturating_mul(8);
                    expand_pdu(
                        comm,
                        contained.pdu,
                        offset,
                        None,
                        gate,
                        &mut issues,
                        &mut reads,
                    );
                }
            }
            PduKind::Multiplexed => {
                // The selector (and any static signal on the mux PDU) is
                // always decoded; dynamic parts are gated below.
                expand_pdu(comm, pdu.id, base, None, None, &mut issues, &mut reads);
                let selector = pdu.selector.as_ref().map(|field| {
                    if let Some(signal) = field.signal {
                        MuxSelector::Signal { signal }
                    } else {
                        MuxSelector::Field {
                            start_bit: base.saturating_add(field.start_bit),
                            length: field.length,
                            byte_order: field.byte_order,
                        }
                    }
                });
                for part in comm.multiplexed_parts.values().filter(|p| p.mux == pdu.id) {
                    let Some(code) = part.selector_code else {
                        // Static part: always present.
                        expand_pdu(comm, part.part, base, None, None, &mut issues, &mut reads);
                        continue;
                    };
                    let Some(selector) = selector.clone() else {
                        issues.push(Issue::warning(
                            IssueKind::Unsupported,
                            format!(
                                "multiplexed PDU {} has no selector field; dynamic part {code} is not expanded",
                                pdu.name
                            ),
                        ));
                        continue;
                    };
                    expand_pdu(
                        comm,
                        part.part,
                        base,
                        Some(MuxCondition {
                            selector,
                            ranges: vec![(code, code)],
                        }),
                        None,
                        &mut issues,
                        &mut reads,
                    );
                }
            }
            PduKind::Secured => {
                let Some(secured) = &pdu.secured else {
                    continue;
                };
                let Some(payload) = secured.payload else {
                    issues.push(Issue::warning(
                        IssueKind::Unsupported,
                        format!(
                            "secured PDU {} has no payload reference; its signals are not decoded",
                            pdu.name
                        ),
                    ));
                    continue;
                };
                let header_bits = secured.header.header_size() * 8;
                let pdu_bits = u64::from(pdu.length) * 8;
                let payload_bits = comm
                    .pdus
                    .get(&payload)
                    .map(|pdu| u64::from(pdu.length) * 8)
                    .unwrap_or(0);
                if u64::from(header_bits) + payload_bits > pdu_bits {
                    issues.push(Issue::warning(
                        IssueKind::LengthConvention,
                        format!(
                            "secured PDU {}: header plus payload is longer than the PDU",
                            pdu.name
                        ),
                    ));
                }
                if let Some((offset, length)) = secured.secured_area
                    && u64::from(offset) + u64::from(length) > pdu_bits
                {
                    issues.push(Issue::warning(
                        IssueKind::LengthConvention,
                        format!(
                            "secured PDU {}: the secured area runs past the PDU",
                            pdu.name
                        ),
                    ));
                }
                if let Some(bytes) = secured.auth_info_length
                    && u64::from(header_bits) + u64::from(bytes) * 8 > pdu_bits
                {
                    issues.push(Issue::warning(
                        IssueKind::LengthConvention,
                        format!(
                            "secured PDU {}: the authenticator does not fit the PDU",
                            pdu.name
                        ),
                    ));
                }
                expand_pdu(
                    comm,
                    payload,
                    base + header_bits,
                    None,
                    None,
                    &mut issues,
                    &mut reads,
                );
            }
        }
    }
    let writes = reads
        .iter()
        .map(|read| SignalWrite {
            signal: read.signal,
            bit_offset: read.bit_offset,
            bit_len: read.bit_len,
            byte_order: read.byte_order,
            signed: read.signed,
            float: read.float,
            factor: read.factor,
            offset: read.offset,
            container: read.container,
            transform: read.transform,
            update_bit: read.update_bit,
        })
        .collect();
    (
        DecodePlan {
            frame: Some(frame.id),
            version,
            reads,
            writes,
            e2e,
        },
        issues,
    )
}

fn expand_pdu(
    comm: &Comm,
    pdu: PduId,
    base: u32,
    mux_part: Option<MuxCondition>,
    container: Option<ContainerGate>,
    issues: &mut Vec<Issue>,
    reads: &mut Vec<SignalRead>,
) {
    for (signal, mapping_start, mapping_order, mapping_update) in comm.signal_layouts_in_pdu(pdu) {
        let mut mux = signal.mux.clone();
        if let Some(part) = mux_part.clone() {
            mux.push(part);
        }
        let transform = match signal.transformation {
            None => None,
            Some(id) => match comm.transformations.get(&id) {
                Some(Transformation {
                    kind: TransformationKind::Identity,
                    ..
                }) => None,
                Some(Transformation {
                    kind: TransformationKind::Linear { scale, offset },
                    ..
                }) => Some(LinearTransform {
                    scale: *scale,
                    offset: *offset,
                }),
                Some(transformation) => {
                    issues.push(Issue::warning(
                        IssueKind::UnsupportedTransformation,
                        format!(
                            "signal {} uses transformation {} of a kind that is shown raw, not converted",
                            signal.name, transformation.name
                        ),
                    ));
                    None
                }
                None => {
                    issues.push(Issue::error(
                        IssueKind::DanglingRef,
                        format!("signal {} refers to a missing transformation", signal.name),
                    ));
                    None
                }
            },
        };
        reads.push(SignalRead {
            signal: signal.id,
            bit_offset: base.saturating_add(mapping_start),
            bit_len: signal.length,
            byte_order: mapping_order,
            signed: signal.signed,
            float: signal.float,
            factor: signal.factor,
            offset: signal.offset,
            mux,
            container,
            transform,
            update_bit: mapping_update.map(|bit| base.saturating_add(bit)),
        });
    }
}
