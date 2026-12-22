//! Stable element and cluster ids for the AUTOSAR model.
//!
//! Ids are assigned from a canonical source key so a re-import produces the
//! same identity without persisting the imported model.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::ClusterId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ElementKind {
    Frame,
    Pdu,
    Signal,
    Mapping,
    Ecu,
    Connector,
    SystemSignal,
    SignalGroup,
    Transformation,
    E2e,
    BaseType,
    CompuMethod,
}

/// FNV-1a over the canonical source key. Stable across platforms and Rust
/// releases, unlike `DefaultHasher`.
pub fn source_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Allocates frame/pdu/signal ids from canonical source keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementIds {
    by_source: BTreeMap<(ElementKind, String), u64>,
    by_id: BTreeMap<(ElementKind, u64), String>,
}

impl ElementIds {
    pub fn new() -> Self {
        Self::default()
    }

    /// The id for `source`, allocating and remembering one if needed.
    pub fn assign(&mut self, kind: ElementKind, source: &str) -> u64 {
        if let Some(id) = self.by_source.get(&(kind, source.to_string())) {
            return *id;
        }
        let mask = 0x7fff_ffff_ffff_ffff;
        let mut candidate = source_hash(source) & mask;
        if candidate == 0 {
            candidate = 1;
        }
        while self.by_id.contains_key(&(kind, candidate)) {
            candidate = candidate.wrapping_add(1) & mask;
            if candidate == 0 {
                candidate = 1;
            }
        }
        self.claim(kind, source, candidate);
        candidate
    }

    pub fn id_for(&self, kind: ElementKind, source: &str) -> Option<u64> {
        self.by_source.get(&(kind, source.to_string())).copied()
    }

    fn claim(&mut self, kind: ElementKind, source: &str, id: u64) {
        self.by_source.insert((kind, source.to_string()), id);
        self.by_id.insert((kind, id), source.to_string());
    }
}

/// Monotonic cluster ids. Unlike element ids these are not derived from a
/// source: a cluster is a project object, and deleting one must not let the
/// next cluster inherit its identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterIds {
    next: u32,
}

impl Default for ClusterIds {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl ClusterIds {
    pub fn new(next: u32) -> Self {
        Self { next: next.max(1) }
    }

    pub fn allocate(&mut self) -> ClusterId {
        let id = ClusterId(self.next.max(1));
        self.next = id.0.saturating_add(1);
        id
    }

    pub fn next(&self) -> u32 {
        self.next
    }
}
