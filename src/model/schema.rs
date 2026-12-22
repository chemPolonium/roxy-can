//! Project schema v2.
//!
//! The imported communication model is not persisted: sources, overrides and
//! id aliases are enough to rebuild it. Workspace sections (windows, nodes,
//! generators, triggers, sysvars, derived, the opaque `workspace`) all have
//! typed fields here; there is no compatibility bucket.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{ClusterKind, ClusterSource};

pub const PROJECT_FORMAT: &str = "roxy-can-project";
pub const PROJECT_VERSION: u32 = 2;

fn default_format() -> String {
    PROJECT_FORMAT.to_string()
}

fn default_version() -> u32 {
    PROJECT_VERSION
}

fn one_u32() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanCfg {
    #[serde(default = "default_bitrate")]
    pub bitrate_kbps: u32,
    #[serde(default = "default_fd_data")]
    pub fd_data_kbps: u32,
}

fn default_bitrate() -> u32 {
    500
}

fn default_fd_data() -> u32 {
    2000
}

impl Default for CanCfg {
    fn default() -> Self {
        Self {
            bitrate_kbps: default_bitrate(),
            fd_data_kbps: default_fd_data(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlexRayCfg {
    #[serde(default)]
    pub speed_kbps: u32,
    #[serde(default)]
    pub cycle_time_ms: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EtherCfg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_layer: Option<String>,
    #[serde(default)]
    pub vlans: Vec<u16>,
    #[serde(default)]
    pub frame_length_includes_header: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterCfg {
    pub id: u32,
    pub kind: ClusterKind,
    pub name: String,
    /// Physical road index for FlexRay/Ethernet; CAN uses list position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<u8>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub sources: Vec<ClusterSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can: Option<CanCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flexray: Option<FlexRayCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ether: Option<EtherCfg>,
    #[serde(default)]
    pub node_roles: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdAliasCfg {
    pub kind: String,
    pub source: String,
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameOverrideCfg {
    pub cluster: u32,
    pub frame: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ethertype: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst_mac: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_mac: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_includes_header: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vlan: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayCfg {
    /// The log's protocol space (`can`, `flexray`, `ethernet`). The same
    /// channel number can appear in more than one space in one log.
    pub kind: String,
    pub file_channel: u8,
    pub cluster: u32,
    /// 明确不回放这一路文件通道；`cluster` 此时不参与路由。
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum GeneratorCfg {
    Can {
        cluster: u32,
        id: u32,
        #[serde(default)]
        active: bool,
        #[serde(default)]
        data_text: String,
        #[serde(default)]
        data: Vec<u8>,
        #[serde(default = "default_cycle")]
        cycle_us: u64,
        #[serde(default)]
        fd: bool,
        #[serde(default)]
        brs: bool,
        #[serde(default)]
        srcs: Vec<crate::config::SrcCfg>,
    },
    FlexRay {
        cluster: u32,
        slot: u16,
        #[serde(default)]
        active: bool,
        #[serde(default)]
        data_text: String,
        #[serde(default = "default_cycle")]
        cycle_us: u64,
        #[serde(default)]
        srcs: Vec<crate::config::SrcCfg>,
    },
}

fn default_cycle() -> u64 {
    100_000
}

fn default_mask() -> u8 {
    0xFF
}

fn default_someip_port() -> u16 {
    30490
}

fn default_neg_one() -> i32 {
    -1
}

/// One trigger rule with its buses named by cluster id. `kind` is the
/// condition code (0 signal crossing … 7 derived) interpreted by
/// `ProjectV2::apply`. Actions 5/6 carry their payload in
/// `actionKey`/`actionValue`; older files leave them out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerCfgV2 {
    pub kind: u8,
    #[serde(default)]
    pub cluster: u32,
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub signal: String,
    #[serde(default)]
    pub threshold: f64,
    #[serde(default)]
    pub rising: bool,
    #[serde(default)]
    pub extended: bool,
    pub action: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_cluster: Option<u32>,
    #[serde(default)]
    pub action_id: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_value: Option<f64>,
    /// Action 8: the Ethernet frame payload as hex text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action_data: String,
    /// PayloadMatch: byte offset, mask and expected value.
    #[serde(default)]
    pub offset: u8,
    #[serde(default = "default_mask")]
    pub mask: u8,
    #[serde(default)]
    pub value: u8,
    /// EthFlow: the optional VLAN tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vlan: Option<u16>,
    /// Action 9: SOME/IP method, client, session and message type.
    #[serde(default)]
    pub someip_method: u16,
    /// SOME/IP condition filters; `None` keeps the wildcard.
    #[serde(default)]
    pub cond_someip_method: Option<u16>,
    #[serde(default)]
    pub cond_someip_type: Option<u8>,
    #[serde(default)]
    pub someip_client: u16,
    #[serde(default)]
    pub someip_session: u16,
    #[serde(default)]
    pub someip_type: u8,
    #[serde(default)]
    pub someip_values: std::collections::BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub someip_transport: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub someip_host: String,
    #[serde(default = "default_someip_port")]
    pub someip_port: u16,
    #[serde(default)]
    pub cooldown_ms: u32,
    /// Start/Stop recording target: 0 = all recorders, otherwise module id.
    #[serde(default)]
    pub action_recorder: u32,
    #[serde(default)]
    pub max_fires: u32,
    /// Per-rule recording context; -1 inherits the global limit.
    #[serde(default = "default_neg_one")]
    pub pre_frames: i32,
    #[serde(default = "default_neg_one")]
    pub post_frames: i32,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HwCfg {
    /// Cluster id, not list position: buses may be renamed or reordered.
    pub cluster_id: u32,
    /// `HwDriver` word (`Kvaser` / `Vector`).
    pub driver: String,
    /// Driver-specific channel index.
    pub channel: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectV2 {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "one_u32")]
    pub next_cluster_id: u32,
    #[serde(default)]
    pub clusters: Vec<ClusterCfg>,
    #[serde(default)]
    pub bus_counter: usize,
    /// Hardware attachments by cluster id. Absent in older projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hardware: Vec<HwCfg>,
    #[serde(default)]
    pub id_aliases: Vec<IdAliasCfg>,
    #[serde(default)]
    pub frame_overrides: Vec<FrameOverrideCfg>,
    #[serde(default)]
    pub replay: Vec<ReplayCfg>,
    #[serde(default)]
    pub generators: Vec<GeneratorCfg>,
    #[serde(default)]
    pub triggers: Vec<TriggerCfgV2>,
    /// UI workspace and observer windows, flattened so their JSON keys
    /// stay where project files already put them.
    #[serde(flatten)]
    pub settings: crate::config::ProjectSettings,
}

impl Default for ProjectV2 {
    fn default() -> Self {
        Self {
            format: PROJECT_FORMAT.to_string(),
            version: PROJECT_VERSION,
            next_cluster_id: 1,
            clusters: Vec::new(),
            bus_counter: 0,
            hardware: Vec::new(),
            id_aliases: Vec::new(),
            frame_overrides: Vec::new(),
            replay: Vec::new(),
            generators: Vec::new(),
            triggers: Vec::new(),
            settings: Default::default(),
        }
    }
}

impl ProjectV2 {
    pub fn new(clusters: Vec<ClusterCfg>) -> Self {
        let next = clusters
            .iter()
            .map(|c| c.id)
            .max()
            .map_or(1, |id| id.saturating_add(1));
        Self {
            next_cluster_id: next,
            clusters,
            ..Self::default()
        }
    }
}
