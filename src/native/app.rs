//! Native canvat shell for the roxy-can Standard workspace.
//!
//! The stateful UI (dynamic dock layout, per-panel table/scroll state, overlays)
//! lives in [`Ui`]; [`NativeApp`] owns the core-facing [`App`] plus that UI.
//! Rendering is in `draw.rs` and fills immediate-mode hit regions used by the
//! event handlers here.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use canvat::{
    App as CanvatApp, CommandItem, CommandPaletteState, CompletionItem, CompletionOutcome,
    CompletionPopupLayout, CompletionPopupState, ConfirmDialog, Context, DialogOutcome,
    DropdownButton, DropdownOutcome, Event, Key, KeyEvent, MenuBarOutcome, MenuBarState, MenuItem,
    MouseButton, MouseEvent, MouseKind, PaletteOutcome, PointerShape, Rect, RepaintHandle,
    SortState, TableEvent, TableState, TextInputState, View,
};
#[cfg(windows)]
use canvat::{OpenFileDialog, SaveFileDialog, SelectFolderDialog};

use super::chart::{ChartCursor, NiceAxis};
use super::filter::{
    FilterAction, FilterGroup, FilterLogic, FilterModal, FilterOp, SavedFilter, normalize_filter,
    normalize_library, ops_for, panel_scope,
};
use super::measurement::{MeasureAction, MeasurementModal, NativeFilter};
use super::model::{self, CatalogSignal, RatePoint, TraceRow};
use super::panel::{PanelBook, PanelDrag, PanelInput, PanelShellAction, ShellMode};
use super::replay::{ReplayAction, ReplayBarAction, ReplayModal};
use super::scripts::{ScriptsAction, ScriptsModal};
use super::theme::{self, UiTheme};
use super::triggers::{TriggersAction, TriggersModal};
use super::variables::{VariablesAction, VariablesModal, VariablesTab};
use crate::observation::ObservationPlan;

pub(super) const DEFAULT_W: u16 = 140;
pub(super) const DEFAULT_H: u16 = 40;
pub(super) const MENU_TITLES: [&str; 5] = ["工程", "布局", "设置", "视图", "帮助"];
/// Manual-drive/test Fast replay slice budget (16 ms, ~60 FPS target). The
/// threaded production core drains on its own thread and separately presents
/// snapshots/wakes the GUI at the same ~16 ms cadence.
const FAST_FRAME_BUDGET: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PanelKind {
    Trace,
    Messages,
    Rate,
    Graphic,
    Values,
    State,
    Statistics,
    Bus,
    Spec,
    SomeIp,
    Write,
    Recorder,
    Calibration,
    PanelPage,
}

impl PanelKind {
    pub(super) const ALL: [PanelKind; 13] = [
        PanelKind::Trace,
        PanelKind::Messages,
        PanelKind::Rate,
        PanelKind::Graphic,
        PanelKind::Values,
        PanelKind::State,
        PanelKind::Statistics,
        PanelKind::Bus,
        PanelKind::Spec,
        PanelKind::SomeIp,
        PanelKind::Write,
        PanelKind::Recorder,
        PanelKind::Calibration,
    ];

    /// Slot chooser menu sections. Every `PanelKind::ALL` variant appears in
    /// exactly one section so the chooser stays easy to scan as panels grow.
    pub(super) const SLOT_GROUPS: [(&'static str, &'static [PanelKind]); 4] = [
        (
            "报文与总线",
            &[
                PanelKind::Trace,
                PanelKind::Messages,
                PanelKind::Rate,
                PanelKind::Statistics,
                PanelKind::Bus,
                PanelKind::Spec,
                PanelKind::SomeIp,
            ],
        ),
        (
            "信号与数值",
            &[PanelKind::Graphic, PanelKind::Values, PanelKind::State],
        ),
        ("日志与录制", &[PanelKind::Write, PanelKind::Recorder]),
        ("工具", &[PanelKind::Calibration]),
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            PanelKind::Trace => "报文列表",
            PanelKind::Messages => "报文",
            PanelKind::Rate => "速率",
            PanelKind::Graphic => "信号曲线",
            PanelKind::Values => "数值",
            PanelKind::State => "状态",
            PanelKind::Statistics => "报文统计",
            PanelKind::Bus => "总线负载",
            PanelKind::Spec => "规格检查",
            PanelKind::SomeIp => "SOME/IP",
            PanelKind::Write => "输出日志",
            PanelKind::Recorder => "录制器",
            PanelKind::Calibration => "标定",
            PanelKind::PanelPage => "面板",
        }
    }

    /// Stable identifier used in persisted workspace keys; display labels are
    /// localized and must not change project data.
    pub(super) fn key(self) -> &'static str {
        match self {
            PanelKind::Trace => "Trace",
            PanelKind::Messages => "Messages",
            PanelKind::Rate => "Rate",
            PanelKind::Graphic => "Graphic",
            PanelKind::Values => "Values",
            PanelKind::State => "State",
            PanelKind::Statistics => "Messages stats",
            PanelKind::Bus => "Bus load",
            PanelKind::Spec => "Spec",
            PanelKind::SomeIp => "SOME/IP",
            PanelKind::Write => "Write",
            PanelKind::Recorder => "Recorder",
            PanelKind::Calibration => "Calibration",
            PanelKind::PanelPage => "Panel",
        }
    }

    pub(super) fn is_multi(self) -> bool {
        matches!(
            self,
            PanelKind::Trace
                | PanelKind::Messages
                | PanelKind::Graphic
                | PanelKind::Values
                | PanelKind::State
                | PanelKind::Recorder
                | PanelKind::PanelPage
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct PanelRef {
    pub(super) kind: PanelKind,
    /// Stable instance id for multi-instance panels; 0 for singletons.
    pub(super) id: u32,
}

impl PanelRef {
    pub(super) fn singleton(kind: PanelKind) -> Self {
        Self { kind, id: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PanelKey {
    pub(super) kind: PanelKind,
    pub(super) id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct SlotId(pub u64);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DockSlot {
    pub id: SlotId,
    /// `None` is the built-in Empty panel; Empty is not a `PanelKind` and is
    /// never offered in the slot's panel chooser.
    pub panel: Option<PanelRef>,
    /// Preferred height weight; per-slot grips adjust this directly.
    pub weight: u16,
    /// Collapsed slots keep only their one-row header; middle-clicking the
    /// slot grip toggles this state without changing `weight`.
    #[serde(default)]
    pub collapsed: bool,
}

pub(super) const DEFAULT_COLUMN_WEIGHT: u32 = 1000;
pub(super) const MIN_COLUMN_WIDTH: u16 = 29;
pub(super) const DOCK_GRIP_WIDTH: u16 = 3;
fn default_column_weight() -> u32 {
    DEFAULT_COLUMN_WEIGHT
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DockColumn {
    pub slots: Vec<DockSlot>,
    /// Preferred width weight; column dividers adjust adjacent weights.
    #[serde(default = "default_column_weight")]
    pub weight: u32,
}

impl Default for DockColumn {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            weight: DEFAULT_COLUMN_WEIGHT,
        }
    }
}

const DEFAULT_SLOT_WEIGHT: u16 = 18;
const NEW_EMPTY_WEIGHT: u16 = 4;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DockLayout {
    pub columns: Vec<DockColumn>,
    pub next_slot: u64,
}

impl DockLayout {
    pub(super) fn new(app: &crate::app::App) -> Self {
        let mut layout = Self {
            columns: vec![
                DockColumn {
                    weight: 1200,
                    ..DockColumn::default()
                },
                DockColumn {
                    weight: 800,
                    ..DockColumn::default()
                },
            ],
            next_slot: 1,
        };
        let left = layout.make_slot(
            Some(first_ref(app, PanelKind::Messages)),
            DEFAULT_SLOT_WEIGHT,
        );
        let rate = layout.make_slot(Some(first_ref(app, PanelKind::Rate)), DEFAULT_SLOT_WEIGHT);
        let stats = layout.make_slot(
            Some(first_ref(app, PanelKind::Statistics)),
            DEFAULT_SLOT_WEIGHT,
        );
        layout.columns[0].slots.push(left);
        layout.columns[1].slots.extend([rate, stats]);
        layout
    }

    fn blank() -> Self {
        Self {
            columns: vec![
                DockColumn {
                    weight: 1200,
                    ..DockColumn::default()
                },
                DockColumn {
                    weight: 800,
                    ..DockColumn::default()
                },
            ],
            next_slot: 1,
        }
    }

    /// Test/helper constructor: one visible column with a single slot.
    #[cfg(test)]
    pub(super) fn single(panel: Option<PanelRef>) -> Self {
        let mut dock = Self {
            columns: vec![DockColumn::default()],
            next_slot: 1,
        };
        let slot = dock.make_slot(panel, DEFAULT_SLOT_WEIGHT);
        dock.columns[0].slots.push(slot);
        dock
    }

    #[cfg(test)]
    pub(super) fn first_visible_slot(&self) -> Option<SlotId> {
        self.visible_slot_ids().into_iter().next()
    }

    #[cfg(test)]
    pub(super) fn visible_panel(&self, index: usize) -> Option<PanelRef> {
        let id = self.visible_slot_ids().into_iter().nth(index)?;
        self.slot(id).and_then(|slot| slot.panel)
    }

    fn make_slot(&mut self, panel: Option<PanelRef>, weight: u16) -> DockSlot {
        let id = SlotId(self.next_slot);
        self.next_slot = self.next_slot.saturating_add(1);
        DockSlot {
            id,
            panel,
            weight,
            collapsed: false,
        }
    }

    fn make_column(&mut self) -> DockColumn {
        let slot = self.make_slot(None, DEFAULT_SLOT_WEIGHT);
        DockColumn {
            slots: vec![slot],
            weight: DEFAULT_COLUMN_WEIGHT,
        }
    }

    pub(super) fn add_column_after(&mut self, column: usize) -> usize {
        let insert_at = column.saturating_add(1).min(self.columns.len());
        let new_column = self.make_column();
        self.columns.insert(insert_at, new_column);
        self.equalize_columns();
        insert_at
    }

    pub(super) fn add_slot(&mut self, column: usize) -> Option<SlotId> {
        if column >= self.columns.len() {
            return None;
        }
        let slot = self.make_slot(None, NEW_EMPTY_WEIGHT);
        let id = slot.id;
        self.columns[column].slots.push(slot);
        Some(id)
    }

    pub(super) fn remove_column(&mut self, index: usize) -> bool {
        if self.columns.len() <= 1 || index >= self.columns.len() {
            return false;
        }
        self.columns.remove(index);
        true
    }

    pub(super) fn equalize_columns(&mut self) {
        for column in &mut self.columns {
            column.weight = DEFAULT_COLUMN_WEIGHT;
        }
    }

    pub(super) fn column_weights(&self) -> Vec<u32> {
        self.columns.iter().map(|column| column.weight).collect()
    }

    pub(super) fn restore_column_weights(&mut self, weights: &[u32]) {
        for (column, weight) in self.columns.iter_mut().zip(weights.iter().copied()) {
            column.weight = weight.max(1);
        }
    }

    /// Resize the divider between column `index` and `index + 1` by
    /// `delta_cells` (positive moves the divider right). Restores
    /// `start_weights` first so callers can apply an absolute drag delta.
    pub(super) fn resize_column_divider(
        &mut self,
        index: usize,
        start_weights: &[u32],
        delta_cells: i32,
        workspace_width: u16,
    ) -> bool {
        if index + 1 >= self.columns.len() || workspace_width == 0 {
            return false;
        }
        if start_weights.len() == self.columns.len() {
            self.restore_column_weights(start_weights);
        }
        let total_weight: f64 = self
            .columns
            .iter()
            .map(|column| f64::from(column.weight.max(1)))
            .sum();
        if total_weight <= 0.0 {
            return false;
        }
        let per_cell = total_weight / f64::from(workspace_width);
        let min_cells = f64::from(MIN_COLUMN_WIDTH.min(workspace_width / 2).max(1));
        let min_weight = per_cell * min_cells;
        let left = f64::from(self.columns[index].weight.max(1));
        let right = f64::from(self.columns[index + 1].weight.max(1));
        let pair = left + right;
        let target_left = (left + f64::from(delta_cells) * per_cell)
            .clamp(min_weight, (pair - min_weight).max(min_weight));
        let min_right = (pair - target_left).max(1.0);
        self.columns[index].weight = target_left.round().max(1.0) as u32;
        self.columns[index + 1].weight = min_right.round().max(1.0) as u32;
        true
    }

    pub(super) fn move_column(&mut self, from: usize, to: usize) -> bool {
        if from >= self.columns.len() {
            return false;
        }
        let to = to.min(self.columns.len().saturating_sub(1));
        if from == to {
            return false;
        }
        let column = self.columns.remove(from);
        self.columns.insert(to, column);
        true
    }

    pub(super) fn slot(&self, id: SlotId) -> Option<&DockSlot> {
        self.columns
            .iter()
            .flat_map(|column| column.slots.iter())
            .find(|slot| slot.id == id)
    }

    pub(super) fn slot_mut(&mut self, id: SlotId) -> Option<&mut DockSlot> {
        self.columns
            .iter_mut()
            .flat_map(|column| column.slots.iter_mut())
            .find(|slot| slot.id == id)
    }

    pub(super) fn find_slot(&self, id: SlotId) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(column, col)| {
            col.slots
                .iter()
                .position(|slot| slot.id == id)
                .map(|index| (column, index))
        })
    }

    pub(super) fn visible_columns(&self) -> usize {
        self.columns.len()
    }

    pub(super) fn visible_slot_ids(&self) -> Vec<SlotId> {
        self.columns
            .iter()
            .flat_map(|column| column.slots.iter().map(|slot| slot.id))
            .collect()
    }

    pub(super) fn panel_slot(&self, panel: PanelRef) -> Option<SlotId> {
        self.visible_slot_ids()
            .into_iter()
            .find(|id| self.slot(*id).is_some_and(|slot| slot.panel == Some(panel)))
    }

    fn any_slot_with_panel(&self, panel: PanelRef) -> Option<SlotId> {
        self.columns
            .iter()
            .flat_map(|column| column.slots.iter())
            .find(|slot| slot.panel == Some(panel))
            .map(|slot| slot.id)
    }

    pub(super) fn set_panel(&mut self, slot_id: SlotId, panel: PanelRef) {
        let current = self.slot(slot_id).and_then(|slot| slot.panel);
        // A Panel page can be shown in more than one slot at once; its id is
        // the page index, not a single-instance window that has to move.
        if panel.kind != PanelKind::PanelPage
            && let Some(other_id) = self.any_slot_with_panel(panel)
            && other_id != slot_id
            && current != Some(panel)
            && let Some(other) = self.slot_mut(other_id)
        {
            other.panel = current;
        }
        if let Some(slot) = self.slot_mut(slot_id) {
            slot.panel = Some(panel);
        }
    }

    pub(super) fn can_close_slot(&self, slot_id: SlotId) -> bool {
        let Some((column, _)) = self.find_slot(slot_id) else {
            return false;
        };
        self.columns[column].slots.len() > 1
            || self.columns[column]
                .slots
                .first()
                .is_some_and(|slot| slot.panel.is_some())
    }

    fn close_slot(&mut self, slot_id: SlotId) -> bool {
        let Some((column, index)) = self.find_slot(slot_id) else {
            return false;
        };
        if self.columns[column].slots.len() > 1 {
            self.columns[column].slots.remove(index);
            true
        } else {
            let slot = &mut self.columns[column].slots[0];
            let had_panel = slot.panel.take().is_some();
            if had_panel {
                slot.collapsed = false;
            }
            had_panel
        }
    }

    pub(super) fn slot_display_label(&self, id: SlotId) -> Option<String> {
        let (column, index) = self.find_slot(id)?;
        Some(format!("列 {} · 槽位 {}", column + 1, index + 1))
    }

    /// Replace every slot holding `removed` with a replacement panel chosen by
    /// `pick`; slots that cannot get a replacement become Empty.
    pub(super) fn replace_panel_where(
        &mut self,
        removed: PanelRef,
        mut pick: impl FnMut(&DockLayout, SlotId) -> Option<PanelRef>,
    ) {
        let mut replacements = Vec::new();
        for column in &self.columns {
            for slot in &column.slots {
                if slot.panel == Some(removed) {
                    replacements.push((slot.id, pick(self, slot.id)));
                }
            }
        }
        for (id, panel) in replacements {
            if let Some(slot) = self.slot_mut(id) {
                slot.panel = panel;
            }
        }
    }
}

/// One visible slot rectangle produced from the dynamic dock layout.
#[derive(Clone, Copy, Debug)]
pub(super) struct DockSlotGeometry {
    pub id: SlotId,
    pub column: usize,
    pub index: usize,
    pub rect: Rect,
}

#[derive(Clone, Debug, Default)]
pub(super) struct DockGeometry {
    pub columns: Vec<Rect>,
    pub slots: Vec<DockSlotGeometry>,
}

impl DockGeometry {
    pub(super) fn slot_rect(&self, id: SlotId) -> Option<Rect> {
        self.slots
            .iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.rect)
    }

    pub(super) fn slot_at(&self, x: u16, y: u16) -> Option<SlotId> {
        self.slots
            .iter()
            .find(|slot| !slot.rect.is_empty() && slot.rect.contains(x, y))
            .map(|slot| slot.id)
    }

    pub(super) fn grip_rect(&self, id: SlotId) -> Option<Rect> {
        let rect = self.slot_rect(id)?;
        if rect.w == 0 || rect.h == 0 {
            return None;
        }
        let width = rect.w.min(DOCK_GRIP_WIDTH);
        Some(Rect::new(
            rect.right().saturating_sub(width),
            rect.y,
            width,
            1,
        ))
    }

    pub(super) fn column_of(&self, x: u16) -> Option<usize> {
        self.columns
            .iter()
            .position(|rect| x >= rect.x && x < rect.right())
    }

    pub(super) fn column_header_rect(&self, column: usize) -> Option<Rect> {
        let rect = *self.columns.get(column)?;
        (rect.w > 0 && rect.h > 0).then(|| Rect::new(rect.x, rect.y, rect.w, 1))
    }

    pub(super) fn column_body_rect(&self, column: usize) -> Option<Rect> {
        let rect = *self.columns.get(column)?;
        let header = u16::from(rect.h > 0);
        (rect.h > header).then(|| {
            Rect::new(
                rect.x,
                rect.y.saturating_add(header),
                rect.w,
                rect.h.saturating_sub(header),
            )
        })
    }

    pub(super) fn column_grip_rect(&self, column: usize) -> Option<Rect> {
        let rect = *self.columns.get(column)?;
        if rect.w == 0 || rect.h == 0 {
            return None;
        }
        let width = rect.w.min(DOCK_GRIP_WIDTH);
        Some(Rect::new(
            rect.right().saturating_sub(width),
            rect.y,
            width,
            1,
        ))
    }

    pub(super) fn column_grip_at(&self, x: u16, y: u16) -> Option<usize> {
        self.columns.iter().position(|rect| {
            if rect.w == 0 || rect.h == 0 || y != rect.y {
                return false;
            }
            let width = rect.w.min(DOCK_GRIP_WIDTH);
            let start = rect.right().saturating_sub(width);
            x >= start && x < rect.right()
        })
    }

    pub(super) fn column_slots(&self, column: usize) -> Vec<DockSlotGeometry> {
        self.slots
            .iter()
            .filter(|slot| slot.column == column)
            .copied()
            .collect()
    }
}

fn split_slot_heights(weights: &[u16], height: u16) -> Vec<u16> {
    let count = weights.len();
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![height];
    }
    let sum: u32 = weights.iter().map(|weight| u32::from(*weight)).sum();
    if sum == 0 {
        let base = height / count as u16;
        let extra = height % count as u16;
        return (0..count)
            .map(|index| base + u16::from((index as u16) < extra))
            .collect();
    }
    let mut heights = vec![0u16; count];
    let mut remainders = Vec::with_capacity(count);
    let mut used = 0u32;
    for (index, weight) in weights.iter().copied().enumerate() {
        let numerator = u64::from(height) * u64::from(weight);
        let value = (numerator / u64::from(sum)) as u16;
        heights[index] = value;
        used += u32::from(value);
        remainders.push((index, numerator % u64::from(sum)));
    }
    let mut leftover = u32::from(height).saturating_sub(used);
    remainders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (index, _) in remainders {
        if leftover == 0 {
            break;
        }
        heights[index] = heights[index].saturating_add(1);
        leftover -= 1;
    }
    heights
}

fn set_column_heights(dock: &mut DockLayout, column: usize, heights: &[u16]) -> bool {
    let Some(col) = dock.columns.get_mut(column) else {
        return false;
    };
    if col.slots.len() != heights.len() {
        return false;
    }
    for (slot, height) in col.slots.iter_mut().zip(heights.iter().copied()) {
        if !slot.collapsed {
            slot.weight = height;
        }
    }
    true
}

fn split_column_widths(weights: &[u32], width: u16) -> Vec<u16> {
    let count = weights.len();
    if count == 0 {
        return Vec::new();
    }
    if width == 0 {
        return vec![0; count];
    }
    let total: u64 = weights
        .iter()
        .map(|weight| u64::from((*weight).max(1)))
        .sum();
    if total == 0 {
        let base = width / count as u16;
        let extra = width % count as u16;
        return (0..count)
            .map(|index| base + u16::from((index as u16) < extra))
            .collect();
    }
    let mut widths = vec![0u16; count];
    let mut remainders = Vec::with_capacity(count);
    let mut used = 0u32;
    for (index, weight) in weights.iter().copied().enumerate() {
        let weight = u64::from(weight.max(1));
        let numerator = u64::from(width) * weight;
        let value = (numerator / total) as u16;
        widths[index] = value;
        used += u32::from(value);
        remainders.push((index, numerator % total));
    }
    let mut leftover = u32::from(width).saturating_sub(used);
    remainders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (index, _) in remainders {
        if leftover == 0 {
            break;
        }
        widths[index] = widths[index].saturating_add(1);
        leftover -= 1;
    }
    if width >= count as u16 {
        for i in 0..count {
            if widths[i] == 0
                && let Some((j, _)) = widths
                    .iter()
                    .enumerate()
                    .filter(|(_, value)| **value > 1)
                    .max_by_key(|(_, value)| **value)
            {
                widths[j] -= 1;
                widths[i] += 1;
            }
        }
    }
    widths
}

pub(super) fn compute_dock(dock: &DockLayout, area: Rect) -> DockGeometry {
    let mut columns = Vec::new();
    let weights: Vec<u32> = dock.columns.iter().map(|column| column.weight).collect();
    let widths = split_column_widths(&weights, area.w);
    let mut x = area.x;
    for width in widths.iter().copied() {
        columns.push(Rect::new(x, area.y, width, area.h));
        x = x.saturating_add(width);
    }
    let mut geometry = DockGeometry {
        columns,
        slots: Vec::new(),
    };
    for (column_index, column) in dock.columns.iter().enumerate() {
        let Some(body) = geometry.column_body_rect(column_index) else {
            continue;
        };
        let collapsed_total = column.slots.iter().filter(|slot| slot.collapsed).count() as u16;
        let collapsed_total = collapsed_total.min(body.h);
        let expanded_weights: Vec<u16> = column
            .slots
            .iter()
            .filter(|slot| !slot.collapsed)
            .map(|slot| slot.weight)
            .collect();
        let remaining = body.h.saturating_sub(collapsed_total);
        let expanded_heights = split_slot_heights(&expanded_weights, remaining);
        let mut collapsed_left = collapsed_total;
        let mut expanded_index = 0usize;
        let mut y = body.y;
        for (index, slot) in column.slots.iter().enumerate() {
            let h = if slot.collapsed {
                if collapsed_left > 0 {
                    collapsed_left -= 1;
                    1
                } else {
                    0
                }
            } else {
                let h = expanded_heights.get(expanded_index).copied().unwrap_or(0);
                expanded_index += 1;
                h
            };
            geometry.slots.push(DockSlotGeometry {
                id: slot.id,
                column: column_index,
                index,
                rect: Rect::new(body.x, y, body.w, h),
            });
            y = y.saturating_add(h);
        }
    }
    geometry
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColumnAction {
    AddAfter(usize),
    AddSlot(usize),
    Equalize,
    Close(usize),
}

pub(super) const DRAG_BUTTON_LEFT: u8 = 1;
pub(super) const DRAG_BUTTON_RIGHT: u8 = 2;

#[derive(Clone, Debug)]
pub(super) enum DockDrag {
    Grip {
        slot: SlotId,
        column: usize,
        index: usize,
        start_y: u16,
        start_layout: DockLayout,
        start_geometry: DockGeometry,
        pointer: (u16, u16),
        valid: bool,
        cross_column: bool,
    },
    ColumnResize {
        index: usize,
        direction: i32,
        start_x: u16,
        start_weights: Vec<u32>,
        workspace_width: u16,
        buttons: u8,
    },
    ColumnMove {
        column: usize,
        preview_column: usize,
        start_layout: DockLayout,
        start_geometry: DockGeometry,
        buttons: u8,
    },
    ColumnBalance {
        buttons: u8,
    },
}

fn button_bit(kind: MouseKind) -> u8 {
    match kind {
        MouseKind::Down(MouseButton::Left) | MouseKind::Up(MouseButton::Left) => DRAG_BUTTON_LEFT,
        MouseKind::Down(MouseButton::Right) | MouseKind::Up(MouseButton::Right) => {
            DRAG_BUTTON_RIGHT
        }
        _ => 0,
    }
}

/// Compute a cross-column insertion preview from the drag-start snapshot.
/// Returns `None` when the target column cannot fit a new slot (for example a
/// zero-height target whose column has no space to push down), which rejects
/// the drop without mutating the layout.
fn cross_column_preview(
    start_layout: &DockLayout,
    start_geometry: &DockGeometry,
    source: SlotId,
    target_column: usize,
    pointer_y: u16,
) -> Option<DockLayout> {
    if target_column >= start_layout.visible_columns() {
        return None;
    }
    let (source_column, source_index) = start_layout.find_slot(source)?;
    if source_column == target_column {
        return None;
    }
    let target_rects: Vec<Rect> = start_geometry
        .column_slots(target_column)
        .into_iter()
        .map(|slot| slot.rect)
        .collect();
    let column_rect = *start_geometry.columns.get(target_column)?;
    if target_rects.is_empty() {
        return None;
    }
    let pointer_y = pointer_y.clamp(column_rect.y, column_rect.bottom());
    let heights: Vec<u16> = target_rects.iter().map(|rect| rect.h).collect();

    enum Placement {
        Boundary(usize),
        Interior(usize, u16),
    }
    let placement = if pointer_y <= target_rects[0].y {
        Placement::Boundary(0)
    } else {
        let mut found = None;
        for (index, rect) in target_rects.iter().enumerate() {
            if pointer_y == rect.y {
                found = Some(Placement::Boundary(index));
                break;
            }
            if pointer_y > rect.y && pointer_y < rect.bottom() {
                found = Some(Placement::Interior(index, pointer_y - rect.y));
                break;
            }
            if pointer_y == rect.bottom() {
                if index + 1 < target_rects.len() {
                    found = Some(Placement::Boundary(index + 1));
                } else {
                    found = Some(Placement::Boundary(target_rects.len()));
                }
                break;
            }
        }
        found.unwrap_or(Placement::Boundary(target_rects.len()))
    };

    let mut new_heights = heights.clone();
    let insert_index = match placement {
        Placement::Interior(index, upper) => {
            let total = heights[index];
            if upper == 0 || upper >= total {
                return None;
            }
            new_heights[index] = upper;
            new_heights.insert(index + 1, total - upper);
            index + 1
        }
        Placement::Boundary(index) => {
            if index < heights.len() {
                let target_h = heights[index];
                if target_h < 2 {
                    return None;
                }
                let above = (target_h / 2).max(1);
                new_heights[index] = target_h - above;
                new_heights.insert(index, above);
                index
            } else {
                let last_index = heights.len() - 1;
                let last_h = heights[last_index];
                if last_h < 2 {
                    return None;
                }
                let below = (last_h / 2).max(1);
                new_heights[last_index] = last_h - below;
                new_heights.push(below);
                heights.len()
            }
        }
    };

    let mut dock = start_layout.clone();
    let slot = dock.columns[source_column].slots.get(source_index)?.clone();
    dock.columns[source_column].slots.remove(source_index);
    if dock.columns[source_column].slots.is_empty() {
        let empty = dock.make_slot(None, DEFAULT_SLOT_WEIGHT);
        dock.columns[source_column].slots.push(empty);
    }
    let mut moved = slot;
    if let Some(weight) = new_heights.get(insert_index).copied() {
        moved.weight = weight;
    }
    if target_column >= dock.columns.len() {
        return None;
    }
    let insert_at = insert_index.min(dock.columns[target_column].slots.len());
    dock.columns[target_column].slots.insert(insert_at, moved);
    if !set_column_heights(&mut dock, target_column, &new_heights) {
        return None;
    }
    Some(dock)
}

fn apply_grip_drag_preview(drag: &mut DockDrag, dock: &mut DockLayout, pointer: (u16, u16)) {
    let DockDrag::Grip {
        slot,
        column,
        index,
        start_y,
        start_layout,
        start_geometry,
        pointer: stored_pointer,
        valid,
        cross_column,
    } = drag
    else {
        return;
    };
    *stored_pointer = pointer;
    dock.clone_from(start_layout);
    *cross_column = false;
    *valid = true;

    if let Some(target_column) = start_geometry.column_of(pointer.0)
        && target_column != *column
    {
        *cross_column = true;
        match cross_column_preview(
            start_layout,
            start_geometry,
            *slot,
            target_column,
            pointer.1,
        ) {
            Some(preview) => *dock = preview,
            None => {
                *dock = start_layout.clone();
                *valid = false;
            }
        }
        return;
    }

    let slots = start_geometry.column_slots(*column);
    if slots.is_empty() {
        return;
    }
    if *index == 0 {
        if slots.len() >= 2 && pointer.1 >= slots[1].rect.y {
            let col = &mut dock.columns[*column].slots;
            if col.len() >= 2 && col[0].id == *slot {
                col.swap(0, 1);
            }
        }
        return;
    }
    let heights: Vec<u16> = slots.iter().map(|slot| slot.rect.h).collect();
    let idx = *index;
    if idx >= heights.len() || heights.len() != dock.columns[*column].slots.len() {
        *valid = false;
        *dock = start_layout.clone();
        return;
    }
    // Dragging a lower slot's grip up onto the previous slot's header swaps
    // the two slots (the previous slot moves down) instead of collapsing it.
    if idx > 0 && pointer.1 <= slots[idx - 1].rect.y {
        let col = &mut dock.columns[*column].slots;
        if col.len() > idx && col[idx - 1].id == slots[idx - 1].id && col[idx].id == *slot {
            col.swap(idx - 1, idx);
        }
        return;
    }
    let column_slots = &start_layout.columns[*column].slots;
    if column_slots.get(idx - 1).is_some_and(|slot| slot.collapsed)
        || column_slots.get(idx).is_some_and(|slot| slot.collapsed)
    {
        return;
    }
    let delta = i32::from(pointer.1) - i32::from(*start_y);
    let prev_h = i32::from(heights[idx - 1]);
    let cur_h = i32::from(heights[idx]);
    let delta = delta.clamp(-prev_h, cur_h);
    let mut next_heights = heights;
    next_heights[idx - 1] = (prev_h + delta) as u16;
    next_heights[idx] = (cur_h - delta) as u16;
    if !set_column_heights(dock, *column, &next_heights) {
        *valid = false;
        *dock = start_layout.clone();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WriteLineAction {
    Copy,
    Jump(u32),
}

#[derive(Clone, Debug)]
pub(super) enum MenuAction {
    NewProject,
    OpenProject,
    OpenRecentProject(String),
    ClearRecentProjects,
    SampleProject,
    SaveProject,
    SaveProjectAs,
    Quit,
    Start,
    Stop,
    SetPaused(bool),
    SetRunMode(crate::app::Mode),
    ReplaySpeed(f64, bool),
    ReplayPlayFor(u64),
    ToggleRecord,
    Column(ColumnAction),
    Calibration(CalibrationAction),
    ToggleTheme,
    SetShellMode(ShellMode),
    Buses,
    Generator,
    Measurement,
    ReplaySetup,
    Scripts,
    Variables,
    Triggers,
    Help,
    About,
    SlotSet {
        slot: SlotId,
        panel: PanelRef,
    },
    ValuesRow {
        window: usize,
        key: crate::observe::SigKey,
        action: RowAction,
    },
    ValueRowCmd(ValueRowAction),
    StateRow {
        window: usize,
        key: crate::observe::SigKey,
    },
    TraceRow {
        text: String,
        filter: String,
    },
    MessageRow {
        key: String,
        kind: &'static str,
        bus: u8,
        id: u32,
        extended: bool,
        frame: Option<String>,
        action: MessageAction,
    },
    ChartCursor {
        window: usize,
        action: ChartCursorAction,
    },
    ChartSignal {
        window: usize,
        key: crate::observe::SigKey,
        action: ChartSignalAction,
    },
    ChartReference {
        window: usize,
        action: ChartReferenceAction,
    },
    ChartExportPng {
        key: PanelKey,
    },
    WriteLine {
        text: String,
        action: WriteLineAction,
    },
    WriteExport {
        key: PanelKey,
    },
    ChartSliceLog {
        window: usize,
    },
    Panel {
        key: PanelKey,
        action: PanelAction,
    },
    BusCmd(BusHit),
    BusBitrate {
        ch: u8,
        kbps: u32,
    },
    BusFdRate {
        ch: u8,
        kbps: u32,
    },
    MeasureCmd(MeasureAction),
    VariablesCmd(VariablesAction),
    ScriptsCmd(ScriptsAction),
    ReplayCmd(ReplayAction),
    TriggersCmd(TriggersAction),
    GenCmd(GenAction),
    PanelShellCmd(PanelShellAction),
    FilterCmd(FilterAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChartReferenceAction {
    LoadLog,
    LoadCsv,
    EditOffset,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowAction {
    ToggleBar,
    Settings,
    MoveUp,
    MoveDown,
    Remove,
}

#[derive(Clone, Debug)]
pub(super) enum ValueRowAction {
    BandSetMenu,
    SetBandSet(String),
    SetDigits(u8),
    Apply,
    Cancel,
}

pub(super) struct ValueRowModal {
    pub(super) window: usize,
    pub(super) key: crate::observe::SigKey,
    pub(super) label: String,
    pub(super) digits: u8,
    pub(super) band_set_id: Option<String>,
    pub(super) error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MessageAction {
    ToggleExpand,
    AddToValues,
    AddToGraphic,
    AddToState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChartSignalAction {
    Remove,
    AddValues,
    AddState,
    MoveUp,
    MoveDown,
    /// `true` = Plot (draw curve); membership is always Read.
    SetPlot(bool),
    SetYMode(crate::observe::YMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChartCursorAction {
    Add(u64),
    Center(u64),
    Remove(u64),
    Clear,
    Fit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalibrationInput {
    Cro,
    Dto,
    Station,
    Raw,
    Phys,
    Def(super::calibration::DefField),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalibrationAction {
    StartInput(CalibrationInput),
    BusMenu,
    SetBus(u8),
    Connect,
    Disconnect,
    ReadAll,
    RestoreAll,
    Select(u32),
    StartAdd,
    StartEdit,
    Delete,
    SaveDef,
    CancelDef,
    ToggleReadOnly,
    DefTypeMenu,
    SetDefType(crate::ccp::CalibrationValueType),
    EndianMenu,
    SetEndian(crate::ccp::ByteOrder),
    Read(u32),
    WriteRaw(u32),
    WritePhysical(u32),
    Restore(u32),
    LoadA2l,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PanelAction {
    ClearTrace,
    ExpandMessages,
    CollapseMessages,
    ClearMessages,
    ValuesAdd,
    ValuesColumnsMenu,
    ValuesSetColumns(u8),
    ValuesClear,
    StateAdd,
    StateWindowMenu,
    StateSetWindow(f64),
    StateClear,
    GraphicAdd,
    GraphicStackMenu,
    GraphicSetStack(bool),
    GraphicAddCursor,
    GraphicFit,
    GraphicToggleLive,
    GraphicExportPng,
    GraphicToggleMax,
    GraphicExportRangeCsv,
    SpecRulesToggle,
    SpecRulesFocus(usize),
    SpecRulesApply,
    SpecRulesCancel,
    SpecClear,
    RecorderToggle,
    RecorderEnable(bool),
    Calibration(CalibrationAction),
}

#[derive(Clone, Debug)]
pub(super) enum Hit {
    ToolbarMenu(ToolbarMenu, Rect),
    Toolbar(MenuAction),
    SlotHeader(SlotId),
    SlotClose(SlotId),
    ColumnCommand(ColumnAction),
    PanelAction {
        key: PanelKey,
        action: PanelAction,
    },
    PanelFilter {
        key: PanelKey,
    },
    SlotPanelWidget {
        slot: SlotId,
        page: usize,
        id: String,
    },
    Search {
        key: PanelKey,
    },
    Row {
        key: PanelKey,
        index: usize,
    },
    WriteArea {
        key: PanelKey,
    },
    WriteLine {
        key: PanelKey,
        text: String,
    },
    ChartLegend {
        key: PanelKey,
        index: usize,
    },
    ModalAction(ModalAction),
    ValueRow(ValueRowAction),
    Bus(BusHit),
    Gen(GenAction),
    Scripts(ScriptsAction),
    Variables(VariablesAction),
    Triggers(TriggersAction),
    Measure(MeasureAction),
    Replay(ReplayAction),
    ReplayBar(ReplayBarAction),
    Panel(PanelShellAction),
    Filter(FilterAction),
    Calibration(CalibrationAction),
    CloseModal,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ToolbarMenu {
    RunMode,
    ReplaySpeed,
    ReplayPlayFor,
}

#[derive(Clone, Debug)]
pub(super) enum ModalAction {
    Save,
    Discard,
    Cancel,
    ReferenceOffsetApply,
    ReferenceOffsetCancel,
    ReplayPlayToApply,
    ReplayPlayToCancel,
}

pub(super) struct PopupMenu {
    pub(super) dropdown: DropdownButton,
    pub(super) actions: Vec<Option<MenuAction>>,
    pub(super) rect: Rect,
}

enum PopupMouseResult {
    Consumed,
    Activate(MenuAction),
}

pub(super) struct TraceCache {
    pub(super) sort: Option<SortState>,
    pub(super) fingerprint: (u64, u64, u64, u64, usize, usize, usize, String),
    pub(super) rows: Vec<TraceRow>,
}

#[derive(Clone, Copy)]
pub(super) struct ChartArea {
    pub(super) plot: Rect,
    /// Graphic panel body (legend + plot + axis row) for cursor/scroll hits.
    pub(super) body: Rect,
    pub(super) from_us: u64,
    pub(super) to_us: u64,
    pub(super) window_id: u32,
    /// Maximum first-visible-lane offset when stacked lanes overflow the
    /// viewport (0 when everything fits or the chart is overlaid).
    pub(super) max_lane_scroll: u16,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ChartView {
    /// `None` follows the live edge; `Some(seconds)` freezes a historical view.
    pub end_s: Option<f64>,
    pub cursors: Vec<ChartCursor>,
    pub next_cursor: u64,
    pub active_cursor: Option<u64>,
    pub y_locks: HashMap<String, NiceAxis>,
    /// First visible stacked lane when lanes exceed the chart height.
    pub lane_scroll: usize,
}

#[derive(Clone, Debug)]
pub(super) enum ChartDragMode {
    Cursor(u64),
    Pan {
        start_fx: f32,
        start_end_s: f64,
        moved: bool,
    },
}

#[derive(Clone, Debug)]
pub(super) struct ChartDrag {
    pub window_id: u32,
    pub mode: ChartDragMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerFocus {
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub(super) struct Picker {
    pub(super) target: PickTarget,
    pub(super) entries: Vec<PickerEntry>,
    pub(super) input: TextInputState,
    pub(super) right_input: TextInputState,
    pub(super) filtered: Vec<usize>,
    pub(super) selected: usize,
    pub(super) scroll: canvat::ScrollState,
    pub(super) focus: PickerFocus,
    /// Canonical source texts currently shown in the right transfer list.
    pub(super) excluded: std::collections::HashSet<String>,
    pub(super) right_scroll: canvat::ScrollState,
    pub(super) right_selected: Option<String>,
    pub(super) right_press: Option<(String, u16)>,
    pub(super) right_drag: Option<String>,
    pub(super) completion: Option<PickerField>,
    pub(super) completion_popup: CompletionPopupState,
    pub(super) completion_anchor: Rect,
    pub(super) completion_bounds: Rect,
    pub(super) completion_layout: Option<CompletionPopupLayout>,
    pub(super) layout: Option<PickerLayout>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerField {
    Bus,
    Msg,
    Ecu,
    Sig,
    Unit,
}

impl PickerField {
    pub(super) const fn key(self) -> &'static str {
        match self {
            PickerField::Bus => "bus",
            PickerField::Msg => "msg",
            PickerField::Ecu => "ecu",
            PickerField::Sig => "sig",
            PickerField::Unit => "unit",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "bus" | "channel" => Some(PickerField::Bus),
            "msg" | "message" => Some(PickerField::Msg),
            "ecu" | "sender" | "node" => Some(PickerField::Ecu),
            "sig" | "signal" | "name" => Some(PickerField::Sig),
            "unit" => Some(PickerField::Unit),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum PickTarget {
    Values(usize),
    Graphic { window: usize },
    State(usize),
    PanelSource(String),
    PanelSources(String),
    PanelSysvar(String),
}

impl PickTarget {
    pub(super) fn title(&self) -> String {
        match self {
            PickTarget::Values(_) => "向数值添加信号".to_string(),
            PickTarget::Graphic { .. } => "信号曲线信号".to_string(),
            PickTarget::State(_) => "向状态添加信号".to_string(),
            PickTarget::PanelSource(_) => "为面板控件选择信号".to_string(),
            PickTarget::PanelSources(_) => "面板来源".to_string(),
            PickTarget::PanelSysvar(_) => "为面板控件选择系统变量".to_string(),
        }
    }

    pub(super) fn is_panel(&self) -> bool {
        matches!(
            self,
            PickTarget::PanelSource(_) | PickTarget::PanelSources(_) | PickTarget::PanelSysvar(_)
        )
    }

    pub(super) fn is_transfer(&self) -> bool {
        matches!(
            self,
            PickTarget::Graphic { .. } | PickTarget::PanelSources(_)
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct PickerEntry {
    pub(super) signal: CatalogSignal,
    pub(super) bus: String,
    pub(super) message: String,
    pub(super) ecu: String,
    /// SysVar source (`namespace::name`) when this entry selects a system
    /// variable rather than a bus/derived signal.
    pub(super) sysvar: Option<String>,
    /// Synthetic "clear source" entry for single-select Panel pickers.
    pub(super) clear: bool,
}

/// Canonical source text used to move a picker entry between the two panes.
pub(super) fn picker_entry_source(entry: &PickerEntry) -> String {
    if entry.clear {
        String::new()
    } else if let Some(sysvar) = entry.sysvar.as_deref() {
        format!("sysvar:{sysvar}")
    } else {
        entry.signal.key.text()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TransferPickerLayout {
    pub(super) left_filter: Rect,
    pub(super) right_filter: Rect,
    pub(super) left_list: Rect,
    pub(super) right_list: Rect,
    pub(super) move_right: Rect,
    pub(super) move_left: Rect,
    pub(super) all_right: Rect,
    pub(super) all_left: Rect,
    pub(super) move_up: Rect,
    pub(super) move_down: Rect,
    pub(super) plot_column: Option<Rect>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PickerLayout {
    pub(super) rect: Rect,
    pub(super) close: Rect,
    pub(super) list: Rect,
    /// Two-pane transfer layout (`Some` only for Graphic / PanelSources targets).
    pub(super) transfer: Option<TransferPickerLayout>,
}

struct PickerTerm {
    field: Option<PickerField>,
    value: String,
}

fn parse_picker_query(query: &str) -> Vec<PickerTerm> {
    query
        .split_whitespace()
        .map(|token| {
            if let Some((key, value)) = token.split_once(':')
                && let Some(field) = PickerField::from_key(key)
            {
                return PickerTerm {
                    field: Some(field),
                    value: value.to_lowercase(),
                };
            }
            PickerTerm {
                field: None,
                value: token.to_lowercase(),
            }
        })
        .collect()
}

fn picker_field_value(entry: &PickerEntry, field: PickerField) -> &str {
    match field {
        PickerField::Bus => &entry.bus,
        PickerField::Msg => &entry.message,
        PickerField::Ecu => &entry.ecu,
        PickerField::Sig => &entry.signal.name,
        PickerField::Unit => &entry.signal.unit,
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hay = haystack.as_bytes();
        let needle = needle.as_bytes();
        hay.len() >= needle.len()
            && hay
                .windows(needle.len())
                .any(|window| window.eq_ignore_ascii_case(needle))
    } else {
        haystack.to_lowercase().contains(needle)
    }
}

fn picker_entry_matches(entry: &PickerEntry, term: &PickerTerm) -> bool {
    if let Some(field) = term.field {
        return contains_ignore_ascii_case(picker_field_value(entry, field), &term.value);
    }
    let value = &term.value;
    contains_ignore_ascii_case(&entry.bus, value)
        || contains_ignore_ascii_case(&entry.message, value)
        || contains_ignore_ascii_case(&entry.ecu, value)
        || contains_ignore_ascii_case(&entry.signal.name, value)
        || contains_ignore_ascii_case(&entry.signal.unit, value)
        || contains_ignore_ascii_case(&entry.signal.comment, value)
        || entry
            .sysvar
            .as_deref()
            .is_some_and(|sysvar| contains_ignore_ascii_case(sysvar, value))
}

fn picker_completion(entries: &[PickerEntry], query: &str) -> Option<(PickerField, Vec<String>)> {
    if query.is_empty() || query.chars().last().is_some_and(|ch| ch.is_whitespace()) {
        return None;
    }
    let token = query.split_whitespace().last()?;
    let (key, prefix) = token.split_once(':')?;
    let field = PickerField::from_key(key)?;
    let mut terms = parse_picker_query(query);
    terms.pop();
    let needle = prefix.to_lowercase();
    let mut unique: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for entry in entries {
        if !terms.iter().all(|term| picker_entry_matches(entry, term)) {
            continue;
        }
        let value = picker_field_value(entry, field).trim();
        if value.is_empty() {
            continue;
        }
        let lower = value.to_lowercase();
        if !needle.is_empty() && !lower.contains(&needle) {
            continue;
        }
        unique.entry(lower).or_insert_with(|| value.to_string());
    }
    let mut ranked: Vec<(bool, String, String)> = unique
        .into_iter()
        .map(|(lower, display)| (lower.starts_with(&needle), lower, display))
        .collect();
    ranked.sort_by(|(ap, al, _), (bp, bl, _)| bp.cmp(ap).then_with(|| al.cmp(bl)));
    let mut candidates: Vec<String> = ranked.into_iter().map(|(_, _, display)| display).collect();
    candidates.truncate(64);
    Some((field, candidates))
}

impl Picker {
    fn rebuild_filtered(&mut self) {
        let query = self.input.text().to_string();
        let terms = parse_picker_query(&query);
        self.filtered.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            let source = picker_entry_source(entry);
            if self.excluded.contains(&source) {
                continue;
            }
            if terms.iter().all(|term| picker_entry_matches(entry, term)) {
                self.filtered.push(index);
            }
        }
        self.scroll.set_len(self.filtered.len());
    }

    pub(super) fn refilter(&mut self) {
        let query = self.input.text().to_string();
        self.rebuild_filtered();
        self.selected = 0;
        self.scroll.scroll_to(0);
        self.completion_layout = None;
        match picker_completion(&self.entries, &query) {
            Some((field, candidates)) => {
                let items = candidates
                    .into_iter()
                    .map(|candidate| {
                        let insert = format!("{}:{} ", field.key(), candidate);
                        CompletionItem::new(candidate, insert)
                    })
                    .collect();
                self.completion = Some(field);
                self.completion_popup.open(items);
            }
            None => {
                self.completion = None;
                self.completion_popup.close();
            }
        }
    }

    /// Rebuild the left list after moving items without resetting the user's
    /// current selection more than necessary.
    pub(super) fn refilter_keep(&mut self) {
        self.rebuild_filtered();
        if self.filtered.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.filtered.len() - 1);
            self.scroll.ensure_visible(self.selected);
        }
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
    }

    pub(super) fn set_focus(&mut self, focus: PickerFocus) {
        self.focus = focus;
        let left = focus == PickerFocus::Left;
        if self.target.is_transfer() {
            self.input.set_focused(left);
            self.right_input.set_focused(!left);
            if !left {
                self.dismiss_completion();
            }
        } else {
            self.input.set_focused(true);
            self.right_input.set_focused(false);
        }
    }

    pub(super) fn focused_input_mut(&mut self) -> &mut TextInputState {
        if self.focus == PickerFocus::Right {
            &mut self.right_input
        } else {
            &mut self.input
        }
    }

    pub(super) fn right_filtered_sources(&self, sources: &[String]) -> Vec<String> {
        let query = self.right_input.text();
        if query.trim().is_empty() {
            return sources.to_vec();
        }
        let terms = parse_picker_query(query);
        sources
            .iter()
            .filter(|source| {
                if let Some(entry) = self
                    .entries
                    .iter()
                    .find(|entry| picker_entry_source(entry) == **source)
                {
                    terms.iter().all(|term| picker_entry_matches(entry, term))
                } else {
                    let lower = source.to_lowercase();
                    terms
                        .iter()
                        .all(|term| term.field.is_none() && lower.contains(&term.value))
                }
            })
            .cloned()
            .collect()
    }

    fn move_selected(&mut self, delta: i32) -> bool {
        let count = self.filtered.len();
        if count == 0 {
            return false;
        }
        let target = self
            .selected
            .saturating_add_signed(delta as isize)
            .min(count - 1);
        if target == self.selected {
            return false;
        }
        self.selected = target;
        self.scroll.ensure_visible(target);
        true
    }

    fn completion_visible(&self) -> bool {
        self.completion_popup.is_open()
    }

    fn accept_completion(&mut self, index: usize) -> bool {
        let Some(item) = self.completion_popup.item(index).cloned() else {
            return false;
        };
        let query = self.input.text().to_string();
        let trimmed = query.trim_end();
        let start = trimmed
            .char_indices()
            .rev()
            .find(|(_, ch)| ch.is_whitespace())
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let next = format!("{}{}", &trimmed[..start], item.insert);
        self.input.set_text(next);
        self.refilter();
        true
    }

    fn accept_selected_completion(&mut self) -> bool {
        let index = self.completion_popup.selected();
        self.accept_completion(index)
    }

    fn dismiss_completion(&mut self) {
        self.completion_popup.close();
        self.completion = None;
        self.completion_layout = None;
    }

    fn scroll_rows(&mut self, delta: i32) {
        if !self.scroll.scroll_by(delta) {
            return;
        }
        let visible = self.scroll.visible_range();
        if visible.is_empty() || visible.contains(&self.selected) {
            return;
        }
        let next = if delta >= 0 {
            visible.start
        } else {
            visible.end.saturating_sub(1)
        };
        self.selected = next.min(self.filtered.len().saturating_sub(1));
    }

    fn handle_mouse(&mut self, rect: Rect, event: MouseEvent) -> Option<usize> {
        let lane = Rect::new(rect.right().saturating_sub(1), rect.y, 1, rect.h);
        let was_dragging = self.scroll.is_dragging();
        let on_lane = self.scroll.can_scroll() && rect.w > 0 && lane.contains(event.x, event.y);
        if matches!(event.kind, MouseKind::Move) {
            self.scroll.handle_scrollbar_mouse(lane, event);
            if on_lane {
                return None;
            }
        }
        if event.kind != MouseKind::Move && (was_dragging || on_lane) {
            let changed = self.scroll.handle_scrollbar_mouse(lane, event);
            if changed {
                let visible = self.scroll.visible_range();
                if !visible.is_empty() && !visible.contains(&self.selected) {
                    self.selected = visible.start.min(self.filtered.len().saturating_sub(1));
                }
            }
            if was_dragging
                || self.scroll.is_dragging()
                || matches!(
                    event.kind,
                    MouseKind::Down(MouseButton::Left)
                        | MouseKind::Drag(MouseButton::Left)
                        | MouseKind::Up(MouseButton::Left)
                )
            {
                return None;
            }
            if on_lane && !matches!(event.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
                return None;
            }
        }
        if !rect.contains(event.x, event.y) {
            return None;
        }
        match event.kind {
            MouseKind::ScrollUp => {
                self.scroll_rows(-canvat::ScrollState::WHEEL_STEP);
                return None;
            }
            MouseKind::ScrollDown => {
                self.scroll_rows(canvat::ScrollState::WHEEL_STEP);
                return None;
            }
            _ => {}
        }
        let row = (event.y - rect.y) as usize;
        let pos = self.scroll.offset() + row;
        if pos >= self.filtered.len() || row >= self.scroll.viewport() as usize {
            return None;
        }
        match event.kind {
            MouseKind::Move => {
                if self.selected != pos {
                    self.selected = pos;
                }
                None
            }
            MouseKind::Down(MouseButton::Left) => {
                self.selected = pos;
                self.filtered.get(pos).copied()
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct BusPending {
    pub(super) kind: &'static str,
    pub(super) bus: u8,
    pub(super) path: String,
    pub(super) clusters: Vec<String>,
    pub(super) error: String,
    /// Remaining files from a multi-file Add description selection, drained
    /// after this cluster choice succeeds or fails.
    pub(super) remaining: Vec<String>,
    /// Errors collected from earlier files in the same multi-file selection.
    pub(super) prior_errors: Vec<String>,
}

impl BusPending {
    pub(super) fn file_name(&self) -> String {
        std::path::Path::new(&self.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.clone())
    }
}

pub(super) struct BusRemoveConfirm {
    pub(super) kind: &'static str,
    pub(super) bus: u8,
    pub(super) label: String,
}

#[derive(Clone, Debug)]
pub(super) struct BusHwChoice {
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) action: BusHit,
}

pub(super) struct BusModal {
    pub(super) selected: usize,
    pub(super) scroll: canvat::ScrollState,
    pub(super) detail_scroll: canvat::ScrollState,
    pub(super) hardware: model::HardwareView,
    pub(super) hardware_choices: Vec<BusHwChoice>,
    pub(super) hardware_key: String,
    pub(super) pending: Option<BusPending>,
    pub(super) edit_name: Option<TextInputState>,
    pub(super) confirm_remove: Option<BusRemoveConfirm>,
    pub(super) error: String,
}

impl BusModal {
    pub(super) fn new(hardware: model::HardwareView) -> Self {
        Self {
            selected: 0,
            scroll: canvat::ScrollState::new(),
            detail_scroll: canvat::ScrollState::new(),
            hardware,
            hardware_choices: Vec::new(),
            hardware_key: String::new(),
            pending: None,
            edit_name: None,
            confirm_remove: None,
            error: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum BusHit {
    AddCan,
    AddFr,
    AddEth,
    Select(usize),
    RenameStart,
    BitrateMenu,
    FdRateMenu,
    HardwareMenu,
    SetBitrate {
        ch: u8,
        kbps: u32,
    },
    SetFdRate {
        ch: u8,
        kbps: u32,
    },
    ToggleNode(String),
    AddDescription,
    RemoveDescription {
        kind: &'static str,
        path: String,
        cluster: String,
    },
    BindCluster(usize),
    CancelPending,
    AttachCan {
        driver: String,
        index: i32,
    },
    DetachCan,
    AttachFr(i32),
    DetachFr,
    AttachEth(String),
    DetachEth,
    ToggleEthHeader,
    RemoveBus,
    ConfirmRemove,
    CancelRemove,
    RefreshHardware,
    BusMode(bool),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SourceField {
    Lo,
    Hi,
    Period,
    Phase,
    Redraw,
    Seq,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum GenInput {
    CanCycle {
        ch: u8,
        id: u32,
    },
    CanHex {
        ch: u8,
        id: u32,
    },
    FrCycle {
        bus: u8,
        slot: u16,
    },
    FrHex {
        bus: u8,
        slot: u16,
    },
    Source {
        ch: u8,
        id: u32,
        name: String,
        field: SourceField,
    },
    Pin {
        ch: u8,
        id: u32,
        name: String,
    },
    FrSource {
        bus: u8,
        slot: u16,
        name: String,
        field: SourceField,
    },
    FrPin {
        bus: u8,
        slot: u16,
        name: String,
    },
    NewBlockName,
    NewBlockNode,
    EditBlockName(u64),
    EditBlockNode(u64),
    EditBlockIds(u64),
}

#[derive(Clone, Debug)]
pub(super) enum GenAction {
    Select(usize),
    SelectEntry(usize),
    AllOn {
        ch: u8,
        on: bool,
    },
    SimulateNodes(u8),
    OpenAddMessage(u8),
    AddEntry {
        ch: u8,
        id: u32,
    },
    ToggleEntry {
        ch: u8,
        id: u32,
        on: bool,
    },
    ToggleFd {
        ch: u8,
        id: u32,
        fd: bool,
    },
    ToggleBrs {
        ch: u8,
        id: u32,
        brs: bool,
    },
    RemoveEntry {
        ch: u8,
        id: u32,
    },
    ToggleSources {
        ch: u8,
        id: u32,
    },
    StartInput(GenInput),
    OpenSourceKind {
        ch: u8,
        id: u32,
        name: String,
    },
    SetSourceKind {
        ch: u8,
        id: u32,
        name: String,
        kind: crate::sim::SrcKind,
    },
    RemoveSource {
        ch: u8,
        id: u32,
        name: String,
    },
    OpenAddSource {
        ch: u8,
        id: u32,
    },
    AddSource {
        ch: u8,
        id: u32,
        name: String,
    },
    FrAllOn {
        bus: u8,
        on: bool,
    },
    OpenAddFrSlot(u8),
    AddFrSlot {
        bus: u8,
        slot: u16,
    },
    FrToggle {
        bus: u8,
        slot: u16,
        on: bool,
    },
    FrRemove {
        bus: u8,
        slot: u16,
    },
    FrToggleSources {
        bus: u8,
        slot: u16,
    },
    FrOpenAddSource {
        bus: u8,
        slot: u16,
    },
    FrAddSource {
        bus: u8,
        slot: u16,
        name: String,
    },
    FrRemoveSource {
        bus: u8,
        slot: u16,
        name: String,
    },
    FrOpenSourceKind {
        bus: u8,
        slot: u16,
        name: String,
    },
    FrSetSourceKind {
        bus: u8,
        slot: u16,
        name: String,
        kind: crate::sim::SrcKind,
    },
    BlockToggle {
        id: u64,
        on: bool,
    },
    BlockDuplicate(u64),
    BlockEdit(u64),
    BlockEditClose,
    BlockEditSave(u64),
    BlockRemove(u64),
    BlockEditBusMenu(u64),
    BlockEditSetBus(u64, u8),
    BlockEditPickLog(u64),
    BlockDraftBusMenu,
    BlockDraftSetBus(u8),
    BlockDraftPickLog,
    PickerPick(usize),
    PickerCancel,
    CancelInput,
    Close,
}

#[derive(Clone, Debug)]
pub(super) struct GenPickerEntry {
    pub(super) label: String,
    pub(super) search: String,
    pub(super) action: GenAction,
}

pub(super) struct GenPicker {
    pub(super) title: String,
    pub(super) entries: Vec<GenPickerEntry>,
    pub(super) palette: CommandPaletteState,
}

pub(super) struct GenBlockEdit {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) node: String,
    pub(super) bus: u8,
    pub(super) path: String,
    pub(super) ids: String,
    pub(super) error: String,
}

pub(super) struct GenKindSelect {
    pub(super) ch: u8,
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) select: canvat::SelectState,
    pub(super) anchor: Option<Rect>,
    pub(super) popup: Option<canvat::SelectPopupLayout>,
}

pub(super) struct GenFrKindSelect {
    pub(super) bus: u8,
    pub(super) slot: u16,
    pub(super) name: String,
    pub(super) select: canvat::SelectState,
    pub(super) anchor: Option<Rect>,
    pub(super) popup: Option<canvat::SelectPopupLayout>,
}

pub(super) struct GenModal {
    pub(super) selected: usize,
    pub(super) entry_selected: usize,
    pub(super) scroll: canvat::ScrollState,
    pub(super) entry_scroll: canvat::ScrollState,
    pub(super) detail_scroll: canvat::ScrollState,
    pub(super) table_rect: Option<Rect>,
    pub(super) sources_open: std::collections::HashSet<(u8, u32)>,
    pub(super) fr_sources_open: std::collections::HashSet<(u8, u16)>,
    pub(super) input: Option<(GenInput, TextInputState)>,
    pub(super) picker: Option<GenPicker>,
    pub(super) kind_select: Option<GenKindSelect>,
    pub(super) fr_kind_select: Option<GenFrKindSelect>,
    pub(super) edit_block: Option<GenBlockEdit>,
    pub(super) block_name: String,
    pub(super) block_node: String,
    pub(super) block_bus: u8,
    pub(super) catalog: model::Catalog,
    pub(super) error: String,
}

impl GenModal {
    pub(super) fn new(catalog: model::Catalog) -> Self {
        let block_bus = catalog
            .channels
            .iter()
            .find(|channel| channel.kind == "can")
            .map(|channel| channel.index)
            .unwrap_or(0);
        Self {
            selected: 0,
            entry_selected: 0,
            scroll: canvat::ScrollState::new(),
            entry_scroll: canvat::ScrollState::new(),
            detail_scroll: canvat::ScrollState::new(),
            table_rect: None,
            sources_open: std::collections::HashSet::new(),
            fr_sources_open: std::collections::HashSet::new(),
            input: None,
            picker: None,
            kind_select: None,
            fr_kind_select: None,
            edit_block: None,
            block_name: String::new(),
            block_node: String::new(),
            block_bus,
            catalog,
            error: String::new(),
        }
    }
}

pub(super) enum Modal {
    Help,
    About,
    Buses(Box<BusModal>),
    Generator(Box<GenModal>),
    Scripts(Box<ScriptsModal>),
    Variables(Box<VariablesModal>),
    Triggers(Box<TriggersModal>),
    Measurement(Box<MeasurementModal>),
    ReplaySetup(Box<ReplayModal>),
    Filter(Box<FilterModal>),
    ValueRow(Box<ValueRowModal>),
    ReferenceOffset {
        input: TextInputState,
        error: String,
    },
    ReplayPlayTo {
        input: TextInputState,
        error: String,
    },
    Unsaved {
        pending: PendingAction,
        dialog: ConfirmDialog,
    },
}

/// Draft state for the Spec panel's inline threshold editor.
#[derive(Clone, Debug)]
pub(super) struct SpecRulesEditor {
    pub(super) tolerance: TextInputState,
    pub(super) grace: TextInputState,
    pub(super) focus: usize,
    pub(super) editing: bool,
    pub(super) error: String,
}

enum TextClipboardAction {
    Copy(Option<String>),
    Cut(Option<String>),
    SelectAll,
}

#[derive(Clone, Debug)]
pub(super) enum PendingAction {
    None,
    Close,
    NewProject,
    OpenProject(PathBuf),
    OpenSample,
}

pub(super) struct Ui {
    pub(super) dock: DockLayout,
    pub(super) dock_drag: Option<DockDrag>,
    pub(super) calibration: super::calibration::CalibrationUi,
    pub(super) tables: HashMap<PanelKey, TableState>,
    pub(super) table_areas: HashMap<PanelKey, Rect>,
    pub(super) scrolls: HashMap<PanelKey, canvat::ScrollState>,
    /// Scrollbar lane rects drawn by standard panels this frame.
    pub(super) scroll_rects: HashMap<PanelKey, Rect>,
    pub(super) auto_follow: HashMap<PanelKey, bool>,
    pub(super) queries: HashMap<PanelKey, String>,
    pub(super) active_input: Option<(PanelKey, TextInputState)>,
    /// Inline Spec panel rule editor (Tolerance % / Grace cycles). `None`
    /// keeps the editor collapsed; the Spec header Rules button toggles it.
    pub(super) spec_rules: Option<SpecRulesEditor>,
    pub(super) trace_cache: HashMap<PanelKey, TraceCache>,
    pub(super) chart_areas: HashMap<PanelKey, ChartArea>,
    pub(super) chart_views: HashMap<u32, ChartView>,
    pub(super) chart_drag: Option<ChartDrag>,
    /// Persistent stacked-lane scroll state and lane rects per chart id.
    pub(super) chart_lane_scrolls: HashMap<u32, canvat::ScrollState>,
    pub(super) chart_lane_scroll_rects: HashMap<u32, Rect>,
    /// Background exact-window queries for Graphic panels (full-resolution
    /// points, cursor values and A/B stats from the original log).
    pub(super) exact: super::exact::ExactGraphicState,
    pub(super) maximized_slot: Option<SlotId>,
    pub(super) panel_filters: HashMap<PanelKey, FilterGroup>,
    pub(super) filter_library: Vec<SavedFilter>,
    pub(super) next_filter_id: u64,
    pub(super) replay_play_for_us: u64,
    pub(super) replay_track: Option<(Rect, u64, u64)>,
    pub(super) rate_series: VecDeque<RatePoint>,
    pub(super) rate_window: VecDeque<(Instant, u64)>,
    pub(super) last_rate_push: Instant,
    pub(super) fps: f64,
    pub(super) hits: Vec<(Rect, Hit)>,
    pub(super) menu_bar: MenuBarState,
    pub(super) menu_bar_rect: Rect,
    pub(super) menu: Option<PopupMenu>,
    pub(super) view_width: u16,
    pub(super) view_height: u16,
    pub(super) last_hit_rect: Option<Rect>,
    pub(super) hovered_slot_header: Option<SlotId>,
    pub(super) hovered_panel_action: Option<(PanelKey, PanelAction)>,
    pub(super) hovered_slot_close: Option<SlotId>,
    /// Left button press captured for the current `handle_mouse` dispatch so a
    /// newly focused text field can position the caret at the click point.
    pub(super) pending_text_click: Option<MouseEvent>,
    pub(super) picker: Option<Picker>,
    pub(super) modal: Option<Modal>,
    pub(super) overlay_hit_start: usize,
    pub(super) ticks: u64,
    pub(super) focused_table: Option<PanelKey>,
    pub(super) active_table: Option<PanelKey>,
    pub(super) dock_geometry: Option<DockGeometry>,
    pub(super) workspace: Rect,
    pub(super) picker_layout: Option<PickerLayout>,
    pub(super) modal_list: Option<Rect>,
    pub(super) modal_detail: Option<Rect>,
    pub(super) modal_picker: Option<Rect>,
    pub(super) modal_editor: Option<Rect>,
    pub(super) last_title: String,
    pub(super) project_label: String,
    pub(super) project_dirty: bool,
    pub(super) window_handle: Option<usize>,
    pub(super) filters: Vec<NativeFilter>,
    pub(super) observation_plan: ObservationPlan,
    pub(super) recorder_filters: HashMap<u32, String>,
    pub(super) window_filters: HashMap<PanelKey, String>,
    pub(super) window_disconnected: std::collections::HashSet<PanelKey>,
    pub(super) shell_mode: ShellMode,
    pub(super) panel_book: PanelBook,
    pub(super) panel_edit: bool,
    pub(super) panel_selected: Option<String>,
    pub(super) panel_notice: String,
    pub(super) panel_input: Option<(PanelInput, TextInputState)>,
    /// When a slot displays a Panel page read-only, the setpoint input it owns
    /// remembers that slot and page so two slots showing the same page do not
    /// both paint the active field.
    pub(super) panel_input_slot: Option<SlotId>,
    pub(super) panel_input_page: Option<usize>,
    pub(super) panel_scroll: canvat::ScrollState,
    pub(super) panel_drag: Option<PanelDrag>,
    pub(super) panel_canvas: Option<Rect>,
    pub(super) panel_inspector: Option<Rect>,
    pub(super) panel_add_select: canvat::SelectState,
    pub(super) panel_add_popup: Option<canvat::SelectPopupLayout>,
    pub(super) panel_tabs: Vec<(Rect, String)>,
    pub(super) panel_undo: Vec<(PanelBook, Option<String>)>,
    pub(super) panel_redo: Vec<(PanelBook, Option<String>)>,
    pub(super) panel_clipboard: Option<serde_json::Map<String, serde_json::Value>>,
    pub(super) hardware_cache: Option<model::HardwareView>,
    pub(super) hardware_probe: Option<std::sync::mpsc::Receiver<model::HardwareView>>,
}

impl Ui {
    fn new() -> Self {
        let mut panel_add_select = canvat::SelectState::new(super::panel::widget_kind_labels());
        panel_add_select.set_searchable(false);
        Self {
            dock: DockLayout::blank(),
            dock_drag: None,
            calibration: super::calibration::CalibrationUi::default(),
            tables: HashMap::new(),
            table_areas: HashMap::new(),
            scrolls: HashMap::new(),
            scroll_rects: HashMap::new(),
            auto_follow: HashMap::new(),
            queries: HashMap::new(),
            active_input: None,
            spec_rules: None,
            trace_cache: HashMap::new(),
            chart_areas: HashMap::new(),
            chart_views: HashMap::new(),
            chart_drag: None,
            chart_lane_scrolls: HashMap::new(),
            chart_lane_scroll_rects: HashMap::new(),
            exact: super::exact::ExactGraphicState::default(),
            maximized_slot: None,
            panel_filters: HashMap::new(),
            filter_library: Vec::new(),
            next_filter_id: 1,
            replay_play_for_us: 1_000_000,
            replay_track: None,
            rate_series: VecDeque::with_capacity(121),
            rate_window: VecDeque::new(),
            last_rate_push: Instant::now() - Duration::from_secs(1),
            fps: 0.0,
            hits: Vec::new(),
            menu_bar: MenuBarState::new(MENU_TITLES),
            menu_bar_rect: Rect::new(0, 0, 0, 0),
            menu: None,
            view_width: DEFAULT_W,
            view_height: DEFAULT_H,
            last_hit_rect: None,
            hovered_slot_header: None,
            hovered_panel_action: None,
            hovered_slot_close: None,
            pending_text_click: None,
            picker: None,
            modal: None,
            overlay_hit_start: 0,
            ticks: 0,
            focused_table: None,
            active_table: None,
            dock_geometry: None,
            workspace: Rect::new(0, 0, 0, 0),
            picker_layout: None,
            modal_list: None,
            modal_detail: None,
            modal_picker: None,
            modal_editor: None,
            last_title: String::new(),
            project_label: "未命名".to_string(),
            project_dirty: false,
            window_handle: None,
            filters: Vec::new(),
            observation_plan: ObservationPlan::default(),
            recorder_filters: HashMap::new(),
            window_filters: HashMap::new(),
            window_disconnected: std::collections::HashSet::new(),
            shell_mode: ShellMode::Standard,
            panel_book: PanelBook::default(),
            panel_edit: false,
            panel_selected: None,
            panel_notice: String::new(),
            panel_input: None,
            panel_input_slot: None,
            panel_input_page: None,
            panel_scroll: canvat::ScrollState::new(),
            panel_drag: None,
            panel_canvas: None,
            panel_inspector: None,
            panel_add_select,
            panel_add_popup: None,
            panel_tabs: Vec::new(),
            panel_undo: Vec::new(),
            panel_redo: Vec::new(),
            panel_clipboard: None,
            hardware_cache: None,
            hardware_probe: None,
        }
    }

    fn reset_after_project_change(&mut self) {
        self.project_dirty = false;
        self.project_label = "未命名".to_string();
        self.tables.clear();
        self.table_areas.clear();
        self.scrolls.clear();
        self.auto_follow.clear();
        self.queries.clear();
        self.active_input = None;
        self.spec_rules = None;
        self.trace_cache.clear();
        self.chart_areas.clear();
        self.chart_views.clear();
        self.chart_drag = None;
        self.exact.clear();
        self.maximized_slot = None;
        self.calibration.reset_for_project();
        self.panel_filters.clear();
        self.filter_library.clear();
        self.observation_plan = ObservationPlan::default();
        self.replay_play_for_us = 1_000_000;
        self.replay_track = None;
        self.rate_series.clear();
        self.rate_window.clear();
        self.fps = 0.0;
        self.hits.clear();
        self.menu_bar.close();
        self.menu_bar_rect = Rect::new(0, 0, 0, 0);
        self.menu = None;
        self.last_hit_rect = None;
        self.hovered_slot_header = None;
        self.hovered_panel_action = None;
        self.hovered_slot_close = None;
        self.pending_text_click = None;
        self.picker = None;
        self.modal = None;
        self.overlay_hit_start = 0;
        self.focused_table = None;
        self.active_table = None;
        self.dock_drag = None;
        self.panel_undo.clear();
        self.panel_redo.clear();
        self.panel_clipboard = None;
        self.panel_tabs.clear();
        self.panel_input = None;
        self.panel_input_slot = None;
        self.panel_input_page = None;
    }

    pub(super) fn close_menu(&mut self) {
        self.menu = None;
        self.menu_bar.close();
    }
}

pub(super) struct NativeApp {
    pub(super) session: crate::app::App,
    pub(super) ui: Ui,
    /// Machine-local recent-project list file; `None` in tests constructs a
    /// scratch app without touching the user's profile.
    recent_store: Option<PathBuf>,
    /// 当前窗口的唤醒/重绘句柄；手动测试 drive 的 Fast 回放会用它请求下一帧。
    repaint: RepaintHandle,
    /// Whether the current session's core thread has the repaint hook installed.
    wake_bound: bool,
    /// True once the first window event supplied a real RepaintHandle.
    window_ready: bool,
}

impl NativeApp {
    fn with_session(session: crate::app::App) -> Self {
        let mut session = session;
        ensure_windows(&mut session);
        session.mark_clean();
        let mut ui = Ui::new();
        ui.dock = DockLayout::new(&session);
        Self {
            session,
            ui,
            recent_store: None,
            repaint: RepaintHandle::noop(),
            wake_bound: false,
            window_ready: false,
        }
    }

    /// Manual-drive native app used by deterministic offscreen tests.
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_session(crate::app::App::blank())
    }

    /// Production native app: the bus core runs on its own thread; the GUI
    /// only sends commands and reads snapshots.
    pub(super) fn threaded() -> Self {
        Self::with_session(crate::app::App::blank_threaded())
    }

    fn bind_wake(&mut self) {
        if self.wake_bound {
            return;
        }
        let repaint = self.repaint.clone();
        self.session
            .set_wake_callback(move || repaint.request_repaint());
        self.wake_bound = true;
    }

    fn reinstall_wake_after_session_swap(&mut self) {
        self.wake_bound = false;
        // Before the first window event the handle is still the noop one used
        // by headless tests/startup; wait for update() to bind the real one.
        if self.window_ready {
            self.bind_wake();
        }
    }

    pub fn with_args(args: &[String]) -> Result<Self, String> {
        let mut app = Self::threaded();
        let recent_store = super::recent_projects_path();
        app.session.recent_projects = load_recent_projects(&recent_store);
        app.recent_store = Some(recent_store);
        let project = flag_value(args, "--project");
        let replay = flag_value(args, "--replay");
        let profile = flag_value(args, "--profile");
        if project.is_some() && replay.is_some() {
            return Err("--project and --replay are mutually exclusive".to_string());
        }
        if profile.is_some() && project.is_none() {
            return Err("--profile overlays a --project; give both".to_string());
        }
        // Reject unknown flags instead of silently ignoring a typo.
        let mut skip_next = false;
        for arg in args {
            if skip_next {
                skip_next = false;
                continue;
            }
            match arg.as_str() {
                "--project" | "--replay" | "--profile" => skip_next = true,
                other if other.starts_with("--") => {
                    return Err(format!("unknown native window flag: {other}"));
                }
                other => return Err(format!("unexpected native window argument: {other}")),
            }
        }
        if let Some(path) = project {
            app.open_project_path(Path::new(&path));
            if let Some(profile) = profile {
                let dir = Path::new(&path).parent().unwrap_or_else(|| Path::new("."));
                match crate::profile::apply_profile(&mut app.session, dir, &profile) {
                    Ok(summary) => {
                        app.session.status = format!("{}；配置方案：{summary}", app.session.status)
                    }
                    Err(error) => app.session.fail(format!("配置方案失败：{error}")),
                }
            }
        }
        if let Some(path) = replay {
            let path = PathBuf::from(path);
            match app
                .session
                .add_to_replay_queue(path.to_string_lossy().into_owned())
            {
                Ok(()) => app.open_recording_path(&path, true),
                Err(error) => app.session.fail(error),
            }
        }
        Ok(app)
    }

    fn sync_title(&mut self, ctx: &mut Context) {
        let project = self
            .session
            .project_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string());
        let dirty = self.session.is_dirty();
        self.ui.project_label = project.clone();
        self.ui.project_dirty = dirty;
        let suffix = if dirty { " *" } else { "" };
        let title = format!("roxy-can — {project}{suffix}");
        if title != self.ui.last_title {
            ctx.set_title(title.clone());
            self.ui.last_title = title;
        }
    }

    fn sample_rate(&mut self) {
        let now = Instant::now();
        let snap = &self.session.snap;
        let running = snap.measuring && !snap.trace_paused;
        if !running {
            self.ui.fps = 0.0;
            self.ui.rate_window.clear();
            return;
        }
        self.ui.rate_window.push_back((now, snap.frame_counter));
        while self.ui.rate_window.len() > 2
            && now.duration_since(self.ui.rate_window[0].0) > Duration::from_secs(1)
        {
            self.ui.rate_window.pop_front();
        }
        let (started, frames_then) = self.ui.rate_window[0];
        let elapsed = now.duration_since(started).as_secs_f64();
        if elapsed >= 0.4 {
            self.ui.fps = snap.frame_counter.saturating_sub(frames_then) as f64 / elapsed;
        }
        if now.duration_since(self.ui.last_rate_push) >= Duration::from_millis(100) {
            self.ui.last_rate_push = now;
            let bus_count = snap.channels.len();
            let mut bus_rates: Vec<f64> = snap
                .bus_loads
                .iter()
                .map(|load| load.frame_rate())
                .collect();
            if bus_rates.len() < bus_count {
                bus_rates.resize(bus_count, 0.0);
            }
            self.ui.rate_series.push_back(RatePoint {
                total: self.ui.fps,
                bus_rates,
            });
            while self.ui.rate_series.len() > 120 {
                self.ui.rate_series.pop_front();
            }
        }
    }

    fn fast_replaying(&self) -> bool {
        self.session.replay_fast
            && self.session.snap.measuring
            && !self.session.snap.trace_paused
            && (self.session.snap.run_mode == crate::app::Mode::Replay
                || self.session.snap.mode == crate::app::Mode::Replay)
    }

    fn spawn_hardware_probe(&mut self) {
        if self.ui.hardware_probe.is_some() {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("hardware-probe".into())
            .spawn(move || {
                let hardware = model::probe_hardware();
                let _ = sender.send(hardware);
            });
        match spawned {
            Ok(_) => self.ui.hardware_probe = Some(receiver),
            Err(error) => {
                let message = format!("硬件探测线程失败：{error}");
                let mut hardware = self.ui.hardware_cache.clone().unwrap_or_default();
                hardware.can_error = message.clone();
                hardware.fr_error = message.clone();
                hardware.eth_error = message;
                self.ui.hardware_cache = Some(hardware.clone());
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.hardware = hardware;
                    state.hardware_key.clear();
                }
            }
        }
    }

    fn poll_hardware_probe(&mut self) {
        let result = match self.ui.hardware_probe.as_ref() {
            Some(receiver) => receiver.try_recv(),
            None => return,
        };
        match result {
            Ok(hardware) => {
                self.ui.hardware_probe = None;
                self.ui.hardware_cache = Some(hardware.clone());
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.hardware = hardware;
                    state.hardware_key.clear();
                    state.error.clear();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.ui.hardware_probe = None;
                let message = "硬件探测线程意外停止".to_string();
                let mut hardware = self.ui.hardware_cache.clone().unwrap_or_default();
                hardware.can_error = message.clone();
                hardware.fr_error = message.clone();
                hardware.eth_error = message;
                self.ui.hardware_cache = Some(hardware.clone());
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.hardware = hardware;
                    state.hardware_key.clear();
                }
            }
        }
    }

    fn tick(&mut self) {
        self.tick_with_fast_budget(FAST_FRAME_BUDGET);
    }

    fn tick_with_fast_budget(&mut self, budget: Duration) {
        let fast_start = Instant::now();
        self.poll_hardware_probe();
        self.session.update();
        self.measurement_drag_scroll_tick();
        // Manual drive only: Fast 回放按时间片推进，不在一次 tick 里排空整份日志；
        // 线程化核心自己推进，并按约 60 FPS 唤醒 GUI 绘制。
        if !self.session.is_threaded() {
            while self.fast_replaying() && fast_start.elapsed() < budget {
                self.session.update();
            }
        }
        self.sample_rate();
    }

    pub(super) fn ensure_windows(&mut self) {
        ensure_windows(&mut self.session);
    }

    fn after_project_change(&mut self, reset_layout_panels: bool) {
        self.ensure_windows();
        self.ui.reset_after_project_change();
        super::measurement::load_measurement_state(&self.session, &mut self.ui);
        super::panel::load_panel_book(&mut self.session, &mut self.ui);
        if reset_layout_panels {
            self.ui.dock = DockLayout::new(&self.session);
            self.ui.dock_drag = None;
        }
        let pages = self.ui.panel_book.pages.clone();
        load_workspace_state(&self.session, &mut self.ui, &pages);
        load_graphic_state(&self.session, &mut self.ui);
        load_filter_state(&self.session, &mut self.ui);
        super::calibration::load_calibration_state(&mut self.session, &mut self.ui);
        self.refresh_observation_plan();
        self.session.mark_clean();
    }

    pub(super) fn open_project_path(&mut self, path: &Path) {
        if self.session.snap.measuring {
            self.session.stop();
        }
        self.session.open_project_path(path);
        self.reinstall_wake_after_session_swap();
        if self.session.project_path.as_deref() == Some(path) {
            self.after_project_change(true);
            self.sync_recent_projects();
        }
    }

    fn new_project(&mut self) {
        if self.session.snap.measuring {
            self.session.stop();
        }
        let recent_projects = std::mem::take(&mut self.session.recent_projects);
        let threaded = self.session.is_threaded();
        self.session = if threaded {
            crate::app::App::blank_threaded()
        } else {
            crate::app::App::blank()
        };
        self.session.recent_projects = recent_projects;
        self.reinstall_wake_after_session_swap();
        self.after_project_change(true);
        self.session.status = "新建工程".to_string();
    }

    fn sync_recent_projects(&self) {
        if let Some(store) = &self.recent_store {
            save_recent_projects(store, &self.session.recent_projects);
        }
    }

    fn default_sample_parent() -> PathBuf {
        if let Some(home) = std::env::var_os("USERPROFILE")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
        {
            let documents = home.join("Documents");
            return if documents.exists() { documents } else { home };
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    fn create_sample_project_in(&mut self, parent: &Path) {
        match crate::sample_project::write_sample_project(parent) {
            Ok(path) => {
                self.open_project_path(&path);
                self.session.status = format!("已创建示例工程：{}", path.display());
            }
            Err(error) => self.session.fail(format!("示例工程创建失败：{error}")),
        }
    }

    fn open_sample_project(&mut self, ctx: &mut Context) {
        let initial = Self::default_sample_parent();
        let Some(parent) = Self::pick_folder_path_owner(
            ctx.raw_window_handle(),
            "选择示例工程文件夹（将创建 roxy-can-sample/）",
            Some(&initial),
        ) else {
            self.session.status = "已取消示例工程".to_string();
            return;
        };
        self.create_sample_project_in(&parent);
    }

    fn save_project(&mut self, force_dialog: bool, ctx: &mut Context) -> bool {
        let target = if force_dialog || self.session.project_path.is_none() {
            pick_save_path(ctx, "保存 roxy-can 工程", "roxy-can.rxproj", "rxproj")
        } else {
            self.session.project_path.clone()
        };
        let Some(path) = target else {
            return false;
        };
        self.session.settle();
        super::measurement::save_measurement_state(&mut self.session, &self.ui);
        save_workspace_state(&mut self.session, &self.ui);
        save_graphic_state(&mut self.session, &self.ui);
        save_filter_state(&mut self.session, &self.ui);
        super::calibration::save_calibration_state(&mut self.session, &self.ui);
        let saved = self.session.save_project(Some(path));
        if saved {
            self.sync_recent_projects();
        }
        saved
    }

    pub(super) fn open_recording_path(&mut self, path: &Path, play: bool) {
        if self.session.snap.measuring {
            self.session.stop();
            self.session.settle();
        }
        let path_text = path.to_string_lossy().into_owned();
        self.session.load_log(&path_text);
        if self.session.log_path == path_text && !self.session.status.contains("failed") {
            self.session.clear_message_expanded();
            self.session.send(crate::bus::BusCommand::ClearTrace);
            self.session.send(crate::bus::BusCommand::ClearAggregates);
            self.session
                .send(crate::bus::BusCommand::SetRunMode(crate::app::Mode::Replay));
            self.session.settle();
            self.ui.trace_cache.clear();
            self.ui.rate_series.clear();
            self.ui.rate_window.clear();
            if play {
                self.session.start_selected();
            }
        }
    }

    fn pick_open_path(ctx: &Context, title: &str, filters: Vec<(&str, &str)>) -> Option<PathBuf> {
        Self::pick_open_path_owner(ctx.raw_window_handle(), title, filters)
    }

    pub(super) fn pick_open_paths_owner(
        owner: Option<usize>,
        title: &str,
        filters: Vec<(&str, &str)>,
    ) -> Vec<PathBuf> {
        #[cfg(windows)]
        {
            let mut dialog = OpenFileDialog::new().title(title).multiple(true);
            for (name, pattern) in filters {
                dialog = dialog.filter(name, pattern);
            }
            dialog.show(owner).ok().flatten().unwrap_or_default()
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, title, filters);
            Vec::new()
        }
    }

    pub(super) fn pick_open_path_owner(
        owner: Option<usize>,
        title: &str,
        filters: Vec<(&str, &str)>,
    ) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            let mut dialog = OpenFileDialog::new().title(title);
            for (name, pattern) in filters {
                dialog = dialog.filter(name, pattern);
            }
            dialog
                .show(owner)
                .ok()
                .flatten()
                .and_then(|paths| paths.into_iter().next())
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, title, filters);
            None
        }
    }

    pub(super) fn pick_folder_path_owner(
        owner: Option<usize>,
        title: &str,
        initial_dir: Option<&Path>,
    ) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            let mut dialog = SelectFolderDialog::new().title(title);
            if let Some(dir) = initial_dir {
                dialog = dialog.initial_dir(dir);
            }
            dialog.show(owner).ok().flatten()
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, title, initial_dir);
            None
        }
    }

    fn pick_save_path_inner(
        ctx: &Context,
        title: &str,
        initial: &str,
        ext: &str,
    ) -> Option<PathBuf> {
        Self::pick_save_path_owner(ctx.raw_window_handle(), title, initial, ext)
    }

    pub(super) fn pick_save_path_owner(
        owner: Option<usize>,
        title: &str,
        initial: &str,
        ext: &str,
    ) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            SaveFileDialog::new()
                .title(title)
                .initial_file(initial)
                .default_extension(ext)
                .filter(format!("{ext} 文件 (*.{ext})"), format!("*.{ext}"))
                .show(owner)
                .ok()
                .flatten()
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, title, initial, ext);
            None
        }
    }

    fn request_pending(&mut self, ctx: &mut Context, pending: PendingAction) {
        if !self.session.is_dirty() {
            self.run_pending(ctx, pending);
            return;
        }
        self.ui.close_menu();
        self.ui.picker = None;
        let project = self
            .session
            .project_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string());
        let message = format!("{project} 有未保存的更改。\n请先保存、放弃更改或取消操作。");
        let dialog = ConfirmDialog::new("未保存的更改", message)
            .buttons(["保存", "放弃", "取消"])
            .danger(1)
            .max_width(60);
        self.ui.modal = Some(Modal::Unsaved { pending, dialog });
    }

    fn apply_unsaved_outcome(&mut self, ctx: &mut Context, outcome: DialogOutcome) {
        match outcome {
            DialogOutcome::Selected(0) => self.execute_modal_action(ctx, ModalAction::Save),
            DialogOutcome::Selected(1) => self.execute_modal_action(ctx, ModalAction::Discard),
            DialogOutcome::Selected(2) => self.execute_modal_action(ctx, ModalAction::Cancel),
            DialogOutcome::Dismissed => self.ui.modal = None,
            DialogOutcome::Ignored | DialogOutcome::Changed | DialogOutcome::Selected(_) => {}
        }
    }

    fn run_pending(&mut self, ctx: &mut Context, pending: PendingAction) {
        match pending {
            PendingAction::None => {}
            PendingAction::Close => ctx.quit(),
            PendingAction::NewProject => self.new_project(),
            PendingAction::OpenProject(path) => self.open_project_path(&path),
            PendingAction::OpenSample => self.open_sample_project(ctx),
        }
    }

    fn open_project_dialog(&mut self, ctx: &mut Context) {
        let Some(path) = Self::pick_open_path(
            ctx,
            "打开 roxy-can 工程",
            vec![("roxy-can 工程 (*.rxproj)", "*.rxproj")],
        ) else {
            return;
        };
        self.request_pending(ctx, PendingAction::OpenProject(path));
    }

    fn start_or_stop(&mut self) {
        self.session.settle();
        if self.session.snap.measuring {
            self.session.stop();
            self.ui.rate_window.clear();
        } else if self.session.snap.run_mode == crate::app::Mode::Replay
            && self.session.replay_queue.is_empty()
        {
            self.session
                .fail("播放队列为空；请在“设置 → 回放设置”中添加录制");
        } else {
            let (errors, warnings) = self.prepare_observation_plan();
            self.session.start_selected();
            self.session.settle();
            if self.session.snap.measuring && (errors > 0 || warnings > 0) {
                self.session.status =
                    format!("观测：{errors} 个错误，{warnings} 个警告（详情见输出日志）");
            }
            self.ui.rate_window.clear();
        }
    }

    pub(super) fn set_simulation_paused(&mut self, on: bool) {
        self.session
            .send(crate::bus::BusCommand::SetTracePaused(on));
        self.ui.rate_window.clear();
    }

    fn set_run_mode(&mut self, mode: crate::app::Mode) {
        if self.session.snap.measuring {
            self.session.stop();
        } else {
            self.session.cancel_replay_queue();
        }
        self.session.send(crate::bus::BusCommand::SetRunMode(mode));
        self.session.status = match mode {
            crate::app::Mode::Virtual => "仿真模式".to_string(),
            crate::app::Mode::Replay if self.session.replay_queue.is_empty() => {
                "回放模式 · 播放队列为空".to_string()
            }
            crate::app::Mode::Replay => "回放模式".to_string(),
        };
    }

    fn toggle_record(&mut self) {
        if self.session.record_path_buf.trim().is_empty() {
            self.session.record_path_buf = "record".to_string();
        }
        self.session.toggle_record();
    }

    // -----------------------------------------------------------------------
    // Menus and actions
    // -----------------------------------------------------------------------

    fn open_top_menu(&mut self, ctx: &mut Context, index: usize, anchor: Rect) {
        self.open_top_menu_size(ctx.width, ctx.height, index, anchor, None, None);
    }

    fn open_top_menu_size(
        &mut self,
        width: u16,
        height: u16,
        index: usize,
        anchor: Rect,
        trigger_rect: Option<Rect>,
        press: Option<MouseEvent>,
    ) {
        let bounds = Rect::new(0, 0, width, height);
        let (items, actions) = self.build_top_menu(index);
        let mut dropdown = DropdownButton::new(items);
        let max_rows = height.saturating_sub(anchor.bottom()).max(4);
        let rect = dropdown.layout_with_anchor(
            trigger_rect.unwrap_or_default(),
            anchor,
            bounds,
            width.saturating_sub(1),
            max_rows,
            canvat::PopupPlacement::Below,
            0,
        );
        if let Some(m) = press {
            let outcome = dropdown.handle_mouse(m);
            if outcome != DropdownOutcome::Open {
                dropdown.open();
            }
        } else {
            dropdown.open();
        }
        // Top menus open on hover/click; do not flash the first item until
        // the pointer enters the dropdown or the keyboard moves the highlight.
        dropdown.menu_mut().clear_highlight();
        self.ui.menu_bar.open(index);
        self.ui.menu = Some(PopupMenu {
            dropdown,
            actions,
            rect,
        });
        self.ui.active_input = None;
    }

    fn build_toolbar_menu(&self, menu: ToolbarMenu) -> (Vec<MenuItem>, Vec<Option<MenuAction>>) {
        let mut items = Vec::new();
        let mut actions = Vec::new();
        match menu {
            ToolbarMenu::RunMode => {
                let virtual_mode = self.session.snap.run_mode == crate::app::Mode::Virtual;
                for (mode, label, hint) in [
                    (crate::app::Mode::Virtual, "仿真", "发生器、脚本与硬件"),
                    (crate::app::Mode::Replay, "回放", "使用回放设置中选择的录制"),
                ] {
                    let active = (mode == crate::app::Mode::Virtual) == virtual_mode;
                    items.push(
                        MenuItem::action(format!("{}{label}", if active { "● " } else { "  " }))
                            .hint(hint),
                    );
                    actions.push(Some(MenuAction::SetRunMode(mode)));
                }
            }
            ToolbarMenu::ReplaySpeed => {
                for (label, speed, fast) in [
                    ("0.5x", 0.5, false),
                    ("1x", 1.0, false),
                    ("2x", 2.0, false),
                    ("4x", 4.0, false),
                    ("快速回放", self.session.replay_speed, true),
                ] {
                    let active = if fast {
                        self.session.replay_fast
                    } else {
                        !self.session.replay_fast
                            && (self.session.replay_speed - speed).abs() < 1e-6
                    };
                    items.push(MenuItem::action(format!(
                        "{}{label}",
                        if active { "● " } else { "  " }
                    )));
                    actions.push(Some(MenuAction::ReplaySpeed(speed, fast)));
                }
            }
            ToolbarMenu::ReplayPlayFor => {
                for duration in super::replay::PLAY_FOR_CHOICES {
                    let active = duration == self.ui.replay_play_for_us;
                    items.push(MenuItem::action(format!(
                        "{}{}",
                        if active { "● " } else { "  " },
                        super::replay::fmt_play_for(duration)
                    )));
                    actions.push(Some(MenuAction::ReplayPlayFor(duration)));
                }
            }
        }
        (items, actions)
    }

    fn open_toolbar_menu(
        &mut self,
        ctx: &mut Context,
        menu: ToolbarMenu,
        anchor: Rect,
        press: Option<MouseEvent>,
    ) {
        let (items, actions) = self.build_toolbar_menu(menu);
        let trigger = press.map(|_| anchor);
        self.open_menu_triggered(
            ctx.width, ctx.height, anchor, items, actions, trigger, press,
        );
    }

    /// Route pointer interactions over the top menu bar through canvat's
    /// `MenuBarState`: an open dropdown switches to whichever title the pointer
    /// hovers, and clicking the active title toggles it closed.
    fn handle_menu_bar_mouse(&mut self, width: u16, height: u16, m: MouseEvent) -> bool {
        let bar = self.ui.menu_bar_rect;
        if !matches!(m.kind, MouseKind::Move | MouseKind::Down(MouseButton::Left)) {
            return false;
        }
        if !bar.contains(m.x, m.y) {
            // Forward pointer moves outside the bar so canvat clears the
            // hovered title instead of leaving it highlighted.
            if m.kind == MouseKind::Move {
                let _ = self.ui.menu_bar.handle_mouse(bar, m);
            }
            return false;
        }
        if self.ui.menu.is_none() && (self.ui.picker.is_some() || self.ui.modal.is_some()) {
            return false;
        }
        match self.ui.menu_bar.handle_mouse(bar, m) {
            MenuBarOutcome::Open(index) | MenuBarOutcome::Switch(index) => {
                if let Some(anchor) = self.ui.menu_bar.item_rect(bar, index) {
                    let pressed = matches!(m.kind, MouseKind::Down(MouseButton::Left));
                    let trigger = pressed.then_some(anchor);
                    let press = pressed.then_some(m);
                    self.open_top_menu_size(width, height, index, anchor, trigger, press);
                }
            }
            MenuBarOutcome::Close => self.ui.close_menu(),
            MenuBarOutcome::Hover | MenuBarOutcome::Ignored => {}
        }
        true
    }

    fn build_top_menu(&self, index: usize) -> (Vec<MenuItem>, Vec<Option<MenuAction>>) {
        let mut items = Vec::new();
        let mut actions = Vec::new();
        let mut push = |item: MenuItem, action: Option<MenuAction>| {
            items.push(item);
            actions.push(action);
        };
        match index {
            0 => {
                push(MenuItem::action("新建工程"), Some(MenuAction::NewProject));
                push(MenuItem::action("打开工程…"), Some(MenuAction::OpenProject));
                push(
                    if self.session.project_path.is_some() {
                        MenuItem::action("保存")
                    } else {
                        MenuItem::action("保存").hint("另存为")
                    },
                    Some(MenuAction::SaveProject),
                );
                push(MenuItem::action("另存为…"), Some(MenuAction::SaveProjectAs));
                if !self.session.recent_projects.is_empty() {
                    push(MenuItem::separator(), None);
                    push(MenuItem::section("最近工程"), None);
                    for path in self.session.recent_projects.iter().take(8) {
                        let (label, hint) = recent_project_menu_text(path);
                        push(
                            MenuItem::action(label).hint(hint),
                            Some(MenuAction::OpenRecentProject(path.clone())),
                        );
                    }
                    push(
                        MenuItem::action("清除最近工程"),
                        Some(MenuAction::ClearRecentProjects),
                    );
                }
                push(MenuItem::separator(), None);
                push(
                    MenuItem::action("示例工程").hint("选择文件夹并创建演示"),
                    Some(MenuAction::SampleProject),
                );
                push(MenuItem::separator(), None);
                push(MenuItem::action("退出"), Some(MenuAction::Quit));
            }
            1 => {
                let last = self.ui.dock.columns.len().saturating_sub(1);
                push(MenuItem::section("列"), None);
                push(
                    MenuItem::action("新列"),
                    Some(MenuAction::Column(ColumnAction::AddAfter(last))),
                );
                push(
                    MenuItem::action("均分列宽"),
                    Some(MenuAction::Column(ColumnAction::Equalize)),
                );
            }
            2 => {
                push(MenuItem::section("总线与回放"), None);
                push(MenuItem::action("总线"), Some(MenuAction::Buses));
                push(MenuItem::action("发生器"), Some(MenuAction::Generator));
                push(MenuItem::action("回放设置"), Some(MenuAction::ReplaySetup));
                push(MenuItem::section("测量"), None);
                push(MenuItem::action("测量设置"), Some(MenuAction::Measurement));
                push(MenuItem::section("自动化"), None);
                push(MenuItem::action("脚本"), Some(MenuAction::Scripts));
                push(MenuItem::action("变量"), Some(MenuAction::Variables));
                push(MenuItem::action("触发器"), Some(MenuAction::Triggers));
            }
            3 => {
                push(MenuItem::section("工作区"), None);
                let standard = self.ui.shell_mode == ShellMode::Standard;
                push(
                    MenuItem::action(format!("{}标准工作区", if standard { "● " } else { "  " })),
                    Some(MenuAction::SetShellMode(ShellMode::Standard)),
                );
                push(
                    MenuItem::action(format!("{}面板页", if standard { "  " } else { "● " })),
                    Some(MenuAction::SetShellMode(ShellMode::Panel)),
                );
                push(MenuItem::separator(), None);
                let theme_label = match theme::active_theme() {
                    UiTheme::Roxy => "主题：Roxy",
                    UiTheme::Orange => "主题：Orange",
                    UiTheme::Dark => "主题：Dark",
                };
                push(MenuItem::action(theme_label), Some(MenuAction::ToggleTheme));
            }
            _ => {
                push(MenuItem::action("帮助"), Some(MenuAction::Help));
                push(MenuItem::action("关于 roxy-can"), Some(MenuAction::About));
            }
        }
        (items, actions)
    }

    fn open_slot_menu(
        &mut self,
        ctx: &mut Context,
        slot: SlotId,
        anchor: Rect,
        trigger: Rect,
        press: MouseEvent,
    ) {
        self.open_slot_menu_size(ctx.width, ctx.height, slot, anchor, trigger, Some(press));
    }

    fn open_slot_menu_size(
        &mut self,
        width: u16,
        height: u16,
        slot: SlotId,
        anchor: Rect,
        trigger: Rect,
        press: Option<MouseEvent>,
    ) {
        let Some(current) = self.ui.dock.slot(slot).map(|entry| entry.panel) else {
            return;
        };
        let mut items = Vec::new();
        let mut actions = Vec::new();
        let mut push = |item: MenuItem, action: Option<MenuAction>| {
            items.push(item);
            actions.push(action);
        };
        for (heading, kinds) in PanelKind::SLOT_GROUPS {
            let mut entries = Vec::new();
            for kind in kinds {
                for (id, title) in panel_instances(&self.session, *kind) {
                    let panel = PanelRef { kind: *kind, id };
                    let active = current == Some(panel);
                    let label = if kind.is_multi() {
                        format!("{}{}", if active { "● " } else { "  " }, title)
                    } else {
                        format!("{}{}", if active { "● " } else { "  " }, kind.label())
                    };
                    entries.push((label, panel));
                }
            }
            if entries.is_empty() {
                continue;
            }
            push(MenuItem::section(heading), None);
            for (label, panel) in entries {
                push(
                    MenuItem::action(label),
                    Some(MenuAction::SlotSet { slot, panel }),
                );
            }
        }
        if !self.ui.panel_book.pages.is_empty() {
            push(MenuItem::section("面板页"), None);
            for (index, page) in self.ui.panel_book.pages.iter().enumerate() {
                let panel = PanelRef {
                    kind: PanelKind::PanelPage,
                    id: index as u32,
                };
                let active = current == Some(panel);
                let label = format!("{}面板 · {}", if active { "● " } else { "  " }, page.name);
                push(
                    MenuItem::action(label),
                    Some(MenuAction::SlotSet { slot, panel }),
                );
            }
        }
        let mut dropdown = DropdownButton::new(items);
        let bounds = Rect::new(0, 0, width, height);
        let rect = dropdown.layout_with_anchor(
            trigger,
            anchor,
            bounds,
            width.saturating_sub(2),
            height.saturating_sub(2),
            canvat::PopupPlacement::Below,
            0,
        );
        if let Some(m) = press {
            let outcome = dropdown.handle_mouse(m);
            if outcome != DropdownOutcome::Open {
                dropdown.open();
            }
        } else {
            dropdown.open();
        }
        dropdown.menu_mut().clear_highlight();
        self.ui.menu_bar.close();
        self.ui.menu = Some(PopupMenu {
            dropdown,
            actions,
            rect,
        });
        self.ui.active_input = None;
    }

    fn open_context_menu(
        &mut self,
        ctx: &mut Context,
        anchor: Rect,
        items: Vec<MenuItem>,
        actions: Vec<Option<MenuAction>>,
    ) {
        self.open_menu_triggered(ctx.width, ctx.height, anchor, items, actions, None, None);
    }

    pub(super) fn open_menu_at_size(
        &mut self,
        width: u16,
        height: u16,
        anchor: Rect,
        items: Vec<MenuItem>,
        actions: Vec<Option<MenuAction>>,
    ) {
        self.open_menu_triggered(width, height, anchor, items, actions, Some(anchor), None);
    }

    /// Open a right-click context menu; no left-button trigger release is
    /// pending, so releasing outside the menu always dismisses it.
    pub(super) fn open_context_menu_at_size(
        &mut self,
        width: u16,
        height: u16,
        anchor: Rect,
        items: Vec<MenuItem>,
        actions: Vec<Option<MenuAction>>,
    ) {
        self.open_menu_triggered(width, height, anchor, items, actions, None, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn open_menu_triggered(
        &mut self,
        width: u16,
        height: u16,
        anchor: Rect,
        items: Vec<MenuItem>,
        actions: Vec<Option<MenuAction>>,
        trigger_rect: Option<Rect>,
        press: Option<MouseEvent>,
    ) {
        let mut dropdown = DropdownButton::new(items);
        let bounds = Rect::new(0, 0, width, height);
        let rect = dropdown.layout_with_anchor(
            trigger_rect.unwrap_or_default(),
            anchor,
            bounds,
            width.saturating_sub(2),
            height.saturating_sub(2),
            canvat::PopupPlacement::Below,
            0,
        );
        if let Some(m) = press {
            let outcome = dropdown.handle_mouse(m);
            if outcome != DropdownOutcome::Open {
                dropdown.open();
            }
        } else {
            dropdown.open();
        }
        // Opening a dropdown must not pre-highlight its first row while the
        // pointer is still on the trigger; wait for hover or keyboard input.
        dropdown.menu_mut().clear_highlight();
        self.ui.menu_bar.close();
        self.ui.menu = Some(PopupMenu {
            dropdown,
            actions,
            rect,
        });
    }

    /// Opens a dropdown menu under the last clicked hit region. Used by modal
    /// and inspector selectors that previously cycled values on each click.
    pub(super) fn open_dropdown(&mut self, options: Vec<(String, bool, MenuAction)>) {
        let mut items = Vec::with_capacity(options.len());
        let mut actions = Vec::with_capacity(options.len());
        for (label, selected, action) in options {
            items.push(MenuItem::action(format!(
                "{}{label}",
                if selected { "● " } else { "  " }
            )));
            actions.push(Some(action));
        }
        let anchor = self.ui.last_hit_rect.unwrap_or(Rect::new(1, 1, 1, 1));
        let width = self.ui.view_width;
        let height = self.ui.view_height;
        self.open_menu_at_size(width, height, anchor, items, actions);
    }

    /// Returns the hit under the pointer inside the active modal and remembers
    /// its rect so selector menus can anchor under the clicked control.
    pub(super) fn take_modal_hit(&mut self, m: MouseEvent) -> Option<Hit> {
        let found = self
            .ui
            .hits
            .iter()
            .skip(self.ui.overlay_hit_start)
            .rev()
            .find(|(rect, _)| rect.contains(m.x, m.y))
            .map(|(rect, hit)| (*rect, hit.clone()));
        if let Some((rect, _)) = found {
            self.ui.last_hit_rect = Some(rect);
        }
        found.map(|(_, hit)| hit)
    }

    fn execute_menu_action(&mut self, ctx: &mut Context, action: MenuAction) {
        match action {
            MenuAction::NewProject => {
                self.request_pending(ctx, PendingAction::NewProject);
            }
            MenuAction::OpenProject => self.open_project_dialog(ctx),
            MenuAction::OpenRecentProject(path) => {
                let target = PathBuf::from(&path);
                if target.exists() {
                    self.request_pending(ctx, PendingAction::OpenProject(target));
                } else {
                    self.session.recent_projects.retain(|entry| entry != &path);
                    self.sync_recent_projects();
                    self.session
                        .fail(format!("未找到最近工程：{}", target.display()));
                }
            }
            MenuAction::ClearRecentProjects => {
                self.session.recent_projects.clear();
                self.sync_recent_projects();
                self.session.status = "已清除最近工程".to_string();
            }
            MenuAction::SampleProject => {
                self.request_pending(ctx, PendingAction::OpenSample);
            }
            MenuAction::SaveProject => {
                if !self.save_project(false, ctx) {
                    self.session.fail("保存需要工程路径；请使用另存为");
                }
            }
            MenuAction::SaveProjectAs => {
                if !self.save_project(true, ctx) {
                    self.session.fail("已取消保存");
                }
            }
            MenuAction::Quit => {
                self.request_pending(ctx, PendingAction::Close);
            }
            MenuAction::Start => {
                if !self.session.snap.measuring {
                    self.start_or_stop();
                }
            }
            MenuAction::Stop => {
                if self.session.snap.measuring {
                    self.start_or_stop();
                }
            }
            MenuAction::SetPaused(on) => {
                self.set_simulation_paused(on);
            }
            MenuAction::SetRunMode(mode) => self.set_run_mode(mode),
            MenuAction::ReplaySpeed(speed, fast) => {
                if fast {
                    self.session.set_replay_fast(true);
                } else if speed.is_finite() && speed > 0.0 {
                    self.session.set_replay_speed(speed);
                }
            }
            MenuAction::ReplayPlayFor(duration) => {
                if duration > 0 {
                    self.ui.replay_play_for_us = duration;
                }
            }
            MenuAction::ToggleRecord => self.toggle_record(),
            MenuAction::Column(action) => self.execute_column_action(action),
            MenuAction::Calibration(action) => self.execute_calibration_action(action),
            MenuAction::ToggleTheme => {
                theme::toggle_theme();
                theme::persist_theme(ctx);
            }
            MenuAction::SetShellMode(mode) => {
                self.set_shell_mode(mode);
            }
            MenuAction::Buses => {
                let hardware = self.ui.hardware_cache.clone().unwrap_or_default();
                self.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(hardware))));
                self.spawn_hardware_probe();
            }
            MenuAction::Generator => {
                self.open_generator_modal();
            }
            MenuAction::Measurement => {
                self.refresh_observation_plan();
                self.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
                    &self.ui,
                ))));
            }
            MenuAction::ReplaySetup => self.open_replay_setup_modal(),
            MenuAction::Scripts => {
                self.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
            }
            MenuAction::Variables => {
                self.ui.modal = Some(Modal::Variables(Box::new(VariablesModal::new(
                    VariablesTab::Values,
                ))));
            }
            MenuAction::Triggers => {
                self.ui.modal = Some(Modal::Triggers(Box::new(TriggersModal::new(&self.session))));
            }
            MenuAction::Help => self.ui.modal = Some(Modal::Help),
            MenuAction::About => self.ui.modal = Some(Modal::About),
            MenuAction::Panel { key, action } => self.panel_action(key, action),
            MenuAction::BusCmd(action) => self.execute_bus_action(action),
            MenuAction::BusBitrate { ch, kbps } => {
                self.execute_bus_action(BusHit::SetBitrate { ch, kbps });
            }
            MenuAction::BusFdRate { ch, kbps } => {
                self.execute_bus_action(BusHit::SetFdRate { ch, kbps });
            }
            MenuAction::MeasureCmd(action) => self.execute_measure_action(action),
            MenuAction::VariablesCmd(action) => self.execute_variables_action(action),
            MenuAction::ScriptsCmd(action) => self.execute_scripts_action(action),
            MenuAction::ReplayCmd(action) => self.execute_replay_action(action),
            MenuAction::TriggersCmd(action) => self.execute_triggers_action(action),
            MenuAction::GenCmd(action) => self.execute_gen_action(action),
            MenuAction::PanelShellCmd(action) => self.execute_panel_action(action),
            MenuAction::FilterCmd(action) => self.execute_filter_action(action),
            MenuAction::SlotSet { slot, panel } => {
                if self.ui.dock.slot(slot).is_some() {
                    self.ui.dock.set_panel(slot, panel);
                    self.ui.maximized_slot = None;
                }
            }
            MenuAction::ValuesRow {
                window,
                key,
                action,
            } => {
                self.values_row_action(window, key, action);
            }
            MenuAction::ValueRowCmd(action) => {
                self.execute_value_row_action(action);
            }
            MenuAction::StateRow { window, key } => {
                if let Some(cfg) = self.session.state_trackers.get_mut(window) {
                    cfg.signals.retain(|signal| signal.key != key);
                }
                self.session.prune_signal(&key);
            }
            MenuAction::TraceRow { text, filter } => {
                if !filter.is_empty() {
                    // Apply the exact-address query to the first Trace window.
                    if let Some(first) = self.session.trace_windows.first() {
                        let key = PanelKey {
                            kind: PanelKind::Trace,
                            id: first.id,
                        };
                        self.ui.queries.insert(key, filter);
                        self.ui.trace_cache.remove(&key);
                        self.ui.active_input = None;
                    }
                } else if !text.is_empty() {
                    ctx.set_clipboard(text);
                    self.session.status = "已复制报文列表行".to_string();
                }
            }
            MenuAction::MessageRow {
                key,
                kind,
                bus,
                id,
                extended,
                frame,
                action,
            } => match action {
                MessageAction::ToggleExpand => {
                    let now = self.session.expanded_messages.contains(&key);
                    self.session.set_message_expanded(&key, !now);
                }
                MessageAction::AddToValues => {
                    self.add_message_signals(kind, bus, id, extended, frame.as_deref(), "values");
                }
                MessageAction::AddToGraphic => {
                    self.add_message_signals(kind, bus, id, extended, frame.as_deref(), "graphic");
                }
                MessageAction::AddToState => {
                    self.add_message_signals(kind, bus, id, extended, frame.as_deref(), "state");
                }
            },
            MenuAction::ChartCursor { window, action } => {
                let Some(window_id) = self.session.graphics.get(window).map(|cfg| cfg.id) else {
                    return;
                };
                match action {
                    ChartCursorAction::Add(t_us) => {
                        self.add_chart_cursor(window_id, t_us);
                    }
                    ChartCursorAction::Center(id) => {
                        let Some(cursor) = self
                            .ui
                            .chart_views
                            .get(&window_id)
                            .and_then(|view| view.cursors.iter().find(|c| c.id == id))
                            .copied()
                        else {
                            return;
                        };
                        let window_s = self
                            .session
                            .graphics
                            .get(window)
                            .map(|cfg| super::chart::nearest_chart_window(cfg.time_window_s))
                            .unwrap_or(10.0);
                        let view = self.ui.chart_views.entry(window_id).or_default();
                        view.end_s = Some(cursor.t_us as f64 / 1e6 + window_s / 2.0);
                    }
                    ChartCursorAction::Remove(id) => {
                        if let Some(view) = self.ui.chart_views.get_mut(&window_id) {
                            view.cursors.retain(|cursor| cursor.id != id);
                            if view.active_cursor == Some(id) {
                                view.active_cursor = None;
                            }
                        }
                    }
                    ChartCursorAction::Clear => {
                        if let Some(view) = self.ui.chart_views.get_mut(&window_id) {
                            view.cursors.clear();
                            view.active_cursor = None;
                        }
                    }
                    ChartCursorAction::Fit => self.fit_chart_window(window),
                }
            }
            MenuAction::ChartSignal {
                window,
                key,
                action,
            } => match action {
                ChartSignalAction::Remove => {
                    if let Some(cfg) = self.session.graphics.get_mut(window) {
                        cfg.signals.retain(|signal| signal.key != key);
                    }
                    self.session.prune_signal(&key);
                }
                ChartSignalAction::AddValues => {
                    if self.session.values_windows.is_empty() {
                        self.session.new_values_window();
                    }
                    self.session.set_win_signal(
                        crate::workspace::PopupTarget::Values(0),
                        key,
                        true,
                    );
                }
                ChartSignalAction::AddState => {
                    if self.session.state_trackers.is_empty() {
                        self.session.new_state_window();
                    }
                    self.session
                        .set_win_signal(crate::workspace::PopupTarget::State(0), key, true);
                }
                ChartSignalAction::MoveUp | ChartSignalAction::MoveDown => {
                    if let Some(cfg) = self.session.graphics.get_mut(window)
                        && let Some(index) = cfg.signals.iter().position(|signal| signal.key == key)
                    {
                        let to = if matches!(action, ChartSignalAction::MoveUp) {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(cfg.signals.len().saturating_sub(1))
                        };
                        if to != index {
                            let signal = cfg.signals.remove(index);
                            cfg.signals.insert(to, signal);
                        }
                    }
                }
                ChartSignalAction::SetPlot(plot) => {
                    self.session
                        .set_graphic_signal_plot(window, key.clone(), plot);
                }
                ChartSignalAction::SetYMode(mode) => {
                    if let Some(cfg) = self.session.graphics.get_mut(window)
                        && let Some(signal) = cfg.signals.iter_mut().find(|s| s.key == key)
                    {
                        signal.y_mode = mode;
                        if let Some(view) = self.ui.chart_views.get_mut(&cfg.id) {
                            view.y_locks.remove(&key.text());
                        }
                    }
                }
            },
            MenuAction::ChartReference { window, action } => match action {
                ChartReferenceAction::LoadLog => self.load_chart_reference_log(ctx, window),
                ChartReferenceAction::LoadCsv => self.load_chart_reference_csv(ctx, window),
                ChartReferenceAction::EditOffset => self.open_reference_offset_modal(),
                ChartReferenceAction::Clear => {
                    self.session.reference = None;
                    self.session.reference_rev = self.session.reference_rev.wrapping_add(1);
                    self.session.status = "已清除参考".into();
                }
            },
            MenuAction::ChartExportPng { key } => self.export_chart_png(ctx, key),
            MenuAction::ChartSliceLog { window } => self.slice_chart_range_log(ctx, window),
            MenuAction::WriteLine { text, action } => match action {
                WriteLineAction::Copy => {
                    ctx.set_clipboard(text);
                    self.session.status = "已复制输出日志行".to_string();
                }
                WriteLineAction::Jump(id) => self.jump_to_trace_id(id),
            },
            MenuAction::WriteExport { key } => self.export_write_log_csv(ctx, key),
        }
    }

    fn open_values_row_modal(&mut self, window: usize, key: crate::observe::SigKey) {
        let Some(row) = self
            .session
            .values_windows
            .get(window)
            .and_then(|cfg| cfg.rows.iter().find(|row| row.key == key))
        else {
            return;
        };
        let label = if row.label.trim().is_empty() {
            key.name().to_string()
        } else {
            row.label.clone()
        };
        self.ui.modal = Some(Modal::ValueRow(Box::new(ValueRowModal {
            window,
            key,
            label,
            digits: row.digits.min(3) as u8,
            band_set_id: row.band_set_id.clone(),
            error: String::new(),
        })));
        self.ui.active_input = None;
        self.ui.close_menu();
    }

    fn handle_value_row_key(&mut self, ev: KeyEvent) {
        match ev.key {
            Key::Esc => self.execute_value_row_action(ValueRowAction::Cancel),
            Key::Enter => self.execute_value_row_action(ValueRowAction::Apply),
            _ => {}
        }
    }

    fn execute_value_row_action(&mut self, action: ValueRowAction) {
        if matches!(action, ValueRowAction::Cancel) {
            self.ui.modal = None;
            return;
        }
        if matches!(action, ValueRowAction::BandSetMenu) {
            let current = match &self.ui.modal {
                Some(Modal::ValueRow(state)) => state.band_set_id.clone(),
                _ => return,
            };
            let mut options = vec![(
                "无色段".to_string(),
                current.is_none(),
                MenuAction::ValueRowCmd(ValueRowAction::SetBandSet(String::new())),
            )];
            for set in self.session.band_sets.clone() {
                let active = current.as_deref() == Some(set.id.as_str());
                options.push((
                    format!("{}  [{}]", set.name, set.id),
                    active,
                    MenuAction::ValueRowCmd(ValueRowAction::SetBandSet(set.id)),
                ));
            }
            self.open_dropdown(options);
            return;
        }
        if let ValueRowAction::SetBandSet(id) = action {
            if let Some(Modal::ValueRow(state)) = self.ui.modal.as_mut() {
                state.band_set_id = if id.is_empty() { None } else { Some(id) };
                state.error.clear();
            }
            return;
        }
        if let ValueRowAction::SetDigits(digits) = action {
            if let Some(Modal::ValueRow(state)) = self.ui.modal.as_mut() {
                state.digits = digits.min(3);
                state.error.clear();
            }
            return;
        }
        if !matches!(action, ValueRowAction::Apply) {
            return;
        }
        let Some((window, key, digits, band_set_id)) = (match &self.ui.modal {
            Some(Modal::ValueRow(state)) => Some((
                state.window,
                state.key.clone(),
                state.digits.min(3),
                state.band_set_id.clone(),
            )),
            _ => None,
        }) else {
            return;
        };
        if let Some(id) = band_set_id.as_deref()
            && !self.session.band_sets.iter().any(|set| set.id == id)
        {
            if let Some(Modal::ValueRow(state)) = self.ui.modal.as_mut() {
                state.error = format!("色段集 \"{id}\" 已不存在");
            }
            return;
        }
        let Some(row) = self
            .session
            .values_windows
            .get_mut(window)
            .and_then(|cfg| cfg.rows.iter_mut().find(|row| row.key == key))
        else {
            if let Some(Modal::ValueRow(state)) = self.ui.modal.as_mut() {
                state.error = "该行已不在当前数值窗口中".into();
            }
            return;
        };
        row.digits = usize::from(digits);
        row.band_set_id = band_set_id;
        if row.band_set_id.is_none() {
            row.bands = vec![crate::band::Band::final_band(Some(0))];
        }
        self.ui.modal = None;
        self.session.status = "已应用数值行设置".into();
    }

    fn values_row_action(&mut self, window: usize, key: crate::observe::SigKey, action: RowAction) {
        match action {
            RowAction::Settings => {
                self.open_values_row_modal(window, key);
            }
            RowAction::ToggleBar => {
                if let Some(cfg) = self.session.values_windows.get_mut(window)
                    && let Some(row) = cfg.rows.iter_mut().find(|row| row.key == key)
                {
                    row.bar = match row.bar {
                        crate::observe::ValueBar::None => crate::observe::ValueBar::Range,
                        crate::observe::ValueBar::Range => crate::observe::ValueBar::Bands,
                        crate::observe::ValueBar::Bands => crate::observe::ValueBar::None,
                    };
                }
            }
            RowAction::MoveUp | RowAction::MoveDown => {
                let Some(cfg) = self.session.values_windows.get_mut(window) else {
                    return;
                };
                let Some(pos) = cfg.rows.iter().position(|row| row.key == key) else {
                    return;
                };
                let to = match action {
                    RowAction::MoveUp => pos.saturating_sub(1),
                    _ => (pos + 1).min(cfg.rows.len().saturating_sub(1)),
                };
                if to != pos {
                    let row = cfg.rows.remove(pos);
                    cfg.rows.insert(to, row);
                }
            }
            RowAction::Remove => {
                if let Some(cfg) = self.session.values_windows.get_mut(window) {
                    cfg.rows.retain(|row| row.key != key);
                }
                self.session.prune_signal(&key);
            }
        }
    }

    fn add_message_signals(
        &mut self,
        kind: &str,
        bus: u8,
        id: u32,
        extended: bool,
        frame: Option<&str>,
        target: &str,
    ) {
        let catalog = model::build_catalog(&self.session);
        let mut added = 0usize;
        let Some(channel) = catalog
            .channels
            .iter()
            .find(|channel| channel.kind == kind && channel.index == bus)
        else {
            self.session.fail("该总线没有信号目录");
            return;
        };
        let message = channel.messages.iter().find(|message| {
            if kind == "can" {
                message.addr == crate::native::model::hex_addr(id, extended)
            } else if kind == "eth" {
                frame.is_some_and(|name| message.name == name)
            } else {
                id == message
                    .addr
                    .strip_prefix("时隙 ")
                    .and_then(|slot| slot.parse::<u32>().ok())
                    .unwrap_or(u32::MAX)
            }
        });
        let Some(message) = message else {
            self.session.fail("此帧没有可解码信号");
            return;
        };
        for signal in &message.signals {
            match target {
                "values" => {
                    if self.session.values_windows.is_empty() {
                        self.session.new_values_window();
                    }
                    let before = self.session.values_windows[0].rows.len();
                    self.session.set_win_signal(
                        crate::workspace::PopupTarget::Values(0),
                        signal.key.clone(),
                        true,
                    );
                    if self.session.values_windows[0].rows.len() > before {
                        added += 1;
                    }
                }
                "graphic" => {
                    if self.session.graphics.is_empty() {
                        self.session.new_graphics_window();
                    }
                    let before = self.session.graphics[0].signals.len();
                    self.session.set_win_signal(
                        crate::workspace::PopupTarget::Graphics(0),
                        signal.key.clone(),
                        true,
                    );
                    if self.session.graphics[0].signals.len() > before {
                        added += 1;
                    }
                }
                "state" => {
                    if self.session.state_trackers.is_empty() {
                        self.session.new_state_window();
                    }
                    let before = self.session.state_trackers[0].signals.len();
                    self.session.set_win_signal(
                        crate::workspace::PopupTarget::State(0),
                        signal.key.clone(),
                        true,
                    );
                    if self.session.state_trackers[0].signals.len() > before {
                        added += 1;
                    }
                }
                _ => {}
            }
        }
        let target_label = match target {
            "values" => "数值",
            "graphic" => "信号曲线",
            "state" => "状态",
            _ => target,
        };
        if added == 0 {
            self.session.fail(format!("信号已在{target_label}中"));
        } else {
            self.session.status = format!("已将 {added} 个信号添加到{target_label}");
        }
    }

    // -----------------------------------------------------------------------
    // Signal picker
    // -----------------------------------------------------------------------

    pub(super) fn panel_widget_sources_by_id(&self, widget_id: &str) -> Vec<String> {
        self.ui
            .panel_book
            .active()
            .and_then(|page| {
                page.widgets.iter().find(|widget| {
                    widget.get("id").and_then(|value| value.as_str()) == Some(widget_id)
                })
            })
            .map(super::panel::widget_sources)
            .unwrap_or_default()
    }

    pub(super) fn open_picker(&mut self, target: PickTarget) {
        let mut entries = if matches!(target, PickTarget::PanelSysvar(_)) {
            build_sysvar_picker_entries(&self.session)
        } else {
            let catalog = model::build_catalog(&self.session);
            build_picker_entries(&catalog)
        };
        if matches!(
            target,
            PickTarget::PanelSource(_) | PickTarget::PanelSources(_)
        ) {
            entries.extend(build_sysvar_picker_entries(&self.session));
        }
        if matches!(target, PickTarget::PanelSource(_)) {
            entries.insert(0, clear_picker_entry());
        }
        let excluded = match &target {
            PickTarget::Graphic { window } => self
                .session
                .graphics
                .get(*window)
                .map(|cfg| cfg.signals.iter().map(|signal| signal.key.text()).collect())
                .unwrap_or_default(),
            PickTarget::PanelSources(id) => {
                self.panel_widget_sources_by_id(id).into_iter().collect()
            }
            _ => std::collections::HashSet::new(),
        };
        let mut picker = Picker {
            target,
            entries,
            input: TextInputState::new(),
            right_input: TextInputState::new(),
            filtered: Vec::new(),
            selected: 0,
            scroll: canvat::ScrollState::new(),
            focus: PickerFocus::Left,
            excluded,
            right_scroll: canvat::ScrollState::new(),
            right_selected: None,
            right_press: None,
            right_drag: None,
            completion: None,
            completion_popup: CompletionPopupState::new(),
            completion_anchor: Rect::new(0, 0, 0, 0),
            completion_bounds: Rect::new(0, 0, 0, 0),
            completion_layout: None,
            layout: None,
        };
        picker.refilter();
        picker.set_focus(PickerFocus::Left);
        self.ui.picker = Some(picker);
        self.ui.active_input = None;
        self.ui.close_menu();
    }

    pub(super) fn picker_add(&mut self, index: usize) {
        let Some(picker) = self.ui.picker.as_mut() else {
            return;
        };
        let Some(entry) = picker.entries.get(index).cloned() else {
            return;
        };
        let key = entry.signal.key.clone();
        let target = picker.target.clone();
        if matches!(
            target,
            PickTarget::PanelSource(_) | PickTarget::PanelSysvar(_)
        ) {
            let value = if entry.clear {
                String::new()
            } else if let Some(sysvar) = entry.sysvar {
                format!("sysvar:{sysvar}")
            } else {
                entry.signal.key.text()
            };
            match &target {
                PickTarget::PanelSource(id) => {
                    self.set_panel_widget_source(id, &value);
                }
                PickTarget::PanelSysvar(id) => {
                    let plain = value.strip_prefix("sysvar:").unwrap_or(&value).to_string();
                    self.set_panel_widget_sysvar(id, &plain);
                }
                _ => {}
            }
            self.ui.picker = None;
            return;
        }
        let added = match &target {
            PickTarget::Values(idx) => {
                let before = self
                    .session
                    .values_windows
                    .get(*idx)
                    .map_or(0, |w| w.rows.len());
                self.session.set_win_signal(
                    crate::workspace::PopupTarget::Values(*idx),
                    key.clone(),
                    true,
                );
                self.session
                    .values_windows
                    .get(*idx)
                    .map_or(0, |w| w.rows.len())
                    > before
            }
            PickTarget::Graphic { window } => {
                let before = self
                    .session
                    .graphics
                    .get(*window)
                    .map_or(0, |w| w.signals.len());
                self.session.set_win_signal(
                    crate::workspace::PopupTarget::Graphics(*window),
                    key.clone(),
                    true,
                );
                self.session
                    .graphics
                    .get(*window)
                    .map_or(0, |w| w.signals.len())
                    > before
            }
            PickTarget::State(idx) => {
                let before = self
                    .session
                    .state_trackers
                    .get(*idx)
                    .map_or(0, |w| w.signals.len());
                self.session.set_win_signal(
                    crate::workspace::PopupTarget::State(*idx),
                    key.clone(),
                    true,
                );
                self.session
                    .state_trackers
                    .get(*idx)
                    .map_or(0, |w| w.signals.len())
                    > before
            }
            PickTarget::PanelSource(_)
            | PickTarget::PanelSources(_)
            | PickTarget::PanelSysvar(_) => false,
        };
        if added {
            self.session.status = format!("已添加 {}", entry.signal.name);
        } else {
            self.session.status = format!("{} 已存在", entry.signal.name);
        }
    }

    fn transfer_right_sources(&self) -> Vec<String> {
        let Some(picker) = self.ui.picker.as_ref() else {
            return Vec::new();
        };
        match &picker.target {
            PickTarget::Graphic { window } => self
                .session
                .graphics
                .get(*window)
                .map(|cfg| cfg.signals.iter().map(|signal| signal.key.text()).collect())
                .unwrap_or_default(),
            PickTarget::PanelSources(id) => self.panel_widget_sources_by_id(id),
            _ => Vec::new(),
        }
    }

    fn transfer_right_filtered(&self) -> Vec<String> {
        let Some(picker) = self.ui.picker.as_ref() else {
            return Vec::new();
        };
        picker.right_filtered_sources(&self.transfer_right_sources())
    }

    fn sync_transfer_picker(&mut self) {
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        let sources = match &target {
            PickTarget::Graphic { window } => self
                .session
                .graphics
                .get(*window)
                .map(|cfg| {
                    cfg.signals
                        .iter()
                        .map(|signal| signal.key.text())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            PickTarget::PanelSources(id) => self.panel_widget_sources_by_id(id),
            _ => return,
        };
        if let Some(picker) = self.ui.picker.as_mut() {
            picker.excluded = sources.iter().cloned().collect();
            if picker
                .right_selected
                .as_ref()
                .is_some_and(|selected| !sources.contains(selected))
            {
                picker.right_selected = None;
            }
            picker.refilter_keep();
        }
    }

    fn transfer_add_source_right(&mut self, source: String) {
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        match target {
            PickTarget::Graphic { window } => {
                let key = self
                    .session
                    .graphics
                    .get(window)
                    .and_then(|cfg| {
                        cfg.signals
                            .iter()
                            .find(|signal| signal.key.text() == source)
                            .map(|signal| signal.key.clone())
                    })
                    .or_else(|| {
                        self.ui.picker.as_ref().and_then(|picker| {
                            picker
                                .entries
                                .iter()
                                .find(|entry| picker_entry_source(entry) == source)
                                .map(|entry| entry.signal.key.clone())
                        })
                    });
                if let Some(key) = key {
                    self.session.set_graphic_signal_plot(window, key, true);
                }
            }
            PickTarget::PanelSources(id) => {
                let mut sources = self.panel_widget_sources_by_id(&id);
                if !sources.contains(&source) {
                    sources.push(source);
                }
                self.set_panel_widget_sources(&id, &sources);
            }
            _ => {}
        }
        self.sync_transfer_picker();
    }

    fn transfer_remove_source_left(&mut self, source: &str) {
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        match target {
            PickTarget::Graphic { window } => {
                let key = self
                    .session
                    .graphics
                    .get(window)
                    .and_then(|cfg| {
                        cfg.signals
                            .iter()
                            .find(|signal| signal.key.text() == source)
                            .map(|signal| signal.key.clone())
                    })
                    .or_else(|| {
                        self.ui.picker.as_ref().and_then(|picker| {
                            picker
                                .entries
                                .iter()
                                .find(|entry| picker_entry_source(entry) == source)
                                .map(|entry| entry.signal.key.clone())
                        })
                    });
                if let Some(key) = key {
                    self.session.remove_graphic_signal(window, &key);
                }
            }
            PickTarget::PanelSources(id) => {
                let mut sources = self.panel_widget_sources_by_id(&id);
                sources.retain(|candidate| candidate != source);
                self.set_panel_widget_sources(&id, &sources);
            }
            _ => {}
        }
        self.sync_transfer_picker();
    }

    fn transfer_move_selected_right(&mut self) {
        let entry_index = self
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.filtered.get(picker.selected).copied());
        let Some(entry_index) = entry_index else {
            return;
        };
        let source = self
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.entries.get(entry_index))
            .map(picker_entry_source);
        if let Some(source) = source {
            self.transfer_add_source_right(source);
        }
    }

    fn transfer_move_selected_left(&mut self) {
        let source = self
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.right_selected.clone());
        if let Some(source) = source {
            if let Some(picker) = self.ui.picker.as_mut() {
                picker.right_press = None;
                picker.right_drag = None;
            }
            self.transfer_remove_source_left(&source);
        }
    }

    fn transfer_all_right(&mut self) {
        let sources: Vec<String> = self
            .ui
            .picker
            .as_ref()
            .map(|picker| {
                picker
                    .filtered
                    .iter()
                    .filter_map(|&entry_index| picker.entries.get(entry_index))
                    .map(picker_entry_source)
                    .collect()
            })
            .unwrap_or_default();
        if sources.is_empty() {
            return;
        }
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        match target {
            PickTarget::Graphic { window } => {
                for source in sources {
                    let key = self.ui.picker.as_ref().and_then(|picker| {
                        picker
                            .entries
                            .iter()
                            .find(|entry| picker_entry_source(entry) == source)
                            .map(|entry| entry.signal.key.clone())
                    });
                    if let Some(key) = key {
                        self.session.set_graphic_signal_plot(window, key, true);
                    }
                }
            }
            PickTarget::PanelSources(id) => {
                let mut current = self.panel_widget_sources_by_id(&id);
                for source in sources {
                    if !current.contains(&source) {
                        current.push(source);
                    }
                }
                self.set_panel_widget_sources(&id, &current);
            }
            _ => return,
        }
        self.sync_transfer_picker();
    }

    fn transfer_all_left(&mut self) {
        let sources = self.transfer_right_filtered();
        if sources.is_empty() {
            return;
        }
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        match target {
            PickTarget::Graphic { window } => {
                for source in sources {
                    let key = self.session.graphics.get(window).and_then(|cfg| {
                        cfg.signals
                            .iter()
                            .find(|signal| signal.key.text() == source)
                            .map(|signal| signal.key.clone())
                    });
                    if let Some(key) = key {
                        self.session.remove_graphic_signal(window, &key);
                    }
                }
            }
            PickTarget::PanelSources(id) => {
                let filtered = self.transfer_right_filtered();
                let mut current = self.panel_widget_sources_by_id(&id);
                current.retain(|source| !filtered.contains(source));
                self.set_panel_widget_sources(&id, &current);
            }
            _ => return,
        }
        if let Some(picker) = self.ui.picker.as_mut() {
            picker.right_press = None;
            picker.right_drag = None;
        }
        self.sync_transfer_picker();
    }

    fn transfer_reorder_selected(&mut self, delta: i32) {
        let right = self.transfer_right_filtered();
        let Some(selected) = self
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.right_selected.clone())
        else {
            return;
        };
        let Some(pos) = right.iter().position(|source| source == &selected) else {
            return;
        };
        let Some(target_pos) = pos.checked_add_signed(delta as isize) else {
            return;
        };
        if target_pos >= right.len() || target_pos == pos {
            return;
        }
        let target_source = right[target_pos].clone();
        self.transfer_reorder_sources(&selected, &target_source);
    }

    fn transfer_reorder_sources(&mut self, source: &str, target_source: &str) {
        if source == target_source {
            return;
        }
        let Some(target) = self.ui.picker.as_ref().map(|picker| picker.target.clone()) else {
            return;
        };
        match target {
            PickTarget::Graphic { window } => {
                let Some(cfg) = self.session.graphics.get(window) else {
                    return;
                };
                let from = cfg
                    .signals
                    .iter()
                    .position(|signal| signal.key.text() == source);
                let to = cfg
                    .signals
                    .iter()
                    .position(|signal| signal.key.text() == target_source);
                if let (Some(from), Some(to)) = (from, to) {
                    let key = cfg.signals[from].key.clone();
                    self.session.move_graphic_signal(window, &key, to);
                }
            }
            PickTarget::PanelSources(id) => {
                let mut sources = self.panel_widget_sources_by_id(&id);
                let from = sources.iter().position(|candidate| candidate == source);
                let to = sources
                    .iter()
                    .position(|candidate| candidate == target_source);
                if let (Some(from), Some(to)) = (from, to) {
                    let moved = sources.remove(from);
                    sources.insert(to.min(sources.len()), moved);
                    self.set_panel_widget_sources(&id, &sources);
                }
            }
            _ => return,
        }
        self.sync_transfer_picker();
    }

    fn transfer_toggle_plot(&mut self, source: &str) {
        let Some(PickTarget::Graphic { window }) =
            self.ui.picker.as_ref().map(|picker| picker.target.clone())
        else {
            return;
        };
        let flags = self.session.graphics.get(window).and_then(|cfg| {
            cfg.signals
                .iter()
                .find(|signal| signal.key.text() == source)
                .map(|signal| (signal.key.clone(), signal.plot))
        });
        if let Some((key, plot)) = flags {
            self.session.set_graphic_signal_plot(window, key, !plot);
        }
    }

    fn transfer_toggle_right_plot_column(&mut self) {
        let Some(PickTarget::Graphic { window }) =
            self.ui.picker.as_ref().map(|picker| picker.target.clone())
        else {
            return;
        };
        let right = self.transfer_right_filtered();
        if right.is_empty() {
            return;
        }
        let rows: Vec<_> = self
            .session
            .graphics
            .get(window)
            .map(|cfg| {
                right
                    .iter()
                    .filter_map(|source| {
                        cfg.signals
                            .iter()
                            .find(|signal| signal.key.text() == *source)
                            .map(|signal| (signal.key.clone(), signal.plot))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if rows.is_empty() {
            return;
        }
        let next = !rows.iter().all(|(_, plot)| *plot);
        for (key, _) in rows {
            self.session.set_graphic_signal_plot(window, key, next);
        }
    }

    fn transfer_navigate(&mut self, delta: i32) {
        let focus = self.ui.picker.as_ref().map(|picker| picker.focus);
        match focus {
            Some(PickerFocus::Left) => {
                if let Some(picker) = self.ui.picker.as_mut() {
                    picker.move_selected(delta);
                }
            }
            Some(PickerFocus::Right) => {
                let filtered = self.transfer_right_filtered();
                if filtered.is_empty() {
                    return;
                }
                let current = self.ui.picker.as_ref().and_then(|picker| {
                    picker
                        .right_selected
                        .as_ref()
                        .and_then(|selected| filtered.iter().position(|item| item == selected))
                });
                let next = match current {
                    Some(index) => index
                        .saturating_add_signed(delta as isize)
                        .min(filtered.len() - 1),
                    None if delta >= 0 => 0,
                    None => filtered.len() - 1,
                };
                let source = filtered[next].clone();
                if let Some(picker) = self.ui.picker.as_mut() {
                    picker.right_selected = Some(source);
                    picker.right_scroll.ensure_visible(next);
                }
            }
            None => {}
        }
    }

    fn transfer_enter(&mut self) {
        let focus = self
            .ui
            .picker
            .as_ref()
            .map(|picker| (picker.focus, picker.target.is_transfer()));
        match focus {
            Some((PickerFocus::Left, true)) => self.transfer_move_selected_right(),
            Some((PickerFocus::Right, true)) => self.transfer_move_selected_left(),
            _ => {}
        }
    }

    fn handle_transfer_picker_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let page = matches!(ev.key, Key::PageUp | Key::PageDown);
        let direction = match ev.key {
            Key::Up | Key::PageUp => -1,
            Key::Down | Key::PageDown => 1,
            _ => 0,
        };
        match ev.key {
            Key::Esc if !ev.ctrl && !ev.alt => {
                self.ui.picker = None;
            }
            Key::Enter if !ev.ctrl && !ev.alt => {
                self.transfer_enter();
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if !ev.ctrl && !ev.alt => {
                let amount = if page {
                    let viewport = self
                        .ui
                        .picker
                        .as_ref()
                        .map(|picker| {
                            if picker.focus == PickerFocus::Right {
                                picker.right_scroll.viewport()
                            } else {
                                picker.scroll.viewport()
                            }
                        })
                        .unwrap_or(1)
                        .max(1) as i32;
                    direction * viewport
                } else {
                    direction
                };
                self.transfer_navigate(amount);
            }
            Key::Tab if !ev.ctrl && !ev.alt && !ev.shift => {
                if let Some(picker) = self.ui.picker.as_mut() {
                    let next = if picker.focus == PickerFocus::Left {
                        PickerFocus::Right
                    } else {
                        PickerFocus::Left
                    };
                    picker.set_focus(next);
                }
            }
            _ => {
                let Some(picker) = self.ui.picker.as_mut() else {
                    return;
                };
                let focus = picker.focus;
                let input = picker.focused_input_mut();
                let before = input.text().to_string();
                let changed = input.handle_key(ev, ticks) && input.text() != before;
                if changed {
                    if focus == PickerFocus::Left {
                        picker.refilter();
                    } else {
                        picker.right_scroll.scroll_to(0);
                    }
                }
            }
        }
    }

    fn handle_transfer_picker_mouse(
        &mut self,
        m: MouseEvent,
        layout: PickerLayout,
        transfer: TransferPickerLayout,
    ) {
        let left_down = matches!(m.kind, MouseKind::Down(MouseButton::Left));
        let left_lane = Rect::new(
            transfer.left_list.right().saturating_sub(1),
            transfer.left_list.y,
            1,
            transfer.left_list.h,
        );
        let right_lane = Rect::new(
            transfer.right_list.right().saturating_sub(1),
            transfer.right_list.y,
            1,
            transfer.right_list.h,
        );
        if let Some(picker) = self.ui.picker.as_mut() {
            if picker.scroll.is_dragging() {
                picker.scroll.handle_scrollbar_mouse(left_lane, m);
                return;
            }
            if picker.right_scroll.is_dragging() {
                picker.right_scroll.handle_scrollbar_mouse(right_lane, m);
                return;
            }
            if matches!(m.kind, MouseKind::Move) {
                picker.scroll.handle_scrollbar_mouse(left_lane, m);
                picker.right_scroll.handle_scrollbar_mouse(right_lane, m);
            }
        }
        if left_down && transfer.left_filter.contains(m.x, m.y) {
            let ticks = self.ui.ticks;
            if let Some(picker) = self.ui.picker.as_mut() {
                picker.set_focus(PickerFocus::Left);
                let _ = picker.input.handle_mouse(transfer.left_filter, m, ticks);
            }
            return;
        }
        if left_down && transfer.right_filter.contains(m.x, m.y) {
            let ticks = self.ui.ticks;
            if let Some(picker) = self.ui.picker.as_mut() {
                picker.set_focus(PickerFocus::Right);
                let _ = picker
                    .right_input
                    .handle_mouse(transfer.right_filter, m, ticks);
            }
            return;
        }
        if left_down {
            if transfer.move_right.contains(m.x, m.y) {
                self.transfer_move_selected_right();
                return;
            }
            if transfer.move_left.contains(m.x, m.y) {
                self.transfer_move_selected_left();
                return;
            }
            if transfer.all_right.contains(m.x, m.y) {
                self.transfer_all_right();
                return;
            }
            if transfer.all_left.contains(m.x, m.y) {
                self.transfer_all_left();
                return;
            }
            if transfer.move_up.contains(m.x, m.y) {
                self.transfer_reorder_selected(-1);
                return;
            }
            if transfer.move_down.contains(m.x, m.y) {
                self.transfer_reorder_selected(1);
                return;
            }
            if m.y == transfer.right_list.y.saturating_sub(1) {
                let plot_hit = transfer
                    .plot_column
                    .is_some_and(|column| Rect::new(column.x, m.y, column.w, 1).contains(m.x, m.y));
                if plot_hit {
                    self.transfer_toggle_right_plot_column();
                    return;
                }
            }
        }
        if transfer.left_list.contains(m.x, m.y) {
            let mut transfer_selected = false;
            if let Some(picker) = self.ui.picker.as_mut() {
                if left_down {
                    picker.set_focus(PickerFocus::Left);
                }
                let activated = picker.handle_mouse(transfer.left_list, m);
                if left_down && m.clicks >= 2 && activated.is_some() {
                    transfer_selected = true;
                }
            }
            if transfer_selected {
                self.transfer_move_selected_right();
            }
            return;
        }
        if transfer.right_list.contains(m.x, m.y) {
            if !matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
                && right_lane.contains(m.x, m.y)
                && let Some(picker) = self.ui.picker.as_mut()
                && picker.right_scroll.can_scroll()
            {
                picker.right_scroll.handle_scrollbar_mouse(right_lane, m);
                return;
            }
            match m.kind {
                MouseKind::ScrollUp | MouseKind::ScrollDown => {
                    let delta = if matches!(m.kind, MouseKind::ScrollUp) {
                        -canvat::ScrollState::WHEEL_STEP
                    } else {
                        canvat::ScrollState::WHEEL_STEP
                    };
                    if let Some(picker) = self.ui.picker.as_mut() {
                        picker.right_scroll.scroll_by(delta);
                    }
                    return;
                }
                MouseKind::Move => {
                    let row = (m.y - transfer.right_list.y) as usize;
                    let filtered = self.transfer_right_filtered();
                    let source = self.ui.picker.as_ref().and_then(|picker| {
                        let pos = picker.right_scroll.offset() + row;
                        (row < transfer.right_list.h as usize)
                            .then(|| filtered.get(pos).cloned())
                            .flatten()
                    });
                    if let Some(source) = source
                        && let Some(picker) = self.ui.picker.as_mut()
                        && picker.right_press.is_none()
                    {
                        picker.right_selected = Some(source);
                    }
                    return;
                }
                MouseKind::Down(MouseButton::Left) => {
                    let row = (m.y - transfer.right_list.y) as usize;
                    let filtered = self.transfer_right_filtered();
                    let source = self.ui.picker.as_ref().and_then(|picker| {
                        let pos = picker.right_scroll.offset() + row;
                        (row < transfer.right_list.h as usize)
                            .then(|| filtered.get(pos).cloned())
                            .flatten()
                    });
                    let Some(source) = source else {
                        return;
                    };
                    if let Some(picker) = self.ui.picker.as_mut() {
                        picker.set_focus(PickerFocus::Right);
                        picker.right_selected = Some(source.clone());
                        picker.right_press = Some((source.clone(), m.y));
                        picker.right_drag = None;
                    }
                    if let Some(column) = transfer.plot_column
                        && column.contains(m.x, m.y)
                    {
                        self.transfer_toggle_plot(&source);
                        if let Some(picker) = self.ui.picker.as_mut() {
                            picker.right_press = None;
                        }
                        return;
                    }
                    if m.clicks >= 2 {
                        if let Some(picker) = self.ui.picker.as_mut() {
                            picker.right_press = None;
                            picker.right_drag = None;
                        }
                        self.transfer_remove_source_left(&source);
                    }
                    return;
                }
                _ => {}
            }
        }
        if matches!(m.kind, MouseKind::Drag(MouseButton::Left)) {
            let press = self
                .ui
                .picker
                .as_ref()
                .and_then(|picker| picker.right_press.clone());
            if let Some((source, _)) = press {
                let filtered = self.transfer_right_filtered();
                if filtered.contains(&source) && !filtered.is_empty() {
                    let row = m.y.saturating_sub(transfer.right_list.y) as usize;
                    let row = row.min(transfer.right_list.h.saturating_sub(1) as usize);
                    let offset = self
                        .ui
                        .picker
                        .as_ref()
                        .map(|picker| picker.right_scroll.offset())
                        .unwrap_or(0);
                    let pos = (offset + row).min(filtered.len() - 1);
                    let target = filtered[pos].clone();
                    if let Some(picker) = self.ui.picker.as_mut() {
                        picker.right_drag = Some(source.clone());
                        picker.right_selected = Some(source.clone());
                    }
                    if target != source {
                        self.transfer_reorder_sources(&source, &target);
                    }
                }
                return;
            }
        }
        if matches!(m.kind, MouseKind::Up(MouseButton::Left)) {
            let had_press =
                self.ui.picker.as_ref().is_some_and(|picker| {
                    picker.right_press.is_some() || picker.right_drag.is_some()
                });
            if had_press {
                if let Some(picker) = self.ui.picker.as_mut() {
                    picker.right_press = None;
                    picker.right_drag = None;
                }
                return;
            }
        }
        if left_down && (layout.close.contains(m.x, m.y) || !layout.rect.contains(m.x, m.y)) {
            self.ui.picker = None;
        }
    }

    // -----------------------------------------------------------------------
    // Panel actions
    // -----------------------------------------------------------------------

    fn panel_action(&mut self, key: PanelKey, action: PanelAction) {
        let window_idx = instance_index(&self.session, key.kind, key.id);
        match action {
            PanelAction::ClearTrace => {
                self.session.send(crate::bus::BusCommand::ClearTrace);
                self.ui.trace_cache.remove(&key);
            }
            PanelAction::ExpandMessages => {
                self.session.set_all_messages_expanded(true);
            }
            PanelAction::CollapseMessages => {
                self.session.clear_message_expanded();
            }
            PanelAction::ClearMessages => {
                self.session.clear_messages();
            }
            PanelAction::ValuesAdd => {
                if let Some(idx) = window_idx {
                    self.open_picker(PickTarget::Values(idx));
                }
            }
            PanelAction::ValuesColumnsMenu => {
                let cols = window_idx
                    .and_then(|idx| self.session.values_windows.get(idx))
                    .map(|window| window.columns)
                    .unwrap_or(1);
                self.open_dropdown(vec![
                    (
                        "1 列".to_string(),
                        cols < 2,
                        MenuAction::Panel {
                            key,
                            action: PanelAction::ValuesSetColumns(1),
                        },
                    ),
                    (
                        "2 列".to_string(),
                        cols >= 2,
                        MenuAction::Panel {
                            key,
                            action: PanelAction::ValuesSetColumns(2),
                        },
                    ),
                ]);
            }
            PanelAction::ValuesSetColumns(columns) => {
                if let Some(idx) = window_idx {
                    self.session.set_values_columns(idx, columns);
                }
            }
            PanelAction::ValuesClear => {
                if let Some(idx) = window_idx {
                    let keys: Vec<_> = self.session.values_windows[idx]
                        .rows
                        .iter()
                        .map(|row| row.key.clone())
                        .collect();
                    self.session.values_windows[idx].rows.clear();
                    for key in keys {
                        self.session.prune_signal(&key);
                    }
                }
            }
            PanelAction::StateAdd => {
                if let Some(idx) = window_idx {
                    self.open_picker(PickTarget::State(idx));
                }
            }
            PanelAction::StateWindowMenu => {
                let current = window_idx
                    .and_then(|idx| self.session.state_trackers.get(idx))
                    .map(|cfg| cfg.time_window_s)
                    .unwrap_or(20.0);
                let options: [(f64, &str); 5] = [
                    (5.0, "5 s"),
                    (20.0, "20 s"),
                    (60.0, "1 min"),
                    (300.0, "5 min"),
                    (1800.0, "30 min"),
                ];
                self.open_dropdown(
                    options
                        .into_iter()
                        .map(|(seconds, label)| {
                            (
                                label.to_string(),
                                (current - seconds).abs() < 0.5,
                                MenuAction::Panel {
                                    key,
                                    action: PanelAction::StateSetWindow(seconds),
                                },
                            )
                        })
                        .collect(),
                );
            }
            PanelAction::StateSetWindow(seconds) => {
                if let Some(idx) = window_idx {
                    self.session.state_trackers[idx].time_window_s = seconds;
                }
            }
            PanelAction::StateClear => {
                if let Some(idx) = window_idx {
                    let keys: Vec<_> = self.session.state_trackers[idx]
                        .signals
                        .iter()
                        .map(|signal| signal.key.clone())
                        .collect();
                    self.session.state_trackers[idx].signals.clear();
                    for key in keys {
                        self.session.prune_signal(&key);
                    }
                }
            }
            PanelAction::GraphicAdd => {
                if let Some(idx) = window_idx {
                    self.open_picker(PickTarget::Graphic { window: idx });
                }
            }
            PanelAction::GraphicStackMenu => {
                let stacked = window_idx
                    .and_then(|idx| self.session.graphics.get(idx))
                    .is_some_and(|cfg| cfg.stacked);
                self.open_dropdown(vec![
                    (
                        "叠加".to_string(),
                        !stacked,
                        MenuAction::Panel {
                            key,
                            action: PanelAction::GraphicSetStack(false),
                        },
                    ),
                    (
                        "堆叠".to_string(),
                        stacked,
                        MenuAction::Panel {
                            key,
                            action: PanelAction::GraphicSetStack(true),
                        },
                    ),
                ]);
            }
            PanelAction::GraphicSetStack(stacked) => {
                if let Some(idx) = window_idx {
                    self.session.graphics[idx].stacked = stacked;
                }
            }
            PanelAction::GraphicAddCursor => {
                if let Some(idx) = window_idx {
                    let id = self.session.graphics[idx].id;
                    let window_s = super::chart::nearest_chart_window(
                        self.session.graphics[idx].time_window_s,
                    );
                    let end_s = self.ui.chart_views.get(&id).and_then(|view| view.end_s);
                    let (from_us, to_us) =
                        super::chart::graphic_window_us(self.session.plot_now_s(), end_s, window_s);
                    let t_us = from_us + (to_us - from_us) / 2;
                    self.add_chart_cursor(id, t_us);
                }
            }
            PanelAction::GraphicFit => {
                if let Some(idx) = window_idx {
                    self.fit_chart_window(idx);
                }
            }
            PanelAction::GraphicToggleLive => {
                if let Some(idx) = window_idx {
                    let id = self.session.graphics[idx].id;
                    let current_end = model::chart_data_bounds(&self.session, idx)
                        .map(|(_, last)| last as f64 / 1e6)
                        .unwrap_or_else(|| self.session.plot_now_s());
                    let view = self.ui.chart_views.entry(id).or_default();
                    view.end_s = if view.end_s.is_some() {
                        None
                    } else {
                        Some(current_end)
                    };
                }
            }
            PanelAction::GraphicExportPng => {}
            PanelAction::GraphicToggleMax => {
                let slot = self.ui.dock.visible_slot_ids().into_iter().find(|id| {
                    self.ui.dock.slot(*id).is_some_and(|entry| {
                        entry
                            .panel
                            .is_some_and(|pref| panel_key(&self.session, pref) == key)
                    })
                });
                if let Some(slot) = slot {
                    self.ui.maximized_slot = if self.ui.maximized_slot == Some(slot) {
                        None
                    } else {
                        Some(slot)
                    };
                }
            }
            PanelAction::GraphicExportRangeCsv => {}
            PanelAction::SpecRulesToggle => {
                self.toggle_spec_rules_editor();
            }
            PanelAction::SpecRulesFocus(index) => {
                if let Some(editor) = self.ui.spec_rules.as_mut() {
                    editor.focus = index.min(1);
                    editor.editing = true;
                    editor.error.clear();
                }
                self.ui.active_input = None;
                self.position_started_text_input();
            }
            PanelAction::SpecRulesApply => {
                self.apply_spec_rules();
            }
            PanelAction::SpecRulesCancel => {
                self.ui.spec_rules = None;
            }
            PanelAction::SpecClear => {
                self.session.send(crate::bus::BusCommand::ClearSpec);
            }
            PanelAction::RecorderToggle => {
                if key.kind == PanelKind::Recorder
                    && self
                        .session
                        .snap
                        .recorders
                        .iter()
                        .any(|recorder| recorder.id == key.id && recorder.enabled)
                {
                    self.session
                        .send(crate::bus::BusCommand::ToggleRecorder { id: key.id });
                }
            }
            PanelAction::RecorderEnable(enabled) => {
                if key.kind == PanelKind::Recorder {
                    self.session
                        .send(crate::bus::BusCommand::SetRecorderEnabled {
                            id: key.id,
                            enabled,
                        });
                }
            }
            PanelAction::Calibration(action) => {
                self.execute_calibration_action(action);
            }
        }
    }

    pub(super) fn open_filter_modal(&mut self, key: PanelKey) {
        let Some(scope) = panel_scope(key.kind) else {
            return;
        };
        let draft = self.ui.panel_filters.get(&key).cloned().unwrap_or_default();
        let mut modal = FilterModal::new(key, scope, draft);
        let pruned = modal.draft.prune();
        if let Some(entry) = self
            .ui
            .filter_library
            .iter()
            .find(|entry| entry.scope == scope && entry.filter.prune() == pruned)
        {
            modal.library_selected = Some(entry.id.clone());
            modal.save_name.set_text(entry.name.clone());
        }
        self.ui.modal = Some(Modal::Filter(Box::new(modal)));
        self.ui.active_input = None;
        self.ui.close_menu();
    }

    fn execute_filter_action(&mut self, action: FilterAction) {
        let Some(Modal::Filter(boxed)) = self.ui.modal.take() else {
            return;
        };
        let mut modal = *boxed;
        let mut keep = true;
        match action {
            FilterAction::Close => keep = false,
            FilterAction::Apply => {
                let pruned = modal.apply_draft();
                let count = pruned.rule_count();
                if count == 0 {
                    self.ui.panel_filters.remove(&modal.key);
                    self.session.status = "已清除高级过滤器".to_string();
                } else {
                    self.ui.panel_filters.insert(modal.key, pruned);
                    self.session.status = format!("已应用高级过滤器 · {count} 个条件");
                }
                self.ui.trace_cache.remove(&modal.key);
                keep = false;
            }
            FilterAction::Clear => {
                modal.draft = FilterGroup::new();
                modal.value_input = None;
                modal.error.clear();
            }
            FilterAction::AddRule(path) => modal.add_rule(&path),
            FilterAction::AddGroup(path) => modal.add_group(&path),
            FilterAction::Remove(path) => modal.remove(&path),
            FilterAction::ToggleNegate(path) => modal.toggle_negate(&path),
            FilterAction::LogicMenu(path) => {
                let current = match &path[..] {
                    [] => modal.draft.op,
                    group => match super::filter::node_at(&modal.draft, group) {
                        Some(crate::native::filter::FilterNode::Group { op, .. }) => *op,
                        _ => FilterLogic::And,
                    },
                };
                self.open_dropdown(
                    [FilterLogic::And, FilterLogic::Or]
                        .into_iter()
                        .map(|logic| {
                            (
                                super::filter::logic_label(logic).to_string(),
                                logic == current,
                                MenuAction::FilterCmd(FilterAction::SetLogic(path.clone(), logic)),
                            )
                        })
                        .collect(),
                );
            }
            FilterAction::SetLogic(path, logic) => modal.set_logic(&path, logic),
            FilterAction::FieldMenu(path) => {
                let current = match super::filter::node_at(&modal.draft, &path) {
                    Some(crate::native::filter::FilterNode::Rule { field, .. }) => field.clone(),
                    _ => modal
                        .scope
                        .fields()
                        .first()
                        .map(|spec| spec.key.to_string())
                        .unwrap_or_default(),
                };
                self.open_dropdown(
                    modal
                        .scope
                        .fields()
                        .iter()
                        .map(|spec| {
                            (
                                super::filter::field_label(modal.scope, spec.key).to_string(),
                                spec.key == current,
                                MenuAction::FilterCmd(FilterAction::SetField(
                                    path.clone(),
                                    spec.key.to_string(),
                                )),
                            )
                        })
                        .collect(),
                );
            }
            FilterAction::SetField(path, key) => modal.set_field(&path, &key),
            FilterAction::OpMenu(path) => {
                let fields = modal.scope.fields();
                let (current, numeric) = match super::filter::node_at(&modal.draft, &path) {
                    Some(crate::native::filter::FilterNode::Rule { field, op, .. }) => {
                        let numeric = fields
                            .iter()
                            .find(|spec| spec.key == *field)
                            .is_some_and(|spec| spec.numeric);
                        (*op, numeric)
                    }
                    _ => (FilterOp::Contains, false),
                };
                self.open_dropdown(
                    ops_for(numeric)
                        .iter()
                        .map(|op| {
                            (
                                super::filter::op_label(*op).to_string(),
                                *op == current,
                                MenuAction::FilterCmd(FilterAction::SetOp(path.clone(), *op)),
                            )
                        })
                        .collect(),
                );
            }
            FilterAction::SetOp(path, op) => modal.set_op(&path, op),
            FilterAction::EditValue(path) => modal.start_value_input(&path),
            FilterAction::FocusSaveName => {
                modal.value_input = None;
                modal.save_name_active = true;
                modal.error.clear();
            }
            FilterAction::Save => {
                let pruned = modal.apply_draft();
                if !pruned.is_active() {
                    modal.error = "请先添加至少一个条件".to_string();
                } else if let Some(selected) = modal.library_selected.clone()
                    && let Some(entry) = self
                        .ui
                        .filter_library
                        .iter_mut()
                        .find(|entry| entry.id == selected && entry.scope == modal.scope)
                {
                    entry.filter = pruned;
                    modal.error.clear();
                    self.session.status = format!("已更新已保存过滤器：{}", entry.name);
                } else {
                    let name = modal
                        .save_name
                        .text()
                        .trim()
                        .chars()
                        .take(40)
                        .collect::<String>();
                    modal.save_name.set_text(name.clone());
                    if name.is_empty() {
                        modal.error = "请为此过滤器命名".to_string();
                    } else if self.ui.filter_library.iter().any(|entry| {
                        entry.scope == modal.scope && entry.name.eq_ignore_ascii_case(&name)
                    }) {
                        modal.error = "该名称已被使用".to_string();
                    } else {
                        let id = loop {
                            let candidate =
                                format!("flt-{}-{}", self.ui.ticks, self.ui.next_filter_id);
                            self.ui.next_filter_id = self.ui.next_filter_id.wrapping_add(1).max(1);
                            if !self
                                .ui
                                .filter_library
                                .iter()
                                .any(|entry| entry.id == candidate)
                            {
                                break candidate;
                            }
                        };
                        self.ui.filter_library.push(SavedFilter {
                            id: id.clone(),
                            name: name.clone(),
                            scope: modal.scope,
                            filter: pruned,
                        });
                        modal.library_selected = Some(id);
                        modal.error.clear();
                        self.session.status = format!("已保存过滤器 {name}");
                    }
                }
            }
            FilterAction::DeleteSaved => {
                if let Some(selected) = modal.library_selected.take() {
                    self.ui
                        .filter_library
                        .retain(|entry| entry.id != selected || entry.scope != modal.scope);
                    modal.error.clear();
                    self.session.status = "已删除已保存过滤器".to_string();
                }
            }
            FilterAction::SelectSaved(id) => {
                if let Some(entry) = self
                    .ui
                    .filter_library
                    .iter()
                    .find(|entry| entry.id == id && entry.scope == modal.scope)
                {
                    modal.draft = entry.filter.clone();
                    modal.library_selected = Some(id);
                    modal.value_input = None;
                    modal.error.clear();
                }
            }
        }
        if keep {
            self.ui.modal = Some(Modal::Filter(Box::new(modal)));
            self.position_started_text_input();
        }
        self.refresh_observation_plan();
    }

    fn handle_filter_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let mut close = false;
        let mut apply = false;
        let mut save = false;
        {
            let Some(Modal::Filter(modal)) = self.ui.modal.as_mut() else {
                return;
            };
            if modal.value_input.is_some() {
                match ev.key {
                    Key::Esc => close = true,
                    Key::Enter | Key::Tab => modal.commit_value_input(),
                    _ => {
                        let changed = modal
                            .value_input
                            .as_mut()
                            .is_some_and(|(_, input)| input.handle_key(ev, ticks));
                        if changed {
                            modal.value_input_changed();
                        }
                    }
                }
            } else if modal.save_name_active {
                match ev.key {
                    Key::Esc => close = true,
                    Key::Enter => {
                        modal.save_name_active = false;
                        save = true;
                    }
                    Key::Tab => modal.save_name_active = false,
                    _ => {
                        modal.save_name.handle_key(ev, ticks);
                    }
                }
            } else {
                match ev.key {
                    Key::Esc => close = true,
                    Key::Enter => apply = true,
                    _ => {}
                }
            }
        }
        if close {
            self.ui.modal = None;
        } else if save {
            self.execute_filter_action(FilterAction::Save);
        } else if apply {
            self.execute_filter_action(FilterAction::Apply);
        }
    }

    fn apply_reference_offset(&mut self) -> bool {
        let parsed = match &self.ui.modal {
            Some(Modal::ReferenceOffset { input, .. }) => input
                .text()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite()),
            _ => None,
        };
        let Some(value) = parsed else {
            if let Some(Modal::ReferenceOffset { error, .. }) = self.ui.modal.as_mut() {
                *error = "请输入有限的秒数偏移".to_string();
            }
            return false;
        };
        let Some(reference) = self.session.reference.as_mut() else {
            self.ui.modal = None;
            return false;
        };
        reference.offset_s = value;
        self.session.reference_rev = self.session.reference_rev.wrapping_add(1);
        self.session.status = format!("参考偏移 {value:+.3} s");
        self.ui.modal = None;
        true
    }

    fn open_reference_offset_modal(&mut self) {
        let Some(reference) = self.session.reference.as_ref() else {
            return;
        };
        let mut input = TextInputState::with_text(format!("{}", reference.offset_s));
        input.move_line_edge(1, true, false);
        self.ui.modal = Some(Modal::ReferenceOffset {
            input,
            error: String::new(),
        });
        self.ui.active_input = None;
        self.ui.close_menu();
    }

    /// Toggles the Spec panel's inline threshold editor. Tolerance and grace
    /// are project-level policy knobs on `App`, applied by the next
    /// measurement step and persisted with the project.
    pub(super) fn toggle_spec_rules_editor(&mut self) {
        if self.ui.spec_rules.is_some() {
            self.ui.spec_rules = None;
            return;
        }
        let mut tolerance = TextInputState::with_text(self.session.spec_tol_pct.to_string());
        tolerance.move_line_edge(1, true, false);
        let mut grace = TextInputState::with_text(self.session.spec_grace.to_string());
        grace.move_line_edge(1, true, false);
        self.ui.spec_rules = Some(SpecRulesEditor {
            tolerance,
            grace,
            focus: 0,
            editing: true,
            error: String::new(),
        });
        self.ui.active_input = None;
    }

    fn apply_spec_rules(&mut self) -> bool {
        let parsed = match &self.ui.spec_rules {
            Some(SpecRulesEditor {
                tolerance, grace, ..
            }) => parse_spec_rules(tolerance.text(), grace.text()),
            None => return false,
        };
        let (tol_pct, grace_cycles) = match parsed {
            Ok(values) => values,
            Err(error) => {
                if let Some(editor) = self.ui.spec_rules.as_mut() {
                    editor.error = error;
                }
                return false;
            }
        };
        self.session.spec_tol_pct = tol_pct;
        self.session.spec_grace = grace_cycles;
        self.session.status = format!("规格检查规则：容差 {tol_pct}% · 宽限 {grace_cycles} 个周期");
        self.ui.spec_rules = None;
        true
    }

    fn handle_spec_rules_key(&mut self, ev: KeyEvent) -> bool {
        let Some(editor) = self.ui.spec_rules.as_mut() else {
            return false;
        };
        if !editor.editing {
            return false;
        }
        match ev.key {
            Key::Esc => {
                self.ui.spec_rules = None;
            }
            Key::Enter => {
                self.apply_spec_rules();
            }
            Key::Tab => {
                editor.focus = 1 - editor.focus.min(1);
                editor.error.clear();
            }
            _ => {
                let input = if editor.focus == 0 {
                    &mut editor.tolerance
                } else {
                    &mut editor.grace
                };
                if input.handle_key(ev, self.ui.ticks) {
                    editor.error.clear();
                }
            }
        }
        true
    }

    fn execute_modal_action(&mut self, ctx: &mut Context, action: ModalAction) {
        match action {
            ModalAction::ReferenceOffsetApply => {
                self.apply_reference_offset();
            }
            ModalAction::ReferenceOffsetCancel => {
                self.ui.modal = None;
            }
            ModalAction::ReplayPlayToApply => {
                self.apply_replay_play_to();
            }
            ModalAction::ReplayPlayToCancel => {
                self.ui.modal = None;
            }
            ModalAction::Save => {
                let pending = match &self.ui.modal {
                    Some(Modal::Unsaved { pending, .. }) => pending.clone(),
                    _ => PendingAction::None,
                };
                if self.save_project(false, ctx) {
                    self.ui.modal = None;
                    self.run_pending(ctx, pending);
                }
            }
            ModalAction::Discard => {
                let pending = match &self.ui.modal {
                    Some(Modal::Unsaved { pending, .. }) => pending.clone(),
                    _ => PendingAction::None,
                };
                self.ui.modal = None;
                self.run_pending(ctx, pending);
            }
            ModalAction::Cancel => {
                self.ui.modal = None;
            }
        }
    }

    fn bus_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
            state.error = message.clone();
        }
        self.session.fail(message);
    }

    fn selected_bus_view(&self) -> Option<model::BusView> {
        let selected = match &self.ui.modal {
            Some(Modal::Buses(state)) => state.selected,
            _ => return None,
        };
        model::bus_views(&self.session).get(selected).cloned()
    }

    fn commit_bus_rename(&mut self) {
        let Some(Modal::Buses(state)) = self.ui.modal.as_mut() else {
            return;
        };
        let Some(input) = state.edit_name.take() else {
            return;
        };
        let name = input.text().trim().to_string();
        if name.is_empty() {
            state.error = "总线名称不能为空".to_string();
            return;
        }
        let selected = state.selected;
        state.error.clear();
        let Some(bus) = model::bus_views(&self.session).get(selected).cloned() else {
            return;
        };
        match bus.kind {
            "can" => {
                self.session.send(crate::bus::BusCommand::SetChannelConfig {
                    ch: bus.index,
                    name: Some(name),
                    dbc_path: None,
                    bitrate_kbps: None,
                    fd_data_kbps: None,
                    node_roles: None,
                });
            }
            "flexray" => {
                self.session.set_flexray_name(bus.index, &name);
                self.session.status = format!("FR{} 已重命名为 {name}", bus.index);
            }
            _ => {}
        }
    }

    fn bind_bus_description(
        &mut self,
        kind: &'static str,
        bus: u8,
        path: &str,
        cluster: Option<&str>,
    ) -> Result<(), String> {
        let lower = path.to_ascii_lowercase();
        match kind {
            "can" if lower.ends_with(".dbc") => {
                self.session.add_can_dbc(bus, path);
                Ok(())
            }
            "can" => {
                let Some(cluster) = cluster.filter(|cluster| !cluster.is_empty()) else {
                    return Err("请在此 ARXML 中选择 CAN 簇".to_string());
                };
                self.session
                    .load_can_arxml_on_bus(path, cluster, bus)
                    .map_err(|error| format!("CAN{}：{error}", bus + 1))
            }
            "flexray" => {
                let source = crate::channel::description_source(path, cluster);
                self.session
                    .add_fr_description(bus, source)
                    .map(|_| ())
                    .map_err(|error| format!("FR{bus}：{error}"))
            }
            "ethernet" => {
                let source = crate::channel::description_source(path, cluster);
                self.session
                    .add_eth_description(bus, source)
                    .map(|_| ())
                    .map_err(|error| format!("ETH{bus}：{error}"))
            }
            _ => Err("未知总线类型".to_string()),
        }
    }

    /// Bind one or more selected description files to the selected bus. Any
    /// multi-cluster ARXML pauses on the existing cluster picker and keeps the
    /// rest of the queue in `BusPending::remaining`.
    fn drain_bus_description_queue(
        &mut self,
        kind: &'static str,
        bus: u8,
        mut queue: std::collections::VecDeque<String>,
        mut errors: Vec<String>,
    ) {
        while let Some(path) = queue.pop_front() {
            let lower = path.to_ascii_lowercase();
            let is_fibex = !lower.ends_with(".dbc")
                && !lower.ends_with(".arxml")
                && crate::channel::is_fibex_file(&path);
            let result = if lower.ends_with(".dbc") {
                if kind != "can" {
                    Err("DBC 文件只能绑定到 CAN 总线".to_string())
                } else {
                    self.session.add_can_dbc(bus, &path);
                    Ok(())
                }
            } else if is_fibex {
                if kind == "can" {
                    Err("FIBEX 可绑定到 FlexRay 或 Ethernet 总线，不能绑定到 CAN".to_string())
                } else {
                    self.bind_bus_description(kind, bus, &path, None)
                }
            } else {
                // ARXML (or .xml): scan clusters for the bus kind.
                self.session.scan_arxml(&path);
                let scan = self.session.arxml_scan.clone();
                let mut clusters: Vec<String> = scan
                    .filter(|scan| scan.path == path)
                    .map(|scan| {
                        scan.clusters
                            .into_iter()
                            .filter(|(cluster_kind, _)| cluster_kind == kind)
                            .map(|(_, name)| name)
                            .collect()
                    })
                    .unwrap_or_default();
                clusters.dedup();
                if clusters.is_empty() {
                    Err(format!(
                        "{}：此 ARXML 中未找到 {} 簇",
                        short_name(&path),
                        bus_kind_label(kind)
                    ))
                } else if clusters.len() == 1 {
                    let cluster = clusters.remove(0);
                    self.bind_bus_description(kind, bus, &path, Some(&cluster))
                } else {
                    if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                        state.pending = Some(BusPending {
                            kind,
                            bus,
                            path,
                            clusters,
                            error: String::new(),
                            remaining: queue.drain(..).collect(),
                            prior_errors: errors,
                        });
                        state.error.clear();
                    }
                    return;
                }
            };
            if let Err(error) = result {
                errors.push(error);
            }
        }
        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
            state.pending = None;
            if errors.is_empty() {
                state.error.clear();
            }
        }
        if !errors.is_empty() {
            let message = if errors.len() == 1 {
                errors.remove(0)
            } else {
                format!("{}（{} 个文件失败）", errors[0], errors.len())
            };
            self.bus_error(message);
        }
    }

    fn execute_bus_action(&mut self, action: BusHit) {
        if !matches!(action, BusHit::RenameStart | BusHit::Close)
            && matches!(&self.ui.modal, Some(Modal::Buses(state)) if state.edit_name.is_some())
        {
            self.commit_bus_rename();
        }
        match action {
            BusHit::AddCan => {
                if self.session.snap.measuring {
                    self.session.stop();
                }
                self.session.add_empty_channel();
                self.session.settle();
                self.session.status = format!(
                    "已添加 CAN{}；请绑定 DBC 或 ARXML 描述",
                    self.session.snap.channel_count
                );
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.selected = model::bus_views(&self.session).len().saturating_sub(1);
                    state.error.clear();
                    state.pending = None;
                }
            }
            BusHit::AddFr => {
                if self.session.snap.measuring {
                    self.session.stop();
                }
                match self.session.add_flexray_bus() {
                    Some(bus) => {
                        self.session.settle();
                        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                            state.selected = model::bus_views(&self.session)
                                .iter()
                                .position(|entry| entry.kind == "flexray" && entry.index == bus)
                                .unwrap_or(0);
                            state.error.clear();
                            state.pending = None;
                        }
                    }
                    None => self.bus_error("没有空闲的 FlexRay 总线"),
                }
            }
            BusHit::AddEth => {
                if self.session.snap.measuring {
                    self.session.stop();
                }
                match self.session.add_eth_bus() {
                    Some(bus) => {
                        self.session.settle();
                        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                            state.selected = model::bus_views(&self.session)
                                .iter()
                                .position(|entry| entry.kind == "ethernet" && entry.index == bus)
                                .unwrap_or(0);
                            state.error.clear();
                            state.pending = None;
                        }
                    }
                    None => self.bus_error("没有空闲的 Ethernet 总线"),
                }
            }
            BusHit::Select(index) => {
                let buses = model::bus_views(&self.session);
                let current = buses.get(index).cloned();
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.selected = index.min(buses.len().saturating_sub(1));
                    state.error.clear();
                    state.edit_name = None;
                    state.detail_scroll = canvat::ScrollState::new();
                    let pending_mismatch = match (state.pending.as_ref(), current.as_ref()) {
                        (Some(pending), Some(bus)) => {
                            pending.kind != bus.kind || pending.bus != bus.index
                        }
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if pending_mismatch {
                        state.pending = None;
                    }
                }
            }
            BusHit::RenameStart => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.edit_name = Some(TextInputState::with_text(bus.name));
                    state.error.clear();
                }
            }
            BusHit::BitrateMenu => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                let Some(can) = bus.can else {
                    return;
                };
                let choices = [10u32, 50, 100, 125, 250, 500, 800, 1000];
                self.open_dropdown(
                    choices
                        .into_iter()
                        .map(|rate| {
                            (
                                format!("{rate} kbit/s"),
                                rate == can.bitrate_kbps,
                                MenuAction::BusBitrate {
                                    ch: bus.index,
                                    kbps: rate,
                                },
                            )
                        })
                        .collect(),
                );
            }
            BusHit::FdRateMenu => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                let Some(can) = bus.can else {
                    return;
                };
                let choices = [0u32, 1000, 2000, 4000, 5000, 8000];
                self.open_dropdown(
                    choices
                        .into_iter()
                        .map(|rate| {
                            (
                                if rate == 0 {
                                    "关闭 (0 kbit/s)".to_string()
                                } else {
                                    format!("{rate} kbit/s")
                                },
                                rate == can.fd_data_kbps,
                                MenuAction::BusFdRate {
                                    ch: bus.index,
                                    kbps: rate,
                                },
                            )
                        })
                        .collect(),
                );
            }
            BusHit::HardwareMenu => {
                let choices = match &self.ui.modal {
                    Some(Modal::Buses(state)) => state
                        .hardware_choices
                        .iter()
                        .map(|choice| {
                            (
                                choice.label.clone(),
                                choice.selected,
                                MenuAction::BusCmd(choice.action.clone()),
                            )
                        })
                        .collect::<Vec<_>>(),
                    _ => return,
                };
                if choices.is_empty() {
                    return;
                }
                self.open_dropdown(choices);
            }
            BusHit::SetBitrate { ch, kbps } => {
                self.session.send(crate::bus::BusCommand::SetChannelConfig {
                    ch,
                    name: None,
                    dbc_path: None,
                    bitrate_kbps: Some(kbps),
                    fd_data_kbps: None,
                    node_roles: None,
                });
                self.session.status = format!("CAN{} 比特率 {kbps} kbit/s", ch + 1);
            }
            BusHit::SetFdRate { ch, kbps } => {
                self.session.send(crate::bus::BusCommand::SetChannelConfig {
                    ch,
                    name: None,
                    dbc_path: None,
                    bitrate_kbps: None,
                    fd_data_kbps: Some(kbps),
                    node_roles: None,
                });
                self.session.status = format!("CAN{} FD 数据段 {kbps} kbit/s", ch + 1);
            }
            BusHit::ToggleNode(node) => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                let Some(can) = bus.can else {
                    return;
                };
                let Some(node_view) = can.nodes.iter().find(|entry| entry.name == node) else {
                    return;
                };
                let role = if node_view.simulated {
                    crate::app::NodeRole::Absent
                } else {
                    crate::app::NodeRole::Simulated
                };
                self.session.set_node_role(bus.index, &node, role);
            }
            BusHit::AddDescription => {
                let Some(bus) = self.selected_bus_view() else {
                    self.bus_error("请先选择总线");
                    return;
                };
                let filters = match bus.kind {
                    "can" => vec![
                        (
                            "描述文件 (*.dbc *.arxml *.xml)".to_string(),
                            "*.dbc;*.arxml;*.xml".to_string(),
                        ),
                        ("DBC (*.dbc)".into(), "*.dbc".into()),
                        ("ARXML (*.arxml *.xml)".into(), "*.arxml;*.xml".into()),
                    ],
                    _ => vec![(
                        "ARXML / FIBEX (*.arxml *.xml)".into(),
                        "*.arxml;*.xml".into(),
                    )],
                };
                let filter_refs: Vec<(&str, &str)> = filters
                    .iter()
                    .map(|(name, pattern)| (name.as_str(), pattern.as_str()))
                    .collect();
                let paths = Self::pick_open_paths_owner(
                    self.ui.window_handle,
                    &format!("为 {} 绑定描述文件", bus.label),
                    filter_refs,
                );
                if paths.is_empty() {
                    return;
                }
                if self.session.snap.measuring {
                    self.session.stop();
                }
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.pending = None;
                    state.error.clear();
                }
                let queue = paths
                    .into_iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                self.drain_bus_description_queue(bus.kind, bus.index, queue, Vec::new());
            }
            BusHit::BindCluster(index) => {
                let pending = match &self.ui.modal {
                    Some(Modal::Buses(state)) => state.pending.clone(),
                    _ => None,
                };
                let Some(pending) = pending else {
                    return;
                };
                let Some(cluster) = pending.clusters.get(index).cloned() else {
                    return;
                };
                match self.bind_bus_description(
                    pending.kind,
                    pending.bus,
                    &pending.path,
                    Some(&cluster),
                ) {
                    Ok(()) => {
                        let remaining: std::collections::VecDeque<String> =
                            pending.remaining.clone().into();
                        let errors = pending.prior_errors.clone();
                        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                            state.pending = None;
                            state.error.clear();
                        }
                        if !remaining.is_empty() || !errors.is_empty() {
                            self.drain_bus_description_queue(
                                pending.kind,
                                pending.bus,
                                remaining,
                                errors,
                            );
                        }
                    }
                    Err(error) => {
                        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                            if let Some(pending) = state.pending.as_mut() {
                                pending.error = error.clone();
                            } else {
                                state.error = error.clone();
                            }
                        }
                        self.session.fail(error);
                    }
                }
            }
            BusHit::CancelPending => {
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.pending = None;
                    state.error.clear();
                }
            }
            BusHit::RemoveDescription {
                kind,
                path,
                cluster,
            } => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                if self.session.snap.measuring {
                    self.session.stop();
                }
                match bus.kind {
                    "can" if kind == "dbc" => self.session.remove_can_dbc(bus.index, &path),
                    "can" => self.session.remove_can_arxml(bus.index, &path, &cluster),
                    "flexray" => self
                        .session
                        .remove_fr_description(bus.index, &path, &cluster),
                    "ethernet" => self
                        .session
                        .remove_eth_description(bus.index, &path, &cluster),
                    _ => {}
                }
                self.session.settle();
                let status = self.session.status.clone();
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    if status.to_lowercase().contains("attached")
                        || status.to_lowercase().contains("fail")
                    {
                        state.error = status;
                    } else {
                        state.error.clear();
                    }
                }
            }
            BusHit::AttachCan { driver, index } => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                let Some(can) = bus.can else {
                    return;
                };
                let Some(driver) = crate::hw::HwDriver::parse(&driver) else {
                    self.bus_error(format!("未知硬件驱动：{driver}"));
                    return;
                };
                self.session.hw_pick.insert(bus.index, (driver, index));
                self.session.set_hardware_channel(
                    bus.index,
                    driver,
                    index,
                    can.bitrate_kbps,
                    Some(can.fd_data_kbps),
                );
                self.session.settle();
                let status = self.session.status.clone();
                if status.to_lowercase().contains("fail")
                    || status.to_lowercase().contains("error")
                    || status.to_lowercase().contains("unable")
                    || status.to_lowercase().contains("refus")
                {
                    if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                        state.error = status;
                        state.hardware_key.clear();
                    }
                } else if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            BusHit::DetachCan => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                self.session.detach_hardware(bus.index);
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                    state.hardware_key.clear();
                }
            }
            BusHit::AttachFr(index) => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                self.session.attach_fr_watch_on(bus.index, index);
                self.session.settle();
                let status = self.session.status.clone();
                if status.to_lowercase().contains("fail")
                    || status.to_lowercase().contains("error")
                    || status.to_lowercase().contains("no cluster")
                {
                    if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                        state.error = status;
                        state.hardware_key.clear();
                    }
                } else if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            BusHit::DetachFr => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                self.session.detach_flexray_watch(bus.index);
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                    state.hardware_key.clear();
                }
            }
            BusHit::AttachEth(device) => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                self.session.send(crate::bus::BusCommand::AttachEthPort {
                    bus: bus.index,
                    device,
                });
                self.session.settle();
                let status = self.session.status.clone();
                if status.to_lowercase().contains("fail")
                    || status.to_lowercase().contains("error")
                    || status.to_lowercase().contains("unable")
                {
                    if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                        state.error = status;
                        state.hardware_key.clear();
                    }
                } else if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            BusHit::DetachEth => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                self.session
                    .send(crate::bus::BusCommand::DetachEthPort { bus: bus.index });
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                    state.hardware_key.clear();
                }
            }
            BusHit::ToggleEthHeader => {
                self.session
                    .set_eth_length_includes_header(!self.session.eth_length_includes_header);
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            BusHit::RemoveBus => {
                let Some(bus) = self.selected_bus_view() else {
                    return;
                };
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.confirm_remove = Some(BusRemoveConfirm {
                        kind: bus.kind,
                        bus: bus.index,
                        label: bus.name,
                    });
                }
            }
            BusHit::ConfirmRemove => {
                let confirm = match &mut self.ui.modal {
                    Some(Modal::Buses(state)) => state.confirm_remove.take(),
                    _ => None,
                };
                let Some(confirm) = confirm else {
                    return;
                };
                if self.session.snap.measuring {
                    self.session.stop();
                }
                match confirm.kind {
                    "can" => self.session.remove_channel(confirm.bus as usize),
                    "flexray" => self.session.remove_fr_bus(confirm.bus),
                    "ethernet" => self.session.remove_eth_bus(confirm.bus),
                    _ => {}
                }
                self.session.clear_message_expanded();
                self.session.send(crate::bus::BusCommand::ClearTrace);
                self.ui.trace_cache.clear();
                self.ui.chart_areas.clear();
                self.session.send(crate::bus::BusCommand::ClearAggregates);
                self.session.settle();
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    let count = model::bus_views(&self.session).len();
                    state.selected = state.selected.min(count.saturating_sub(1));
                    state.pending = None;
                    state.edit_name = None;
                    state.error.clear();
                    state.detail_scroll = canvat::ScrollState::new();
                }
            }
            BusHit::CancelRemove => {
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.confirm_remove = None;
                }
            }
            BusHit::RefreshHardware => {
                self.session.send(crate::bus::BusCommand::RefreshHardware);
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
                self.spawn_hardware_probe();
            }
            BusHit::BusMode(real) => {
                if self.session.snap.run_mode == crate::app::Mode::Replay {
                    self.bus_error("回放模式不接触真实总线；切换到仿真运行模式后再更改总线模式");
                    return;
                }
                let attached = self.session.snap.hw.len();
                if real && attached == 0 {
                    self.bus_error("请先接入设备");
                    return;
                }
                self.session
                    .send(crate::bus::BusCommand::SetBusMode { real });
                if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            BusHit::Close => {
                self.ui.modal = None;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Interactive Generator
    // -----------------------------------------------------------------------

    pub(super) fn open_generator_modal(&mut self) {
        let catalog = model::build_catalog(&self.session);
        self.ui.modal = Some(Modal::Generator(Box::new(GenModal::new(catalog))));
    }

    fn gen_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.error = message.clone();
        }
        self.session.fail(message);
    }

    fn clear_gen_error(&mut self) {
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.error.clear();
        }
    }

    fn open_gen_picker(&mut self, title: impl Into<String>, entries: Vec<GenPickerEntry>) {
        if entries.is_empty() {
            return;
        }
        let items = entries
            .iter()
            .map(|entry| {
                let label = if entry.search.is_empty() {
                    entry.label.clone()
                } else {
                    entry.search.clone()
                };
                CommandItem::new(label)
            })
            .collect();
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.picker = Some(GenPicker {
                title: title.into(),
                entries,
                palette: CommandPaletteState::new(items),
            });
        }
    }

    fn start_gen_input(&mut self, key: GenInput) {
        let already = matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.input.as_ref().is_some_and(|(active, _)| *active == key)
        );
        if already {
            return;
        }
        if !self.commit_gen_input() {
            return;
        }
        let prefill = match &key {
            GenInput::CanCycle { ch, id } => self
                .session
                .snap
                .tx
                .iter()
                .find(|entry| entry.channel == *ch && entry.id == *id)
                .map(|entry| ms_text(entry.cycle_us)),
            GenInput::CanHex { ch, id } => self
                .session
                .snap
                .tx
                .iter()
                .find(|entry| entry.channel == *ch && entry.id == *id)
                .map(|entry| entry.data_text.clone()),
            GenInput::FrCycle { bus, slot } => {
                let cycle_us = model::bus_views(&self.session)
                    .iter()
                    .find(|view| view.kind == "flexray" && view.index == *bus)
                    .and_then(|view| view.flexray.as_ref())
                    .map(|fr| fr.cycle_us)
                    .unwrap_or(0);
                self.session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == *bus && entry.slot == *slot)
                    .map(|entry| {
                        if cycle_us > 0 {
                            ((entry.cycle_us as f64 / cycle_us as f64).round().max(1.0) as u64)
                                .to_string()
                        } else {
                            ms_text(entry.cycle_us)
                        }
                    })
            }
            GenInput::FrHex { bus, slot } => self
                .session
                .snap
                .fr_tx
                .iter()
                .find(|entry| entry.bus == *bus && entry.slot == *slot)
                .map(|entry| entry.data_text.clone()),
            GenInput::Source {
                ch,
                id,
                name,
                field,
            } => self
                .session
                .snap
                .tx
                .iter()
                .find(|entry| entry.channel == *ch && entry.id == *id)
                .and_then(|entry| entry.srcs.iter().find(|src| src.name == *name))
                .map(|src| match field {
                    SourceField::Lo => fmt_num(src.lo),
                    SourceField::Hi => fmt_num(src.hi),
                    SourceField::Period => ms_text(src.period_us),
                    SourceField::Phase => ms_text(src.phase_us),
                    SourceField::Redraw => ms_text(src.redraw_us),
                    SourceField::Seq => src
                        .seq
                        .iter()
                        .map(|value| fmt_num(*value))
                        .collect::<Vec<_>>()
                        .join(", "),
                }),
            GenInput::Pin { ch, id, name } => {
                let catalog = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "can" && channel.index == *ch),
                    _ => None,
                };
                catalog
                    .and_then(|channel| channel.messages.iter().find(|message| message.id == *id))
                    .and_then(|message| message.signals.iter().find(|signal| signal.name == *name))
                    .map(|signal| fmt_num(signal.initial.unwrap_or(signal.min)))
            }
            GenInput::FrSource {
                bus,
                slot,
                name,
                field,
            } => self
                .session
                .snap
                .fr_tx
                .iter()
                .find(|entry| entry.bus == *bus && entry.slot == *slot)
                .and_then(|entry| entry.srcs.iter().find(|src| src.name == *name))
                .map(|src| match field {
                    SourceField::Lo => fmt_num(src.lo),
                    SourceField::Hi => fmt_num(src.hi),
                    SourceField::Period => ms_text(src.period_us),
                    SourceField::Phase => ms_text(src.phase_us),
                    SourceField::Redraw => ms_text(src.redraw_us),
                    SourceField::Seq => src
                        .seq
                        .iter()
                        .map(|value| fmt_num(*value))
                        .collect::<Vec<_>>()
                        .join(", "),
                }),
            GenInput::FrPin { bus, slot, name } => {
                let catalog = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "fr" && channel.index == *bus),
                    _ => None,
                };
                catalog
                    .and_then(|channel| {
                        channel
                            .messages
                            .iter()
                            .find(|message| message.id == u32::from(*slot))
                    })
                    .and_then(|message| message.signals.iter().find(|signal| signal.name == *name))
                    .map(|signal| fmt_num(signal.initial.unwrap_or(signal.min)))
            }
            GenInput::NewBlockName => match &self.ui.modal {
                Some(Modal::Generator(state)) => Some(state.block_name.clone()),
                _ => None,
            },
            GenInput::NewBlockNode => match &self.ui.modal {
                Some(Modal::Generator(state)) => Some(state.block_node.clone()),
                _ => None,
            },
            GenInput::EditBlockName(id) => match &self.ui.modal {
                Some(Modal::Generator(state)) => state
                    .edit_block
                    .as_ref()
                    .filter(|edit| edit.id == *id)
                    .map(|edit| edit.name.clone()),
                _ => None,
            },
            GenInput::EditBlockNode(id) => match &self.ui.modal {
                Some(Modal::Generator(state)) => state
                    .edit_block
                    .as_ref()
                    .filter(|edit| edit.id == *id)
                    .map(|edit| edit.node.clone()),
                _ => None,
            },
            GenInput::EditBlockIds(id) => match &self.ui.modal {
                Some(Modal::Generator(state)) => state
                    .edit_block
                    .as_ref()
                    .filter(|edit| edit.id == *id)
                    .map(|edit| edit.ids.clone()),
                _ => None,
            },
        };
        let Some(prefill) = prefill else {
            return;
        };
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.input = Some((key, TextInputState::with_text(prefill)));
            state.error.clear();
        }
    }

    fn commit_gen_input(&mut self) -> bool {
        let Some((key, text)) = (match &self.ui.modal {
            Some(Modal::Generator(state)) => state
                .input
                .as_ref()
                .map(|(key, input)| (key.clone(), input.text().to_string())),
            _ => None,
        }) else {
            return true;
        };
        let result: Result<(), String> = match key {
            GenInput::CanCycle { ch, id } => {
                let current = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .map(|entry| entry.cycle_us);
                let Some(current) = current else {
                    return self.finish_gen_input(Ok(()));
                };
                match text.trim().parse::<f64>() {
                    Ok(ms) if ms.is_finite() && (0.0..=1.0e15).contains(&ms) => {
                        let cycle_us = (ms * 1000.0).round() as u64;
                        if cycle_us != current {
                            self.session.send(crate::bus::BusCommand::SetEntryCycle {
                                ch,
                                id,
                                cycle_us,
                            });
                        }
                        Ok(())
                    }
                    _ => Err("周期必须是非负的毫秒数".to_string()),
                }
            }
            GenInput::CanHex { ch, id } => {
                let current = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .map(|entry| entry.data_text.clone());
                let Some(current) = current else {
                    return self.finish_gen_input(Ok(()));
                };
                let trimmed = text.trim();
                if crate::generator::parse_hex_bytes(trimmed).is_none() {
                    Err("十六进制负载需要 1..64 个字节对，例如 00 1A FF".to_string())
                } else {
                    if trimmed != current {
                        self.session.send(crate::bus::BusCommand::SetEntryHex {
                            ch,
                            id,
                            text: trimmed.to_string(),
                        });
                    }
                    Ok(())
                }
            }
            GenInput::FrCycle { bus, slot } => {
                let current = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .map(|entry| entry.cycle_us);
                let Some(current) = current else {
                    return self.finish_gen_input(Ok(()));
                };
                let cycle_us = model::bus_views(&self.session)
                    .iter()
                    .find(|view| view.kind == "flexray" && view.index == bus)
                    .and_then(|view| view.flexray.as_ref())
                    .map(|fr| fr.cycle_us)
                    .unwrap_or(0);
                let next = if cycle_us > 0 {
                    match text.trim().parse::<u64>() {
                        Ok(0) => {
                            Err("静态时隙不是事件触发的：至少使用 1 个周期；取消启用可停止"
                                .to_string())
                        }
                        Ok(count) => count
                            .checked_mul(cycle_us)
                            .ok_or_else(|| "周期数过大".to_string()),
                        Err(_) => Err("请输入整数周期数".to_string()),
                    }
                } else {
                    match text.trim().parse::<f64>() {
                        Ok(ms) if ms.is_finite() && ms > 0.0 && ms <= 1.0e15 => {
                            Ok((ms * 1000.0).round() as u64)
                        }
                        _ => Err("请输入大于 0 ms 的周期时间".to_string()),
                    }
                };
                match next {
                    Ok(next) => {
                        if next != current {
                            self.session.send(crate::bus::BusCommand::SetFrEntryCycle {
                                bus,
                                slot,
                                cycle_us: next,
                            });
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            GenInput::FrHex { bus, slot } => {
                let Some((current, current_len)) = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .map(|entry| {
                        (
                            entry.data_text.clone(),
                            entry.data_text.split_whitespace().count(),
                        )
                    })
                else {
                    return self.finish_gen_input(Ok(()));
                };
                let declared = self.session.fr_db(bus).and_then(|db| {
                    let ix = db.frame_ix_of_slot(slot)?;
                    let frame = db.frame_index(ix)?;
                    (frame.length > 0).then_some(frame.length as usize)
                });
                let len = declared.unwrap_or(current_len);
                let trimmed = text.trim();
                if let Some(why) = crate::generator::fr_hex_refusal(trimmed, len) {
                    Err(why)
                } else {
                    if trimmed != current {
                        self.session.send(crate::bus::BusCommand::SetFrEntryHex {
                            bus,
                            slot,
                            text: trimmed.to_string(),
                        });
                    }
                    Ok(())
                }
            }
            GenInput::Source {
                ch,
                id,
                name,
                field,
            } => {
                let current = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .cloned();
                let Some(mut src) = current else {
                    return self.finish_gen_input(Ok(()));
                };
                let numeric =
                    |label: &str, text: &str, positive_only: bool| -> Result<f64, String> {
                        match text.trim().parse::<f64>() {
                            Ok(value)
                                if value.is_finite()
                                    && if positive_only {
                                        value > 0.0
                                    } else {
                                        value >= 0.0
                                    } =>
                            {
                                Ok(value)
                            }
                            _ => Err(format!(
                                "{label}必须为{}",
                                if positive_only { "正数" } else { "非负数" }
                            )),
                        }
                    };
                let result = match field {
                    SourceField::Lo => numeric("下限", &text, false).map(|value| src.lo = value),
                    SourceField::Hi => numeric("上限", &text, false).map(|value| src.hi = value),
                    SourceField::Period => numeric("周期", &text, false).map(|ms| {
                        src.period_us = (ms * 1000.0).round() as u64;
                    }),
                    SourceField::Phase => numeric("相位", &text, false).map(|ms| {
                        src.phase_us = (ms * 1000.0).round() as u64;
                    }),
                    SourceField::Redraw => numeric("重绘间隔", &text, false).map(|ms| {
                        src.redraw_us = (ms * 1000.0).round() as u64;
                    }),
                    SourceField::Seq => {
                        let mut seq = Vec::new();
                        let mut error = None;
                        for part in text
                            .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';')
                            .filter(|part| !part.is_empty())
                        {
                            match part.parse::<f64>() {
                                Ok(value) if value.is_finite() => seq.push(value),
                                _ => {
                                    error = Some("seq 需要以逗号分隔的数字".to_string());
                                    break;
                                }
                            }
                        }
                        match error {
                            Some(error) => Err(error),
                            None => {
                                src.seq = seq;
                                Ok(())
                            }
                        }
                    }
                };
                match result {
                    Ok(()) => {
                        self.session
                            .send(crate::bus::BusCommand::SetEntrySource { ch, id, src });
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            GenInput::Pin { ch, id, name } => match text.trim().parse::<f64>() {
                Ok(value) if value.is_finite() => {
                    self.session.send(crate::bus::BusCommand::PinEntrySignal {
                        ch,
                        id,
                        name,
                        value,
                    });
                    self.session.settle();
                    let status = self.session.status.clone();
                    if status.contains("could not be encoded") {
                        Err(status)
                    } else {
                        Ok(())
                    }
                }
                _ => Err("值必须是数字".to_string()),
            },
            GenInput::FrSource {
                bus,
                slot,
                name,
                field,
            } => {
                let current = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .cloned();
                let Some(mut src) = current else {
                    return self.finish_gen_input(Ok(()));
                };
                match apply_source_field(&mut src, field, &text) {
                    Ok(()) => {
                        self.session.send(crate::bus::BusCommand::SetFrEntrySource {
                            bus,
                            slot,
                            src,
                        });
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            GenInput::FrPin { bus, slot, name } => match text.trim().parse::<f64>() {
                Ok(value) if value.is_finite() => {
                    self.session.send(crate::bus::BusCommand::PinFrEntrySignal {
                        bus,
                        slot,
                        name,
                        value,
                    });
                    self.session.settle();
                    let status = self.session.status.clone();
                    if status.contains("could not be encoded") {
                        Err(status)
                    } else {
                        Ok(())
                    }
                }
                _ => Err("值必须是数字".to_string()),
            },
            GenInput::NewBlockName => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.block_name = text;
                }
                Ok(())
            }
            GenInput::NewBlockNode => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.block_node = text;
                }
                Ok(())
            }
            GenInput::EditBlockName(id) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(edit) = state.edit_block.as_mut()
                    && edit.id == id
                {
                    edit.name = text;
                }
                Ok(())
            }
            GenInput::EditBlockNode(id) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(edit) = state.edit_block.as_mut()
                    && edit.id == id
                {
                    edit.node = text;
                }
                Ok(())
            }
            GenInput::EditBlockIds(id) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(edit) = state.edit_block.as_mut()
                    && edit.id == id
                {
                    edit.ids = text;
                }
                Ok(())
            }
        };
        self.finish_gen_input(result)
    }

    fn finish_gen_input(&mut self, result: Result<(), String>) -> bool {
        match result {
            Ok(()) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.input = None;
                    state.error.clear();
                }
                true
            }
            Err(error) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.error = error;
                }
                false
            }
        }
    }

    pub(super) fn execute_gen_action(&mut self, action: GenAction) {
        match action {
            GenAction::Close => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.input = None;
                    state.picker = None;
                    state.kind_select = None;
                    state.fr_kind_select = None;
                    state.edit_block = None;
                }
                self.ui.modal = None;
                return;
            }
            GenAction::CancelInput => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.input = None;
                    state.error.clear();
                }
                return;
            }
            GenAction::PickerCancel => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.picker = None;
                    state.error.clear();
                }
                return;
            }
            GenAction::PickerPick(index) => {
                let chosen = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .picker
                        .as_ref()
                        .and_then(|picker| picker.entries.get(index))
                        .map(|entry| entry.action.clone()),
                    _ => None,
                };
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.picker = None;
                }
                if let Some(chosen) = chosen {
                    self.execute_gen_action(chosen);
                }
                return;
            }
            GenAction::StartInput(key) => {
                self.start_gen_input(key);
                self.position_started_text_input();
                return;
            }
            GenAction::BlockEditClose => {
                let edit_input = matches!(
                    &self.ui.modal,
                    Some(Modal::Generator(state))
                        if matches!(
                            state.input.as_ref().map(|(key, _)| key),
                            Some(
                                GenInput::EditBlockName(_)
                                    | GenInput::EditBlockNode(_)
                                    | GenInput::EditBlockIds(_)
                            )
                        )
                );
                if edit_input {
                    if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                        state.input = None;
                    }
                } else if !self.commit_gen_input() {
                    return;
                }
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.input = None;
                    state.edit_block = None;
                    state.error.clear();
                }
                return;
            }
            _ => {}
        }
        if matches!(&self.ui.modal, Some(Modal::Generator(state)) if state.picker.is_some()) {
            return;
        }
        if !self.commit_gen_input() {
            return;
        }
        match action {
            GenAction::Select(index) => {
                let count = model::gen_sections(&self.session).len();
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if state.selected != index.min(count.saturating_sub(1)) {
                        state.entry_selected = 0;
                        state.entry_scroll = canvat::ScrollState::new();
                        state.kind_select = None;
                        state.fr_kind_select = None;
                    }
                    state.selected = index.min(count.saturating_sub(1));
                    state.detail_scroll = canvat::ScrollState::new();
                    state.error.clear();
                }
            }
            GenAction::SelectEntry(index) => {
                let block_id = self.session.snap.blocks.get(index).map(|block| block.id);
                let section_kind = model::gen_sections(&self.session)
                    .get(match &self.ui.modal {
                        Some(Modal::Generator(state)) => state.selected,
                        _ => return,
                    })
                    .map(|section| section.kind)
                    .unwrap_or("");
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.entry_selected = index;
                    state.detail_scroll = canvat::ScrollState::new();
                    state.error.clear();
                    if section_kind == "blocks"
                        && state
                            .edit_block
                            .as_ref()
                            .is_some_and(|edit| Some(edit.id) != block_id)
                    {
                        state.edit_block = None;
                        state.input = None;
                    }
                }
            }
            GenAction::AllOn { ch, on } => {
                let ids: Vec<u32> = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .filter(|entry| entry.channel == ch)
                    .map(|entry| entry.id)
                    .collect();
                if ids.is_empty() {
                    self.gen_error("此总线上没有发生器条目");
                    return;
                }
                for id in ids {
                    self.session
                        .send(crate::bus::BusCommand::SetEntryActive { ch, id, on });
                }
                self.clear_gen_error();
            }
            GenAction::SimulateNodes(ch) => {
                let channel = self.session.snap.channels.get(ch as usize);
                let nodes = channel
                    .and_then(|channel| channel.dbc.as_ref())
                    .map(|db| db.nodes.clone())
                    .unwrap_or_default();
                if nodes.is_empty() {
                    let bound = channel.is_some_and(|channel| !channel.dbc_paths.is_empty());
                    let message = if bound {
                        "此总线未声明发送节点"
                    } else {
                        "请先在此总线上加载 DBC 或 CAN ARXML"
                    };
                    self.gen_error(message);
                    return;
                }
                for node in &nodes {
                    self.session
                        .set_node_role(ch, node, crate::app::NodeRole::Simulated);
                }
                self.clear_gen_error();
            }
            GenAction::OpenAddMessage(ch) => {
                let existing: std::collections::HashSet<u32> = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .filter(|entry| entry.channel == ch)
                    .map(|entry| entry.id)
                    .collect();
                let info = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "can" && channel.index == ch)
                        .map(|channel| {
                            let entries: Vec<GenPickerEntry> = channel
                                .messages
                                .iter()
                                .filter(|message| !existing.contains(&message.id))
                                .map(|message| GenPickerEntry {
                                    label: format!(
                                        "{}  {}  （{} 个信号{}）",
                                        message.addr,
                                        message.name,
                                        message.signals.len(),
                                        if message.fd { " · FD" } else { "" }
                                    ),
                                    search: format!(
                                        "{} {} {}",
                                        message.addr, message.name, message.comment
                                    ),
                                    action: GenAction::AddEntry { ch, id: message.id },
                                })
                                .collect();
                            (channel.name.clone(), entries)
                        }),
                    _ => None,
                };
                let Some((name, entries)) = info else {
                    self.gen_error("没有 DBC 报文：请先在“设置 → 总线”中为此总线绑定 DBC");
                    return;
                };
                if entries.is_empty() {
                    self.gen_error("此总线上所有 DBC 报文均已添加");
                    return;
                }
                self.open_gen_picker(format!("向 CAN{} 添加报文 ({name})", ch + 1), entries);
                self.clear_gen_error();
            }
            GenAction::AddEntry { ch, id } => {
                self.session
                    .send(crate::bus::BusCommand::AddEntry { ch, id });
                self.clear_gen_error();
            }
            GenAction::ToggleEntry { ch, id, on } => {
                self.session
                    .send(crate::bus::BusCommand::SetEntryActive { ch, id, on });
                self.clear_gen_error();
            }
            GenAction::ToggleFd { ch, id, fd } => {
                self.session
                    .send(crate::bus::BusCommand::SetEntryFd { ch, id, fd });
                self.clear_gen_error();
            }
            GenAction::ToggleBrs { ch, id, brs } => {
                let enabled = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .is_some_and(|entry| entry.fd);
                if brs && !enabled {
                    self.gen_error("请先为条目启用 FD 再开启 BRS");
                    return;
                }
                self.session
                    .send(crate::bus::BusCommand::SetEntryBrs { ch, id, brs });
                self.clear_gen_error();
            }
            GenAction::RemoveEntry { ch, id } => {
                self.session
                    .send(crate::bus::BusCommand::RemoveEntry { ch, id });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.sources_open.remove(&(ch, id));
                    state.error.clear();
                }
            }
            GenAction::ToggleSources { ch, id } => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if !state.sources_open.remove(&(ch, id)) {
                        state.sources_open.insert((ch, id));
                    }
                    state.error.clear();
                }
            }
            GenAction::OpenSourceKind { ch, id, name } => {
                let current = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .map(|src| src.kind);
                let Some(current) = current else {
                    return;
                };
                let labels: Vec<String> = crate::sim::KINDS
                    .iter()
                    .map(|kind| kind.label().to_string())
                    .collect();
                let mut select = canvat::SelectState::new(labels);
                select.set_searchable(false);
                select.set_selected(crate::sim::KINDS.iter().position(|kind| *kind == current));
                select.open();
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.kind_select = Some(GenKindSelect {
                        ch,
                        id,
                        name,
                        select,
                        anchor: None,
                        popup: None,
                    });
                    state.error.clear();
                }
            }
            GenAction::SetSourceKind { ch, id, name, kind } => {
                let current = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .cloned();
                let Some(mut src) = current else {
                    return;
                };
                src.kind = kind;
                self.session
                    .send(crate::bus::BusCommand::SetEntrySource { ch, id, src });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.kind_select = None;
                    state.error.clear();
                }
            }
            GenAction::RemoveSource { ch, id, name } => {
                self.session
                    .send(crate::bus::BusCommand::ClearEntrySource { ch, id, name });
                self.clear_gen_error();
            }
            GenAction::OpenAddSource { ch, id } => {
                let entry = self
                    .session
                    .snap
                    .tx
                    .iter()
                    .find(|entry| entry.channel == ch && entry.id == id)
                    .cloned();
                let Some(entry) = entry else {
                    self.gen_error("发生器条目已不存在");
                    return;
                };
                let driven: std::collections::HashSet<String> =
                    entry.srcs.iter().map(|src| src.name.clone()).collect();
                let message_signals = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "can" && channel.index == ch)
                        .and_then(|channel| {
                            channel.messages.iter().find(|message| message.id == id)
                        })
                        .map(|message| message.signals.clone()),
                    _ => None,
                };
                let Some(signals) = message_signals else {
                    self.gen_error("加载此报文的 DBC 以驱动其信号");
                    return;
                };
                if signals.is_empty() {
                    self.gen_error("加载此报文的 DBC 以驱动其信号");
                    return;
                }
                let entries: Vec<GenPickerEntry> = signals
                    .iter()
                    .filter(|signal| !driven.contains(&signal.name))
                    .map(|signal| GenPickerEntry {
                        label: format!(
                            "{}  ({} · {}..{})",
                            signal.name,
                            if signal.unit.is_empty() {
                                "无单位"
                            } else {
                                &signal.unit
                            },
                            fmt_num(signal.min),
                            fmt_num(signal.max)
                        ),
                        search: format!(
                            "{} {} {} {} {} {}",
                            signal.name,
                            signal.unit,
                            signal.comment,
                            signal.group.as_deref().unwrap_or(""),
                            signal.min,
                            signal.max
                        ),
                        action: GenAction::AddSource {
                            ch,
                            id,
                            name: signal.name.clone(),
                        },
                    })
                    .collect();
                if entries.is_empty() {
                    self.gen_error("所有信号均已驱动");
                    return;
                }
                let entry_name = if entry.name.is_empty() {
                    format!("0x{:03X}", entry.id)
                } else {
                    entry.name.clone()
                };
                self.open_gen_picker(format!("向 {entry_name} 添加来源"), entries);
                self.clear_gen_error();
            }
            GenAction::AddSource { ch, id, name } => {
                let signal = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "can" && channel.index == ch)
                        .and_then(|channel| {
                            channel.messages.iter().find(|message| message.id == id)
                        })
                        .and_then(|message| {
                            message.signals.iter().find(|signal| signal.name == name)
                        })
                        .cloned(),
                    _ => None,
                };
                let Some(signal) = signal else {
                    self.gen_error("此总线的描述中没有该信号");
                    return;
                };
                if !self
                    .session
                    .snap
                    .tx
                    .iter()
                    .any(|entry| entry.channel == ch && entry.id == id)
                {
                    self.gen_error("发生器条目已不存在");
                    return;
                }
                let src = crate::sim::ValueSrc::new(
                    &name,
                    crate::sim::SrcKind::Ramp,
                    signal.min,
                    signal.max,
                );
                self.session
                    .send(crate::bus::BusCommand::SetEntrySource { ch, id, src });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.sources_open.insert((ch, id));
                    state.error.clear();
                }
            }
            GenAction::FrAllOn { bus, on } => {
                let slots: Vec<u16> = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .filter(|entry| entry.bus == bus)
                    .map(|entry| entry.slot)
                    .collect();
                if slots.is_empty() {
                    self.gen_error("此总线上没有 FlexRay 条目");
                    return;
                }
                for slot in slots {
                    self.session
                        .send(crate::bus::BusCommand::SetFrEntryActive { bus, slot, on });
                }
                self.clear_gen_error();
            }
            GenAction::OpenAddFrSlot(bus) => {
                let view = model::bus_views(&self.session)
                    .into_iter()
                    .find(|view| view.kind == "flexray" && view.index == bus);
                let Some(fr) = view.and_then(|view| view.flexray) else {
                    self.gen_error("请先加载 FIBEX 或 ARXML 簇描述");
                    return;
                };
                if fr.tx_slots.is_empty() {
                    self.gen_error(if fr.cluster.is_empty() {
                        "请先加载 FIBEX 或 ARXML 簇描述"
                    } else {
                        "该簇描述未声明带发送节点的时隙"
                    });
                    return;
                }
                let existing: std::collections::HashSet<u16> = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .filter(|entry| entry.bus == bus)
                    .map(|entry| entry.slot)
                    .collect();
                let entries: Vec<GenPickerEntry> = fr
                    .tx_slots
                    .into_iter()
                    .filter(|choice| !existing.contains(&choice.slot))
                    .map(|choice| GenPickerEntry {
                        label: format!("{} · {} ({})", choice.slot, choice.name, choice.node),
                        search: format!("{} {} {}", choice.slot, choice.name, choice.node),
                        action: GenAction::AddFrSlot {
                            bus,
                            slot: choice.slot,
                        },
                    })
                    .collect();
                if entries.is_empty() {
                    self.gen_error("所有发送时隙均已添加");
                    return;
                }
                self.open_gen_picker(format!("向 FR{bus} 添加时隙"), entries);
                self.clear_gen_error();
            }
            GenAction::AddFrSlot { bus, slot } => {
                self.session.add_fr_tx(bus, slot);
                self.session.settle();
                let status = self.session.status.clone();
                if status.contains("description does not") || status.contains("has no cluster") {
                    self.gen_error(status);
                } else {
                    self.clear_gen_error();
                }
            }
            GenAction::FrToggle { bus, slot, on } => {
                self.session
                    .send(crate::bus::BusCommand::SetFrEntryActive { bus, slot, on });
                self.clear_gen_error();
            }
            GenAction::FrRemove { bus, slot } => {
                self.session
                    .send(crate::bus::BusCommand::RemoveFrEntry { bus, slot });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.fr_sources_open.remove(&(bus, slot));
                }
                self.clear_gen_error();
            }
            GenAction::FrToggleSources { bus, slot } => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if !state.fr_sources_open.remove(&(bus, slot)) {
                        state.fr_sources_open.insert((bus, slot));
                    }
                    state.error.clear();
                }
            }
            GenAction::FrOpenAddSource { bus, slot } => {
                let entry = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .cloned();
                let Some(entry) = entry else {
                    self.gen_error("发生器条目已不存在");
                    return;
                };
                let driven: std::collections::HashSet<String> =
                    entry.srcs.iter().map(|src| src.name.clone()).collect();
                let message_signals = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "fr" && channel.index == bus)
                        .and_then(|channel| {
                            channel
                                .messages
                                .iter()
                                .find(|message| message.id == u32::from(slot))
                        })
                        .map(|message| message.signals.clone()),
                    _ => None,
                };
                let Some(signals) = message_signals else {
                    self.gen_error("请先加载 FIBEX 或 ARXML 簇描述以驱动其信号");
                    return;
                };
                if signals.is_empty() {
                    self.gen_error("请先加载 FIBEX 或 ARXML 簇描述以驱动其信号");
                    return;
                }
                let entries: Vec<GenPickerEntry> = signals
                    .iter()
                    .filter(|signal| !driven.contains(&signal.name))
                    .map(|signal| GenPickerEntry {
                        label: format!(
                            "{}  ({} · {}..{})",
                            signal.name,
                            if signal.unit.is_empty() {
                                "无单位"
                            } else {
                                &signal.unit
                            },
                            fmt_num(signal.min),
                            fmt_num(signal.max)
                        ),
                        search: format!(
                            "{} {} {} {} {} {}",
                            signal.name,
                            signal.unit,
                            signal.comment,
                            signal.group.as_deref().unwrap_or(""),
                            signal.min,
                            signal.max
                        ),
                        action: GenAction::FrAddSource {
                            bus,
                            slot,
                            name: signal.name.clone(),
                        },
                    })
                    .collect();
                if entries.is_empty() {
                    self.gen_error("所有信号均已驱动");
                    return;
                }
                let entry_name = if entry.name.is_empty() {
                    format!("时隙 {slot}")
                } else {
                    entry.name.clone()
                };
                self.open_gen_picker(format!("向 {entry_name} 添加来源"), entries);
                self.clear_gen_error();
            }
            GenAction::FrAddSource { bus, slot, name } => {
                let signal = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .catalog
                        .channels
                        .iter()
                        .find(|channel| channel.kind == "fr" && channel.index == bus)
                        .and_then(|channel| {
                            channel
                                .messages
                                .iter()
                                .find(|message| message.id == u32::from(slot))
                        })
                        .and_then(|message| {
                            message.signals.iter().find(|signal| signal.name == name)
                        })
                        .cloned(),
                    _ => None,
                };
                let Some(signal) = signal else {
                    self.gen_error("此总线的描述中没有该信号");
                    return;
                };
                if !self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .any(|entry| entry.bus == bus && entry.slot == slot)
                {
                    self.gen_error("发生器条目已不存在");
                    return;
                }
                let src = crate::sim::ValueSrc::new(
                    &name,
                    crate::sim::SrcKind::Ramp,
                    signal.min,
                    signal.max,
                );
                self.session
                    .send(crate::bus::BusCommand::SetFrEntrySource { bus, slot, src });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.fr_sources_open.insert((bus, slot));
                    state.error.clear();
                }
            }
            GenAction::FrRemoveSource { bus, slot, name } => {
                self.session
                    .send(crate::bus::BusCommand::ClearFrEntrySource { bus, slot, name });
                self.clear_gen_error();
            }
            GenAction::FrOpenSourceKind { bus, slot, name } => {
                let current = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .map(|src| src.kind);
                let Some(current) = current else {
                    return;
                };
                let labels: Vec<String> = crate::sim::KINDS
                    .iter()
                    .map(|kind| kind.label().to_string())
                    .collect();
                let mut select = canvat::SelectState::new(labels);
                select.set_searchable(false);
                select.set_selected(crate::sim::KINDS.iter().position(|kind| *kind == current));
                select.open();
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.fr_kind_select = Some(GenFrKindSelect {
                        bus,
                        slot,
                        name,
                        select,
                        anchor: None,
                        popup: None,
                    });
                    state.error.clear();
                }
            }
            GenAction::FrSetSourceKind {
                bus,
                slot,
                name,
                kind,
            } => {
                let current = self
                    .session
                    .snap
                    .fr_tx
                    .iter()
                    .find(|entry| entry.bus == bus && entry.slot == slot)
                    .and_then(|entry| entry.srcs.iter().find(|src| src.name == name))
                    .cloned();
                let Some(mut src) = current else {
                    return;
                };
                src.kind = kind;
                self.session
                    .send(crate::bus::BusCommand::SetFrEntrySource { bus, slot, src });
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.fr_kind_select = None;
                    state.error.clear();
                }
            }
            GenAction::BlockToggle { id, on } => {
                self.session.set_replay_block_enabled(id, on);
                self.clear_gen_error();
            }
            GenAction::BlockDuplicate(id) => {
                self.session.duplicate_replay_block(id);
                self.clear_gen_error();
            }
            GenAction::BlockEdit(id) => {
                let block = self
                    .session
                    .snap
                    .blocks
                    .iter()
                    .find(|block| block.id == id)
                    .map(|block| {
                        (
                            block.name.clone(),
                            block.node_filter.clone().unwrap_or_default(),
                            block.channel,
                            block.path.clone(),
                            model::format_replay_ids(&block.ids),
                        )
                    });
                let Some((name, node, bus, path, ids)) = block else {
                    self.gen_error("回放块已不存在");
                    return;
                };
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.edit_block = Some(GenBlockEdit {
                        id,
                        name,
                        node,
                        bus,
                        path,
                        ids,
                        error: String::new(),
                    });
                    state.error.clear();
                }
            }
            GenAction::BlockEditSave(id) => {
                let edit = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .edit_block
                        .as_ref()
                        .filter(|edit| edit.id == id)
                        .map(|edit| GenBlockEdit {
                            id: edit.id,
                            name: edit.name.clone(),
                            node: edit.node.clone(),
                            bus: edit.bus,
                            path: edit.path.clone(),
                            ids: edit.ids.clone(),
                            error: String::new(),
                        }),
                    _ => None,
                };
                let Some(mut edit) = edit else {
                    return;
                };
                let path = edit.path.trim().to_string();
                if path.is_empty() {
                    edit.error = "请选择日志文件".to_string();
                    let message = edit.error.clone();
                    if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                        state.edit_block = Some(edit);
                        state.error = message;
                    }
                    return;
                }
                let ids = match model::parse_replay_ids(&edit.ids) {
                    Ok(ids) => ids,
                    Err(error) => {
                        edit.error = error;
                        let message = edit.error.clone();
                        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                            state.edit_block = Some(edit);
                            state.error = message;
                        }
                        return;
                    }
                };
                let original_name = self
                    .session
                    .snap
                    .blocks
                    .iter()
                    .find(|block| block.id == id)
                    .map(|block| block.name.clone())
                    .unwrap_or_else(|| "回放块".to_string());
                let name = if edit.name.trim().is_empty() {
                    original_name
                } else {
                    edit.name.trim().to_string()
                };
                let node = if edit.node.trim().is_empty() {
                    None
                } else {
                    Some(edit.node.trim().to_string())
                };
                self.session
                    .set_replay_block(id, edit.bus, name, path, node, ids);
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.edit_block = None;
                    state.error.clear();
                }
            }
            GenAction::BlockRemove(id) => {
                self.session.remove_replay_block(id);
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if state.edit_block.as_ref().is_some_and(|edit| edit.id == id) {
                        state.edit_block = None;
                    }
                    state.error.clear();
                }
            }
            GenAction::BlockEditBusMenu(id) => {
                let buses = model::can_bus_choices(&self.session);
                if buses.is_empty() {
                    self.gen_error("请先在“设置 → 总线”中添加 CAN 总线");
                    return;
                }
                let current = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .edit_block
                        .as_ref()
                        .filter(|edit| edit.id == id)
                        .map(|edit| edit.bus),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                self.open_dropdown(
                    buses
                        .into_iter()
                        .map(|(bus, name)| {
                            (
                                name,
                                bus == current,
                                MenuAction::GenCmd(GenAction::BlockEditSetBus(id, bus)),
                            )
                        })
                        .collect(),
                );
            }
            GenAction::BlockEditSetBus(id, bus) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(edit) = state.edit_block.as_mut()
                    && edit.id == id
                {
                    edit.bus = bus;
                    edit.error.clear();
                    state.error.clear();
                }
            }
            GenAction::BlockEditPickLog(id) => {
                let filters = [
                    ("录制文件 (*.asc *.blf)", "*.asc;*.blf"),
                    ("ASC (*.asc)", "*.asc"),
                    ("BLF (*.blf)", "*.blf"),
                ];
                let refs: Vec<(&str, &str)> = filters.to_vec();
                let Some(path) =
                    Self::pick_open_path_owner(self.ui.window_handle, "替换回放块日志", refs)
                else {
                    return;
                };
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(edit) = state.edit_block.as_mut()
                    && edit.id == id
                {
                    edit.path = path.to_string_lossy().into_owned();
                    edit.error.clear();
                    state.error.clear();
                }
            }
            GenAction::BlockDraftBusMenu => {
                let buses = model::can_bus_choices(&self.session);
                if buses.is_empty() {
                    self.gen_error("请先在“设置 → 总线”中添加 CAN 总线");
                    return;
                }
                let current = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state.block_bus,
                    _ => return,
                };
                self.open_dropdown(
                    buses
                        .into_iter()
                        .map(|(bus, name)| {
                            (
                                name,
                                bus == current,
                                MenuAction::GenCmd(GenAction::BlockDraftSetBus(bus)),
                            )
                        })
                        .collect(),
                );
            }
            GenAction::BlockDraftSetBus(bus) => {
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.block_bus = bus;
                    state.error.clear();
                }
            }
            GenAction::BlockDraftPickLog => {
                let (bus, name_draft, node_draft) = match &self.ui.modal {
                    Some(Modal::Generator(state)) => (
                        state.block_bus,
                        state.block_name.clone(),
                        state.block_node.clone(),
                    ),
                    _ => return,
                };
                let buses = model::can_bus_choices(&self.session);
                if buses.is_empty() || !buses.iter().any(|(index, _)| *index == bus) {
                    let bus = if let Some((bus, _)) = buses.first() {
                        *bus
                    } else {
                        self.gen_error("请先在“设置 → 总线”中添加 CAN 总线");
                        return;
                    };
                    if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                        state.block_bus = bus;
                    }
                }
                let filters = [
                    ("录制文件 (*.asc *.blf)", "*.asc;*.blf"),
                    ("ASC (*.asc)", "*.asc"),
                    ("BLF (*.blf)", "*.blf"),
                ];
                let refs: Vec<(&str, &str)> = filters.to_vec();
                let Some(path) =
                    Self::pick_open_path_owner(self.ui.window_handle, "从日志添加回放块", refs)
                else {
                    return;
                };
                let bus = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state.block_bus,
                    _ => return,
                };
                let name = if name_draft.trim().is_empty() {
                    format!("回放块 {}", self.session.snap.blocks.len() + 1)
                } else {
                    name_draft.trim().to_string()
                };
                let node = if node_draft.trim().is_empty() {
                    None
                } else {
                    Some(node_draft.trim().to_string())
                };
                let attached = node.clone().map(|node| (bus, node));
                self.session.add_replay_block(
                    bus,
                    name,
                    path.to_string_lossy().into_owned(),
                    node,
                    attached,
                );
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    state.block_name.clear();
                    state.block_node.clear();
                    state.error.clear();
                }
            }
            GenAction::PickerPick(_)
            | GenAction::PickerCancel
            | GenAction::CancelInput
            | GenAction::Close
            | GenAction::StartInput(_)
            | GenAction::BlockEditClose => {}
        }
    }

    fn gen_section_move(&mut self, delta: i64) {
        let count = model::gen_sections(&self.session).len();
        if count == 0 {
            return;
        }
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            let next = (state.selected as i64 + delta).clamp(0, count as i64 - 1) as usize;
            if next != state.selected {
                state.selected = next;
                state.entry_selected = 0;
                state.entry_scroll = canvat::ScrollState::new();
                state.detail_scroll = canvat::ScrollState::new();
                state.kind_select = None;
                state.fr_kind_select = None;
                state.error.clear();
            }
        }
    }

    fn gen_entry_count(&self) -> usize {
        let sections = model::gen_sections(&self.session);
        let Some(state) = (match &self.ui.modal {
            Some(Modal::Generator(state)) => Some(state.as_ref()),
            _ => None,
        }) else {
            return 0;
        };
        let Some(section) = sections.get(state.selected) else {
            return 0;
        };
        match section.kind {
            "can" => self
                .session
                .snap
                .tx
                .iter()
                .filter(|entry| entry.channel == section.index)
                .count(),
            "flexray" => self
                .session
                .snap
                .fr_tx
                .iter()
                .filter(|entry| entry.bus == section.index)
                .count(),
            _ => self.session.snap.blocks.len(),
        }
    }

    fn gen_entry_move(&mut self, delta: i64) {
        let count = self.gen_entry_count();
        if count == 0 {
            return;
        }
        if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            let next = (state.entry_selected as i64 + delta).clamp(0, count as i64 - 1) as usize;
            if next != state.entry_selected {
                state.entry_selected = next;
                state.detail_scroll = canvat::ScrollState::new();
                state.error.clear();
            }
        }
    }

    fn handle_generator_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        if matches!(&self.ui.modal, Some(Modal::Generator(state)) if state.picker.is_some()) {
            let outcome = match self.ui.modal.as_mut() {
                Some(Modal::Generator(state)) => state
                    .picker
                    .as_mut()
                    .map(|picker| picker.palette.handle_key(ev, ticks)),
                _ => None,
            };
            match outcome {
                Some(PaletteOutcome::Close) => {
                    self.execute_gen_action(GenAction::PickerCancel);
                }
                Some(PaletteOutcome::Activate(index)) => {
                    self.execute_gen_action(GenAction::PickerPick(index));
                }
                Some(PaletteOutcome::Ignored | PaletteOutcome::Changed) | None => {}
            }
            return;
        }
        if matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.kind_select.is_some()
        ) {
            let before = match &self.ui.modal {
                Some(Modal::Generator(state)) => state
                    .kind_select
                    .as_ref()
                    .and_then(|picker| picker.select.selected()),
                _ => None,
            };
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.kind_select.as_mut()
            {
                let _ = picker.select.handle_key(ev.key);
            }
            self.finish_gen_kind_choice(before);
            return;
        }
        if matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.fr_kind_select.is_some()
        ) {
            let before = match &self.ui.modal {
                Some(Modal::Generator(state)) => state
                    .fr_kind_select
                    .as_ref()
                    .and_then(|picker| picker.select.selected()),
                _ => None,
            };
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.fr_kind_select.as_mut()
            {
                let _ = picker.select.handle_key(ev.key);
            }
            self.finish_gen_fr_kind_choice(before);
            return;
        }
        if matches!(&self.ui.modal, Some(Modal::Generator(state)) if state.input.is_some()) {
            match ev.key {
                Key::Esc => {
                    self.execute_gen_action(GenAction::CancelInput);
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_gen_input();
                    return;
                }
                _ => {}
            }
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some((_, input)) = state.input.as_mut()
            {
                input.handle_key(ev, ticks);
            }
            return;
        }
        match ev.key {
            Key::Esc => {
                let editing = matches!(&self.ui.modal, Some(Modal::Generator(state)) if state.edit_block.is_some());
                if editing {
                    self.execute_gen_action(GenAction::BlockEditClose);
                } else {
                    self.execute_gen_action(GenAction::Close);
                }
            }
            Key::Up => self.gen_section_move(-1),
            Key::Down => self.gen_section_move(1),
            Key::PageUp => self.gen_entry_move(-1),
            Key::PageDown => self.gen_entry_move(1),
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Event handling
    // -----------------------------------------------------------------------

    /// Return the text input that currently owns keyboard/clipboard focus in
    /// the active UI layer (menu -> picker -> modal -> Panel -> Standard).
    fn active_text_input_mut(&mut self) -> Option<&mut TextInputState> {
        if self.ui.menu.is_some() {
            return None;
        }
        if self.ui.picker.is_some() {
            return self
                .ui
                .picker
                .as_mut()
                .map(|picker| picker.focused_input_mut());
        }
        if self.ui.modal.is_some() {
            let modal = self.ui.modal.as_mut()?;
            return match modal {
                Modal::Buses(state) => state.edit_name.as_mut(),
                Modal::Generator(state) => {
                    if let Some(picker) = state.picker.as_mut() {
                        Some(picker.palette.input_mut())
                    } else {
                        state.input.as_mut().map(|(_, input)| input)
                    }
                }
                Modal::Scripts(state) => state.input.as_mut().map(|(_, input)| input),
                Modal::Variables(state) => state.input.as_mut().map(|(_, input)| input),
                Modal::Triggers(state) => state.input.as_mut().map(|(_, input)| input),
                Modal::Measurement(state) => state.input.as_mut().map(|(_, input)| input),
                Modal::Filter(modal) => {
                    if modal.save_name_active {
                        Some(&mut modal.save_name)
                    } else {
                        modal.value_input.as_mut().map(|(_, input)| input)
                    }
                }
                Modal::ReferenceOffset { input, .. } => Some(input),
                Modal::ReplayPlayTo { input, .. } => Some(input),
                _ => None,
            };
        }
        if self.ui.shell_mode == ShellMode::Panel {
            return self.ui.panel_input.as_mut().map(|(_, input)| input);
        }
        if self.ui.shell_mode == ShellMode::Standard && self.ui.panel_input_slot.is_some() {
            return self.ui.panel_input.as_mut().map(|(_, input)| input);
        }
        if self.ui.shell_mode == ShellMode::Standard
            && let Some((_, input)) = self.ui.calibration.input.as_mut()
        {
            return Some(input);
        }
        if let Some(editor) = self.ui.spec_rules.as_mut()
            && editor.editing
        {
            return Some(if editor.focus == 0 {
                &mut editor.tolerance
            } else {
                &mut editor.grace
            });
        }
        self.ui.active_input.as_mut().map(|(_, input)| input)
    }

    /// Apply the left click that focused a text input. Newly created inputs
    /// (no rendered rectangle yet) and persistent inputs rendered in the
    /// clicked rectangle (`Filter` save-name) are positioned; an input that was
    /// already active is handled by mouse routing before layer click handlers.
    pub(super) fn position_started_text_input(&mut self) {
        let Some(m) = self.ui.pending_text_click.take() else {
            return;
        };
        let Some(rect) = self.ui.last_hit_rect else {
            return;
        };
        if !rect.contains(m.x, m.y) {
            return;
        }
        let ticks = self.ui.ticks;
        let text_rect = super::form::input_text_rect(rect);
        if let Some(input) = self.active_text_input_mut()
            && (input.last_rect().is_none()
                || input.last_rect() == Some(rect)
                || input.last_rect() == Some(text_rect))
        {
            let _ = input.handle_mouse(text_rect, m, ticks);
        }
    }

    /// Route mouse interaction to whichever text input owns focus. Returns
    /// `Some(true)` when the I-beam pointer should be shown. An ongoing drag
    /// keeps receiving events even outside the input rectangle; ordinary moves
    /// only consume events while over the field.
    fn route_active_text_input_mouse(&mut self, m: MouseEvent) -> Option<bool> {
        let ticks = self.ui.ticks;
        let fallback = self.ui.last_hit_rect.unwrap_or(Rect::new(0, 0, 1, 1));
        let input = self.active_text_input_mut()?;
        if input.is_mouse_dragging() {
            let rect = input.last_rect().unwrap_or(fallback);
            let _ = input.handle_mouse(rect, m, ticks);
            let ibeam = matches!(m.kind, MouseKind::Up(MouseButton::Left))
                && rect.contains(m.x, m.y)
                || !matches!(m.kind, MouseKind::Up(MouseButton::Left));
            return Some(ibeam);
        }
        let rect = input.last_rect()?;
        match m.kind {
            MouseKind::Move if rect.contains(m.x, m.y) => Some(true),
            MouseKind::Down(MouseButton::Left) if rect.contains(m.x, m.y) => {
                if input.handle_mouse(rect, m, ticks) {
                    Some(true)
                } else {
                    None
                }
            }
            MouseKind::Down(MouseButton::Right) if rect.contains(m.x, m.y) => Some(true),
            _ => None,
        }
    }

    /// After a clipboard cut changed text in place, refresh the live
    /// projections/validation of whichever input is focused.
    fn sync_active_text_edited(&mut self) {
        if self.ui.picker.is_some() {
            if let Some(picker) = self.ui.picker.as_mut() {
                if picker.target.is_transfer() && picker.focus == PickerFocus::Right {
                    picker.right_scroll.scroll_to(0);
                } else {
                    picker.refilter();
                }
            }
            return;
        }
        if self.ui.modal.is_some() {
            match self.ui.modal.as_mut() {
                Some(Modal::Generator(state)) => {
                    if let Some(picker) = state.picker.as_mut() {
                        picker.palette.refilter();
                    } else {
                        state.error.clear();
                    }
                }
                Some(Modal::Filter(modal))
                    if !modal.save_name_active && modal.value_input.is_some() =>
                {
                    modal.value_input_changed();
                }
                Some(Modal::Buses(state)) => state.error.clear(),
                Some(Modal::Scripts(state)) => state.error.clear(),
                Some(Modal::Variables(state)) => state.error.clear(),
                Some(Modal::Triggers(state)) => state.error.clear(),
                Some(Modal::Measurement(state)) => state.error.clear(),
                Some(Modal::Filter(modal)) => modal.error.clear(),
                Some(Modal::ReferenceOffset { error, .. })
                | Some(Modal::ReplayPlayTo { error, .. }) => error.clear(),
                _ => {}
            }
            return;
        }
        if self.ui.calibration.input.is_some() {
            self.ui.calibration.error.clear();
            return;
        }
        if let Some(editor) = self.ui.spec_rules.as_mut()
            && editor.editing
        {
            editor.error.clear();
            return;
        }
        if self.ui.shell_mode == ShellMode::Panel || self.ui.panel_input_slot.is_some() {
            self.ui.panel_notice.clear();
            return;
        }
        if let Some((key, input)) = self.ui.active_input.as_ref() {
            let text = input.text().to_string();
            let key = *key;
            self.ui.queries.insert(key, text);
            if key.kind == PanelKind::Trace {
                self.ui.trace_cache.remove(&key);
            }
        }
    }

    fn active_text_clipboard_action(&mut self, ev: KeyEvent) -> Option<TextClipboardAction> {
        if !(ev.ctrl && !ev.alt) {
            return None;
        }
        let ticks = self.ui.ticks;
        if ev.is_ctrl('c') {
            let input = self.active_text_input_mut()?;
            input.touch(ticks);
            return Some(TextClipboardAction::Copy(input.copy_selection()));
        }
        if ev.is_ctrl('x') {
            let input = self.active_text_input_mut()?;
            input.touch(ticks);
            return Some(TextClipboardAction::Cut(input.cut_selection()));
        }
        if ev.is_ctrl('a') {
            let input = self.active_text_input_mut()?;
            input.touch(ticks);
            input.select_all();
            return Some(TextClipboardAction::SelectAll);
        }
        None
    }

    fn handle_text_clipboard_key(&mut self, ctx: &mut Context, ev: KeyEvent) -> bool {
        let Some(action) = self.active_text_clipboard_action(ev) else {
            return false;
        };
        match action {
            TextClipboardAction::Copy(text) => {
                if let Some(text) = text {
                    ctx.set_clipboard(text);
                }
            }
            TextClipboardAction::Cut(text) => {
                if let Some(text) = text {
                    ctx.set_clipboard(text);
                }
                self.sync_active_text_edited();
            }
            TextClipboardAction::SelectAll => {}
        }
        true
    }

    fn handle_key(&mut self, ctx: &mut Context, ev: KeyEvent) {
        if self.ui.menu.is_some() {
            match self.ui.menu_bar.handle_key(ev.key) {
                MenuBarOutcome::Switch(index) => {
                    if let Some(anchor) = self.ui.menu_bar.item_rect(self.ui.menu_bar_rect, index) {
                        self.open_top_menu(ctx, index, anchor);
                        return;
                    }
                }
                MenuBarOutcome::Close => {
                    self.ui.close_menu();
                    return;
                }
                _ => {}
            }
            let outcome = self
                .ui
                .menu
                .as_mut()
                .map(|menu| menu.dropdown.handle_key(ev.key))
                .unwrap_or(DropdownOutcome::Ignored);
            self.apply_dropdown_outcome(ctx, outcome);
            return;
        }
        if self.ui.dock_drag.is_some() && ev.key == Key::Esc && !ev.ctrl && !ev.alt {
            if self.cancel_dock_drag() {
                ctx.reset_cursor();
            }
            return;
        }
        if self.handle_text_clipboard_key(ctx, ev) {
            return;
        }
        if self.ui.picker.is_some() {
            self.handle_picker_key(ev);
            return;
        }
        if self.ui.modal.is_some() {
            self.handle_modal_key(ctx, ev);
            return;
        }
        if self.handle_spec_rules_key(ev) {
            return;
        }
        if self.handle_calibration_key(ev) {
            return;
        }
        if self.ui.shell_mode == ShellMode::Standard
            && self.ui.panel_input_slot.is_some()
            && self.ui.panel_input.is_some()
        {
            match ev.key {
                Key::Esc => {
                    self.ui.panel_input = None;
                    self.ui.panel_input_slot = None;
                    self.ui.panel_input_page = None;
                    self.ui.panel_notice.clear();
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_panel_input();
                    return;
                }
                _ => {}
            }
            if let Some((_, input)) = self.ui.panel_input.as_mut() {
                input.handle_key(ev, self.ui.ticks);
            }
            return;
        }
        if let Some((key, input)) = self.ui.active_input.as_mut() {
            if matches!(ev.key, Key::Esc | Key::Enter | Key::Tab) && !ev.shift {
                let text = input.text().to_string();
                self.ui.queries.insert(*key, text);
                self.ui.active_input = None;
                return;
            }
            let changed = input.handle_key(ev, self.ui.ticks);
            if changed {
                let text = input.text().to_string();
                self.ui.queries.insert(*key, text);
                if key.kind == PanelKind::Trace {
                    self.ui.trace_cache.remove(key);
                }
            }
            return;
        }
        // Global shortcuts.
        if ev.ctrl && !ev.alt {
            if ev.is_ctrl('n') {
                self.request_pending(ctx, PendingAction::NewProject);
                return;
            }
            if ev.is_ctrl('o') {
                self.open_project_dialog(ctx);
                return;
            }
            if ev.is_ctrl('s') {
                if !self.save_project(ev.shift, ctx) && !ev.shift {
                    self.session.fail("已取消保存；请使用另存为");
                }
                return;
            }
            if ev.is_ctrl('t') {
                theme::toggle_theme();
                theme::persist_theme(ctx);
                return;
            }
            if ev.is_ctrl('q') {
                self.request_pending(ctx, PendingAction::Close);
                return;
            }
            if ev.is_ctrl('c')
                && let Some(key) = self.ui.focused_table
            {
                self.copy_table_selection(ctx, key);
                return;
            }
        }
        if ev.key == Key::F(9) {
            let on = !self.session.snap.trace_paused;
            self.set_simulation_paused(on);
            return;
        }
        if self.ui.shell_mode == ShellMode::Panel {
            self.handle_panel_key(ev);
            return;
        }
        match ev.key {
            Key::F(1) => self.ui.modal = Some(Modal::Help),
            Key::F(5) => self.start_or_stop(),
            Key::Esc => {
                if let Some(key) = self.ui.active_table.take()
                    && let Some(table) = self.ui.tables.get_mut(&key)
                {
                    table.cancel_drag();
                }
                ctx.reset_cursor();
                self.ui.focused_table = None;
                self.ui.close_menu();
            }
            Key::Tab => {
                // Cycle the focused slot's panel table/list focus is handled
                // by clicking; Tab moves panel focus among visible slots.
                self.cycle_focus();
            }
            key => {
                if let Some(focused) = self.ui.focused_table {
                    let Some(table) = self.ui.tables.get_mut(&focused) else {
                        return;
                    };
                    if let Some(event) = table.handle_key(key) {
                        self.handle_table_event(ctx, focused, event);
                    }
                }
            }
        }
    }

    fn handle_picker_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let completion_visible =
            self.ui.picker.as_ref().is_some_and(|picker| {
                picker.focus == PickerFocus::Left && picker.completion_visible()
            });
        if completion_visible {
            let outcome = if ev.shift && matches!(ev.key, Key::Tab) {
                CompletionOutcome::Ignored
            } else {
                self.ui
                    .picker
                    .as_mut()
                    .map(|picker| picker.completion_popup.handle_key(ev))
                    .unwrap_or(CompletionOutcome::Ignored)
            };
            match outcome {
                CompletionOutcome::Accept(index) => {
                    if let Some(picker) = self.ui.picker.as_mut() {
                        picker.accept_completion(index);
                    }
                    return;
                }
                CompletionOutcome::Close => {
                    if let Some(picker) = self.ui.picker.as_mut() {
                        picker.dismiss_completion();
                    }
                    return;
                }
                CompletionOutcome::Changed => return,
                CompletionOutcome::Ignored => {}
            }
        }
        let transfer = self
            .ui
            .picker
            .as_ref()
            .is_some_and(|picker| picker.target.is_transfer());
        if transfer {
            self.handle_transfer_picker_key(ev);
            return;
        }
        let mut activate = None;
        let Some(picker) = self.ui.picker.as_mut() else {
            return;
        };
        match ev.key {
            Key::Esc if !ev.ctrl && !ev.alt => {
                self.ui.picker = None;
                return;
            }
            Key::Enter if !ev.ctrl && !ev.alt => {
                activate = picker.filtered.get(picker.selected).copied();
            }
            Key::Up if !ev.ctrl && !ev.alt => {
                picker.move_selected(-1);
            }
            Key::Down if !ev.ctrl && !ev.alt => {
                picker.move_selected(1);
            }
            Key::PageUp if !ev.ctrl && !ev.alt => {
                let step = i32::from(picker.scroll.viewport().max(1));
                picker.move_selected(-step);
            }
            Key::PageDown if !ev.ctrl && !ev.alt => {
                let step = i32::from(picker.scroll.viewport().max(1));
                picker.move_selected(step);
            }
            Key::Tab if !ev.ctrl && !ev.alt && !ev.shift => {
                let _ = picker.accept_selected_completion();
            }
            _ => {
                let before = picker.input.text().to_string();
                if picker.input.handle_key(ev, ticks) && picker.input.text() != before {
                    picker.refilter();
                }
            }
        }
        if let Some(index) = activate {
            self.picker_add(index);
        }
    }

    fn handle_modal_key(&mut self, ctx: &mut Context, ev: KeyEvent) {
        match self.ui.modal {
            Some(Modal::Help) | Some(Modal::About) => {
                if matches!(ev.key, Key::Esc | Key::Enter | Key::Char(' ')) {
                    self.ui.modal = None;
                }
            }
            Some(Modal::Unsaved { .. }) => {
                let outcome = match self.ui.modal.as_mut() {
                    Some(Modal::Unsaved { dialog, .. }) => dialog.handle_key(ev),
                    _ => DialogOutcome::Ignored,
                };
                self.apply_unsaved_outcome(ctx, outcome);
            }
            Some(Modal::Generator(_)) => {
                self.handle_generator_key(ev);
            }
            Some(Modal::Scripts(_)) => {
                self.handle_scripts_key(ev);
            }
            Some(Modal::Variables(_)) => {
                self.handle_variables_key(ev);
            }
            Some(Modal::Triggers(_)) => {
                self.handle_triggers_key(ev);
            }
            Some(Modal::Measurement(_)) => {
                self.handle_measurement_key(ev);
            }
            Some(Modal::ReplaySetup(_)) => {
                self.handle_replay_key(ev);
            }
            Some(Modal::ValueRow(_)) => {
                self.handle_value_row_key(ev);
            }
            Some(Modal::Filter(_)) => {
                self.handle_filter_key(ev);
            }
            Some(Modal::ReferenceOffset { .. }) => match ev.key {
                Key::Esc => self.ui.modal = None,
                Key::Enter => self.execute_modal_action(ctx, ModalAction::ReferenceOffsetApply),
                _ => {
                    if let Some(Modal::ReferenceOffset { input, error }) = self.ui.modal.as_mut()
                        && input.handle_key(ev, self.ui.ticks)
                    {
                        error.clear();
                    }
                }
            },
            Some(Modal::ReplayPlayTo { .. }) => match ev.key {
                Key::Esc => self.ui.modal = None,
                Key::Enter => self.execute_modal_action(ctx, ModalAction::ReplayPlayToApply),
                _ => {
                    if let Some(Modal::ReplayPlayTo { input, error }) = self.ui.modal.as_mut()
                        && input.handle_key(ev, self.ui.ticks)
                    {
                        error.clear();
                    }
                }
            },
            Some(Modal::Buses(_)) => {
                let editing = matches!(
                    &self.ui.modal,
                    Some(Modal::Buses(state)) if state.edit_name.is_some()
                );
                if editing {
                    if ev.key == Key::Esc {
                        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
                            state.edit_name = None;
                            state.error.clear();
                        }
                        return;
                    }
                    if ev.key == Key::Enter {
                        self.commit_bus_rename();
                        return;
                    }
                    if let Some(Modal::Buses(state)) = self.ui.modal.as_mut()
                        && let Some(input) = state.edit_name.as_mut()
                    {
                        input.handle_key(ev, self.ui.ticks);
                    }
                    return;
                }
                let confirming = matches!(
                    &self.ui.modal,
                    Some(Modal::Buses(state)) if state.confirm_remove.is_some()
                );
                if confirming {
                    match ev.key {
                        Key::Esc => self.execute_bus_action(BusHit::CancelRemove),
                        Key::Enter => self.execute_bus_action(BusHit::ConfirmRemove),
                        _ => {}
                    }
                    return;
                }
                match ev.key {
                    Key::Esc => self.execute_bus_action(BusHit::Close),
                    Key::Up => {
                        let count = model::bus_views(&self.session).len();
                        if count > 0
                            && let Some(Modal::Buses(state)) = self.ui.modal.as_mut()
                        {
                            let next = state.selected.saturating_sub(1);
                            state.selected = next;
                            state.detail_scroll = canvat::ScrollState::new();
                        }
                    }
                    Key::Down => {
                        let count = model::bus_views(&self.session).len();
                        if count > 0
                            && let Some(Modal::Buses(state)) = self.ui.modal.as_mut()
                        {
                            let next = (state.selected + 1).min(count - 1);
                            state.selected = next;
                            state.detail_scroll = canvat::ScrollState::new();
                        }
                    }
                    Key::Enter => {
                        self.execute_bus_action(BusHit::AddDescription);
                    }
                    Key::F(5) => self.execute_bus_action(BusHit::RefreshHardware),
                    _ => {}
                }
            }
            None => {}
        }
    }

    fn cycle_focus(&mut self) {
        let geometry = self.ui.dock_geometry.clone();
        let Some(geometry) = geometry else {
            return;
        };
        let mut candidates = Vec::new();
        for slot in &geometry.slots {
            if let Some(pref) = self.ui.dock.slot(slot.id).and_then(|entry| entry.panel) {
                candidates.push(panel_key(&self.session, pref));
            }
        }
        if candidates.is_empty() {
            return;
        }
        let current = self
            .ui
            .focused_table
            .and_then(|key| candidates.iter().position(|candidate| *candidate == key));
        let next = current.map_or(0, |index| (index + 1) % candidates.len());
        let key = candidates[next];
        if matches!(
            key.kind,
            PanelKind::Trace
                | PanelKind::Messages
                | PanelKind::Statistics
                | PanelKind::Spec
                | PanelKind::SomeIp
        ) {
            self.ui.focused_table = Some(key);
        } else {
            self.ui.focused_table = None;
        }
    }

    fn copy_table_selection(&mut self, ctx: &mut Context, key: PanelKey) {
        let Some(table) = self.ui.tables.get(&key) else {
            return;
        };
        let Some(row) = table.selected_row() else {
            return;
        };
        let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
        let text = match key.kind {
            PanelKind::Trace => {
                let rows = self.trace_rows_for(key, &query);
                rows.get(row).map(|row| {
                    format!(
                        "{:.6}\t{}\t{}\t{}\t{}\t{}\t{}",
                        row.t_us as f64 / 1e6,
                        row.bus_name,
                        row.addr,
                        row.name,
                        row.dir,
                        row.len,
                        row.data
                    )
                })
            }
            PanelKind::Messages => self.messages_rows_for(key, &query).get(row).map(|row| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    row.bus_name, row.addr, row.name, row.count, row.cycle_ms, row.data
                )
            }),
            PanelKind::Statistics => model::stats_rows(&self.session).get(row).map(|row| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    row.label,
                    row.bus,
                    row.count,
                    row.min_ms,
                    row.avg_ms,
                    row.max_ms,
                    row.jitter_ms,
                    row.share,
                    row.len
                )
            }),
            PanelKind::Spec => model::spec_rows(&self.session).get(row).map(|row| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    row.name, row.addr, row.bus, row.rule, row.declared, row.measured, row.count
                )
            }),
            PanelKind::SomeIp => model::someip_rows(&self.session).get(row).map(|row| {
                format!(
                    "{:.6}\tETH{}\t{}\t0x{:04X}/0x{:04X}\t{}\t{}",
                    row.t_us as f64 / 1e6,
                    row.bus,
                    row.dir,
                    row.service,
                    row.method,
                    row.fields,
                    row.sd
                )
            }),
            _ => None,
        };
        if let Some(text) = text {
            ctx.set_clipboard(text);
            self.session.status = "已复制所选行".to_string();
        }
    }

    fn handle_mouse(&mut self, ctx: &mut Context, m: MouseEvent) {
        self.ui.pending_text_click =
            matches!(m.kind, MouseKind::Down(MouseButton::Left)).then_some(m);
        if matches!(m.kind, MouseKind::Down(MouseButton::Left))
            && self
                .ui
                .spec_rules
                .as_ref()
                .is_some_and(|editor| editor.editing)
        {
            let on_rules_control = self
                .ui
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(m.x, m.y))
                .is_some_and(|(_, hit)| {
                    matches!(
                        hit,
                        Hit::PanelAction {
                            action: PanelAction::SpecRulesToggle
                                | PanelAction::SpecRulesFocus(_)
                                | PanelAction::SpecRulesApply
                                | PanelAction::SpecRulesCancel,
                            ..
                        }
                    )
                });
            if !on_rules_control && let Some(editor) = self.ui.spec_rules.as_mut() {
                editor.editing = false;
            }
        }
        self.dispatch_mouse(ctx, m);
        self.ui.pending_text_click = None;
    }

    pub(super) fn update_slot_header_hover(&mut self, m: MouseEvent) {
        if !matches!(m.kind, MouseKind::Move) {
            return;
        }
        let mut hovered_header = None;
        let mut hovered_action = None;
        let mut hovered_close = None;
        if self.ui.shell_mode == ShellMode::Standard
            && self.ui.menu.is_none()
            && self.ui.picker.is_none()
            && self.ui.modal.is_none()
            && let Some((_, hit)) = self
                .ui
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(m.x, m.y))
        {
            match hit {
                Hit::SlotHeader(slot) => hovered_header = Some(*slot),
                Hit::PanelAction { key, action } => hovered_action = Some((*key, *action)),
                Hit::SlotClose(slot) => hovered_close = Some(*slot),
                _ => {}
            }
        }
        self.ui.hovered_slot_header = hovered_header;
        self.ui.hovered_panel_action = hovered_action;
        self.ui.hovered_slot_close = hovered_close;
    }

    fn dispatch_mouse(&mut self, ctx: &mut Context, m: MouseEvent) {
        if matches!(m.kind, MouseKind::Move) {
            for table in self.ui.tables.values_mut() {
                table.clear_scrollbar_hover();
            }
            self.update_slot_header_hover(m);
            ctx.reset_cursor();
            // Forward every move to the open dropdown so leaving it clears
            // the hovered item highlight, even when over the top bar.
            if let Some(menu) = self.ui.menu.as_mut() {
                let _ = menu.dropdown.handle_mouse(m);
            }
        }
        if self.handle_menu_bar_mouse(ctx.width, ctx.height, m) {
            return;
        }
        if let Some(result) = self.handle_popup_menu_mouse(m) {
            if let PopupMouseResult::Activate(action) = result {
                self.execute_menu_action(ctx, action);
            }
            return;
        }
        if let Some(ibeam) = self.route_active_text_input_mouse(m) {
            if ibeam {
                ctx.set_cursor(PointerShape::IBeam);
            } else {
                ctx.reset_cursor();
            }
            return;
        }
        if self.ui.picker.is_some() {
            self.handle_picker_mouse(m);
            return;
        }
        if self.ui.modal.is_some() {
            self.handle_modal_mouse(ctx, m);
            return;
        }
        if self.ui.shell_mode == ShellMode::Panel && self.ui.workspace.contains(m.x, m.y) {
            self.handle_panel_mouse(m);
            return;
        }
        if self.handle_scroll_drag_mouse(m) {
            return;
        }
        if matches!(m.kind, MouseKind::Down(_)) {
            if self
                .ui
                .calibration
                .input
                .as_ref()
                .is_some_and(|(_, input)| {
                    input
                        .last_rect()
                        .is_none_or(|rect| !rect.contains(m.x, m.y))
                })
            {
                self.commit_calibration_input();
            }
            if self.ui.panel_input_slot.is_some()
                && self.ui.panel_input.as_ref().is_some_and(|(_, input)| {
                    input
                        .last_rect()
                        .is_none_or(|rect| !rect.contains(m.x, m.y))
                })
            {
                let _ = self.commit_panel_input();
            }
            self.blur_active_input();
        }
        if matches!(m.kind, MouseKind::Move)
            && let Some(chart) = self
                .ui
                .chart_areas
                .values()
                .find(|chart| chart.body.contains(m.x, m.y))
            && let Some(shape) = self.chart_hover_cursor(chart, m)
        {
            ctx.set_cursor(shape);
        }
        // Chart cursor/pan drags keep receiving events outside the plot.
        if self.handle_chart_drag(m) {
            return;
        }
        // Dynamic dock grips (column width, slot resize/reorder/cross-column).
        let dock_consumed = self.handle_dock_mouse(ctx, m);
        if dock_consumed
            && matches!(
                m.kind,
                MouseKind::Down(_) | MouseKind::Drag(_) | MouseKind::Up(_)
            )
        {
            return;
        }
        // Active table drag capture.
        if let Some(key) = self.ui.active_table
            && matches!(m.kind, MouseKind::Drag(_) | MouseKind::Up(_))
        {
            let Some(area) = self.ui.table_areas.get(&key).copied() else {
                self.ui.active_table = None;
                return;
            };
            let event = if let Some(table) = self.ui.tables.get_mut(&key) {
                let event = table.handle_mouse(area, m);
                let layout = table.layout(area);
                table.apply_pointer_shape_mouse(ctx, &layout, m);
                event
            } else {
                None
            };
            if matches!(m.kind, MouseKind::Up(_)) {
                self.ui.active_table = None;
            }
            if let Some(event) = event {
                self.handle_table_event(ctx, key, event);
            }
            return;
        }
        // Table areas get all mouse events before generic hits.
        if let Some((key, area)) = self
            .ui
            .table_areas
            .iter()
            .find(|(_, area)| area.contains(m.x, m.y))
            .map(|(key, area)| (*key, *area))
        {
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                self.ui.focused_table = Some(key);
                self.ui.active_table = Some(key);
            }
            let event = if let Some(table) = self.ui.tables.get_mut(&key) {
                let event = table.handle_mouse(area, m);
                let layout = table.layout(area);
                table.apply_pointer_shape_mouse(ctx, &layout, m);
                event
            } else {
                None
            };
            if let Some(event) = event {
                self.handle_table_event(ctx, key, event);
            }
            return;
        }
        // Chart plots: drag cursors/pans; click places a cursor; wheel zooms.
        if let Some((panel_key, chart)) = self
            .ui
            .chart_areas
            .iter()
            .find(|(_, chart)| chart.plot.contains(m.x, m.y))
            .map(|(key, chart)| (*key, *chart))
        {
            let window = instance_index(&self.session, PanelKind::Graphic, panel_key.id);
            match m.kind {
                MouseKind::Down(MouseButton::Left) => {
                    if let Some(id) = self.chart_cursor_at(&chart, m.fx(), m.fy()) {
                        if let Some(view) = self.ui.chart_views.get_mut(&chart.window_id) {
                            view.active_cursor = Some(id);
                        }
                        self.ui.chart_drag = Some(ChartDrag {
                            window_id: chart.window_id,
                            mode: ChartDragMode::Cursor(id),
                        });
                    } else {
                        self.ui.chart_drag = Some(ChartDrag {
                            window_id: chart.window_id,
                            mode: ChartDragMode::Pan {
                                start_fx: m.fx(),
                                start_end_s: chart.to_us as f64 / 1e6,
                                moved: false,
                            },
                        });
                    }
                }
                MouseKind::Down(MouseButton::Right) => {
                    if let Some(id) = self.chart_cursor_at(&chart, m.fx(), m.fy()) {
                        let window_index = window.unwrap_or(0);
                        let items = vec![
                            MenuItem::action("将视图居中到游标"),
                            MenuItem::separator(),
                            MenuItem::action("移除游标").danger(),
                            MenuItem::action("清除所有游标"),
                        ];
                        let actions = vec![
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Center(id),
                            }),
                            None,
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Remove(id),
                            }),
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Clear,
                            }),
                        ];
                        self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
                    } else {
                        let t_us = Self::chart_time_us_at(&chart, m.fx());
                        let window_index = window.unwrap_or(0);
                        let slice_ready =
                            matches!(self.session.snap.run_mode, crate::app::Mode::Replay)
                                && !self.session.log_path.trim().is_empty()
                                && std::path::Path::new(&self.session.log_path).is_file()
                                && self
                                    .ui
                                    .chart_views
                                    .get(&chart.window_id)
                                    .is_some_and(|view| view.cursors.len() >= 2);
                        let mut items = vec![
                            MenuItem::action("在此添加游标"),
                            MenuItem::action("适配全部数据"),
                            MenuItem::action("清除游标"),
                            MenuItem::action("导出 PNG…"),
                        ];
                        let mut actions = vec![
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Add(t_us),
                            }),
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Fit,
                            }),
                            Some(MenuAction::ChartCursor {
                                window: window_index,
                                action: ChartCursorAction::Clear,
                            }),
                            Some(MenuAction::ChartExportPng { key: panel_key }),
                        ];
                        if slice_ready {
                            items.push(MenuItem::action("将原始日志裁剪到 A/B…"));
                            actions.push(Some(MenuAction::ChartSliceLog {
                                window: window_index,
                            }));
                        }
                        items.push(MenuItem::separator());
                        actions.push(None);
                        if self.session.reference.is_some() {
                            items.push(MenuItem::action("参考偏移…"));
                            actions.push(Some(MenuAction::ChartReference {
                                window: window_index,
                                action: ChartReferenceAction::EditOffset,
                            }));
                            items.push(MenuItem::action("清除参考"));
                            actions.push(Some(MenuAction::ChartReference {
                                window: window_index,
                                action: ChartReferenceAction::Clear,
                            }));
                        } else {
                            items.push(MenuItem::action("加载参考日志…"));
                            actions.push(Some(MenuAction::ChartReference {
                                window: window_index,
                                action: ChartReferenceAction::LoadLog,
                            }));
                            items.push(MenuItem::action("加载参考 CSV…"));
                            actions.push(Some(MenuAction::ChartReference {
                                window: window_index,
                                action: ChartReferenceAction::LoadCsv,
                            }));
                        }
                        self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
                    }
                }
                MouseKind::ScrollUp | MouseKind::ScrollDown => {
                    if m.shift && chart.max_lane_scroll > 0 {
                        let delta = if m.kind == MouseKind::ScrollUp { -1 } else { 1 };
                        self.scroll_chart_lanes(chart.window_id, delta);
                        return;
                    }
                    let window_s = self
                        .session
                        .graphics
                        .get(window.unwrap_or(0))
                        .map(|cfg| cfg.time_window_s)
                        .unwrap_or(10.0);
                    let window_s = super::chart::nearest_chart_window(window_s);
                    let next_window =
                        super::chart::step_chart_window(window_s, m.kind == MouseKind::ScrollUp);
                    let old_end = chart.to_us as f64 / 1e6;
                    let frac = if chart.plot.w <= 1 {
                        0.5
                    } else {
                        ((m.fx() - chart.plot.x as f32)
                            / chart.plot.w.saturating_sub(1).max(1) as f32)
                            .clamp(0.0, 1.0)
                    };
                    let at = old_end - window_s + f64::from(frac) * window_s;
                    let next_end = at + (1.0 - f64::from(frac)) * next_window;
                    if let Some(index) = window {
                        self.session.graphics[index].time_window_s = next_window;
                        let window_id = self.session.graphics[index].id;
                        let bounds = model::chart_data_bounds(&self.session, index);
                        let view = self.ui.chart_views.entry(window_id).or_default();
                        if view.end_s.is_some() {
                            let first_s =
                                bounds.map(|(first, _)| first as f64 / 1e6).unwrap_or(0.0);
                            let last_s = bounds
                                .map(|(_, last)| last as f64 / 1e6)
                                .unwrap_or(next_end);
                            let min_end = first_s + next_window;
                            let max_end = last_s.max(min_end);
                            view.end_s = Some(next_end.clamp(min_end, max_end));
                        }
                    }
                }
                _ => {}
            }
            let _ = chart;
            return;
        }
        // Wheel over a Graphic legend/axis row scrolls stacked lanes when the
        // panel has more lanes than fit in its chart height.
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
            && let Some(chart) = self
                .ui
                .chart_areas
                .values()
                .find(|chart| chart.body.contains(m.x, m.y) && chart.max_lane_scroll > 0)
        {
            let delta = if m.kind == MouseKind::ScrollUp { -1 } else { 1 };
            self.scroll_chart_lanes(chart.window_id, delta);
            return;
        }
        // Wheel over custom-scrolling panels.
        if matches!(
            m.kind,
            MouseKind::ScrollUp
                | MouseKind::ScrollDown
                | MouseKind::ScrollLeft
                | MouseKind::ScrollRight
        ) {
            if let Some(key) = self.panel_key_at(m.x, m.y)
                && let Some(scroll) = self.ui.scrolls.get_mut(&key)
                && scroll.handle_wheel(m)
                && key.kind == PanelKind::Write
            {
                self.ui.auto_follow.insert(key, false);
            }
            return;
        }
        if matches!(m.kind, MouseKind::Move) {
            return;
        }
        if let MouseKind::Down(button) = m.kind {
            let found = self
                .ui
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(m.x, m.y))
                .map(|(rect, hit)| (*rect, hit.clone()));
            if let Some((rect, hit)) = found {
                self.ui.last_hit_rect = Some(rect);
                self.activate_hit(ctx, hit, m, button);
            }
        }
    }

    /// Route a mouse event to the open popup menu through canvat's
    /// `DropdownButton`, which owns trigger press/release, press-drag-release
    /// selection and outside cancellation. Returns `None` when no menu is open.
    fn handle_popup_menu_mouse(&mut self, m: MouseEvent) -> Option<PopupMouseResult> {
        let restart_context = {
            let menu = self.ui.menu.as_ref()?;
            matches!(m.kind, MouseKind::Down(MouseButton::Right))
                && !menu.dropdown.menu().contains_point(m.x, m.y)
        };
        if restart_context {
            // A right click elsewhere dismisses the current menu and falls
            // through to the clicked target so its own context menu opens in
            // one action instead of needing a separate dismissal click.
            self.ui.close_menu();
            return None;
        }
        let outcome = self.ui.menu.as_mut()?.dropdown.handle_mouse(m);
        match outcome {
            DropdownOutcome::Activate(path) => {
                let action = self.ui.menu.as_ref().and_then(|menu| {
                    let index = path.root_index()?;
                    (path.len() == 1)
                        .then(|| menu.actions.get(index).cloned().flatten())
                        .flatten()
                });
                self.ui.close_menu();
                Some(match action {
                    Some(action) => PopupMouseResult::Activate(action),
                    None => PopupMouseResult::Consumed,
                })
            }
            DropdownOutcome::Close => {
                self.ui.close_menu();
                Some(PopupMouseResult::Consumed)
            }
            DropdownOutcome::Ignored | DropdownOutcome::Open | DropdownOutcome::Changed => {
                Some(PopupMouseResult::Consumed)
            }
        }
    }

    fn apply_dropdown_outcome(&mut self, ctx: &mut Context, outcome: DropdownOutcome) {
        match outcome {
            DropdownOutcome::Activate(path) => {
                let action = self.ui.menu.as_ref().and_then(|menu| {
                    let index = path.root_index()?;
                    (path.len() == 1)
                        .then(|| menu.actions.get(index).cloned().flatten())
                        .flatten()
                });
                self.ui.close_menu();
                if let Some(action) = action {
                    self.execute_menu_action(ctx, action);
                }
            }
            DropdownOutcome::Close => self.ui.close_menu(),
            DropdownOutcome::Ignored | DropdownOutcome::Open | DropdownOutcome::Changed => {}
        }
    }

    fn blur_active_input(&mut self) {
        if let Some((key, input)) = self.ui.active_input.take() {
            let text = input.text().to_string();
            self.ui.queries.insert(key, text);
        }
    }

    fn activate_hit(&mut self, ctx: &mut Context, hit: Hit, m: MouseEvent, button: MouseButton) {
        match hit {
            Hit::ToolbarMenu(menu, anchor) => {
                if button == MouseButton::Left {
                    self.open_toolbar_menu(ctx, menu, anchor, Some(m));
                } else if button == MouseButton::Right && matches!(menu, ToolbarMenu::ReplayPlayFor)
                {
                    self.open_toolbar_menu(ctx, menu, anchor, None);
                }
            }
            Hit::Toolbar(action) => {
                if button == MouseButton::Left {
                    self.execute_menu_action(ctx, action);
                }
            }
            Hit::Calibration(action) => {
                if button == MouseButton::Left {
                    self.execute_calibration_action(action);
                }
            }
            Hit::SlotClose(slot) => {
                if button == MouseButton::Left {
                    self.close_dock_slot(slot);
                }
            }
            Hit::ColumnCommand(action) => {
                if button == MouseButton::Left {
                    self.execute_column_action(action);
                }
            }
            Hit::SlotHeader(slot) => {
                if button == MouseButton::Left {
                    let anchor = self
                        .ui
                        .dock_geometry
                        .as_ref()
                        .and_then(|geometry| geometry.slot_rect(slot))
                        .map(|rect| Rect::new(rect.x, rect.y, 1, 1))
                        .unwrap_or(Rect::new(0, 1, 1, 1));
                    let trigger = self.ui.last_hit_rect.unwrap_or(anchor);
                    self.open_slot_menu(ctx, slot, anchor, trigger, m);
                }
            }
            Hit::PanelAction { key, action } => {
                if button == MouseButton::Left {
                    match action {
                        PanelAction::GraphicExportPng => self.export_chart_png(ctx, key),
                        PanelAction::GraphicExportRangeCsv => self.export_chart_range_csv(ctx, key),
                        _ => self.panel_action(key, action),
                    }
                }
            }
            Hit::PanelFilter { key } => {
                if button == MouseButton::Left {
                    self.open_filter_modal(key);
                }
            }
            Hit::SlotPanelWidget { slot, page, id } => {
                if button == MouseButton::Left {
                    self.press_panel_widget_on_page(Some(page), Some(slot), &id);
                }
            }
            Hit::ReplayBar(action) => match action {
                ReplayBarAction::PlayFor => {
                    if button == MouseButton::Left {
                        self.handle_replay_bar_action(action, m.fx());
                    } else if button == MouseButton::Right {
                        let anchor = self.ui.last_hit_rect.unwrap_or(Rect::new(m.x, m.y, 1, 1));
                        self.open_toolbar_menu(ctx, ToolbarMenu::ReplayPlayFor, anchor, None);
                    }
                }
                _ => {
                    if button == MouseButton::Left {
                        self.handle_replay_bar_action(action, m.fx());
                    }
                }
            },
            Hit::Search { key } => {
                if button == MouseButton::Left {
                    let text = self.ui.queries.get(&key).cloned().unwrap_or_default();
                    let mut input = TextInputState::with_text(text);
                    input.move_line_edge(1, true, false);
                    self.ui.active_input = Some((key, input));
                    self.ui.focused_table = None;
                    self.position_started_text_input();
                }
            }
            Hit::Row { key, index } => {
                if button == MouseButton::Left {
                    self.ui.focused_table = None;
                }
                self.context_row_hit(ctx, key, index, m, button);
            }
            Hit::WriteLine { key, text } => {
                if button == MouseButton::Right {
                    self.open_write_context_menu(ctx, key, Some(&text), m);
                } else if button == MouseButton::Left && m.clicks >= 2 {
                    if let Some(id) = super::model::write_hex_ids(&text).first().copied() {
                        self.jump_to_trace_id(id);
                    } else {
                        self.session.status = "输出日志行没有可跳转的 0x 地址".to_string();
                    }
                }
            }
            Hit::WriteArea { key } if button == MouseButton::Right => {
                self.open_write_context_menu(ctx, key, None, m);
            }
            Hit::ChartLegend { key, index } if button == MouseButton::Right => {
                self.open_chart_legend_menu(ctx, key, index, m);
            }
            _ => {}
        }
    }

    fn context_row_hit(
        &mut self,
        ctx: &mut Context,
        key: PanelKey,
        index: usize,
        m: MouseEvent,
        button: MouseButton,
    ) {
        let window = instance_index(&self.session, key.kind, key.id).unwrap_or(0);
        match key.kind {
            PanelKind::Values => {
                let view = model::values_view(&self.session, window, "");
                let Some(card) = view.rows.get(index) else {
                    return;
                };
                if button == MouseButton::Right {
                    let items = vec![
                        MenuItem::action("设置…（色段、小数位）"),
                        MenuItem::action("切换条（无 / 范围 / 色段）"),
                        MenuItem::action("上移"),
                        MenuItem::action("下移"),
                        MenuItem::separator(),
                        MenuItem::action("删除行").danger(),
                    ];
                    let actions = vec![
                        Some(MenuAction::ValuesRow {
                            window,
                            key: card.key.clone(),
                            action: RowAction::Settings,
                        }),
                        Some(MenuAction::ValuesRow {
                            window,
                            key: card.key.clone(),
                            action: RowAction::ToggleBar,
                        }),
                        Some(MenuAction::ValuesRow {
                            window,
                            key: card.key.clone(),
                            action: RowAction::MoveUp,
                        }),
                        Some(MenuAction::ValuesRow {
                            window,
                            key: card.key.clone(),
                            action: RowAction::MoveDown,
                        }),
                        None,
                        Some(MenuAction::ValuesRow {
                            window,
                            key: card.key.clone(),
                            action: RowAction::Remove,
                        }),
                    ];
                    self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
                }
            }
            PanelKind::State => {
                let view = model::state_view(&self.session, window);
                let Some(row) = view.rows.get(index) else {
                    return;
                };
                if button == MouseButton::Right {
                    let items = vec![MenuItem::action("删除行").danger()];
                    let actions = vec![Some(MenuAction::StateRow {
                        window,
                        key: row.key.clone(),
                    })];
                    self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
                }
            }
            PanelKind::SomeIp => {}
            _ => {}
        }
    }

    fn chart_time_us_at(chart: &ChartArea, fx: f32) -> u64 {
        let plot_w = chart.plot.w.saturating_sub(1).max(1) as f32;
        let rel = ((fx - chart.plot.x as f32) / plot_w).clamp(0.0, 1.0);
        (chart.from_us as f64 + f64::from(rel) * chart.to_us.saturating_sub(chart.from_us) as f64)
            as u64
    }

    fn chart_hover_cursor(&self, chart: &ChartArea, m: MouseEvent) -> Option<PointerShape> {
        (chart.plot.contains(m.x, m.y) && self.chart_cursor_at(chart, m.fx(), m.fy()).is_some())
            .then_some(PointerShape::ResizeHorizontal)
    }

    fn chart_cursor_at(&self, chart: &ChartArea, fx: f32, fy: f32) -> Option<u64> {
        if fy < chart.plot.y as f32 || fy > chart.plot.bottom() as f32 {
            return None;
        }
        let view = self.ui.chart_views.get(&chart.window_id)?;
        let plot_w = chart.plot.w.saturating_sub(1).max(1) as f32;
        let span = chart.to_us.saturating_sub(chart.from_us).max(1) as f64;
        let mut best: Option<(f32, u64)> = None;
        for cursor in &view.cursors {
            if cursor.t_us < chart.from_us || cursor.t_us > chart.to_us {
                continue;
            }
            let rel = (cursor.t_us.saturating_sub(chart.from_us) as f64 / span) as f32;
            let x = chart.plot.x as f32 + rel * plot_w;
            let distance = (fx - x).abs();
            if distance <= 1.25 && best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, cursor.id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn scroll_chart_lanes(&mut self, window_id: u32, delta: i32) {
        let max = self
            .ui
            .chart_areas
            .values()
            .find(|chart| chart.window_id == window_id)
            .map(|chart| chart.max_lane_scroll as usize)
            .unwrap_or(0);
        if max == 0 {
            return;
        }
        let view = self.ui.chart_views.entry(window_id).or_default();
        view.lane_scroll = super::chart::scroll_stacked_lane(view.lane_scroll, delta, max);
    }

    fn add_chart_cursor(&mut self, window_id: u32, t_us: u64) {
        let view = self.ui.chart_views.entry(window_id).or_default();
        if let Some(existing) = view
            .cursors
            .iter()
            .find(|cursor| cursor.t_us.abs_diff(t_us) <= 1_000)
        {
            view.active_cursor = Some(existing.id);
            return;
        }
        let id = view.next_cursor.max(1);
        view.next_cursor = id + 1;
        view.cursors.push(ChartCursor { id, t_us });
        view.active_cursor = Some(id);
    }

    fn fit_chart_window(&mut self, window: usize) {
        let Some((first, last)) = model::chart_data_bounds(&self.session, window) else {
            return;
        };
        if last <= first {
            return;
        }
        let span = super::chart::fit_chart_window_span((last - first) as f64 / 1e6);
        let Some(cfg) = self.session.graphics.get_mut(window) else {
            return;
        };
        cfg.time_window_s = span;
        let id = cfg.id;
        let view = self.ui.chart_views.entry(id).or_default();
        view.end_s = None;
    }

    fn handle_chart_drag(&mut self, m: MouseEvent) -> bool {
        let Some(drag) = self.ui.chart_drag.clone() else {
            return false;
        };
        let Some(chart) = self
            .ui
            .chart_areas
            .values()
            .find(|chart| chart.window_id == drag.window_id)
            .copied()
        else {
            self.ui.chart_drag = None;
            return false;
        };
        let plot_w = chart.plot.w.saturating_sub(1).max(1) as f32;
        match (drag.mode.clone(), m.kind) {
            (ChartDragMode::Cursor(id), MouseKind::Drag(MouseButton::Left))
            | (ChartDragMode::Cursor(id), MouseKind::Up(MouseButton::Left)) => {
                let t_us = Self::chart_time_us_at(&chart, m.fx());
                if let Some(view) = self.ui.chart_views.get_mut(&drag.window_id)
                    && let Some(cursor) = view.cursors.iter_mut().find(|c| c.id == id)
                {
                    cursor.t_us = t_us;
                }
                if matches!(m.kind, MouseKind::Up(MouseButton::Left)) {
                    self.ui.chart_drag = None;
                }
                true
            }
            (
                ChartDragMode::Pan {
                    start_fx,
                    start_end_s,
                    moved,
                },
                MouseKind::Drag(MouseButton::Left),
            )
            | (
                ChartDragMode::Pan {
                    start_fx,
                    start_end_s,
                    moved,
                },
                MouseKind::Up(MouseButton::Left),
            ) => {
                let dx = m.fx() - start_fx;
                let moved = moved || dx.abs() >= 0.5;
                if moved {
                    let Some(index) = self
                        .session
                        .graphics
                        .iter()
                        .position(|cfg| cfg.id == drag.window_id)
                    else {
                        self.ui.chart_drag = None;
                        return true;
                    };
                    let window_s = self
                        .session
                        .graphics
                        .get(index)
                        .map(|cfg| cfg.time_window_s)
                        .unwrap_or(10.0)
                        .max(super::chart::MIN_CHART_WINDOW_S);
                    let delta = -f64::from(dx) / f64::from(plot_w) * window_s;
                    let bounds = model::chart_data_bounds(&self.session, index);
                    let first_s = bounds.map(|(first, _)| first as f64 / 1e6).unwrap_or(0.0);
                    let last_s = bounds
                        .map(|(_, last)| last as f64 / 1e6)
                        .unwrap_or(start_end_s);
                    let min_end = first_s + window_s;
                    let max_end = last_s.max(min_end);
                    let next_end = (start_end_s + delta).clamp(min_end, max_end);
                    let view = self.ui.chart_views.entry(drag.window_id).or_default();
                    // Panning holds the view at the dragged position; only the
                    // explicit Live control returns to live follow mode.
                    view.end_s = Some(next_end);
                }
                if matches!(m.kind, MouseKind::Up(MouseButton::Left)) {
                    self.ui.chart_drag = None;
                } else {
                    self.ui.chart_drag = Some(ChartDrag {
                        window_id: drag.window_id,
                        mode: ChartDragMode::Pan {
                            start_fx,
                            start_end_s,
                            moved,
                        },
                    });
                }
                true
            }
            _ => true,
        }
    }

    fn chart_window_keys(&self, window: usize) -> Vec<crate::observe::SigKey> {
        self.session
            .graphics
            .get(window)
            .map(|cfg| {
                cfg.signals
                    .iter()
                    .map(|signal| signal.key.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn load_chart_reference_log(&mut self, ctx: &mut Context, window: usize) {
        let Some(path) = NativeApp::pick_open_path(
            ctx,
            "加载参考日志",
            vec![
                ("录制文件 (*.asc *.blf)", "*.asc;*.blf"),
                ("ASC (*.asc)", "*.asc"),
                ("BLF (*.blf)", "*.blf"),
            ],
        ) else {
            return;
        };
        let keys = self.chart_window_keys(window);
        let path_text = path.to_string_lossy().into_owned();
        match crate::reference::load(&path_text, &keys, &self.session) {
            Ok(run) => {
                self.session.status = format!("已加载参考 {}", run.name);
                self.session.reference = Some(run);
                self.session.reference_rev = self.session.reference_rev.wrapping_add(1);
            }
            Err(error) => {
                self.session.fail(error);
            }
        }
    }

    fn export_chart_png(&mut self, ctx: &mut Context, key: PanelKey) {
        if self.session.graphics.is_empty()
            || instance_index(&self.session, PanelKind::Graphic, key.id).is_none()
        {
            return;
        }
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let initial = format!("signals-{stamp}.png");
        let Some(path) = pick_save_path(ctx, "导出信号曲线 PNG", &initial, "png") else {
            return;
        };
        match self.write_chart_png(&path, ctx.width, ctx.height, key) {
            Ok(()) => {
                self.session.status = format!("信号曲线已导出：{}", path.display());
            }
            Err(error) => {
                self.session.fail(error);
            }
        }
    }

    fn write_chart_png(
        &mut self,
        path: &std::path::Path,
        width: u16,
        height: u16,
        key: PanelKey,
    ) -> Result<(), String> {
        let width = width.max(40);
        let height = height.max(8);
        let mut buffer = canvat::Buffer::new(width, height);
        {
            let mut view = buffer.view();
            super::draw::draw_ui(&self.session, &mut self.ui, &mut view);
        }
        let p = super::theme::palette();
        let options = canvat::RenderOptions::default().background(p.background);
        let image = canvat::render_buffer(&buffer, &options)
            .map_err(|error| format!("信号曲线导出失败：{error}"))?;
        // Prefer just the visible Graphic panel (without its slot header); if
        // no Graphic slot is visible, fall back to the whole window frame.
        let slot = self
            .ui
            .dock
            .panel_slot(PanelRef {
                kind: PanelKind::Graphic,
                id: key.id,
            })
            .and_then(|id| {
                self.ui
                    .dock_geometry
                    .as_ref()
                    .and_then(|geometry| geometry.slot_rect(id))
            });
        let cropped = slot.and_then(|rect| {
            if rect.h <= 1 {
                return None;
            }
            let cell_w = image.width() / u32::from(width);
            let cell_h = image.height() / u32::from(height);
            if cell_w == 0 || cell_h == 0 {
                return None;
            }
            let x = u32::from(rect.x) * cell_w;
            let y = u32::from(rect.y + 1) * cell_h;
            let w = u32::from(rect.w) * cell_w;
            let h = u32::from(rect.h - 1) * cell_h;
            if x + w > image.width() || y + h > image.height() || w == 0 || h == 0 {
                return None;
            }
            let rgba = image.to_rgba();
            let stride = image.width() as usize * 4;
            let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
            for row in 0..h {
                let start = (y + row) as usize * stride + x as usize * 4;
                let end = start + w as usize * 4;
                pixels.extend_from_slice(&rgba[start..end]);
            }
            canvat::Image::from_rgba(w, h, pixels).ok()
        });
        match cropped {
            Some(cropped) => cropped
                .save_png(path)
                .map_err(|error| format!("信号曲线导出失败：{error}")),
            None => image
                .save_png(path)
                .map_err(|error| format!("信号曲线导出失败：{error}")),
        }
    }

    fn filtered_chart_keys(&self, key: PanelKey) -> Vec<crate::observe::SigKey> {
        let Some(window) = instance_index(&self.session, PanelKind::Graphic, key.id) else {
            return Vec::new();
        };
        let Some(cfg) = self.session.graphics.get(window) else {
            return Vec::new();
        };
        let query = self
            .ui
            .queries
            .get(&key)
            .map(|text| text.trim().to_lowercase())
            .unwrap_or_default();
        let mfilter =
            super::measurement::window_filter(&self.ui, key).filter(|filter| !filter.is_empty());
        let advanced = self.ui.panel_filters.get(&key);
        cfg.signals
            .iter()
            .filter(|signal| {
                if let Some(filter) = &mfilter
                    && !filter.matches(super::measurement::signal_filter_target(
                        &self.session,
                        &signal.key,
                    ))
                {
                    return false;
                }
                let (name, bus, path, unit) =
                    model::signal_display_meta(&self.session, &signal.key);
                if !query.is_empty()
                    && !name.to_lowercase().contains(&query)
                    && !bus.to_lowercase().contains(&query)
                    && !path.to_lowercase().contains(&query)
                    && !unit.to_lowercase().contains(&query)
                {
                    return false;
                }
                advanced.is_none_or(|filter| {
                    super::filter::matches_signal_meta(filter, &name, &name, &bus, &path, &unit)
                })
            })
            .map(|signal| signal.key.clone())
            .collect()
    }

    fn export_chart_range_csv(&mut self, ctx: &mut Context, key: PanelKey) {
        let Some(window) = instance_index(&self.session, PanelKind::Graphic, key.id) else {
            return;
        };
        let Some(cfg) = self.session.graphics.get(window) else {
            return;
        };
        let Some(view) = self.ui.chart_views.get(&cfg.id) else {
            return;
        };
        let (Some(a), Some(b)) = (view.cursors.first(), view.cursors.get(1)) else {
            self.session.fail("范围导出需要在信号曲线上放置游标 A 和 B");
            return;
        };
        let from_us = a.t_us.min(b.t_us);
        let to_us = a.t_us.max(b.t_us);
        if to_us <= from_us {
            self.session.fail("范围导出：游标 B 必须不同于游标 A");
            return;
        }
        let keys = self.filtered_chart_keys(key);
        if keys.is_empty() {
            self.session.fail("范围导出：没有可见的信号曲线信号");
            return;
        }
        let initial = format!(
            "signals-{:.3}-{:.3}.csv",
            from_us as f64 / 1e6,
            to_us as f64 / 1e6
        );
        let Some(path) = pick_save_path(ctx, "导出信号范围 CSV", &initial, "csv") else {
            return;
        };
        let path_text = path.to_string_lossy().into_owned();
        let exact_ready = matches!(self.session.snap.run_mode, crate::app::Mode::Replay)
            && !self.session.log_path.trim().is_empty()
            && std::path::Path::new(&self.session.log_path).is_file();
        let labels: Vec<String> = keys
            .iter()
            .map(|key| {
                let (name, bus, _, _) = model::signal_display_meta(&self.session, key);
                format!("{bus}:{name}")
            })
            .collect();
        let request = crate::exact::ExactRequest {
            from_us,
            to_us,
            point_budget: 0,
            keys: keys.clone(),
            cursors: Vec::new(),
            stats_range: None,
        };
        let context = crate::exact::capture_context(&self.session);
        if exact_ready {
            let Some(context) = context else {
                let _ = std::fs::remove_file(&path_text);
                self.session.fail("精确范围导出失败：精确解码上下文不可用");
                return;
            };
            let index = match crate::log::time_index::LogTimeIndex::build(&self.session.log_path) {
                Ok(index) => index,
                Err(error) => {
                    let _ = std::fs::remove_file(&path_text);
                    self.session.fail(format!("精确范围索引失败：{error}"));
                    return;
                }
            };
            let snapshot = self.session.snap.clone();
            let extra: Vec<crate::exact::ExtraCsvColumn<'_>> = keys
                .iter()
                .filter_map(|key| {
                    let sub = snapshot.subs.iter().find(|sub| &sub.key == key)?;
                    Some(crate::exact::ExtraCsvColumn {
                        key: key.clone(),
                        samples: sub.recent.as_ref(),
                        complete: sub.recent_complete,
                    })
                })
                .collect();
            match crate::exact::export_exact_window_csv(
                &index, &context, &request, &labels, &extra, &path_text,
            ) {
                Ok((rows, columns, 0)) => {
                    self.session.status =
                        format!("已将 {rows} 个精确采样 × {columns} 个信号导出到 {path_text}");
                }
                Ok((rows, columns, extra_cols)) => {
                    self.session.status = format!(
                        "已将 {rows} 行 × {columns} 个信号（{extra_cols} 个运行时）导出到 {path_text}"
                    );
                }
                Err(error) => {
                    let _ = std::fs::remove_file(&path_text);
                    self.session.fail(format!("精确范围导出失败：{error}"));
                }
            }
            return;
        }
        let snapshot = self.session.snap.clone();
        let inputs: Vec<crate::exact::RecentWindowInput<'_>> = snapshot
            .subs
            .iter()
            .map(|sub| crate::exact::RecentWindowInput {
                key: sub.key.clone(),
                recent: sub.recent.as_ref(),
                complete: sub.recent_complete,
            })
            .collect();
        match crate::exact::export_recent_window_csv(
            &request,
            &inputs,
            context.as_deref(),
            &labels,
            &path_text,
        ) {
            Ok((rows, columns)) => {
                self.session.status =
                    format!("已将 {rows} 个精确采样 × {columns} 个信号导出到 {path_text}");
            }
            Err(error) => {
                let _ = std::fs::remove_file(&path_text);
                self.session.fail(format!("精确范围导出失败：{error}"));
            }
        }
    }

    /// Slices raw frames in the A/B interval from the active replay log into
    /// a new ASC/BLF/PCAP file using the same sparse index and stream reader
    /// as the exact chart window. Keeps the output format matching the source.
    fn slice_chart_range_log(&mut self, ctx: &mut Context, window: usize) {
        let Some(cfg) = self.session.graphics.get(window) else {
            return;
        };
        let Some(view) = self.ui.chart_views.get(&cfg.id) else {
            self.session
                .fail("原始日志裁剪需要在信号曲线上放置游标 A 和 B");
            return;
        };
        let (Some(a), Some(b)) = (view.cursors.first(), view.cursors.get(1)) else {
            self.session
                .fail("原始日志裁剪需要在信号曲线上放置游标 A 和 B");
            return;
        };
        let from_us = a.t_us.min(b.t_us);
        let to_us = a.t_us.max(b.t_us);
        if to_us <= from_us {
            self.session.fail("原始日志裁剪：游标 B 必须不同于游标 A");
            return;
        }
        let source = self.session.log_path.trim().to_string();
        if !matches!(self.session.snap.run_mode, crate::app::Mode::Replay)
            || source.is_empty()
            || !std::path::Path::new(&source).is_file()
        {
            self.session.fail("原始日志裁剪需要已加载的回放日志文件");
            return;
        }
        let ext = std::path::Path::new(&source)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .filter(|ext| matches!(ext.as_str(), "asc" | "blf" | "pcap"))
            .unwrap_or_else(|| "asc".to_string());
        let initial = format!(
            "slice-{:.3}-{:.3}.{}",
            from_us as f64 / 1e6,
            to_us as f64 / 1e6,
            ext
        );
        let Some(path) = pick_save_path(ctx, "将原始日志裁剪到 A/B", &initial, &ext) else {
            return;
        };
        let text = path.to_string_lossy().into_owned();
        match crate::log::time_index::LogTimeIndex::build(&source) {
            Ok(index) => {
                match crate::log::time_index::slice_log_window(&index, from_us, to_us, &text) {
                    Ok(frames) => {
                        self.session.status = format!("已将 {frames} 个原始帧裁剪到 {text}");
                    }
                    Err(error) => self.session.fail(format!("原始日志裁剪失败：{error}")),
                }
            }
            Err(error) => self.session.fail(format!("原始日志裁剪索引失败：{error}")),
        }
    }

    fn load_chart_reference_csv(&mut self, ctx: &mut Context, window: usize) {
        let Some(path) =
            NativeApp::pick_open_path(ctx, "加载参考 CSV", vec![("对齐信号 CSV (*.csv)", "*.csv")])
        else {
            return;
        };
        let keys = self.chart_window_keys(window);
        match read_reference_csv(&path, &keys, &self.session) {
            Ok(run) => {
                self.session.status = format!("已加载参考 {}", run.name);
                self.session.reference = Some(run);
                self.session.reference_rev = self.session.reference_rev.wrapping_add(1);
            }
            Err(error) => {
                self.session.fail(error);
            }
        }
    }

    fn open_write_context_menu(
        &mut self,
        ctx: &mut Context,
        key: PanelKey,
        text: Option<&str>,
        m: MouseEvent,
    ) {
        let (items, actions) = write_context_items(key, text);
        self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
    }

    /// Focuses a Trace panel and applies the quick query for a CAN id from a
    /// Write line (`id:0x…`). If the current layout has no Trace slot, the
    /// first slot is pointed at the Trace window; a different maximized panel
    /// is restored so the filtered Trace is actually visible.
    fn jump_to_trace_id(&mut self, id: u32) {
        let query = format!("id:0x{id:X}");
        let trace_ref = first_ref(&self.session, PanelKind::Trace);
        let slot = self.ui.dock.visible_slot_ids().into_iter().find(|id| {
            self.ui
                .dock
                .slot(*id)
                .and_then(|entry| entry.panel)
                .is_some_and(|pref| pref.kind == PanelKind::Trace)
        });
        let target_slot = if let Some(slot) = slot {
            slot
        } else {
            let first = self
                .ui
                .dock
                .visible_slot_ids()
                .into_iter()
                .next()
                .unwrap_or_else(|| {
                    self.ui.dock.columns[0].slots.push(DockSlot {
                        id: SlotId(self.ui.dock.next_slot),
                        panel: None,
                        weight: DEFAULT_SLOT_WEIGHT,
                        collapsed: false,
                    });
                    self.ui.dock.next_slot = self.ui.dock.next_slot.saturating_add(1);
                    self.ui.dock.columns[0].slots[0].id
                });
            self.ui.dock.set_panel(first, trace_ref);
            first
        };
        if self.ui.maximized_slot.is_some() && self.ui.maximized_slot != Some(target_slot) {
            self.ui.maximized_slot = None;
        }
        let key = PanelKey {
            kind: PanelKind::Trace,
            id: trace_ref.id,
        };
        self.ui.queries.insert(key, query.clone());
        self.ui.trace_cache.remove(&key);
        self.ui.active_input = None;
        self.session.status = format!("输出日志跳转：在报文列表中筛选 {query}");
    }

    fn write_write_log_to(&self, key: PanelKey, path: &str) -> Result<usize, String> {
        let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
        let rows = model::write_rows_filtered(&self.session, &query);
        if rows.is_empty() {
            return Err(if query.trim().is_empty() {
                "输出日志为空".to_string()
            } else {
                "输出日志过滤器未匹配任何行".to_string()
            });
        }
        let text = model::write_log_csv(&rows);
        std::fs::write(path, text).map_err(|error| format!("输出日志导出失败：{error}"))?;
        Ok(rows.len())
    }

    fn export_write_log_csv(&mut self, ctx: &mut Context, key: PanelKey) {
        let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
        if model::write_rows_filtered(&self.session, &query).is_empty() {
            self.session.fail(if query.trim().is_empty() {
                "输出日志为空"
            } else {
                "输出日志过滤器未匹配任何行"
            });
            return;
        }
        let initial = if query.trim().is_empty() {
            "write-log.csv".to_string()
        } else {
            "write-log-filtered.csv".to_string()
        };
        let Some(path) = pick_save_path(ctx, "导出输出日志 CSV", &initial, "csv") else {
            return;
        };
        let path_text = path.to_string_lossy().into_owned();
        match self.write_write_log_to(key, &path_text) {
            Ok(lines) => {
                self.session.status = format!("已将 {lines} 行输出日志导出到 {path_text}");
            }
            Err(error) => self.session.fail(error),
        }
    }

    fn open_chart_legend_menu(
        &mut self,
        ctx: &mut Context,
        key: PanelKey,
        index: usize,
        m: MouseEvent,
    ) {
        let window = instance_index(&self.session, key.kind, key.id).unwrap_or(0);
        let Some(cfg) = self.session.graphics.get(window) else {
            return;
        };
        let Some(signal) = cfg.signals.get(index) else {
            return;
        };
        let signal_key = signal.key.clone();
        let mode = signal.y_mode;
        let plot = signal.plot;
        let mut items = vec![
            MenuItem::action("添加到数值"),
            MenuItem::action("添加到状态"),
            MenuItem::separator(),
            MenuItem::section("模式"),
        ];
        let mut actions = vec![
            Some(MenuAction::ChartSignal {
                window,
                key: signal_key.clone(),
                action: ChartSignalAction::AddValues,
            }),
            Some(MenuAction::ChartSignal {
                window,
                key: signal_key.clone(),
                action: ChartSignalAction::AddState,
            }),
            None,
            None,
        ];
        items.push(MenuItem::action(format!(
            "{}绘制曲线",
            if plot { "● " } else { "  " }
        )));
        actions.push(Some(MenuAction::ChartSignal {
            window,
            key: signal_key.clone(),
            action: ChartSignalAction::SetPlot(!plot),
        }));
        items.push(MenuItem::separator());
        actions.push(None);
        items.push(MenuItem::action("上移"));
        actions.push(Some(MenuAction::ChartSignal {
            window,
            key: signal_key.clone(),
            action: ChartSignalAction::MoveUp,
        }));
        items.push(MenuItem::action("下移"));
        actions.push(Some(MenuAction::ChartSignal {
            window,
            key: signal_key.clone(),
            action: ChartSignalAction::MoveDown,
        }));
        items.push(MenuItem::separator());
        actions.push(None);
        for (y_mode, label) in [
            (crate::observe::YMode::Auto, "Y：自动"),
            (crate::observe::YMode::Lock, "Y：锁定"),
            (crate::observe::YMode::FitAll, "Y：适配全部"),
            (crate::observe::YMode::Dbc, "Y：DBC 范围"),
        ] {
            items.push(MenuItem::action(format!(
                "{}{label}",
                if mode == y_mode { "● " } else { "  " }
            )));
            actions.push(Some(MenuAction::ChartSignal {
                window,
                key: signal_key.clone(),
                action: ChartSignalAction::SetYMode(y_mode),
            }));
        }
        items.push(MenuItem::separator());
        actions.push(None);
        if self.session.reference.is_some() {
            items.push(MenuItem::action("参考偏移…"));
            actions.push(Some(MenuAction::ChartReference {
                window,
                action: ChartReferenceAction::EditOffset,
            }));
            items.push(MenuItem::action("清除参考"));
            actions.push(Some(MenuAction::ChartReference {
                window,
                action: ChartReferenceAction::Clear,
            }));
        } else {
            items.push(MenuItem::action("加载参考日志…"));
            actions.push(Some(MenuAction::ChartReference {
                window,
                action: ChartReferenceAction::LoadLog,
            }));
            items.push(MenuItem::action("加载参考 CSV…"));
            actions.push(Some(MenuAction::ChartReference {
                window,
                action: ChartReferenceAction::LoadCsv,
            }));
        }
        items.push(MenuItem::action("导出信号曲线 PNG…"));
        actions.push(Some(MenuAction::ChartExportPng {
            key: PanelKey {
                kind: PanelKind::Graphic,
                id: key.id,
            },
        }));
        items.push(MenuItem::action("从信号曲线移除").danger());
        actions.push(Some(MenuAction::ChartSignal {
            window,
            key: signal_key,
            action: ChartSignalAction::Remove,
        }));
        self.open_context_menu(ctx, Rect::new(m.x, m.y, 1, 1), items, actions);
    }

    fn handle_table_event(&mut self, ctx: &mut Context, key: PanelKey, event: TableEvent) {
        match event {
            TableEvent::ActivateCell { row, .. } => match key.kind {
                PanelKind::Messages => {
                    let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
                    let rows = self.messages_rows_for(key, &query);
                    let display = message_display_rows(&self.session, &rows);
                    if let Some(entry) = display.get(row) {
                        let msg = &rows[entry.msg];
                        let now = self.session.expanded_messages.contains(&msg.key);
                        self.session.set_message_expanded(&msg.key, !now);
                    }
                }
                PanelKind::Trace => {
                    let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
                    let rows = self.trace_rows_for(key, &query);
                    if let Some(row) = rows.get(row) {
                        let filter = format!("id:0x{:X}", row.id);
                        let text = format!(
                            "{:.6}\t{}\t{}\t{}\t{}\t{}\t{}",
                            row.t_us as f64 / 1e6,
                            row.bus_name,
                            row.addr,
                            row.name,
                            row.dir,
                            row.len,
                            row.data
                        );
                        let items = vec![
                            MenuItem::action("复制行"),
                            MenuItem::action(format!("筛选 {filter}")),
                        ];
                        let actions = vec![
                            Some(MenuAction::TraceRow {
                                text,
                                filter: String::new(),
                            }),
                            Some(MenuAction::TraceRow {
                                text: String::new(),
                                filter,
                            }),
                        ];
                        let area = self
                            .ui
                            .table_areas
                            .get(&key)
                            .copied()
                            .unwrap_or(Rect::new(0, 0, 1, 1));
                        self.open_context_menu(
                            ctx,
                            Rect::new(area.x + 1, area.y + 1, 1, 1),
                            items,
                            actions,
                        );
                    }
                }
                _ => {}
            },
            TableEvent::ContextMenu { row, col } => {
                self.open_table_context_menu(ctx, key, row, col);
            }
            _ => {}
        }
    }

    fn open_table_context_menu(
        &mut self,
        ctx: &mut Context,
        key: PanelKey,
        row: usize,
        col: usize,
    ) {
        let window = instance_index(&self.session, key.kind, key.id).unwrap_or(0);
        let query = self.ui.queries.get(&key).cloned().unwrap_or_default();
        match key.kind {
            PanelKind::Messages => {
                let rows = self.messages_rows_for(key, &query);
                let display = message_display_rows(&self.session, &rows);
                let Some(entry) = display.get(row) else {
                    return;
                };
                let msg = &rows[entry.msg];
                let expanded = self.session.expanded_messages.contains(&msg.key);
                let items = vec![
                    MenuItem::action(if expanded { "折叠" } else { "展开信号" }),
                    MenuItem::separator(),
                    MenuItem::action("将此帧所有信号添加到信号曲线"),
                    MenuItem::action("将此帧所有信号添加到数值"),
                    MenuItem::action("将此帧所有信号添加到状态"),
                ];
                let actions = vec![
                    Some(MenuAction::MessageRow {
                        key: msg.key.clone(),
                        kind: msg.kind,
                        bus: msg.bus,
                        id: msg.id,
                        extended: msg.extended,
                        frame: (msg.kind == "eth").then(|| msg.name.clone()),
                        action: MessageAction::ToggleExpand,
                    }),
                    None,
                    Some(MenuAction::MessageRow {
                        key: msg.key.clone(),
                        kind: msg.kind,
                        bus: msg.bus,
                        id: msg.id,
                        extended: msg.extended,
                        frame: (msg.kind == "eth").then(|| msg.name.clone()),
                        action: MessageAction::AddToGraphic,
                    }),
                    Some(MenuAction::MessageRow {
                        key: msg.key.clone(),
                        kind: msg.kind,
                        bus: msg.bus,
                        id: msg.id,
                        extended: msg.extended,
                        frame: (msg.kind == "eth").then(|| msg.name.clone()),
                        action: MessageAction::AddToValues,
                    }),
                    Some(MenuAction::MessageRow {
                        key: msg.key.clone(),
                        kind: msg.kind,
                        bus: msg.bus,
                        id: msg.id,
                        extended: msg.extended,
                        frame: (msg.kind == "eth").then(|| msg.name.clone()),
                        action: MessageAction::AddToState,
                    }),
                ];
                let area = self
                    .ui
                    .table_areas
                    .get(&key)
                    .copied()
                    .unwrap_or(Rect::new(0, 0, 1, 1));
                let anchor = Rect::new(area.x + col as u16, area.y + row as u16 + 1, 1, 1);
                self.open_context_menu(ctx, anchor, items, actions);
            }
            PanelKind::Trace => {
                let rows = self.trace_rows_for(key, &query);
                let Some(row_data) = rows.get(row) else {
                    return;
                };
                let filter = format!("id:0x{:X}", row_data.id);
                let text = format!(
                    "{:.6}\t{}\t{}\t{}\t{}\t{}\t{}",
                    row_data.t_us as f64 / 1e6,
                    row_data.bus_name,
                    row_data.addr,
                    row_data.name,
                    row_data.dir,
                    row_data.len,
                    row_data.data
                );
                let items = vec![
                    MenuItem::action("复制行"),
                    MenuItem::action(format!("筛选 {filter}")),
                ];
                let actions = vec![
                    Some(MenuAction::TraceRow {
                        text,
                        filter: String::new(),
                    }),
                    Some(MenuAction::TraceRow {
                        text: String::new(),
                        filter,
                    }),
                ];
                let area = self
                    .ui
                    .table_areas
                    .get(&key)
                    .copied()
                    .unwrap_or(Rect::new(0, 0, 1, 1));
                let anchor = Rect::new(area.x + col as u16, area.y + row as u16 + 1, 1, 1);
                self.open_context_menu(ctx, anchor, items, actions);
            }
            PanelKind::Statistics | PanelKind::Spec | PanelKind::SomeIp => {
                if let Some(table) = self.ui.tables.get_mut(&key) {
                    table.select_cell(row, col);
                }
                self.copy_table_selection(ctx, key);
            }
            _ => {
                let _ = window;
            }
        }
    }

    pub(super) fn execute_column_action(&mut self, action: ColumnAction) {
        match action {
            ColumnAction::AddAfter(index) => {
                let width = self.ui.workspace.w;
                let too_narrow = width > 0
                    && (self.ui.dock.columns.len() + 1)
                        .saturating_mul(usize::from(MIN_COLUMN_WIDTH))
                        > usize::from(width);
                if too_narrow {
                    self.session.status = "窗口宽度不足，无法添加更多列".to_string();
                } else {
                    let inserted = self.ui.dock.add_column_after(index);
                    self.ui.maximized_slot = None;
                    self.session.status = format!("已添加第 {} 列", inserted + 1);
                }
            }
            ColumnAction::AddSlot(column) => {
                if self.ui.dock.add_slot(column).is_some() {
                    self.session.status = format!("已在第 {} 列新增槽位", column + 1);
                }
            }
            ColumnAction::Equalize => {
                self.ui.dock.equalize_columns();
                self.session.status = "已均分列宽".to_string();
            }
            ColumnAction::Close(index) => {
                if self.ui.dock.remove_column(index) {
                    if let Some(max) = self.ui.maximized_slot
                        && self.ui.dock.slot(max).is_none()
                    {
                        self.ui.maximized_slot = None;
                    }
                    self.session.status = format!("已关闭第 {} 列", index + 1);
                }
            }
        }
        self.ui.dock_drag = None;
        self.ui.focused_table = None;
        self.ui.active_input = None;
    }

    fn close_dock_slot(&mut self, slot: SlotId) {
        if self.ui.dock.close_slot(slot) && self.ui.maximized_slot == Some(slot) {
            self.ui.maximized_slot = None;
        }
        self.ui.dock_drag = None;
    }

    pub(super) fn cancel_dock_drag(&mut self) -> bool {
        let Some(drag) = self.ui.dock_drag.take() else {
            return false;
        };
        match drag {
            DockDrag::Grip { start_layout, .. } | DockDrag::ColumnMove { start_layout, .. } => {
                self.ui.dock = start_layout;
            }
            DockDrag::ColumnResize { start_weights, .. } => {
                self.ui.dock.restore_column_weights(&start_weights);
            }
            DockDrag::ColumnBalance { .. } => {}
        }
        true
    }

    fn toggle_slot_collapsed(&mut self, slot: SlotId) {
        if let Some(entry) = self.ui.dock.slot_mut(slot) {
            entry.collapsed = !entry.collapsed;
        }
        self.ui.dock_drag = None;
    }

    fn minimize_slot(&mut self, slot: SlotId) {
        if self.ui.maximized_slot == Some(slot) {
            self.ui.maximized_slot = None;
            if let Some(entry) = self.ui.dock.slot_mut(slot) {
                entry.collapsed = true;
            }
        } else {
            self.toggle_slot_collapsed(slot);
        }
        self.ui.dock_drag = None;
    }

    fn handle_dock_mouse(&mut self, ctx: &mut Context, m: MouseEvent) -> bool {
        self.handle_dock_mouse_impl(m, Some(ctx))
    }

    #[cfg(test)]
    fn handle_dock_mouse_test(&mut self, m: MouseEvent) -> bool {
        self.handle_dock_mouse_impl(m, None)
    }

    fn handle_dock_mouse_impl(&mut self, m: MouseEvent, ctx: Option<&mut Context>) -> bool {
        let mut ctx = ctx;
        if self.ui.dock_drag.is_some() {
            return self.handle_active_dock_drag(m, &mut ctx);
        }
        let Some(geometry) = self.ui.dock_geometry.clone() else {
            return false;
        };
        let maximized = self.ui.maximized_slot.is_some();
        if !maximized && let Some(column) = geometry.column_grip_at(m.x, m.y) {
            match m.kind {
                MouseKind::Down(MouseButton::Left) => {
                    if self.ui.dock.columns.len() > 1 {
                        let last = self.ui.dock.columns.len().saturating_sub(1);
                        let index = column.min(last.saturating_sub(1));
                        let direction = if column == last { -1 } else { 1 };
                        self.ui.dock_drag = Some(DockDrag::ColumnResize {
                            index,
                            direction,
                            start_x: m.x,
                            start_weights: self.ui.dock.column_weights(),
                            workspace_width: self.ui.workspace.w,
                            buttons: DRAG_BUTTON_LEFT,
                        });
                        if let Some(ctx) = ctx.as_deref_mut() {
                            ctx.set_cursor(PointerShape::ResizeHorizontal);
                        }
                    }
                    return true;
                }
                MouseKind::Down(MouseButton::Right) => {
                    if self.ui.dock.columns.len() > 1 {
                        self.ui.dock_drag = Some(DockDrag::ColumnMove {
                            column,
                            preview_column: column,
                            start_layout: self.ui.dock.clone(),
                            start_geometry: geometry.clone(),
                            buttons: DRAG_BUTTON_RIGHT,
                        });
                        if let Some(ctx) = ctx.as_deref_mut() {
                            ctx.set_cursor(PointerShape::ResizeAll);
                        }
                    }
                    return true;
                }
                MouseKind::Move => {
                    if self.ui.dock.columns.len() > 1
                        && let Some(ctx) = ctx.as_deref_mut()
                    {
                        ctx.set_cursor(PointerShape::ResizeHorizontal);
                    }
                    return false;
                }
                MouseKind::Up(_) => return true,
                _ => {}
            }
            return false;
        }
        for slot in &geometry.slots {
            let Some(grip) = geometry.grip_rect(slot.id) else {
                continue;
            };
            if !grip.contains(m.x, m.y) {
                continue;
            }
            if maximized {
                if self.ui.maximized_slot != Some(slot.id) {
                    continue;
                }
                match m.kind {
                    MouseKind::Down(MouseButton::Left) if m.clicks >= 2 => {
                        self.ui.maximized_slot = None;
                        return true;
                    }
                    MouseKind::Down(MouseButton::Middle) => {
                        self.close_dock_slot(slot.id);
                        return true;
                    }
                    MouseKind::Down(MouseButton::Right) => {
                        self.minimize_slot(slot.id);
                        return true;
                    }
                    MouseKind::Down(_) | MouseKind::Up(_) | MouseKind::Drag(_) => return true,
                    _ => return false,
                }
            }
            match m.kind {
                MouseKind::Down(MouseButton::Left) if m.clicks >= 2 => {
                    self.ui.maximized_slot = Some(slot.id);
                    self.ui.dock_drag = None;
                    return true;
                }
                MouseKind::Down(MouseButton::Middle) => {
                    self.close_dock_slot(slot.id);
                    return true;
                }
                MouseKind::Down(MouseButton::Right) => {
                    self.minimize_slot(slot.id);
                    return true;
                }
                MouseKind::Down(MouseButton::Left) => {
                    let start_layout = self.ui.dock.clone();
                    self.ui.dock_drag = Some(DockDrag::Grip {
                        slot: slot.id,
                        column: slot.column,
                        index: slot.index,
                        start_y: slot.rect.y,
                        start_layout,
                        start_geometry: geometry.clone(),
                        pointer: (m.x, m.y),
                        valid: true,
                        cross_column: false,
                    });
                    return true;
                }
                MouseKind::Move => {
                    if let Some(ctx) = ctx.as_deref_mut() {
                        ctx.set_cursor(PointerShape::ResizeVertical);
                    }
                    return false;
                }
                MouseKind::Up(_) => return true,
                _ => {}
            }
        }
        false
    }

    fn handle_active_dock_drag(&mut self, m: MouseEvent, ctx: &mut Option<&mut Context>) -> bool {
        let mut drag = self.ui.dock_drag.take().expect("active dock drag");
        match &mut drag {
            DockDrag::Grip { .. } => {
                match m.kind {
                    MouseKind::Move
                    | MouseKind::Drag(MouseButton::Left)
                    | MouseKind::Up(MouseButton::Left) => {
                        let pointer = (m.x, m.y);
                        apply_grip_drag_preview(&mut drag, &mut self.ui.dock, pointer);
                        if matches!(m.kind, MouseKind::Up(MouseButton::Left)) {
                            if let DockDrag::Grip {
                                start_layout,
                                valid,
                                ..
                            } = &drag
                                && !*valid
                            {
                                self.ui.dock = start_layout.clone();
                            }
                            if let Some(ctx) = ctx.as_deref_mut() {
                                ctx.reset_cursor();
                            }
                        } else {
                            self.ui.dock_drag = Some(drag);
                        }
                    }
                    MouseKind::Down(MouseButton::Left) => {}
                    _ => {
                        self.ui.dock_drag = Some(drag);
                    }
                }
                true
            }
            DockDrag::ColumnResize {
                index,
                direction,
                start_x,
                start_weights,
                workspace_width,
                buttons,
            } => {
                match m.kind {
                    MouseKind::Move | MouseKind::Drag(MouseButton::Left) => {
                        let delta =
                            (i32::from(m.x) - i32::from(*start_x)).saturating_mul(*direction);
                        self.ui.dock.resize_column_divider(
                            *index,
                            start_weights,
                            delta,
                            *workspace_width,
                        );
                        self.ui.dock_drag = Some(drag);
                    }
                    MouseKind::Down(MouseButton::Right) => {
                        *buttons |= DRAG_BUTTON_RIGHT;
                        self.ui.dock.restore_column_weights(start_weights);
                        let balance = *buttons;
                        self.ui.dock_drag = Some(DockDrag::ColumnBalance { buttons: balance });
                    }
                    MouseKind::Up(MouseButton::Left) | MouseKind::Up(MouseButton::Right) => {
                        *buttons &= !button_bit(m.kind);
                        if *buttons == 0 {
                            if let Some(ctx) = ctx.as_deref_mut() {
                                ctx.reset_cursor();
                            }
                        } else {
                            self.ui.dock_drag = Some(drag);
                        }
                    }
                    MouseKind::Down(MouseButton::Left) => {
                        self.ui.dock_drag = Some(drag);
                    }
                    _ => {
                        self.ui.dock_drag = Some(drag);
                    }
                }
                true
            }
            DockDrag::ColumnMove {
                column,
                preview_column,
                start_layout,
                start_geometry,
                buttons,
            } => {
                match m.kind {
                    MouseKind::Move | MouseKind::Drag(MouseButton::Right) => {
                        let snapshot = start_layout.clone();
                        let geometry = start_geometry.clone();
                        self.ui.dock = snapshot;
                        let target = geometry
                            .columns
                            .iter()
                            .position(|rect| m.x < rect.right())
                            .unwrap_or_else(|| geometry.columns.len().saturating_sub(1));
                        self.ui.dock.move_column(*column, target);
                        *preview_column = target.min(geometry.columns.len().saturating_sub(1));
                        self.ui.dock_drag = Some(drag);
                    }
                    MouseKind::Down(MouseButton::Left) => {
                        *buttons |= DRAG_BUTTON_LEFT;
                        self.ui.dock = start_layout.clone();
                        let balance = *buttons;
                        self.ui.dock_drag = Some(DockDrag::ColumnBalance { buttons: balance });
                    }
                    MouseKind::Up(MouseButton::Left) | MouseKind::Up(MouseButton::Right) => {
                        *buttons &= !button_bit(m.kind);
                        if *buttons == 0 {
                            if let Some(ctx) = ctx.as_deref_mut() {
                                ctx.reset_cursor();
                            }
                        } else {
                            self.ui.dock_drag = Some(drag);
                        }
                    }
                    MouseKind::Down(MouseButton::Right) => {
                        self.ui.dock_drag = Some(drag);
                    }
                    _ => {
                        self.ui.dock_drag = Some(drag);
                    }
                }
                true
            }
            DockDrag::ColumnBalance { buttons } => {
                match m.kind {
                    MouseKind::Down(MouseButton::Left) | MouseKind::Down(MouseButton::Right) => {
                        *buttons |= button_bit(m.kind);
                        self.ui.dock_drag = Some(drag);
                    }
                    MouseKind::Up(MouseButton::Left) | MouseKind::Up(MouseButton::Right) => {
                        *buttons &= !button_bit(m.kind);
                        if *buttons == 0 {
                            self.ui.dock.equalize_columns();
                            if let Some(ctx) = ctx.as_deref_mut() {
                                ctx.reset_cursor();
                            }
                        } else {
                            self.ui.dock_drag = Some(drag);
                        }
                    }
                    _ => {
                        self.ui.dock_drag = Some(drag);
                    }
                }
                true
            }
        }
    }

    fn handle_picker_mouse(&mut self, m: MouseEvent) {
        let Some(layout) = self.ui.picker.as_ref().and_then(|picker| picker.layout) else {
            return;
        };
        let completion_open = self
            .ui
            .picker
            .as_ref()
            .is_some_and(|picker| picker.completion_popup.is_open());
        if completion_open {
            let mut accept = None;
            let mut inside = false;
            if let Some(picker) = self.ui.picker.as_mut() {
                let anchor = picker.completion_anchor;
                let bounds = picker.completion_bounds;
                inside = picker
                    .completion_popup
                    .popup_rect(anchor, bounds)
                    .is_some_and(|rect| rect.contains(m.x, m.y));
                if inside {
                    match picker.completion_popup.handle_mouse(anchor, bounds, m) {
                        CompletionOutcome::Accept(index) => accept = Some(index),
                        CompletionOutcome::Close => picker.dismiss_completion(),
                        CompletionOutcome::Changed | CompletionOutcome::Ignored => {}
                    }
                }
            }
            if inside {
                if let Some(index) = accept
                    && let Some(picker) = self.ui.picker.as_mut()
                {
                    picker.accept_completion(index);
                }
                return;
            }
        }
        if let Some(transfer) = layout.transfer {
            self.handle_transfer_picker_mouse(m, layout, transfer);
            return;
        }
        let activate = match self.ui.picker.as_mut() {
            Some(picker) => {
                if matches!(m.kind, MouseKind::Down(MouseButton::Left))
                    && picker.completion_visible()
                {
                    picker.dismiss_completion();
                }
                picker.handle_mouse(layout.list, m)
            }
            None => return,
        };
        if let Some(index) = activate {
            self.picker_add(index);
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Left))
            && (layout.close.contains(m.x, m.y) || !layout.rect.contains(m.x, m.y))
        {
            self.ui.picker = None;
        }
    }

    fn handle_modal_mouse(&mut self, ctx: &mut Context, m: MouseEvent) {
        if matches!(self.ui.modal, Some(Modal::Unsaved { .. })) {
            let rect = match self.ui.modal.as_ref() {
                Some(Modal::Unsaved { dialog, .. }) => {
                    center_dialog_rect(dialog, ctx.width, ctx.height)
                }
                _ => return,
            };
            let outcome = match self.ui.modal.as_mut() {
                Some(Modal::Unsaved { dialog, .. }) => dialog.handle_mouse(rect, m),
                _ => DialogOutcome::Ignored,
            };
            self.apply_unsaved_outcome(ctx, outcome);
            return;
        }
        if matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.picker.is_some()
        ) {
            let popup = self.ui.modal_picker;
            if matches!(m.kind, MouseKind::Down(MouseButton::Left))
                && popup.is_none_or(|rect| !rect.contains(m.x, m.y))
            {
                self.execute_gen_action(GenAction::PickerCancel);
                return;
            }
            let outcome = popup.and_then(|popup| {
                let list = gen_picker_list_rect(popup);
                match self.ui.modal.as_mut() {
                    Some(Modal::Generator(state)) => state
                        .picker
                        .as_mut()
                        .map(|picker| picker.palette.handle_mouse(list, m)),
                    _ => None,
                }
            });
            if let Some(PaletteOutcome::Activate(index)) = outcome {
                self.execute_gen_action(GenAction::PickerPick(index));
            }
            return;
        }
        if matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.kind_select.is_some()
        ) {
            self.handle_gen_kind_mouse(m);
            return;
        }
        if matches!(
            &self.ui.modal,
            Some(Modal::Generator(state)) if state.fr_kind_select.is_some()
        ) {
            self.handle_gen_fr_kind_mouse(m);
            return;
        }
        let modal_is_info = matches!(self.ui.modal, Some(Modal::Help) | Some(Modal::About));
        if modal_is_info {
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                self.ui.modal = None;
            }
            return;
        }
        if matches!(self.ui.modal, Some(Modal::Scripts(_))) {
            self.handle_scripts_mouse(m);
            return;
        }
        if matches!(self.ui.modal, Some(Modal::Variables(_))) {
            self.handle_variables_mouse(m);
            return;
        }
        if matches!(self.ui.modal, Some(Modal::Triggers(_))) {
            self.handle_triggers_mouse(m);
            return;
        }
        if matches!(self.ui.modal, Some(Modal::Measurement(_))) {
            self.handle_measurement_mouse(m);
            return;
        }
        if matches!(self.ui.modal, Some(Modal::ReplaySetup(_))) {
            self.handle_replay_mouse(m);
            return;
        }
        if matches!(self.ui.modal, Some(Modal::Filter(_))) {
            let tree = self.ui.modal_list;
            if let Some(Modal::Filter(modal)) = self.ui.modal.as_mut() {
                if modal.scroll.is_dragging() {
                    if let Some(rect) = tree
                        && rect.w > 0
                    {
                        let lane = Rect::new(rect.right() - 1, rect.y, 1, rect.h);
                        modal.scroll.handle_scrollbar_mouse(lane, m);
                    }
                    return;
                }
                if matches!(m.kind, MouseKind::Down(MouseButton::Left))
                    && let Some(rect) = tree
                    && rect.w > 0
                {
                    let lane = Rect::new(rect.right() - 1, rect.y, 1, rect.h);
                    if lane.contains(m.x, m.y) && modal.scroll.can_scroll() {
                        modal.scroll.handle_scrollbar_mouse(lane, m);
                        return;
                    }
                }
                if matches!(m.kind, MouseKind::Move) {
                    if let Some(rect) = tree.filter(|rect| rect.w > 0) {
                        let lane = Rect::new(rect.right() - 1, rect.y, 1, rect.h);
                        modal.scroll.handle_scrollbar_mouse(lane, m);
                    } else {
                        modal.scroll.clear_scrollbar_hover();
                    }
                    return;
                }
                if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
                    modal.scroll.handle_wheel(m);
                    return;
                }
            }
        }
        if matches!(self.ui.modal, Some(Modal::Buses(_))) {
            self.handle_buses_mouse(m);
            return;
        }
        // Generator section/table/detail scrolling and scrollbar dragging.
        if matches!(self.ui.modal, Some(Modal::Generator(_))) {
            let list = self.ui.modal_list;
            let table = match &self.ui.modal {
                Some(Modal::Generator(state)) => state.table_rect,
                _ => None,
            };
            let detail = self.ui.modal_detail;
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                if state.scroll.is_dragging() {
                    if let Some(rect) = list {
                        state.scroll.handle_mouse(rect, m);
                    }
                    return;
                }
                if state.entry_scroll.is_dragging() {
                    if let Some(rect) = table {
                        state.entry_scroll.handle_mouse(rect, m);
                    }
                    return;
                }
                if state.detail_scroll.is_dragging() {
                    if let Some(rect) = detail {
                        state.detail_scroll.handle_mouse(rect, m);
                    }
                    return;
                }
                if matches!(m.kind, MouseKind::Move) {
                    if let Some(rect) = list {
                        state.scroll.handle_mouse(rect, m);
                    } else {
                        state.scroll.clear_scrollbar_hover();
                    }
                    if let Some(rect) = table {
                        state.entry_scroll.handle_mouse(rect, m);
                    } else {
                        state.entry_scroll.clear_scrollbar_hover();
                    }
                    if let Some(rect) = detail {
                        state.detail_scroll.handle_mouse(rect, m);
                    } else {
                        state.detail_scroll.clear_scrollbar_hover();
                    }
                    return;
                }
                if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
                    if let Some(rect) = list
                        && rect.contains(m.x, m.y)
                    {
                        state.scroll.handle_mouse(rect, m);
                    } else if let Some(rect) = table
                        && rect.contains(m.x, m.y)
                    {
                        state.entry_scroll.handle_mouse(rect, m);
                    } else if let Some(rect) = detail
                        && rect.contains(m.x, m.y)
                    {
                        state.detail_scroll.handle_mouse(rect, m);
                    }
                    return;
                }
                if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                    for (rect, scroll) in [
                        (list, &mut state.scroll),
                        (table, &mut state.entry_scroll),
                        (detail, &mut state.detail_scroll),
                    ] {
                        let Some(rect) = rect.filter(|rect| rect.w > 0) else {
                            continue;
                        };
                        let lane = Rect::new(rect.right() - 1, rect.y, 1, rect.h);
                        if lane.contains(m.x, m.y) && scroll.can_scroll() {
                            scroll.handle_scrollbar_mouse(lane, m);
                            return;
                        }
                    }
                }
            }
        }
        if let MouseKind::Down(button) = m.kind {
            let confirming = matches!(
                &self.ui.modal,
                Some(Modal::Buses(state)) if state.confirm_remove.is_some()
            );
            let hit = self.take_modal_hit(m);
            if confirming {
                if button == MouseButton::Left {
                    match hit {
                        Some(Hit::Bus(BusHit::ConfirmRemove)) => {
                            self.execute_bus_action(BusHit::ConfirmRemove);
                        }
                        Some(Hit::Bus(BusHit::CancelRemove)) => {
                            self.execute_bus_action(BusHit::CancelRemove);
                        }
                        _ => {}
                    }
                }
                return;
            }
            if matches!(self.ui.modal, Some(Modal::Generator(_))) {
                if button == MouseButton::Left {
                    match hit {
                        Some(Hit::Gen(action)) => {
                            self.execute_gen_action(action);
                        }
                        None => {
                            let _ = self.commit_gen_input();
                        }
                        _ => {}
                    }
                }
                return;
            }
            match hit {
                Some(Hit::ModalAction(action)) if button == MouseButton::Left => {
                    self.execute_modal_action(ctx, action);
                }
                Some(Hit::ValueRow(action)) if button == MouseButton::Left => {
                    self.execute_value_row_action(action);
                }
                Some(Hit::Filter(action)) if button == MouseButton::Left => {
                    self.execute_filter_action(action);
                }
                Some(Hit::Replay(action)) if button == MouseButton::Left => {
                    self.execute_replay_action(action);
                }
                Some(Hit::CloseModal) if button == MouseButton::Left => {
                    self.ui.modal = None;
                }
                Some(Hit::Bus(action)) if button == MouseButton::Left => {
                    self.execute_bus_action(action);
                }
                _ => {}
            }
        }
    }

    fn finish_gen_kind_choice(&mut self, before: Option<usize>) {
        let (action, closed) = match &self.ui.modal {
            Some(Modal::Generator(state)) => match state.kind_select.as_ref() {
                Some(picker) => {
                    let after = picker.select.selected();
                    let action = if after != before {
                        after.and_then(|index| {
                            crate::sim::KINDS.get(index).copied().map(|kind| {
                                GenAction::SetSourceKind {
                                    ch: picker.ch,
                                    id: picker.id,
                                    name: picker.name.clone(),
                                    kind,
                                }
                            })
                        })
                    } else {
                        None
                    };
                    (action, !picker.select.is_open())
                }
                None => (None, true),
            },
            _ => (None, true),
        };
        if let Some(action) = action {
            self.execute_gen_action(action);
        } else if closed && let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.kind_select = None;
        }
    }

    fn finish_gen_fr_kind_choice(&mut self, before: Option<usize>) {
        let (action, closed) = match &self.ui.modal {
            Some(Modal::Generator(state)) => match state.fr_kind_select.as_ref() {
                Some(picker) => {
                    let after = picker.select.selected();
                    let action = if after != before {
                        after.and_then(|index| {
                            crate::sim::KINDS.get(index).copied().map(|kind| {
                                GenAction::FrSetSourceKind {
                                    bus: picker.bus,
                                    slot: picker.slot,
                                    name: picker.name.clone(),
                                    kind,
                                }
                            })
                        })
                    } else {
                        None
                    };
                    (action, !picker.select.is_open())
                }
                None => (None, true),
            },
            _ => (None, true),
        };
        if let Some(action) = action {
            self.execute_gen_action(action);
        } else if closed && let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
            state.fr_kind_select = None;
        }
    }

    fn handle_gen_fr_kind_mouse(&mut self, m: MouseEvent) {
        let popup = match &self.ui.modal {
            Some(Modal::Generator(state)) => state
                .fr_kind_select
                .as_ref()
                .and_then(|picker| picker.popup),
            _ => None,
        };
        let Some(layout) = popup else {
            return;
        };
        if matches!(m.kind, MouseKind::Move) {
            if layout.rect.contains(m.x, m.y)
                && let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.fr_kind_select.as_mut()
            {
                let _ = picker.select.handle_mouse_popup(&layout, m);
            }
            return;
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
            && layout.rect.contains(m.x, m.y)
        {
            let key = if m.kind == MouseKind::ScrollUp {
                Key::Up
            } else {
                Key::Down
            };
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.fr_kind_select.as_mut()
            {
                let _ = picker.select.handle_key(key);
            }
            return;
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
            if layout.rect.contains(m.x, m.y) {
                let before = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .fr_kind_select
                        .as_ref()
                        .and_then(|picker| picker.select.selected()),
                    _ => None,
                };
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(picker) = state.fr_kind_select.as_mut()
                {
                    let _ = picker.select.handle_mouse_popup(&layout, m);
                }
                self.finish_gen_fr_kind_choice(before);
            } else if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                state.fr_kind_select = None;
            }
        }
    }

    fn handle_gen_kind_mouse(&mut self, m: MouseEvent) {
        let popup = match &self.ui.modal {
            Some(Modal::Generator(state)) => {
                state.kind_select.as_ref().and_then(|picker| picker.popup)
            }
            _ => None,
        };
        let Some(layout) = popup else {
            return;
        };
        if matches!(m.kind, MouseKind::Move) {
            if layout.rect.contains(m.x, m.y)
                && let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.kind_select.as_mut()
            {
                let _ = picker.select.handle_mouse_popup(&layout, m);
            }
            return;
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
            && layout.rect.contains(m.x, m.y)
        {
            let key = if m.kind == MouseKind::ScrollUp {
                Key::Up
            } else {
                Key::Down
            };
            if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                && let Some(picker) = state.kind_select.as_mut()
            {
                let _ = picker.select.handle_key(key);
            }
            return;
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
            if layout.rect.contains(m.x, m.y) {
                let before = match &self.ui.modal {
                    Some(Modal::Generator(state)) => state
                        .kind_select
                        .as_ref()
                        .and_then(|picker| picker.select.selected()),
                    _ => None,
                };
                if let Some(Modal::Generator(state)) = self.ui.modal.as_mut()
                    && let Some(picker) = state.kind_select.as_mut()
                {
                    let _ = picker.select.handle_mouse_popup(&layout, m);
                }
                self.finish_gen_kind_choice(before);
            } else if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                state.kind_select = None;
            }
        }
    }

    fn handle_buses_mouse(&mut self, m: MouseEvent) {
        let list = self.ui.modal_list;
        let detail = self.ui.modal_detail;
        let confirming = matches!(
            &self.ui.modal,
            Some(Modal::Buses(state)) if state.confirm_remove.is_some()
        );
        if confirming {
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                let hit = self.take_modal_hit(m);
                match hit {
                    Some(Hit::Bus(BusHit::ConfirmRemove)) => {
                        self.execute_bus_action(BusHit::ConfirmRemove);
                    }
                    Some(Hit::Bus(BusHit::CancelRemove)) => {
                        self.execute_bus_action(BusHit::CancelRemove);
                    }
                    _ => {}
                }
            }
            return;
        }
        if let Some(Modal::Buses(state)) = self.ui.modal.as_mut() {
            if state.scroll.is_dragging() {
                if let Some(rect) = list {
                    state.scroll.handle_mouse(rect, m);
                }
                return;
            }
            if state.detail_scroll.is_dragging() {
                if let Some(rect) = detail {
                    state.detail_scroll.handle_mouse(rect, m);
                }
                return;
            }
            if matches!(m.kind, MouseKind::Move) {
                if let Some(rect) = list {
                    state.scroll.handle_mouse(rect, m);
                } else {
                    state.scroll.clear_scrollbar_hover();
                }
                if let Some(rect) = detail {
                    state.detail_scroll.handle_mouse(rect, m);
                } else {
                    state.detail_scroll.clear_scrollbar_hover();
                }
                return;
            }
            if matches!(
                m.kind,
                MouseKind::ScrollUp
                    | MouseKind::ScrollDown
                    | MouseKind::ScrollLeft
                    | MouseKind::ScrollRight
            ) {
                if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
                    if let Some(rect) = list
                        && rect.contains(m.x, m.y)
                    {
                        state.scroll.handle_mouse(rect, m);
                    } else if let Some(rect) = detail
                        && rect.contains(m.x, m.y)
                    {
                        state.detail_scroll.handle_mouse(rect, m);
                    }
                }
                return;
            }
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                for (rect, scroll) in [
                    (list, &mut state.scroll),
                    (detail, &mut state.detail_scroll),
                ] {
                    let Some(rect) = rect.filter(|rect| rect.w > 0) else {
                        continue;
                    };
                    let lane = Rect::new(rect.right() - 1, rect.y, 1, rect.h);
                    if lane.contains(m.x, m.y) && scroll.can_scroll() {
                        scroll.handle_scrollbar_mouse(lane, m);
                        return;
                    }
                }
            }
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
            let hit = self.take_modal_hit(m);
            if let Some(Hit::Bus(action)) = hit {
                self.execute_bus_action(action);
            }
        }
    }

    fn slot_at(&self, x: u16, y: u16) -> Option<SlotId> {
        self.ui
            .dock_geometry
            .as_ref()
            .and_then(|geometry| geometry.slot_at(x, y))
    }

    fn panel_key_at(&self, x: u16, y: u16) -> Option<PanelKey> {
        let slot = self.slot_at(x, y)?;
        let pref = self.ui.dock.slot(slot)?.panel?;
        Some(panel_key(&self.session, pref))
    }

    /// Handle custom-panel vertical scrollbar click/drag plus the active drag
    /// capture for standard panels and Graphic stacked-lane scrollbars.
    fn handle_scroll_drag_mouse(&mut self, m: MouseEvent) -> bool {
        if let Some((key, lane)) = self.ui.scroll_rects.iter().find_map(|(key, lane)| {
            self.ui
                .scrolls
                .get(key)
                .is_some_and(|scroll| scroll.is_dragging())
                .then_some((*key, *lane))
        }) {
            let changed = self
                .ui
                .scrolls
                .get_mut(&key)
                .is_some_and(|scroll| scroll.handle_scrollbar_mouse(lane, m));
            if key.kind == PanelKind::Write && changed {
                self.ui.auto_follow.insert(key, false);
            }
            return true;
        }
        if let Some((id, lane)) = self
            .ui
            .chart_lane_scroll_rects
            .iter()
            .find_map(|(id, lane)| {
                self.ui
                    .chart_lane_scrolls
                    .get(id)
                    .is_some_and(|scroll| scroll.is_dragging())
                    .then_some((*id, *lane))
            })
        {
            if let Some(scroll) = self.ui.chart_lane_scrolls.get_mut(&id) {
                let _ = scroll.handle_scrollbar_mouse(lane, m);
                let offset = scroll.offset();
                if let Some(view) = self.ui.chart_views.get_mut(&id) {
                    view.lane_scroll = offset;
                }
            }
            return true;
        }
        if matches!(m.kind, MouseKind::Move) {
            let lanes = self.ui.scroll_rects.clone();
            for (key, scroll) in self.ui.scrolls.iter_mut() {
                if let Some(lane) = lanes.get(key) {
                    scroll.handle_scrollbar_mouse(*lane, m);
                } else {
                    scroll.clear_scrollbar_hover();
                }
            }
            let chart_lanes = self.ui.chart_lane_scroll_rects.clone();
            for (id, scroll) in self.ui.chart_lane_scrolls.iter_mut() {
                if let Some(lane) = chart_lanes.get(id) {
                    scroll.handle_scrollbar_mouse(*lane, m);
                } else {
                    scroll.clear_scrollbar_hover();
                }
            }
            return false;
        }
        if matches!(
            m.kind,
            MouseKind::ScrollUp
                | MouseKind::ScrollDown
                | MouseKind::ScrollLeft
                | MouseKind::ScrollRight
        ) {
            return false;
        }
        if let Some(key) = self.panel_key_at(m.x, m.y)
            && let Some(lane) = self.ui.scroll_rects.get(&key).copied()
            && lane.contains(m.x, m.y)
        {
            let scroll = self.ui.scrolls.entry(key).or_default();
            let changed = scroll.handle_scrollbar_mouse(lane, m);
            let dragging = scroll.is_dragging();
            if key.kind == PanelKind::Write && (changed || dragging) {
                self.ui.auto_follow.insert(key, false);
            }
            if dragging
                || matches!(
                    m.kind,
                    MouseKind::Down(MouseButton::Left)
                        | MouseKind::Drag(MouseButton::Left)
                        | MouseKind::Up(MouseButton::Left)
                )
            {
                return true;
            }
        }
        if let Some((id, lane)) = self
            .ui
            .chart_lane_scroll_rects
            .iter()
            .find_map(|(id, lane)| lane.contains(m.x, m.y).then_some((*id, *lane)))
        {
            let scroll = self.ui.chart_lane_scrolls.entry(id).or_default();
            let changed = scroll.handle_scrollbar_mouse(lane, m);
            let dragging = scroll.is_dragging();
            if changed || dragging {
                let offset = scroll.offset();
                if let Some(view) = self.ui.chart_views.get_mut(&id) {
                    view.lane_scroll = offset;
                }
            }
            if dragging
                || matches!(
                    m.kind,
                    MouseKind::Down(MouseButton::Left)
                        | MouseKind::Drag(MouseButton::Left)
                        | MouseKind::Up(MouseButton::Left)
                )
            {
                return true;
            }
        }
        false
    }

    fn messages_rows_for(&self, key: PanelKey, query: &str) -> Vec<model::MessageRow> {
        let mut rows = model::messages(&self.session, query);
        if let Some(mfilter) = super::measurement::window_filter(&self.ui, key)
            && !mfilter.is_empty()
        {
            rows.retain(|row| mfilter.matches(super::draw::message_filter_target(row)));
        }
        if let Some(filter) = self.ui.panel_filters.get(&key) {
            rows.retain(|row| super::filter::matches_message(filter, row));
        }
        rows
    }

    fn trace_rows_for(&mut self, key: PanelKey, query: &str) -> &[TraceRow] {
        let filter_sig = super::measurement::window_filter_signature(&self.ui, key);
        let mfilter = super::measurement::window_filter(&self.ui, key).unwrap_or_default();
        let advanced = self.ui.panel_filters.get(&key).cloned();
        let advanced_key = advanced
            .as_ref()
            .map(|filter| serde_json::to_string(filter).unwrap_or_default())
            .unwrap_or_default();
        let mut fingerprint = model::trace_fingerprint(&self.session, query);
        fingerprint.7 = format!("{}\u{1f}{filter_sig}\u{1f}{advanced_key}", fingerprint.7);
        let needs = self
            .ui
            .trace_cache
            .get(&key)
            .is_none_or(|cache| cache.fingerprint != fingerprint);
        if needs {
            let mut rows = model::build_trace_rows(&self.session, query, 50_000);
            if !mfilter.is_empty() {
                rows.retain(|row| mfilter.matches(super::draw::trace_filter_target(row)));
            }
            if let Some(filter) = advanced.as_ref() {
                rows.retain(|row| super::filter::matches_trace(filter, row));
            }
            self.ui.trace_cache.insert(
                key,
                TraceCache {
                    sort: None,
                    fingerprint,
                    rows,
                },
            );
        }
        self.ui
            .trace_cache
            .get(&key)
            .map(|cache| cache.rows.as_slice())
            .unwrap_or(&[])
    }
}

fn write_context_items(
    key: PanelKey,
    text: Option<&str>,
) -> (Vec<MenuItem>, Vec<Option<MenuAction>>) {
    let mut items = Vec::new();
    let mut actions = Vec::new();
    if let Some(text) = text {
        items.push(MenuItem::action("复制行"));
        actions.push(Some(MenuAction::WriteLine {
            text: text.to_string(),
            action: WriteLineAction::Copy,
        }));
        for id in super::model::write_hex_ids(text).into_iter().take(3) {
            items.push(MenuItem::action(format!("在报文列表中跳转到 0x{id:X}")));
            actions.push(Some(MenuAction::WriteLine {
                text: text.to_string(),
                action: WriteLineAction::Jump(id),
            }));
        }
        items.push(MenuItem::separator());
        actions.push(None);
    }
    items.push(MenuItem::action("导出输出日志…"));
    actions.push(Some(MenuAction::WriteExport { key }));
    (items, actions)
}

fn parse_spec_rules(tolerance: &str, grace: &str) -> Result<(u64, u64), String> {
    let tolerance = tolerance
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|value| *value <= 100)
        .ok_or_else(|| "容差必须是 0 到 100 之间的整数百分比".to_string())?;
    let grace = grace
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|value| (1..=1000).contains(value))
        .ok_or_else(|| "宽限必须是 1 到 1000 之间的整数周期".to_string())?;
    Ok((tolerance, grace))
}

impl CanvatApp for NativeApp {
    fn update(&mut self, ctx: &mut Context, event: Event) {
        // Blink phases advance only with real window ticks. Advancing them on
        // every input event made the Scripts editor caret strobe at mouse-move
        // frequency.
        self.ui.ticks = self.ui.ticks.max(ctx.ticks);
        self.ui.window_handle = ctx.raw_window_handle();
        self.repaint = ctx.repaint_handle();
        self.window_ready = true;
        self.bind_wake();
        let refresh_info = match &event {
            Event::Tick
            | Event::Key(_)
            | Event::Paste(_)
            | Event::FilesDropped(_)
            | Event::CloseRequested => true,
            // Fast replay wakes the GUI at ~60 FPS; recomputing the project
            // dirty/title JSON on every one of those wakes is wasted GUI work.
            Event::Wake => !self.fast_replaying(),
            Event::Mouse(m) => matches!(m.kind, MouseKind::Down(_)),
            _ => false,
        };
        match event {
            Event::Tick | Event::Wake => self.tick(),
            Event::Resize(_, _) => {}
            Event::Key(ev) => self.handle_key(ctx, ev),
            Event::Mouse(m) => {
                self.handle_mouse(ctx, m);
                if !self.session.snap.measuring {
                    self.session.update();
                }
            }
            Event::Paste(text) => {
                if self.ui.modal.is_none()
                    && self.ui.picker.is_none()
                    && self.ui.menu.is_none()
                    && let Some(editor) = self.ui.spec_rules.as_mut()
                    && editor.editing
                {
                    let input = if editor.focus == 0 {
                        &mut editor.tolerance
                    } else {
                        &mut editor.grace
                    };
                    input.insert(&text);
                    editor.error.clear();
                } else if let Some((_, input)) = self.ui.calibration.input.as_mut() {
                    input.insert(&text);
                    self.ui.calibration.error.clear();
                } else if let Some((key, input)) = self.ui.active_input.as_mut() {
                    input.insert(&text);
                    let text = input.text().to_string();
                    self.ui.queries.insert(*key, text);
                    if key.kind == PanelKind::Trace {
                        self.ui.trace_cache.remove(key);
                    }
                } else if let Some(picker) = self.ui.picker.as_mut() {
                    let focus = picker.focus;
                    let transfer = picker.target.is_transfer();
                    picker.focused_input_mut().insert(&text);
                    if transfer && focus == PickerFocus::Right {
                        picker.right_scroll.scroll_to(0);
                    } else {
                        picker.refilter();
                    }
                } else if let Some(Modal::Buses(state)) = self.ui.modal.as_mut()
                    && let Some(input) = state.edit_name.as_mut()
                {
                    input.insert(&text);
                } else if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if let Some(picker) = state.picker.as_mut() {
                        picker.palette.input_mut().insert(&text);
                        picker.palette.refilter();
                    } else if let Some((_, input)) = state.input.as_mut() {
                        input.insert(&text);
                    }
                } else if matches!(self.ui.modal, Some(Modal::Scripts(_))) {
                    let mut pasted = false;
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        if let Some((_, input)) = state.input.as_mut() {
                            input.insert(&text);
                        } else if !state.help_open && state.confirm_remove.is_none() {
                            state.editor.paste(&text);
                            pasted = true;
                        }
                    }
                    if pasted {
                        self.process_scripts_events();
                    }
                } else if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    input.insert(&text);
                } else if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    input.insert(&text);
                } else if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    input.insert(&text);
                } else if let Some(Modal::Filter(modal)) = self.ui.modal.as_mut() {
                    if modal.save_name_active {
                        modal.save_name.insert(&text);
                    } else if modal.value_input.is_some() {
                        if let Some((_, input)) = modal.value_input.as_mut() {
                            input.insert(&text);
                        }
                        modal.value_input_changed();
                    }
                } else if let Some(Modal::ReferenceOffset { input, error }) = self.ui.modal.as_mut()
                {
                    input.insert(&text);
                    error.clear();
                } else if let Some(Modal::ReplayPlayTo { input, error }) = self.ui.modal.as_mut() {
                    input.insert(&text);
                    error.clear();
                } else if let Some((_, input)) = self.ui.panel_input.as_mut() {
                    input.insert(&text);
                }
            }
            Event::Composition(text) => {
                if self.ui.modal.is_none()
                    && self.ui.picker.is_none()
                    && self.ui.menu.is_none()
                    && let Some(editor) = self.ui.spec_rules.as_mut()
                    && editor.editing
                {
                    let input = if editor.focus == 0 {
                        &mut editor.tolerance
                    } else {
                        &mut editor.grace
                    };
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some((_, input)) = self.ui.calibration.input.as_mut() {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some((_, input)) = self.ui.active_input.as_mut() {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(picker) = self.ui.picker.as_mut() {
                    match text {
                        Some(text) => picker.focused_input_mut().set_composition(text),
                        None => picker.focused_input_mut().clear_composition(),
                    }
                } else if let Some(Modal::Buses(state)) = self.ui.modal.as_mut()
                    && let Some(input) = state.edit_name.as_mut()
                {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(Modal::Generator(state)) = self.ui.modal.as_mut() {
                    if let Some(picker) = state.picker.as_mut() {
                        match text {
                            Some(text) => picker.palette.input_mut().set_composition(text),
                            None => picker.palette.input_mut().clear_composition(),
                        }
                    } else if let Some((_, input)) = state.input.as_mut() {
                        match text {
                            Some(text) => input.set_composition(text),
                            None => input.clear_composition(),
                        }
                    }
                } else if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    if let Some((_, input)) = state.input.as_mut() {
                        match text {
                            Some(text) => input.set_composition(text),
                            None => input.clear_composition(),
                        }
                    } else {
                        match text {
                            Some(text) => state.editor.set_composition(text),
                            None => state.editor.clear_composition(),
                        }
                    }
                } else if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some((_, input)) = state.input.as_mut()
                {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(Modal::Filter(modal)) = self.ui.modal.as_mut() {
                    let target = if modal.save_name_active {
                        Some(&mut modal.save_name)
                    } else {
                        modal.value_input.as_mut().map(|(_, input)| input)
                    };
                    if let Some(input) = target {
                        match text {
                            Some(text) => input.set_composition(text),
                            None => input.clear_composition(),
                        }
                    }
                } else if let Some(Modal::ReferenceOffset { input, .. }) = self.ui.modal.as_mut() {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some(Modal::ReplayPlayTo { input, .. }) = self.ui.modal.as_mut() {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                } else if let Some((_, input)) = self.ui.panel_input.as_mut() {
                    match text {
                        Some(text) => input.set_composition(text),
                        None => input.clear_composition(),
                    }
                }
            }
            Event::FilesDropped(paths) => {
                if let Some(path) = paths.into_iter().next() {
                    let lower = path.to_string_lossy().to_ascii_lowercase();
                    if lower.ends_with(".rxproj") {
                        self.request_pending(ctx, PendingAction::OpenProject(path));
                    } else if matches!(
                        path.extension()
                            .and_then(|ext| ext.to_str())
                            .map(|ext| ext.to_ascii_lowercase())
                            .as_deref(),
                        Some("asc" | "blf" | "pcap" | "pcapng")
                    ) {
                        match self
                            .session
                            .add_replay_file(path.to_string_lossy().into_owned())
                        {
                            Ok(_) => self.open_replay_setup_modal(),
                            Err(error) => self.session.fail(error),
                        }
                    } else {
                        self.session.fail(format!(
                            "尚未支持拖放绑定；请在“设置 → 总线”中绑定 {}",
                            path.display()
                        ));
                    }
                }
            }
            Event::Blur => {
                if let Some(key) = self.ui.active_table.take()
                    && let Some(table) = self.ui.tables.get_mut(&key)
                {
                    table.cancel_drag();
                }
                self.ui.dock_drag = None;
                self.ui.hovered_slot_header = None;
                self.ui.hovered_panel_action = None;
                self.ui.hovered_slot_close = None;
                ctx.reset_cursor();
                self.ui.close_menu();
            }
            Event::CloseRequested => {
                if self.session.is_dirty() {
                    ctx.cancel_close();
                    self.request_pending(ctx, PendingAction::Close);
                } else {
                    ctx.quit();
                }
            }
        }
        if refresh_info {
            self.sync_title(ctx);
        }
        ctx.set_background_color(theme::palette().background);
    }

    fn draw(&mut self, view: &mut View<'_>) {
        if !self.session.snap.measuring {
            self.session.update();
        }
        super::draw::draw_ui(&self.session, &mut self.ui, view);
        if self.fast_replaying() && !self.session.is_threaded() {
            // Manual test drive: request the next slice after drawing. The
            // threaded core publishes/wakes the GUI itself at ~60 FPS.
            self.repaint.request_repaint();
        }
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

pub(super) fn center_dialog_rect(dialog: &ConfirmDialog, width: u16, height: u16) -> Rect {
    let bounds = Rect::new(0, 0, width, height);
    let (w, h) = dialog.size(bounds);
    canvat::place_overlay(
        Rect::new(0, 0, 0, 0),
        (w, h),
        bounds,
        canvat::PopupPlacement::Center,
        0,
    )
}

fn recent_project_menu_text(path: &str) -> (String, String) {
    let parsed = Path::new(path);
    let name = parsed
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string());
    let parent = parsed
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    let hint = if parent.chars().count() > 36 {
        let tail: String = parent.chars().skip(parent.chars().count() - 35).collect();
        format!("…{tail}")
    } else {
        parent
    };
    (name, hint)
}

fn load_recent_projects(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(entries) = serde_json::from_str::<Vec<String>>(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.trim().to_string();
        if entry.is_empty() || out.iter().any(|existing| existing == &entry) {
            continue;
        }
        out.push(entry);
        if out.len() >= 8 {
            break;
        }
    }
    out
}

fn save_recent_projects(path: &Path, projects: &[String]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(projects) {
        let _ = std::fs::write(path, text);
    }
}

const WORKSPACE_STATE_KEY: &str = "nativeWorkspace";
const GRAPHIC_STATE_KEY: &str = "nativeGraphic";
const FILTER_STATE_KEY: &str = "nativeFilters";

fn load_workspace_state(session: &crate::app::App, ui: &mut Ui, pages: &[super::panel::PanelPage]) {
    let Some(state) = session
        .project_workspace
        .as_ref()
        .and_then(|workspace| workspace.get(WORKSPACE_STATE_KEY))
    else {
        return;
    };
    if let Some(saved) = state.get("dock")
        && let Ok(mut dock) =
            serde_json::from_value::<DockLayout>(migrate_dock_value(saved.clone()))
        && dock_is_valid(&dock)
    {
        for column in &mut dock.columns {
            for slot in &mut column.slots {
                if let Some(panel) = slot.panel {
                    slot.panel = Some(resolve_workspace_panel(session, pages, panel));
                }
            }
        }
        for column in 0..dock.columns.len() {
            if dock.columns[column].weight == 0 {
                dock.columns[column].weight = DEFAULT_COLUMN_WEIGHT;
            }
            if dock.columns[column].slots.is_empty() {
                let id = SlotId(dock.next_slot);
                dock.next_slot = dock.next_slot.saturating_add(1);
                dock.columns[column].slots.push(DockSlot {
                    id,
                    panel: None,
                    weight: DEFAULT_SLOT_WEIGHT,
                    collapsed: false,
                });
            }
        }
        ui.dock = dock;
        ui.maximized_slot = None;
    }
    if let Some(page) = state.get("panelPage").and_then(|value| value.as_str())
        && ui
            .panel_book
            .pages
            .iter()
            .any(|candidate| candidate.id == page)
    {
        ui.panel_book.active_id = page.to_string();
        ui.panel_selected = None;
    }
}

fn migrate_dock_value(mut saved: serde_json::Value) -> serde_json::Value {
    let Some(object) = saved.as_object_mut() else {
        return saved;
    };
    let legacy_single = object
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|mode| mode == "single");
    let legacy_left = object.get("left_width").and_then(serde_json::Value::as_u64);
    if let Some(columns) = object
        .get_mut("columns")
        .and_then(serde_json::Value::as_array_mut)
    {
        if legacy_single && columns.len() > 1 {
            columns.truncate(1);
        }
        let missing_weight = columns.iter().any(|column| {
            column
                .get("weight")
                .and_then(serde_json::Value::as_u64)
                .is_none()
        });
        if missing_weight {
            let count = columns.len();
            for (index, column) in columns.iter_mut().enumerate() {
                let Some(entry) = column.as_object_mut() else {
                    continue;
                };
                let weight = if let Some(left) = legacy_left
                    && count == 2
                {
                    if index == 0 {
                        left.max(1)
                    } else {
                        u64::from(140u16.saturating_sub(left as u16)).max(1)
                    }
                } else {
                    u64::from(DEFAULT_COLUMN_WEIGHT)
                };
                entry.insert("weight".to_string(), serde_json::json!(weight));
            }
        }
    }
    object.remove("mode");
    object.remove("left_width");
    saved
}

fn dock_is_valid(dock: &DockLayout) -> bool {
    if dock.next_slot == 0 || dock.columns.is_empty() {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    let mut max_id = 0u64;
    for column in &dock.columns {
        for slot in &column.slots {
            if slot.id.0 == 0 || !seen.insert(slot.id) {
                return false;
            }
            max_id = max_id.max(slot.id.0);
        }
    }
    dock.next_slot > max_id
}

fn resolve_workspace_panel(
    app: &crate::app::App,
    pages: &[super::panel::PanelPage],
    saved: PanelRef,
) -> PanelRef {
    if saved.kind == PanelKind::PanelPage {
        if pages.is_empty() {
            return PanelRef::singleton(saved.kind);
        }
        return PanelRef {
            kind: PanelKind::PanelPage,
            id: saved.id.min(pages.len().saturating_sub(1) as u32),
        };
    }
    if saved.kind.is_multi() {
        if instance_index(app, saved.kind, saved.id).is_some() {
            saved
        } else {
            first_ref(app, saved.kind)
        }
    } else {
        PanelRef::singleton(saved.kind)
    }
}

fn save_workspace_state(session: &mut crate::app::App, ui: &Ui) {
    let mut state = serde_json::json!({
        "dock": ui.dock,
    });
    if !ui.panel_book.active_id.is_empty() {
        state["panelPage"] = serde_json::Value::String(ui.panel_book.active_id.clone());
    }
    let mut workspace = session
        .project_workspace
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    object.insert(WORKSPACE_STATE_KEY.to_string(), state);
    session.project_workspace = Some(workspace);
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct GraphicStateFile {
    #[serde(default)]
    windows: Vec<GraphicWindowState>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct GraphicWindowState {
    id: u32,
    #[serde(default)]
    end_s: Option<f64>,
    #[serde(default)]
    cursors: Vec<GraphicCursorState>,
    #[serde(default)]
    next_cursor: u64,
    #[serde(default)]
    active_cursor: Option<u64>,
    #[serde(default)]
    y_locks: HashMap<String, NiceAxis>,
    #[serde(default)]
    lane_scroll: usize,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct GraphicCursorState {
    id: u64,
    t_us: u64,
}

fn load_graphic_state(session: &crate::app::App, ui: &mut Ui) {
    let Some(state) = session
        .project_workspace
        .as_ref()
        .and_then(|workspace| workspace.get(GRAPHIC_STATE_KEY))
        .and_then(|value| serde_json::from_value::<GraphicStateFile>(value.clone()).ok())
    else {
        return;
    };
    for window in state.windows {
        if !session.graphics.iter().any(|cfg| cfg.id == window.id) {
            continue;
        }
        let mut cursors: Vec<ChartCursor> = window
            .cursors
            .into_iter()
            .map(|cursor| ChartCursor {
                id: cursor.id.max(1),
                t_us: cursor.t_us,
            })
            .collect();
        cursors.sort_by_key(|cursor| cursor.id);
        let next_cursor = window.next_cursor.max(
            cursors
                .iter()
                .map(|cursor| cursor.id + 1)
                .max()
                .unwrap_or(1),
        );
        let active_cursor = window
            .active_cursor
            .filter(|id| cursors.iter().any(|cursor| cursor.id == *id));
        ui.chart_views.insert(
            window.id,
            ChartView {
                end_s: window.end_s.filter(|value| value.is_finite()),
                cursors,
                next_cursor,
                active_cursor,
                y_locks: window.y_locks,
                lane_scroll: window.lane_scroll,
            },
        );
    }
}

fn save_graphic_state(session: &mut crate::app::App, ui: &Ui) {
    let windows: Vec<GraphicWindowState> = ui
        .chart_views
        .iter()
        .filter_map(|(id, view)| {
            let end_s = view.end_s.filter(|value| value.is_finite());
            if end_s.is_none()
                && view.cursors.is_empty()
                && view.y_locks.is_empty()
                && view.lane_scroll == 0
            {
                return None;
            }
            Some(GraphicWindowState {
                id: *id,
                end_s,
                cursors: view
                    .cursors
                    .iter()
                    .map(|cursor| GraphicCursorState {
                        id: cursor.id,
                        t_us: cursor.t_us,
                    })
                    .collect(),
                next_cursor: view.next_cursor,
                active_cursor: view.active_cursor,
                y_locks: view.y_locks.clone(),
                lane_scroll: view.lane_scroll,
            })
        })
        .collect();
    let mut workspace = session
        .project_workspace
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    if windows.is_empty() {
        object.remove(GRAPHIC_STATE_KEY);
    } else {
        let state = GraphicStateFile { windows };
        if let Ok(value) = serde_json::to_value(state) {
            object.insert(GRAPHIC_STATE_KEY.to_string(), value);
        }
    }
    session.project_workspace = Some(workspace);
}

fn load_filter_state(session: &crate::app::App, ui: &mut Ui) {
    let Some(state) = session
        .project_workspace
        .as_ref()
        .and_then(|workspace| workspace.get(FILTER_STATE_KEY))
    else {
        return;
    };
    if let Some(library) = state.get("library") {
        ui.filter_library = normalize_library(library);
    }
    if let Some(panels) = state.get("panels").and_then(|value| value.as_object()) {
        ui.panel_filters.clear();
        for (key_text, filter_value) in panels {
            let Some(key) = super::measurement::parse_panel_key(key_text) else {
                continue;
            };
            let Some(scope) = panel_scope(key.kind) else {
                continue;
            };
            let group = normalize_filter(filter_value, scope);
            if group.is_active() {
                ui.panel_filters.insert(key, group);
            }
        }
    }
}

fn save_filter_state(session: &mut crate::app::App, ui: &Ui) {
    let mut workspace = session
        .project_workspace
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    let panels: serde_json::Map<String, serde_json::Value> = ui
        .panel_filters
        .iter()
        .filter_map(|(key, filter)| {
            let pruned = filter.prune();
            if !pruned.is_active() {
                return None;
            }
            Some((
                super::measurement::panel_key_text(*key),
                serde_json::to_value(pruned).ok()?,
            ))
        })
        .collect();
    if ui.filter_library.is_empty() && panels.is_empty() {
        object.remove(FILTER_STATE_KEY);
    } else {
        let library =
            serde_json::to_value(&ui.filter_library).unwrap_or_else(|_| serde_json::json!([]));
        object.insert(
            FILTER_STATE_KEY.to_string(),
            serde_json::json!({ "library": library, "panels": panels }),
        );
    }
    session.project_workspace = Some(workspace);
}

fn read_reference_csv(
    path: &Path,
    keys: &[crate::observe::SigKey],
    app: &crate::app::App,
) -> Result<crate::reference::ReferenceRun, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("读取参考 CSV 失败：{error}"))?;
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header = lines.next().ok_or_else(|| "参考 CSV 为空".to_string())?;
    let columns: Vec<&str> = header.split(',').map(str::trim).collect();
    let mut selected: Vec<(usize, crate::observe::SigKey, Vec<[f64; 2]>)> = Vec::new();
    for key in keys {
        let bus_name = app.sig_bus_label(key);
        let qualified = format!("{bus_name}:{}", key.name());
        let index = columns
            .iter()
            .position(|column| *column == qualified)
            .or_else(|| columns.iter().position(|column| *column == key.name()))
            .or_else(|| columns.iter().position(|column| *column == key.text()));
        if let Some(index) = index
            && index > 0
        {
            selected.push((index, key.clone(), Vec::new()));
        }
    }
    if selected.is_empty() {
        return Err("参考 CSV 中没有与信号曲线信号匹配的列".to_string());
    }
    for line in lines.take(200_000) {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let Some(time) = fields
            .first()
            .and_then(|field| field.parse::<f64>().ok())
            .filter(|value| value.is_finite())
        else {
            continue;
        };
        for (index, _, points) in &mut selected {
            if let Some(value) = fields
                .get(*index)
                .and_then(|field| field.parse::<f64>().ok())
                .filter(|value| value.is_finite())
            {
                points.push([time, value]);
            }
        }
    }
    let signals: Vec<crate::reference::ReferenceSignal> = selected
        .into_iter()
        .filter(|(_, _, points)| !points.is_empty())
        .map(|(_, key, points)| crate::reference::ReferenceSignal {
            name: key.name().to_string(),
            bus: app.sig_bus_label(&key),
            unit: app
                .snap
                .subs
                .iter()
                .find(|sub| sub.key == key)
                .map(|sub| sub.unit.clone())
                .unwrap_or_default(),
            key: key.text(),
            points,
        })
        .collect();
    if signals.is_empty() {
        return Err("参考 CSV 中没有信号曲线信号的采样".to_string());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    Ok(crate::reference::ReferenceRun {
        name,
        offset_s: 0.0,
        signals,
    })
}

pub(super) fn pick_save_path(
    ctx: &Context,
    title: &str,
    initial: &str,
    ext: &str,
) -> Option<PathBuf> {
    NativeApp::pick_save_path_inner(ctx, title, initial, ext)
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

pub(super) fn ensure_windows(app: &mut crate::app::App) {
    if app.trace_windows.is_empty() {
        app.new_trace_window();
    }
    if app.msg_windows.is_empty() {
        app.new_msg_window();
    }
    if app.stats_windows.is_empty() {
        app.new_stats_window();
    }
    if app.graphics.is_empty() {
        app.new_graphics_window();
    }
    if app.values_windows.is_empty() {
        app.new_values_window();
    }
    if app.state_trackers.is_empty() {
        app.new_state_window();
    }
}

pub(super) fn panel_instances(app: &crate::app::App, kind: PanelKind) -> Vec<(u32, String)> {
    match kind {
        PanelKind::Trace => app
            .trace_windows
            .iter()
            .map(|window| (window.id, window.name.clone()))
            .collect(),
        PanelKind::Messages => app
            .msg_windows
            .iter()
            .map(|window| (window.id, window.name.clone()))
            .collect(),
        PanelKind::Graphic => app
            .graphics
            .iter()
            .map(|window| (window.id, window.name.clone()))
            .collect(),
        PanelKind::Values => app
            .values_windows
            .iter()
            .map(|window| (window.id, window.name.clone()))
            .collect(),
        PanelKind::State => app
            .state_trackers
            .iter()
            .map(|window| (window.id, window.name.clone()))
            .collect(),
        PanelKind::Recorder => app
            .snap
            .recorders
            .iter()
            .map(|recorder| (recorder.id, recorder.name.clone()))
            .collect(),
        PanelKind::Rate
        | PanelKind::Statistics
        | PanelKind::Bus
        | PanelKind::Spec
        | PanelKind::SomeIp
        | PanelKind::Write
        | PanelKind::Calibration => vec![(0, kind.label().to_string())],
        PanelKind::PanelPage => Vec::new(),
    }
}

pub(super) fn first_ref(app: &crate::app::App, kind: PanelKind) -> PanelRef {
    let id = match kind {
        PanelKind::Trace => app.trace_windows.first().map(|w| w.id).unwrap_or(0),
        PanelKind::Messages => app.msg_windows.first().map(|w| w.id).unwrap_or(0),
        PanelKind::Graphic => app.graphics.first().map(|w| w.id).unwrap_or(0),
        PanelKind::Values => app.values_windows.first().map(|w| w.id).unwrap_or(0),
        PanelKind::State => app.state_trackers.first().map(|w| w.id).unwrap_or(0),
        PanelKind::Recorder => app.snap.recorders.first().map(|r| r.id).unwrap_or(1),
        _ => 0,
    };
    PanelRef { kind, id }
}

pub(super) fn create_window(app: &mut crate::app::App, kind: PanelKind) -> u32 {
    match kind {
        PanelKind::Trace => {
            app.new_trace_window();
            app.trace_windows.last().map(|w| w.id).unwrap_or(0)
        }
        PanelKind::Messages => {
            app.new_msg_window();
            app.msg_windows.last().map(|w| w.id).unwrap_or(0)
        }
        PanelKind::Graphic => {
            app.new_graphics_window();
            app.graphics.last().map(|w| w.id).unwrap_or(0)
        }
        PanelKind::Values => {
            app.new_values_window();
            app.values_windows.last().map(|w| w.id).unwrap_or(0)
        }
        PanelKind::State => {
            app.new_state_window();
            app.state_trackers.last().map(|w| w.id).unwrap_or(0)
        }
        _ => 0,
    }
}

pub(super) fn panel_title(app: &crate::app::App, pref: PanelRef) -> String {
    match pref.kind {
        PanelKind::Trace => app
            .trace_windows
            .iter()
            .find(|window| window.id == pref.id)
            .map(|window| window.name.clone()),
        PanelKind::Messages => app
            .msg_windows
            .iter()
            .find(|window| window.id == pref.id)
            .map(|window| window.name.clone()),
        PanelKind::Graphic => app
            .graphics
            .iter()
            .find(|window| window.id == pref.id)
            .map(|window| window.name.clone()),
        PanelKind::Values => app
            .values_windows
            .iter()
            .find(|window| window.id == pref.id)
            .map(|window| window.name.clone()),
        PanelKind::State => app
            .state_trackers
            .iter()
            .find(|window| window.id == pref.id)
            .map(|window| window.name.clone()),
        PanelKind::Recorder => app
            .snap
            .recorders
            .iter()
            .find(|recorder| recorder.id == pref.id)
            .map(|recorder| recorder.name.clone()),
        PanelKind::PanelPage => None,
        _ => Some(pref.kind.label().to_string()),
    }
    .unwrap_or_else(|| format!("{}（缺失）", pref.kind.label()))
}

pub(super) fn instance_index(app: &crate::app::App, kind: PanelKind, id: u32) -> Option<usize> {
    match kind {
        PanelKind::Trace => app.trace_windows.iter().position(|w| w.id == id),
        PanelKind::Messages => app.msg_windows.iter().position(|w| w.id == id),
        PanelKind::Graphic => app.graphics.iter().position(|w| w.id == id),
        PanelKind::Values => app.values_windows.iter().position(|w| w.id == id),
        PanelKind::State => app.state_trackers.iter().position(|w| w.id == id),
        PanelKind::Recorder => app.snap.recorders.iter().position(|r| r.id == id),
        PanelKind::Rate
        | PanelKind::Statistics
        | PanelKind::Bus
        | PanelKind::Spec
        | PanelKind::SomeIp
        | PanelKind::Write
        | PanelKind::Calibration => Some(0),
        PanelKind::PanelPage => None,
    }
}

pub(super) fn panel_key(app: &crate::app::App, pref: PanelRef) -> PanelKey {
    // Keep the slot selector as the key id for singletons; for multi-instance
    // panels the selector already is the stable window id.
    let _ = app;
    PanelKey {
        kind: pref.kind,
        id: pref.id,
    }
}

pub(super) fn panel_queries(ui: &Ui, key: PanelKey) -> String {
    ui.queries.get(&key).cloned().unwrap_or_default()
}

pub(super) struct MessageDisplay {
    pub(super) msg: usize,
    pub(super) child: Option<usize>,
}

pub(super) fn message_display_rows(
    app: &crate::app::App,
    rows: &[model::MessageRow],
) -> Vec<MessageDisplay> {
    let mut out = Vec::new();
    for (msg, row) in rows.iter().enumerate() {
        out.push(MessageDisplay { msg, child: None });
        if app.expanded_messages.contains(&row.key) {
            for child in 0..row.signals.len() {
                out.push(MessageDisplay {
                    msg,
                    child: Some(child),
                });
            }
        }
    }
    out
}

fn clear_picker_entry() -> PickerEntry {
    PickerEntry {
        signal: CatalogSignal {
            key: crate::observe::SigKey::derived("clear", "（清除）"),
            name: "（清除）".to_string(),
            unit: String::new(),
            min: 0.0,
            max: 0.0,
            initial: None,
            comment: String::new(),
            group: None,
        },
        bus: String::new(),
        message: String::new(),
        ecu: String::new(),
        sysvar: None,
        clear: true,
    }
}

fn build_sysvar_picker_entries(app: &crate::app::App) -> Vec<PickerEntry> {
    app.snap
        .sysvars
        .iter()
        .map(|view| {
            let full = format!("{}::{}", view.def.namespace, view.def.name);
            PickerEntry {
                signal: CatalogSignal {
                    key: crate::observe::SigKey::derived("sysvar", view.def.name.clone()),
                    name: view.def.name.clone(),
                    unit: view.def.unit.clone(),
                    min: view.def.min.unwrap_or(0.0),
                    max: view.def.max.unwrap_or(0.0),
                    initial: Some(view.def.init),
                    comment: view.def.comment.clone(),
                    group: None,
                },
                bus: "系统变量".to_string(),
                message: view.def.namespace.clone(),
                ecu: String::new(),
                sysvar: Some(full),
                clear: false,
            }
        })
        .collect()
}

fn build_picker_entries(catalog: &model::Catalog) -> Vec<PickerEntry> {
    let mut entries = Vec::new();
    let mut push_signal = |bus: &str, message: &str, ecu: &str, signal: &CatalogSignal| {
        entries.push(PickerEntry {
            signal: signal.clone(),
            bus: bus.to_string(),
            message: message.to_string(),
            ecu: ecu.to_string(),
            sysvar: None,
            clear: false,
        });
    };
    for channel in &catalog.channels {
        for message in &channel.messages {
            for signal in &message.signals {
                push_signal(&channel.name, &message.name, &message.ecu, signal);
            }
        }
    }
    for signal in &catalog.derived {
        push_signal("派生", "派生通道", "", signal);
    }
    entries.sort_by(|a, b| {
        a.bus
            .cmp(&b.bus)
            .then_with(|| a.message.cmp(&b.message))
            .then_with(|| a.signal.name.cmp(&b.signal.name))
    });
    entries
}

fn short_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn bus_kind_label(kind: &str) -> &'static str {
    match kind {
        "can" => "CAN",
        "flexray" => "FlexRay",
        "ethernet" => "Ethernet",
        _ => "总线",
    }
}

fn gen_picker_list_rect(popup: Rect) -> Rect {
    Rect::new(
        popup.x + 2,
        popup.y + 2,
        popup.w.saturating_sub(4),
        popup.h.saturating_sub(4),
    )
}

pub(super) fn apply_source_field(
    src: &mut crate::sim::ValueSrc,
    field: SourceField,
    text: &str,
) -> Result<(), String> {
    let numeric = |label: &str, text: &str, positive_only: bool| -> Result<f64, String> {
        match text.trim().parse::<f64>() {
            Ok(value)
                if value.is_finite()
                    && if positive_only {
                        value > 0.0
                    } else {
                        value >= 0.0
                    } =>
            {
                Ok(value)
            }
            _ => Err(format!(
                "{label}必须为{}",
                if positive_only { "正数" } else { "非负数" }
            )),
        }
    };
    match field {
        SourceField::Lo => numeric("下限", text, false).map(|value| src.lo = value),
        SourceField::Hi => numeric("上限", text, false).map(|value| src.hi = value),
        SourceField::Period => numeric("周期", text, false).map(|ms| {
            src.period_us = (ms * 1000.0).round() as u64;
        }),
        SourceField::Phase => numeric("相位", text, false).map(|ms| {
            src.phase_us = (ms * 1000.0).round() as u64;
        }),
        SourceField::Redraw => numeric("重绘间隔", text, false).map(|ms| {
            src.redraw_us = (ms * 1000.0).round() as u64;
        }),
        SourceField::Seq => {
            let mut seq = Vec::new();
            for part in text
                .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';')
                .filter(|part| !part.is_empty())
            {
                match part.parse::<f64>() {
                    Ok(value) if value.is_finite() => seq.push(value),
                    _ => return Err("seq 需要以逗号分隔的数字".to_string()),
                }
            }
            src.seq = seq;
            Ok(())
        }
    }
}

pub(super) fn ms_text(us: u64) -> String {
    if us.is_multiple_of(1000) {
        return (us / 1000).to_string();
    }
    let mut text = format!("{:.3}", us as f64 / 1000.0);
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

pub(super) fn fmt_num(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_screenshot(native: &mut NativeApp, cols: u16, rows: u16, file: &str) -> (u32, u32) {
        let mut buffer = canvat::Buffer::new(cols, rows);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let p = super::super::theme::palette();
        let options = canvat::RenderOptions::default().background(p.background);
        let image = canvat::render_buffer(&buffer, &options).expect("offscreen render");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        image.save_png(&path).expect("write screenshot");
        (image.width(), image.height())
    }

    fn screenshot_workspace() -> (NativeApp, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("roxy_can_screenshot_sample_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.open_project_path(&project);
        let catalog = model::build_catalog(&native.session);
        let key_for = |name: &str| {
            catalog
                .channels
                .iter()
                .flat_map(|channel| &channel.messages)
                .flat_map(|message| &message.signals)
                .find(|signal| signal.name == name)
                .map(|signal| signal.key.clone())
                .unwrap_or_else(|| panic!("sample signal {name}"))
        };
        for name in ["EngineSpeed", "ThrottlePos", "VehicleSpeed"] {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Values(0),
                key_for(name),
                true,
            );
        }
        for row in &mut native.session.values_windows[0].rows {
            let name = row.key.name().to_string();
            if name == "EngineSpeed" {
                row.band_set_id = Some(crate::sample_project::SAMPLE_SCRIPT_BAND_SET.to_string());
                row.bar = crate::observe::ValueBar::Bands;
                row.digits = 0;
            } else {
                row.bar = crate::observe::ValueBar::Range;
                row.digits = if name == "ThrottlePos" { 0 } else { 1 };
            }
        }
        native.session.values_windows[0].columns = 1;

        for name in ["EngineSpeed", "ThrottlePos", "VehicleSpeed"] {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::State(0),
                key_for(name),
                true,
            );
        }
        let engine_key = key_for("EngineSpeed");
        native.session.state_trackers[0].rules.insert(
            engine_key,
            crate::observe::StateRule {
                bands: vec![
                    crate::band::Band {
                        upper: Some(2_000.0),
                        inclusive: false,
                        text: "idle".to_string(),
                        color: Some(1),
                    },
                    crate::band::Band {
                        upper: Some(5_000.0),
                        inclusive: false,
                        text: "cruise".to_string(),
                        color: Some(2),
                    },
                    crate::band::Band {
                        upper: None,
                        inclusive: false,
                        text: "boost".to_string(),
                        color: Some(3),
                    },
                ],
                band_set_id: Some(crate::sample_project::SAMPLE_SCRIPT_BAND_SET.to_string()),
            },
        );
        native.session.state_trackers[0].time_window_s = 20.0;

        native.session.start_virtual();
        for step in 1..=290u64 {
            let now = step * 50_000;
            if step == 40 {
                native.execute_calibration_action(CalibrationAction::Connect);
            }
            if step == 80 {
                native.execute_calibration_action(CalibrationAction::ReadAll);
            }
            if step == 100 {
                native.session.send(crate::bus::BusCommand::PanelSendFrame {
                    channel: 0,
                    id: 0x501,
                    extended: false,
                    data: vec![1],
                    physical: false,
                    signals: Default::default(),
                });
            }
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let mut now = 290 * 50_000;
        let mut lights_on = false;
        for _ in 0..2 {
            native.session.send(crate::bus::BusCommand::PanelSendFrame {
                channel: 0,
                id: 0x501,
                extended: false,
                data: vec![1],
                physical: false,
                signals: Default::default(),
            });
            now += 50_000;
            native.session.advance_clock(now);
            native.session.tick(now);
            let mut last_light_level = 0u8;
            for frame in native.session.snap.trace.iter() {
                if frame.id == 0x502 {
                    last_light_level = frame.data[0] & 3;
                }
            }
            if last_light_level == 3 {
                lights_on = true;
                break;
            }
        }
        assert!(lights_on, "car lights end the screenshot run switched on");
        native.session.status = "测量中 · 仿真 · 1 条总线 · 2 个发生器条目".to_string();
        for index in 0..120 {
            let x = index as f64;
            let total = 205.0 + 16.0 * (x * 0.37).sin() + 7.0 * (x * 0.73).cos();
            let can1 = total * (0.40 + 0.03 * (x * 0.19).sin());
            native.ui.rate_series.push_back(RatePoint {
                total,
                bus_rates: vec![can1, total - can1],
            });
        }
        native.ui.fps = 205.0;
        (native, dir)
    }

    #[test]
    #[ignore = "regenerates the README screenshots; run manually with --ignored"]
    fn generate_readme_screenshots() {
        if super::super::theme::active_theme() != UiTheme::Roxy {
            super::super::theme::set_theme(UiTheme::Roxy);
        }
        let (mut native, dir) = screenshot_workspace();
        native.ui.project_label = "roxy-can-sample.rxproj".to_string();
        native.ui.project_dirty = false;
        let graphic = first_ref(&native.session, PanelKind::Graphic);
        let state = first_ref(&native.session, PanelKind::State);
        let rate = first_ref(&native.session, PanelKind::Rate);
        let bus = first_ref(&native.session, PanelKind::Bus);
        let stats = first_ref(&native.session, PanelKind::Statistics);
        let trace = first_ref(&native.session, PanelKind::Trace);
        let calibration = first_ref(&native.session, PanelKind::Calibration);
        let sample_dock = native.ui.dock.clone();

        // 1. Sample default workspace: Calibration / Graphic | Trace / Messages / Values.
        native.ui.maximized_slot = None;
        native.session.graphics[0].stacked = true;
        native.session.graphics[0].time_window_s = 10.0;
        let dims = save_screenshot(&mut native, 160, 40, "screenshot.png");
        println!("screenshot.png {}x{}", dims.0, dims.1);

        // 2. Analysis layout: Rate / Bus load | State | Messages stats.
        let mut dock = DockLayout::blank();
        dock.columns.truncate(1);
        dock.columns[0].weight = 1200;
        let left = [
            dock.make_slot(Some(rate), DEFAULT_SLOT_WEIGHT),
            dock.make_slot(Some(bus), DEFAULT_SLOT_WEIGHT),
        ];
        let middle = [dock.make_slot(Some(state), DEFAULT_SLOT_WEIGHT)];
        let right = [dock.make_slot(Some(stats), DEFAULT_SLOT_WEIGHT)];
        dock.columns[0].slots.extend(left);
        dock.columns.push(DockColumn {
            slots: middle.to_vec(),
            weight: 900,
        });
        dock.columns.push(DockColumn {
            slots: right.to_vec(),
            weight: 1300,
        });
        native.ui.dock = dock;
        native.ui.maximized_slot = None;
        let dims = save_screenshot(&mut native, 210, 40, "screenshot-layouts.png");
        println!("screenshot-layouts.png {}x{}", dims.0, dims.1);

        // 3. Single column Graphic maximized with A/B analysis.
        native.ui.dock = DockLayout::single(Some(graphic));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].stacked = true;
        native.session.graphics[0].time_window_s = 9.0;
        let last_s = model::chart_data_bounds(&native.session, 0)
            .map(|(_, last)| last as f64 / 1e6)
            .unwrap_or(15.0);
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            ChartView {
                end_s: None,
                cursors: vec![
                    ChartCursor {
                        id: 1,
                        t_us: ((last_s - 6.6).max(0.0) * 1e6) as u64,
                    },
                    ChartCursor {
                        id: 2,
                        t_us: ((last_s - 4.0).max(0.0) * 1e6) as u64,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: HashMap::new(),
                lane_scroll: 0,
            },
        );
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-signals.png");
        println!("screenshot-signals.png {}x{}", dims.0, dims.1);

        // 4. Calibration connected to the scripted ECU, with Trace alongside.
        let mut dock = DockLayout::blank();
        dock.columns[0].weight = 1250;
        dock.columns[1].weight = 750;
        let left = [dock.make_slot(Some(calibration), DEFAULT_SLOT_WEIGHT)];
        let right = [dock.make_slot(Some(trace), DEFAULT_SLOT_WEIGHT)];
        dock.columns[0].slots.extend(left);
        dock.columns[1].slots.extend(right);
        native.ui.dock = dock;
        native.ui.maximized_slot = None;
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-calibration.png");
        println!("screenshot-calibration.png {}x{}", dims.0, dims.1);

        // 5. Panel operation page showing live car-light status.
        native.ui.dock = sample_dock.clone();
        native.ui.maximized_slot = None;
        native.ui.shell_mode = ShellMode::Panel;
        native.ui.panel_edit = false;
        native.ui.panel_selected = None;
        if let Some(page) = native
            .ui
            .panel_book
            .pages
            .iter()
            .find(|page| page.name == "Car lights")
        {
            native.ui.panel_book.active_id = page.id.clone();
        }
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-panel.png");
        println!("screenshot-panel.png {}x{}", dims.0, dims.1);

        // 6. Panel edit mode with the Right light Value selected in the inspector.
        native.execute_panel_action(PanelShellAction::EditToggle);
        let selected = native
            .ui
            .panel_book
            .active()
            .and_then(|page| {
                page.widgets.iter().find(|widget| {
                    widget.get("kind").and_then(|value| value.as_str()) == Some("value")
                })
            })
            .and_then(|widget| widget.get("id"))
            .and_then(|id| id.as_str())
            .map(str::to_string)
            .expect("sample value widget");
        native.execute_panel_action(PanelShellAction::SelectWidget(selected));
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-panel-edit.png");
        println!("screenshot-panel-edit.png {}x{}", dims.0, dims.1);
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.ui.panel_selected = None;
        native.ui.shell_mode = ShellMode::Standard;

        // 7. Node Scripts editor with the sample body ECU source checked.
        native.ui.dock = sample_dock.clone();
        native.ui.maximized_slot = None;
        let node_id = native
            .session
            .snap
            .nodes
            .first()
            .expect("sample script node")
            .id;
        let source = native.session.snap.nodes[0].source.clone();
        native
            .session
            .send(crate::bus::BusCommand::CheckNodeSource {
                id: node_id,
                source,
            });
        native.session.settle();
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-scripts.png");
        println!("screenshot-scripts.png {}x{}", dims.0, dims.1);

        // 8. Interactive Generator with the EngineStatus sources expanded.
        native.ui.modal = None;
        native.open_generator_modal();
        if let Some(Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.selected = 0;
            state.entry_selected = 0;
            state.sources_open.clear();
            state.sources_open.insert((0, 0x100));
        }
        let dims = save_screenshot(&mut native, 160, 40, "screenshot-generator.png");
        println!("screenshot-generator.png {}x{}", dims.0, dims.1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picker_adds_signals_to_values_graphic_and_state() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        for (target, kind) in [
            (PickTarget::Values(0), PanelKind::Values),
            (PickTarget::Graphic { window: 0 }, PanelKind::Graphic),
            (PickTarget::State(0), PanelKind::State),
        ] {
            native.open_picker(target);
            let picker = native.ui.picker.as_ref().expect("picker opens");
            assert!(!picker.entries.is_empty(), "catalog has sample signals");
            native.picker_add(0);
            let count = match kind {
                PanelKind::Values => native.session.values_windows[0].rows.len(),
                PanelKind::Graphic => native.session.graphics[0].signals.len(),
                PanelKind::State => native.session.state_trackers[0].signals.len(),
                _ => unreachable!(),
            };
            assert_eq!(count, 1, "{kind:?} received the signal");
            native.ui.picker = None;
        }
    }

    fn picker_mouse(x: u16, y: u16, kind: MouseKind, clicks: u8) -> MouseEvent {
        MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        }
    }

    fn render_picker(native: &mut NativeApp, width: u16, height: u16) -> (String, canvat::Buffer) {
        let mut buffer = canvat::Buffer::new(width, height);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    out.push(ch);
                }
            }
            out.push('\n');
        }
        (out, buffer)
    }

    #[test]
    fn graphic_transfer_picker_double_click_buttons_and_checkboxes() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        native.panel_action(graphic_key, PanelAction::GraphicAdd);
        assert!(native.ui.menu.is_none(), "Graphic + Add opens the picker");
        assert!(matches!(
            native.ui.picker.as_ref().map(|picker| &picker.target),
            Some(PickTarget::Graphic { window: 0 })
        ));
        let (out, _) = render_picker(&mut native, 120, 32);
        assert!(
            out.contains("可用")
                && out.contains("已选")
                && out.contains("绘制")
                && !out.contains("只读"),
            "two-pane transfer picker renders both lists with only Plot checkbox column: {out}"
        );
        let layout = native
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.layout)
            .expect("picker layout");
        let transfer = layout.transfer.expect("transfer layout");
        let left_list = transfer.left_list;
        let right_list = transfer.right_list;
        {
            let picker = native.ui.picker.as_ref().unwrap();
            assert!(
                picker.input.is_focused() && !picker.right_input.is_focused(),
                "left filter starts active, right filter starts inactive"
            );
        }
        native.handle_picker_mouse(picker_mouse(
            transfer.right_filter.x + 1,
            transfer.right_filter.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        {
            let picker = native.ui.picker.as_ref().unwrap();
            assert!(
                !picker.input.is_focused() && picker.right_input.is_focused(),
                "clicking the right filter transfers canvat focus state"
            );
        }
        native.handle_picker_mouse(picker_mouse(
            transfer.left_filter.x + 1,
            transfer.left_filter.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        {
            let picker = native.ui.picker.as_ref().unwrap();
            assert!(
                picker.input.is_focused() && !picker.right_input.is_focused(),
                "clicking the left filter reactivates it"
            );
        }

        // Double-click the first available row to move it right.
        native.handle_picker_mouse(picker_mouse(
            left_list.x + 2,
            left_list.y,
            MouseKind::Down(MouseButton::Left),
            2,
        ));
        assert_eq!(native.session.graphics[0].signals.len(), 1);
        let source = native.session.graphics[0].signals[0].key.text();
        assert!(
            !native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .filtered
                .iter()
                .any(|&index| {
                    let picker = native.ui.picker.as_ref().unwrap();
                    picker_entry_source(&picker.entries[index]) == source
                }),
            "signal moved right disappears from the available list"
        );
        assert!(native.session.graphics[0].signals[0].plot);
        let selected_name = native.session.graphics[0].signals[0].key.name().to_string();
        let (out, _) = render_picker(&mut native, 120, 32);
        assert!(
            out.contains(&selected_name) && out.contains("已选 (1)"),
            "selected right-list row is actually rendered after moving it right: {out}"
        );

        // Only Plot is optional; the right row stays selected/Read when unchecked.
        let plot_column = transfer.plot_column.expect("Plot column");
        native.handle_picker_mouse(picker_mouse(
            plot_column.x + 1,
            right_list.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let signal = &native.session.graphics[0].signals[0];
        assert!(
            !signal.plot,
            "Plot unchecked but signal stays on the right (implicit Read)"
        );
        assert_eq!(native.session.graphics[0].signals.len(), 1);
        assert!(native.ui.picker.is_some(), "picker stays open");

        // Double-click right row moves it back left.
        native.handle_picker_mouse(picker_mouse(
            right_list.x + 2,
            right_list.y,
            MouseKind::Down(MouseButton::Left),
            2,
        ));
        assert!(native.session.graphics[0].signals.is_empty());
    }

    #[test]
    fn graphic_transfer_picker_filters_all_reorders_and_drags() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        native.panel_action(graphic_key, PanelAction::GraphicAdd);
        {
            let picker = native.ui.picker.as_mut().expect("Graphic picker");
            picker.input.set_text("Engine");
            picker.refilter();
            assert!(
                picker.filtered.len() >= 2 && picker.filtered.len() < picker.entries.len(),
                "Engine filter narrows the available list"
            );
        }
        let filtered_sources: Vec<String> = {
            let picker = native.ui.picker.as_ref().unwrap();
            picker
                .filtered
                .iter()
                .map(|&index| picker_entry_source(&picker.entries[index]))
                .collect()
        };
        let total_entries = native.ui.picker.as_ref().unwrap().entries.len();
        let (_, _) = render_picker(&mut native, 120, 32);
        let layout = native.ui.picker.as_ref().unwrap().layout.unwrap();
        let transfer = layout.transfer.unwrap();
        // All -> right moves only the filtered available rows.
        native.handle_picker_mouse(picker_mouse(
            transfer.all_right.x + 1,
            transfer.all_right.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let signals = &native.session.graphics[0].signals;
        assert_eq!(signals.len(), filtered_sources.len());
        assert!(signals.len() < total_entries);
        assert!(
            signals
                .iter()
                .all(|signal| filtered_sources.contains(&signal.key.text()))
        );

        // Clear left filter, add every remaining signal right, then filter the
        // right list and move only those filtered rows back left.
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.input.set_text("");
            picker.refilter();
        }
        render_picker(&mut native, 120, 32);
        let transfer = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .layout
            .unwrap()
            .transfer
            .unwrap();
        native.handle_picker_mouse(picker_mouse(
            transfer.all_right.x + 1,
            transfer.all_right.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let all_count = native.session.graphics[0].signals.len();
        assert!(all_count > filtered_sources.len());
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.right_input.set_text("Engine");
        }
        render_picker(&mut native, 120, 32);
        let transfer = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .layout
            .unwrap()
            .transfer
            .unwrap();
        native.handle_picker_mouse(picker_mouse(
            transfer.all_left.x + 1,
            transfer.all_left.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        assert_eq!(
            native.session.graphics[0].signals.len(),
            all_count - filtered_sources.len(),
            "All <- moves only right rows matching the right filter"
        );
        assert!(
            native.session.graphics[0]
                .signals
                .iter()
                .all(|signal| !filtered_sources.contains(&signal.key.text()))
        );

        // Clear the right filter and test up/down buttons plus drag reorder.
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.right_input.set_text("");
            picker.right_scroll.scroll_to(0);
        }
        render_picker(&mut native, 120, 32);
        let transfer = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .layout
            .unwrap()
            .transfer
            .unwrap();
        let before: Vec<String> = native.session.graphics[0]
            .signals
            .iter()
            .map(|signal| signal.key.text())
            .collect();
        assert!(before.len() >= 3, "need at least three remaining signals");
        // Select first right row and move it down one.
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        native.handle_picker_mouse(picker_mouse(
            transfer.move_down.x + 1,
            transfer.move_down.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let after_down: Vec<String> = native.session.graphics[0]
            .signals
            .iter()
            .map(|signal| signal.key.text())
            .collect();
        assert_eq!(after_down[0], before[1]);
        assert_eq!(after_down[1], before[0]);
        // Move it back up.
        native.handle_picker_mouse(picker_mouse(
            transfer.move_up.x + 1,
            transfer.move_up.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let after_up: Vec<String> = native.session.graphics[0]
            .signals
            .iter()
            .map(|signal| signal.key.text())
            .collect();
        assert_eq!(after_up, before);
        // Drag first row down onto row 3.
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y + 2,
            MouseKind::Drag(MouseButton::Left),
            0,
        ));
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y + 2,
            MouseKind::Up(MouseButton::Left),
            0,
        ));
        let after_drag: Vec<String> = native.session.graphics[0]
            .signals
            .iter()
            .map(|signal| signal.key.text())
            .collect();
        assert_eq!(after_drag[0], before[1]);
        assert_eq!(after_drag[1], before[2]);
        assert_eq!(after_drag[2], before[0]);
    }

    #[test]
    fn graphic_transfer_header_checkboxes_toggle_filtered_right_rows() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        native.panel_action(graphic_key, PanelAction::GraphicAdd);
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.input.set_text("");
            picker.refilter();
        }
        render_picker(&mut native, 120, 32);
        let transfer = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .layout
            .unwrap()
            .transfer
            .unwrap();
        native.handle_picker_mouse(picker_mouse(
            transfer.all_right.x + 1,
            transfer.all_right.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let total = native.session.graphics[0].signals.len();
        native.handle_picker_mouse(picker_mouse(
            transfer.all_left.x + 1,
            transfer.all_left.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        assert_eq!(native.session.graphics[0].signals.len(), 0);
        // Put everything back, then filter the right pane to Engine rows.
        native.handle_picker_mouse(picker_mouse(
            transfer.all_right.x + 1,
            transfer.all_right.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        assert_eq!(native.session.graphics[0].signals.len(), total);
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.right_input.set_text("Engine");
        }
        render_picker(&mut native, 120, 32);
        let transfer = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .layout
            .unwrap()
            .transfer
            .unwrap();
        let plot_col = transfer.plot_column.unwrap();
        let header_y = transfer.right_list.y - 1;
        let filtered_sources = native.transfer_right_filtered();
        assert!(
            filtered_sources.len() >= 2 && filtered_sources.len() < total,
            "right filter narrows the selected rows"
        );
        native.handle_picker_mouse(picker_mouse(
            plot_col.x + 1,
            header_y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let signals = &native.session.graphics[0].signals;
        let filtered: Vec<_> = signals
            .iter()
            .filter(|signal| filtered_sources.contains(&signal.key.text()))
            .collect();
        assert_eq!(filtered.len(), filtered_sources.len());
        assert!(filtered.iter().all(|signal| !signal.plot));
        assert!(
            signals
                .iter()
                .filter(|signal| !filtered_sources.contains(&signal.key.text()))
                .all(|signal| signal.plot)
        );
    }

    #[test]
    fn panel_value_picker_uses_two_pane_transfer_and_preserves_source_order() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("value".into()));
        let id = native.ui.panel_selected.clone().expect("value selected");
        native.execute_panel_action(PanelShellAction::PickSource);
        assert!(matches!(
            native.ui.picker.as_ref().map(|picker| &picker.target),
            Some(PickTarget::PanelSources(widget)) if widget == &id
        ));
        assert!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .all(|entry| !entry.clear),
            "Value picker is a transfer list, not a single clear row"
        );
        {
            let picker = native.ui.picker.as_mut().unwrap();
            picker.input.set_text("Engine");
            picker.refilter();
            assert!(picker.filtered.len() >= 2);
        }
        let (out, _) = render_picker(&mut native, 120, 32);
        assert!(
            out.contains("可用") && out.contains("已选"),
            "Panel value picker uses the two-pane transfer form: {out}"
        );
        let transfer = native
            .ui
            .picker
            .as_ref()
            .and_then(|picker| picker.layout)
            .and_then(|layout| layout.transfer)
            .expect("transfer layout");
        assert!(
            transfer.plot_column.is_none(),
            "Panel value picker has no Plot column"
        );
        let row_y = transfer.left_list.y;
        native.handle_picker_mouse(picker_mouse(
            transfer.left_list.x + 2,
            row_y,
            MouseKind::Down(MouseButton::Left),
            2,
        ));
        native.handle_picker_mouse(picker_mouse(
            transfer.left_list.x + 2,
            row_y,
            MouseKind::Down(MouseButton::Left),
            2,
        ));
        let sources = native.panel_widget_sources_by_id(&id);
        assert_eq!(sources.len(), 2, "two signals can be selected");
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget.get("id").and_then(|value| value.as_str()) == Some(id.as_str()))
            .cloned()
            .unwrap();
        assert_eq!(
            widget.get("source").and_then(|value| value.as_str()),
            sources.first().map(String::as_str),
            "first source mirrors into legacy source field"
        );
        assert_eq!(
            widget
                .get("sources")
                .and_then(|value| value.as_array())
                .map(Vec::len),
            Some(2),
            "ordered sources array is stored"
        );
        // Reorder with the right-side down button.
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        native.handle_picker_mouse(picker_mouse(
            transfer.move_down.x + 1,
            transfer.move_down.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        let reordered = native.panel_widget_sources_by_id(&id);
        assert_eq!(reordered[0], sources[1]);
        assert_eq!(reordered[1], sources[0]);
        // Double-click right row moves it back left and updates the source field.
        native.handle_picker_mouse(picker_mouse(
            transfer.right_list.x + 2,
            transfer.right_list.y,
            MouseKind::Down(MouseButton::Left),
            2,
        ));
        let remaining = native.panel_widget_sources_by_id(&id);
        assert_eq!(remaining.len(), 1);
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget.get("id").and_then(|value| value.as_str()) == Some(id.as_str()))
            .cloned()
            .unwrap();
        assert_eq!(
            widget.get("source").and_then(|value| value.as_str()),
            remaining.first().map(String::as_str)
        );
    }

    #[test]
    fn picker_completion_popup_supports_arrows_mouse_and_escape() {
        let key = |key: Key| KeyEvent {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let mouse = |x: u16, y: u16, kind: MouseKind, clicks: u8| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(PickTarget::Values(0));
        for ch in "bus:".chars() {
            native.handle_picker_key(key(Key::Char(ch)));
        }
        let picker = native.ui.picker.as_ref().unwrap();
        assert_eq!(picker.completion, Some(PickerField::Bus));
        let candidates: Vec<String> = picker
            .completion_popup
            .items()
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert!(candidates.len() >= 2, "sample has at least two buses");

        native.handle_picker_key(key(Key::Down));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            1
        );
        native.handle_picker_key(key(Key::Up));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            0
        );
        native.handle_picker_key(key(Key::Up));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            0
        );
        native.handle_picker_key(key(Key::Down));
        native.handle_picker_key(key(Key::Enter));
        assert_eq!(
            native.ui.picker.as_ref().unwrap().input.text(),
            format!("bus:{} ", candidates[1])
        );
        assert!(
            native.session.values_windows[0].rows.is_empty(),
            "Enter accepts the completion instead of adding a result row"
        );
        assert!(native.ui.picker.is_some());

        let picker = native.ui.picker.as_mut().unwrap();
        picker.input.set_text("bus:");
        picker.refilter();
        let mut buffer = canvat::Buffer::new(120, 34);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let layout = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .completion_layout
            .expect("completion popup layout");
        let row_y = layout.rect.y + 1;
        let row_x = layout.rect.x + 1;
        native.handle_picker_mouse(mouse(row_x, row_y, MouseKind::Move, 0));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            1,
            "hovering a popup row selects it"
        );
        native.handle_picker_mouse(mouse(row_x, row_y, MouseKind::Down(MouseButton::Left), 1));
        assert_eq!(
            native.ui.picker.as_ref().unwrap().input.text(),
            format!("bus:{} ", candidates[1]),
            "clicking a popup row accepts it"
        );
        assert!(native.ui.picker.is_some());

        let picker = native.ui.picker.as_mut().unwrap();
        picker.input.set_text("bus:");
        picker.refilter();
        assert!(native.ui.picker.as_ref().unwrap().completion_visible());
        native.handle_picker_key(key(Key::Esc));
        let picker = native.ui.picker.as_ref().expect("picker stays open");
        assert!(
            picker.completion.is_none(),
            "first Esc dismisses completion"
        );
        assert!(!picker.completion_popup.is_open());
        native.handle_picker_key(key(Key::Esc));
        assert!(native.ui.picker.is_none(), "second Esc closes the picker");
    }

    #[test]
    fn picker_completion_popup_wheel_scrolls_candidates_without_moving_selection() {
        let mouse = |x: u16, y: u16, kind: MouseKind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(PickTarget::Values(0));
        let picker = native.ui.picker.as_mut().expect("picker opens");
        for index in 0..12 {
            let name = format!("WheelCandidate{index:02}");
            picker.entries.push(PickerEntry {
                signal: CatalogSignal {
                    key: crate::observe::SigKey::derived("wheel-test", &name),
                    name: name.clone(),
                    unit: "rpm".to_string(),
                    min: 0.0,
                    max: 100.0,
                    initial: None,
                    comment: String::new(),
                    group: None,
                },
                bus: "CAN Wheel".to_string(),
                message: "WheelFrame".to_string(),
                ecu: "WheelEcu".to_string(),
                sysvar: None,
                clear: false,
            });
        }
        picker.input.set_text("sig:WheelCandidate");
        picker.refilter();
        assert_eq!(picker.completion_popup.items().len(), 12);
        native.handle_picker_key(KeyEvent {
            key: Key::Down,
            ctrl: false,
            alt: false,
            shift: false,
        });
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            1
        );

        let mut buffer = canvat::Buffer::new(120, 34);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let layout = native
            .ui
            .picker
            .as_ref()
            .unwrap()
            .completion_layout
            .expect("completion popup layout");
        let over = (layout.rect.x + 1, layout.rect.y + 1);
        native.handle_picker_mouse(mouse(over.0, over.1, MouseKind::ScrollDown));
        let picker = native.ui.picker.as_ref().unwrap();
        assert_eq!(
            picker.completion_popup.selected(),
            1,
            "wheel over the completion popup keeps the selected item"
        );
        assert_eq!(
            picker.completion_popup.scroll_offset(),
            3,
            "wheel scrolls the candidate window instead"
        );
        native.handle_picker_mouse(mouse(over.0, over.1, MouseKind::ScrollDown));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .scroll_offset(),
            4,
            "wheel scroll clamps to len - visible_rows"
        );
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .selected(),
            1
        );
        native.handle_picker_mouse(mouse(over.0, over.1, MouseKind::ScrollUp));
        assert_eq!(
            native
                .ui
                .picker
                .as_ref()
                .unwrap()
                .completion_popup
                .scroll_offset(),
            1
        );
    }

    #[test]
    fn picker_query_tokens_filter_by_bus_message_ecu_signal_and_unit() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(PickTarget::Values(0));
        let picker = native.ui.picker.as_mut().expect("picker opens");
        let total = picker.filtered.len();
        assert!(total > 4, "sample catalog has several signals");
        let target = picker
            .entries
            .iter()
            .find(|entry| {
                !entry.ecu.is_empty()
                    && !entry.signal.unit.is_empty()
                    && entry.signal.name.contains("Speed")
            })
            .cloned()
            .expect("sample signal with sender and unit");
        let query = format!(
            "bus:{} msg:{} ecu:{} sig:{} unit:{}",
            target.bus.to_lowercase(),
            target.message.to_lowercase(),
            target.ecu.to_lowercase(),
            target.signal.name.to_lowercase(),
            target.signal.unit.to_lowercase()
        );
        picker.input.set_text(&query);
        picker.refilter();
        assert!(
            picker.filtered.iter().any(|&index| {
                let entry = &picker.entries[index];
                entry.signal.name == target.signal.name && entry.message == target.message
            }),
            "structured tokens find the signal"
        );
        assert!(
            picker.filtered.len() < total,
            "structured tokens narrow the catalog"
        );
        assert!(
            picker.filtered.iter().all(|&index| {
                let entry = &picker.entries[index];
                entry.bus.eq_ignore_ascii_case(&target.bus)
                    && entry.message.eq_ignore_ascii_case(&target.message)
                    && entry.ecu.eq_ignore_ascii_case(&target.ecu)
                    && entry.signal.unit.eq_ignore_ascii_case(&target.signal.unit)
            }),
            "every row satisfies all ANDed field tokens"
        );

        picker.input.set_text("bus:NoSuchBus");
        picker.refilter();
        assert!(picker.filtered.is_empty(), "unknown bus matches nothing");
        picker.input.set_text("ecu:NoSuchSender");
        picker.refilter();
        assert!(picker.filtered.is_empty(), "unknown ECU matches nothing");
        picker.input.set_text("Speed");
        picker.refilter();
        assert!(
            picker.filtered.iter().all(|&index| {
                let entry = &picker.entries[index];
                entry.signal.name.to_lowercase().contains("speed")
                    || entry.message.to_lowercase().contains("speed")
                    || entry.bus.to_lowercase().contains("speed")
                    || entry.ecu.to_lowercase().contains("speed")
                    || entry.signal.unit.to_lowercase().contains("speed")
                    || entry.signal.comment.to_lowercase().contains("speed")
            }),
            "bare terms match any displayed field"
        );
    }

    #[test]
    fn picker_keyboard_tab_completes_and_enter_selects() {
        let key = |key: Key| KeyEvent {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(PickTarget::Values(0));
        for ch in "bus:".chars() {
            native.handle_picker_key(key(Key::Char(ch)));
        }
        let picker = native.ui.picker.as_ref().expect("picker stays open");
        assert_eq!(picker.input.text(), "bus:");
        let first_bus = picker.completion_popup.items()[0].label.clone();
        native.handle_picker_key(key(Key::Tab));
        assert_eq!(
            native.ui.picker.as_ref().unwrap().input.text(),
            format!("bus:{first_bus} ")
        );
        let picker = native.ui.picker.as_ref().unwrap();
        let entry_index = picker.filtered[picker.selected];
        let expected = picker.entries[entry_index].signal.key.clone();
        native.handle_picker_key(key(Key::Enter));
        assert!(
            native.session.values_windows[0]
                .rows
                .iter()
                .any(|row| row.key == expected),
            "Enter activates the selected signal row"
        );
        assert!(
            native.ui.picker.is_some(),
            "multi-add pickers stay open after one row"
        );
        native.handle_picker_key(key(Key::Esc));
        assert!(native.ui.picker.is_none(), "Esc closes the picker");
    }

    #[test]
    fn picker_completion_cycles_bus_message_and_ecu_hints() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(PickTarget::Values(0));
        let picker = native.ui.picker.as_mut().expect("picker opens");

        picker.input.set_text("bus:");
        picker.refilter();
        assert_eq!(picker.completion, Some(PickerField::Bus));
        assert!(!picker.completion_popup.items().is_empty());
        let first_bus = picker.completion_popup.items()[0].label.clone();
        assert!(
            picker.accept_selected_completion(),
            "accepting completion replaces the token"
        );
        assert_eq!(picker.input.text(), format!("bus:{first_bus} "));
        assert!(
            picker.completion.is_none(),
            "a trailing space ends completion"
        );
        assert!(!picker.completion_popup.is_open());
        assert!(
            picker
                .filtered
                .iter()
                .all(|&index| { picker.entries[index].bus.eq_ignore_ascii_case(&first_bus) })
        );

        let target = picker
            .entries
            .iter()
            .find(|entry| !entry.ecu.is_empty() && !entry.message.is_empty())
            .cloned()
            .expect("sample signal with message and sender");
        let ecu_prefix: String = target.ecu.chars().take(2).collect();
        picker.input.set_text(format!(
            "bus:{} msg:{} ecu:{}",
            target.bus, target.message, ecu_prefix
        ));
        picker.refilter();
        assert_eq!(picker.completion, Some(PickerField::Ecu));
        let candidates: Vec<String> = picker
            .completion_popup
            .items()
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert!(
            candidates
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&target.ecu)),
            "matching ECU is offered: {:?}",
            candidates
        );
        let first_ecu = candidates[0].clone();
        assert!(picker.accept_selected_completion());
        assert_eq!(
            picker.input.text(),
            format!("bus:{} msg:{} ecu:{first_ecu} ", target.bus, target.message)
        );
        assert!(!picker.filtered.is_empty());
        assert!(
            picker
                .filtered
                .iter()
                .all(|&index| { picker.entries[index].ecu.eq_ignore_ascii_case(&first_ecu) })
        );

        picker
            .input
            .set_text(format!("bus:{} msg:Engine", target.bus));
        picker.refilter();
        assert_eq!(picker.completion, Some(PickerField::Msg));
        assert!(
            picker
                .completion_popup
                .items()
                .iter()
                .all(|item| item.label.to_lowercase().contains("engine"))
        );
    }

    #[test]
    fn values_row_actions_reorder_toggle_and_remove() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key_a = native
            .session
            .can_key(0, 0x100, false, "EngineSpeed".to_string());
        let key_b = native
            .session
            .can_key(0, 0x200, false, "VehicleSpeed".to_string());
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Values(0),
            key_a.clone(),
            true,
        );
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Values(0),
            key_b.clone(),
            true,
        );
        native.values_row_action(0, key_a.clone(), RowAction::ToggleBar);
        assert_eq!(
            native.session.values_windows[0].rows[0].bar,
            crate::observe::ValueBar::Range
        );
        native.values_row_action(0, key_b.clone(), RowAction::MoveUp);
        assert_eq!(native.session.values_windows[0].rows[0].key, key_b);
        native.values_row_action(0, key_b, RowAction::Remove);
        assert_eq!(native.session.values_windows[0].rows.len(), 1);
    }

    #[test]
    fn values_row_settings_bind_band_set_and_digits() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.band_sets.push(crate::band::BandSet {
            id: "zones".into(),
            name: "Zones".into(),
            bands: vec![
                crate::band::Band {
                    upper: Some(50.0),
                    inclusive: true,
                    text: "low".into(),
                    color: Some(1),
                },
                crate::band::Band::final_band(Some(3)),
            ],
        });
        let key = native
            .session
            .can_key(0, 0x100, false, "EngineSpeed".to_string());
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Values(0), key.clone(), true);
        native.values_row_action(0, key.clone(), RowAction::Settings);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ValueRow(state)) if state.digits == 1 && state.band_set_id.is_none()
        ));
        native.execute_value_row_action(ValueRowAction::BandSetMenu);
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 2));
        native.ui.close_menu();
        native.execute_value_row_action(ValueRowAction::SetBandSet("zones".into()));
        native.execute_value_row_action(ValueRowAction::SetDigits(3));
        native.execute_value_row_action(ValueRowAction::Apply);
        assert!(native.ui.modal.is_none());
        let row = &native.session.values_windows[0].rows[0];
        assert_eq!(row.digits, 3);
        assert_eq!(row.band_set_id.as_deref(), Some("zones"));
        let view = model::values_view(&native.session, 0, "");
        assert_eq!(view.rows[0].bands.len(), 2);
        assert_eq!(crate::band::band_index(&view.rows[0].bands, 25.0), Some(0));
        assert_eq!(crate::band::band_index(&view.rows[0].bands, 75.0), Some(1));

        native.values_row_action(0, key, RowAction::Settings);
        native.execute_value_row_action(ValueRowAction::SetBandSet(String::new()));
        native.execute_value_row_action(ValueRowAction::Apply);
        let row = &native.session.values_windows[0].rows[0];
        assert!(row.band_set_id.is_none());
        assert_eq!(row.bands.len(), 1);
        assert!(row.bands[0].upper.is_none());
    }

    #[test]
    fn simulation_pause_state_toggles_without_duplicate_run_menu() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        assert!(!native.session.snap.trace_paused);
        native.set_simulation_paused(true);
        assert!(native.session.snap.trace_paused);
        native.set_simulation_paused(false);
        assert!(!native.session.snap.trace_paused);
        assert_eq!(MENU_TITLES, ["工程", "布局", "设置", "视图", "帮助"]);
        assert!(
            !MENU_TITLES.contains(&"Run"),
            "high-frequency run controls stay in the toolbar"
        );
    }

    #[test]
    fn expand_all_messages_covers_can_flexray_and_ethernet_rows() {
        use crate::aggregate::{EthAgg, EthFlowKey, FrFrameAgg, FrOccupant, MessageAgg};
        use crate::can::frame::{Direction, FrameFlags};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let eth_key = EthFlowKey {
            bus: 1,
            vlan: Some(7),
            dst: [1, 2, 3, 4, 5, 6],
            src: [6, 5, 4, 3, 2, 1],
            ethertype: 0x0800,
            len: 46,
        };
        let expected_eth = eth_key.message_key();
        native.session.snap = std::sync::Arc::new(crate::bus::Snapshot {
            aggs: vec![MessageAgg {
                id: 0x100,
                extended: false,
                channel: 0,
                dir: Direction::Rx,
                count: 1,
                rx: 1,
                tx: 0,
                last_t_us: 1,
                cycle_us: 0.0,
                min_us: f64::MAX,
                max_us: 0.0,
                jitter_us: 0.0,
                len: 0,
                data: [0; crate::can::frame::MAX_CAN_FD_LEN],
                changed_mask: 0,
                flags: FrameFlags::NONE,
            }],
            fr_aggs: vec![FrFrameAgg {
                bus: 0,
                slot: 3,
                occupant: FrOccupant::Frame(2),
                name: None,
                ab: 0,
                count: 1,
                last_t_us: 1,
                cycle_us: 0.0,
                min_us: 0.0,
                max_us: 0.0,
                jitter_us: 0.0,
                payload: Vec::new(),
            }],
            eth_aggs: vec![EthAgg {
                key: eth_key,
                count: 1,
                last_t_us: 1,
                cycle_us: 0.0,
                min_us: 0.0,
                max_us: 0.0,
                jitter_us: 0.0,
                payload: std::sync::Arc::from(Vec::<u8>::new()),
            }],
            ..Default::default()
        });
        native.session.set_all_messages_expanded(true);
        for key in ["can:0:256:false", "fr:0:3:f2", expected_eth.as_str()] {
            assert!(
                native.session.expanded_messages.contains(key),
                "expand all should include {key}: {:?}",
                native.session.expanded_messages
            );
        }
        native.session.set_all_messages_expanded(false);
        assert!(native.session.expanded_messages.is_empty());
    }

    #[test]
    fn panel_actions_select_columns_windows_and_stack() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let values_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Values),
        );
        native.panel_action(values_key, PanelAction::ValuesColumnsMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 2),
            "columns selector opens a dropdown"
        );
        native.ui.close_menu();
        native.panel_action(values_key, PanelAction::ValuesSetColumns(2));
        assert_eq!(native.session.values_windows[0].columns, 2);
        let state_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::State),
        );
        native.panel_action(state_key, PanelAction::StateWindowMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 5),
            "state window opens a dropdown"
        );
        native.ui.close_menu();
        native.panel_action(state_key, PanelAction::StateSetWindow(60.0));
        assert_eq!(native.session.state_trackers[0].time_window_s, 60.0);
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        native.panel_action(graphic_key, PanelAction::GraphicStackMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 2),
            "stack mode opens a dropdown"
        );
        native.ui.close_menu();
        native.panel_action(graphic_key, PanelAction::GraphicSetStack(true));
        assert!(native.session.graphics[0].stacked);
    }

    #[test]
    fn buses_modal_applies_background_hardware_probe_result() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        assert!(
            native.ui.hardware_probe.is_none(),
            "modal construction itself must not block on driver probing"
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        native.ui.hardware_probe = Some(receiver);
        let hardware = model::HardwareView {
            can: vec![model::HwChannelView {
                driver: "Vector".to_string(),
                index: 3,
                name: "VN1610 Channel 4".to_string(),
                detail: None,
            }],
            ..Default::default()
        };
        sender.send(hardware).expect("probe result");
        native.poll_hardware_probe();
        assert!(native.ui.hardware_probe.is_none());
        assert_eq!(
            native.ui.hardware_cache.as_ref().map(|view| view.can.len()),
            Some(1)
        );
        match &native.ui.modal {
            Some(Modal::Buses(state)) => {
                assert_eq!(state.hardware.can.len(), 1);
                assert_eq!(state.hardware.can[0].name, "VN1610 Channel 4");
            }
            _ => panic!("bus modal"),
        }
    }

    #[test]
    fn buses_modal_actions_edit_rates_names_nodes_and_buses() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        let buses = model::bus_views(&native.session);
        assert_eq!(buses.len(), 2);
        native.execute_bus_action(BusHit::Select(0));
        native.execute_bus_action(BusHit::BitrateMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 8),
            "bitrate opens a dropdown of standard rates"
        );
        native.ui.close_menu();
        native.execute_bus_action(BusHit::SetBitrate { ch: 0, kbps: 125 });
        assert_eq!(native.session.snap.channels[0].bitrate_kbps, 125);
        native.execute_bus_action(BusHit::FdRateMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 6),
            "FD data rate opens a dropdown"
        );
        native.ui.close_menu();
        native.execute_bus_action(BusHit::SetFdRate { ch: 0, kbps: 2000 });
        assert_eq!(native.session.snap.channels[0].fd_data_kbps, 2000);

        native.execute_bus_action(BusHit::RenameStart);
        if let Some(Modal::Buses(state)) = native.ui.modal.as_mut() {
            state
                .edit_name
                .as_mut()
                .expect("rename input")
                .set_text("Powertrain");
        }
        native.commit_bus_rename();
        assert_eq!(native.session.snap.channels[0].name, "Powertrain");

        let node = buses[0].can.as_ref().expect("CAN detail").nodes[0]
            .name
            .clone();
        native.execute_bus_action(BusHit::ToggleNode(node.clone()));
        let updated = model::bus_views(&native.session);
        assert!(
            updated[0]
                .can
                .as_ref()
                .expect("CAN detail")
                .nodes
                .iter()
                .find(|entry| entry.name == node)
                .expect("node")
                .simulated,
            "clicking a node toggles it to simulated"
        );

        native.execute_bus_action(BusHit::AddCan);
        assert_eq!(native.session.snap.channel_count, 3);
        native.execute_bus_action(BusHit::AddFr);
        assert_eq!(native.session.fr_buses.len(), 1);
        native.execute_bus_action(BusHit::AddEth);
        assert_eq!(native.session.eth_buses.len(), 1);
        let entries = model::bus_views(&native.session);
        let can3 = entries
            .iter()
            .position(|bus| bus.kind == "can" && bus.index == 2)
            .expect("third CAN bus");
        native.execute_bus_action(BusHit::Select(can3));
        native.execute_bus_action(BusHit::RemoveBus);
        assert!(matches!(
            native.ui.modal,
            Some(Modal::Buses(ref state)) if state.confirm_remove.is_some()
        ));
        native.execute_bus_action(BusHit::ConfirmRemove);
        assert_eq!(native.session.snap.channel_count, 2);
        assert!(matches!(
            native.ui.modal,
            Some(Modal::Buses(ref state)) if state.confirm_remove.is_none()
        ));
    }

    #[test]
    fn buses_modal_mouse_clicks_list_rows_and_detail_actions() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        native.ui.modal_list = Some(Rect::new(0, 0, 20, 10));
        native.ui.modal_detail = Some(Rect::new(30, 0, 40, 20));
        native.ui.overlay_hit_start = 0;
        let click = |x: u16, y: u16| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Down(MouseButton::Left),
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };

        native
            .ui
            .hits
            .push((Rect::new(1, 1, 10, 1), Hit::Bus(BusHit::Select(1))));
        native.handle_buses_mouse(click(2, 1));
        assert!(
            matches!(&native.ui.modal, Some(Modal::Buses(state)) if state.selected == 1),
            "clicking a row in the bus list selects it"
        );

        native
            .ui
            .hits
            .push((Rect::new(1, 2, 10, 1), Hit::Bus(BusHit::Select(0))));
        let node = model::bus_views(&native.session)[0]
            .can
            .as_ref()
            .expect("CAN detail")
            .nodes[0]
            .name
            .clone();
        native.ui.hits.push((
            Rect::new(31, 2, 20, 1),
            Hit::Bus(BusHit::ToggleNode(node.clone())),
        ));
        native.handle_buses_mouse(click(2, 2));
        native.handle_buses_mouse(click(32, 2));
        let bus = &model::bus_views(&native.session)[0];
        assert!(
            bus.can
                .as_ref()
                .expect("CAN detail")
                .nodes
                .iter()
                .find(|entry| entry.name == node)
                .is_some_and(|entry| entry.simulated),
            "clicking a detail action inside the detail pane executes it"
        );
    }

    #[test]
    fn buses_modal_hardware_dropdown_opens_and_selects_with_mouse() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        if let Some(Modal::Buses(state)) = native.ui.modal.as_mut() {
            state.hardware_choices = vec![
                BusHwChoice {
                    label: "alpha".into(),
                    selected: false,
                    action: BusHit::Select(0),
                },
                BusHwChoice {
                    label: "beta".into(),
                    selected: false,
                    action: BusHit::Select(1),
                },
            ];
        }
        native.execute_bus_action(BusHit::HardwareMenu);
        let actions = match &native.ui.menu {
            Some(menu) => {
                assert_eq!(menu.actions.len(), 2, "hardware list opens in a dropdown");
                menu.actions.clone()
            }
            None => panic!("hardware dropdown did not open"),
        };
        native.ui.close_menu();
        let action = actions
            .into_iter()
            .nth(1)
            .flatten()
            .expect("second hardware action");
        match action {
            MenuAction::BusCmd(hit) => native.execute_bus_action(hit),
            other => panic!("unexpected menu action: {other:?}"),
        }
        match &native.ui.modal {
            Some(Modal::Buses(state)) => {
                assert_eq!(state.selected, 1, "the chosen option executed its action");
            }
            _ => panic!("bus modal"),
        }
    }

    #[test]
    fn buses_modal_description_removal_and_bus_mode_errors() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        native.execute_bus_action(BusHit::Select(0));
        native.execute_bus_action(BusHit::RemoveDescription {
            kind: "dbc",
            path: "builtin:sample.dbc".to_string(),
            cluster: String::new(),
        });
        let bus = &model::bus_views(&native.session)[0];
        assert!(bus.descriptions.is_empty(), "DBC description was removed");
        assert!(bus.frames == 0);
        assert!(
            bus.can.as_ref().is_some_and(|can| can.nodes.is_empty()),
            "nodes disappear with the bound database"
        );
        native.execute_bus_action(BusHit::BusMode(true));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Buses(state)) if state.error.contains("请先接入设备")
        ));
        native.execute_bus_action(BusHit::AddEth);
        let before = native.session.eth_length_includes_header;
        native.execute_bus_action(BusHit::ToggleEthHeader);
        assert_eq!(native.session.eth_length_includes_header, !before);
    }

    #[test]
    fn bus_add_description_binds_multiple_files_and_queues_arxml_choice() {
        let dir = std::env::temp_dir().join(format!("roxy_bus_multi_desc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let a = dir.join("a.dbc");
        let b = dir.join("b.dbc");
        let extra = dir.join("extra.dbc");
        let arxml = dir.join("multi.arxml");
        std::fs::write(&a, crate::sample_data::SAMPLE_DBC).expect("write a.dbc");
        std::fs::write(&b, crate::sample_data::SAMPLE_DBC).expect("write b.dbc");
        std::fs::write(&extra, crate::sample_data::MOTBUS_DBC).expect("write extra.dbc");
        std::fs::write(&arxml, crate::test_assets::CAN_ARXML_SAMPLE).expect("write multi.arxml");
        let a_text = a.to_string_lossy().into_owned();
        let b_text = b.to_string_lossy().into_owned();
        let extra_text = extra.to_string_lossy().into_owned();
        let arxml_text = arxml.to_string_lossy().into_owned();

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Buses(Box::new(BusModal::new(
            model::HardwareView::default(),
        ))));
        native.execute_bus_action(BusHit::Select(0));
        let before = model::bus_views(&native.session)[0].descriptions.len();
        native.drain_bus_description_queue(
            "can",
            0,
            [a_text.clone(), b_text.clone()].into_iter().collect(),
            Vec::new(),
        );
        let bus = &model::bus_views(&native.session)[0];
        assert_eq!(
            bus.descriptions.len(),
            before + 2,
            "both selected DBC files bind to the same bus"
        );
        assert!(bus.descriptions.iter().any(|desc| desc.path == a_text));
        assert!(bus.descriptions.iter().any(|desc| desc.path == b_text));

        let before = bus.descriptions.len();
        native.drain_bus_description_queue(
            "can",
            0,
            [arxml_text.clone(), extra_text.clone()]
                .into_iter()
                .collect(),
            Vec::new(),
        );
        let pending = match &native.ui.modal {
            Some(Modal::Buses(state)) => state.pending.clone(),
            _ => None,
        }
        .expect("multi-cluster ARXML waits for cluster choice");
        assert_eq!(pending.path, arxml_text);
        assert_eq!(pending.clusters.len(), 2);
        assert!(pending.clusters.iter().any(|name| name == "CanA"));
        assert!(pending.clusters.iter().any(|name| name == "CanB"));
        assert_eq!(pending.remaining, vec![extra_text.clone()]);
        assert_eq!(pending.prior_errors.len(), 0);

        native.execute_bus_action(BusHit::BindCluster(0));
        let bus = &model::bus_views(&native.session)[0];
        assert_eq!(
            bus.descriptions.len(),
            before + 2,
            "cluster choice binds ARXML and continues with remaining files"
        );
        assert!(
            bus.descriptions.iter().any(|desc| desc.kind == "arxml"
                && desc.path == arxml_text
                && desc.cluster == "CanA")
        );
        assert!(
            bus.descriptions
                .iter()
                .any(|desc| desc.kind == "dbc" && desc.path == extra_text)
        );
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Buses(state)) if state.pending.is_none() && state.error.is_empty()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_add_files_accepts_multiple_recordings() {
        let dir = std::env::temp_dir().join(format!("roxy_replay_multi_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let a = dir.join("a.asc");
        let b = dir.join("b.asc");
        std::fs::write(
            &a,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n",
        )
        .expect("write a.asc");
        std::fs::write(
            &b,
            "base hex  timestamps absolute\n0.000000 1 101 Rx d 2 CC DD\n",
        )
        .expect("write b.asc");
        let a_text = a.to_string_lossy().into_owned();
        let b_text = b.to_string_lossy().into_owned();
        let mut app = crate::app::App::headless();
        let scan = app
            .add_replay_files(vec![a_text.clone(), b_text.clone()])
            .expect("multi-select replay files added");
        assert_eq!(scan, 2);
        assert!(app.replay_files.iter().any(|path| path == &a_text));
        assert!(app.replay_scan.iter().any(|file| file.path == a_text));
        assert!(app.replay_scan.iter().any(|file| file.path == b_text));
        let mut bad = crate::app::App::headless();
        assert!(
            bad.add_replay_files(vec![a_text.clone(), "not-a-recording.txt".into()])
                .is_err()
        );
        assert!(
            bad.replay_files.is_empty(),
            "invalid selection does not partially add files"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sample_project_is_created_in_the_chosen_folder() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let parent =
            std::env::temp_dir().join(format!("roxy_sample_parent_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).expect("temp parent");
        native.create_sample_project_in(&parent);
        let project = native
            .session
            .project_path
            .as_ref()
            .expect("sample project opened");
        assert_eq!(
            project,
            &parent
                .join("roxy-can-sample")
                .join(crate::sample_project::SAMPLE_PROJECT_FILE),
            "the sample is written under the user-selected folder"
        );
        assert!(project.exists());
        assert!(native.session.status.contains("已创建示例工程"));
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn generator_modal_edits_can_entries_sources_and_blocks() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_generator_modal();
        let catalog = match &native.ui.modal {
            Some(Modal::Generator(state)) => state.catalog.clone(),
            _ => panic!("generator modal opened"),
        };
        let channel = catalog
            .channels
            .iter()
            .find(|channel| {
                channel.kind == "can"
                    && channel
                        .messages
                        .iter()
                        .any(|message| !message.signals.is_empty())
            })
            .expect("sample CAN catalog with signals");
        let ch = channel.index;
        let message = channel
            .messages
            .iter()
            .find(|message| !message.signals.is_empty())
            .expect("message with signals");
        let id = message.id;
        let signal = message.signals[0].clone();
        let tx_entry = |native: &NativeApp| {
            native
                .session
                .snap
                .tx
                .iter()
                .find(|entry| entry.channel == ch && entry.id == id)
                .cloned()
                .expect("generator entry exists")
        };
        let set_input = |native: &mut NativeApp, text: &str| {
            if let Some(Modal::Generator(state)) = native.ui.modal.as_mut() {
                state.input.as_mut().expect("active input").1.set_text(text);
            }
        };

        if native
            .session
            .snap
            .tx
            .iter()
            .any(|entry| entry.channel == ch && entry.id == id)
        {
            native.execute_gen_action(GenAction::RemoveEntry { ch, id });
        }
        assert!(!tx_entry_opt(&native, ch, id));
        native.execute_gen_action(GenAction::AddEntry { ch, id });
        assert!(tx_entry_opt(&native, ch, id));
        native.execute_gen_action(GenAction::ToggleEntry { ch, id, on: true });
        assert!(tx_entry(&native).active);
        native.execute_gen_action(GenAction::ToggleFd { ch, id, fd: true });
        assert!(tx_entry(&native).fd);
        native.execute_gen_action(GenAction::ToggleBrs { ch, id, brs: true });
        assert!(tx_entry(&native).brs);
        native.execute_gen_action(GenAction::ToggleFd { ch, id, fd: false });
        assert!(!tx_entry(&native).fd);
        assert!(!tx_entry(&native).brs);
        native.execute_gen_action(GenAction::ToggleBrs { ch, id, brs: true });
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.error.contains("启用 FD")
        ));

        native.execute_gen_action(GenAction::StartInput(GenInput::CanCycle { ch, id }));
        set_input(&mut native, "250");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).cycle_us, 250_000);
        native.execute_gen_action(GenAction::StartInput(GenInput::CanCycle { ch, id }));
        set_input(&mut native, "not-a-number");
        assert!(!native.commit_gen_input());
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state))
                if state.input.is_some() && state.error.contains("周期")
        ));
        native.execute_gen_action(GenAction::CancelInput);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.input.is_none() && state.error.is_empty()
        ));
        native.execute_gen_action(GenAction::StartInput(GenInput::CanHex { ch, id }));
        set_input(&mut native, "01 02 03 04");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).data_text, "01 02 03 04");

        let name = signal.name.clone();
        native.execute_gen_action(GenAction::AddSource {
            ch,
            id,
            name: name.clone(),
        });
        let entry = tx_entry(&native);
        assert_eq!(entry.srcs.len(), 1);
        assert_eq!(entry.srcs[0].kind, crate::sim::SrcKind::Ramp);
        assert_eq!(entry.srcs[0].lo, signal.min);
        assert_eq!(entry.srcs[0].hi, signal.max);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.sources_open.contains(&(ch, id))
        ));
        native.execute_gen_action(GenAction::OpenSourceKind {
            ch,
            id,
            name: name.clone(),
        });
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state))
                if state
                    .kind_select
                    .as_ref()
                    .is_some_and(|picker| picker.select.is_open()
                        && picker.select.len() == crate::sim::KINDS.len())
        ));
        native.execute_gen_action(GenAction::SetSourceKind {
            ch,
            id,
            name: name.clone(),
            kind: crate::sim::SrcKind::Sine,
        });
        assert_eq!(tx_entry(&native).srcs[0].kind, crate::sim::SrcKind::Sine);
        native.execute_gen_action(GenAction::SetSourceKind {
            ch,
            id,
            name: name.clone(),
            kind: crate::sim::SrcKind::Step,
        });
        assert_eq!(tx_entry(&native).srcs[0].kind, crate::sim::SrcKind::Step);
        native.execute_gen_action(GenAction::StartInput(GenInput::Source {
            ch,
            id,
            name: name.clone(),
            field: SourceField::Lo,
        }));
        set_input(&mut native, "5");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).srcs[0].lo, 5.0);
        native.execute_gen_action(GenAction::StartInput(GenInput::Source {
            ch,
            id,
            name: name.clone(),
            field: SourceField::Period,
        }));
        set_input(&mut native, "250");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).srcs[0].period_us, 250_000);
        native.execute_gen_action(GenAction::StartInput(GenInput::Source {
            ch,
            id,
            name: name.clone(),
            field: SourceField::Seq,
        }));
        set_input(&mut native, "1, 2, 3");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).srcs[0].seq, vec![1.0, 2.0, 3.0]);
        native.execute_gen_action(GenAction::SetSourceKind {
            ch,
            id,
            name: name.clone(),
            kind: crate::sim::SrcKind::Random,
        });
        assert_eq!(tx_entry(&native).srcs[0].kind, crate::sim::SrcKind::Random);
        native.execute_gen_action(GenAction::StartInput(GenInput::Source {
            ch,
            id,
            name: name.clone(),
            field: SourceField::Redraw,
        }));
        set_input(&mut native, "100");
        assert!(native.commit_gen_input());
        assert_eq!(tx_entry(&native).srcs[0].redraw_us, 100_000);
        native.execute_gen_action(GenAction::StartInput(GenInput::Pin {
            ch,
            id,
            name: name.clone(),
        }));
        set_input(&mut native, "12");
        assert!(native.commit_gen_input());
        native.execute_gen_action(GenAction::RemoveSource {
            ch,
            id,
            name: name.clone(),
        });
        assert!(tx_entry(&native).srcs.is_empty());

        let nodes = native
            .session
            .snap
            .channels
            .get(ch as usize)
            .and_then(|channel| channel.dbc.as_ref())
            .map(|db| db.nodes.clone())
            .unwrap_or_default();
        if !nodes.is_empty() {
            native.execute_gen_action(GenAction::SimulateNodes(ch));
            let buses = model::bus_views(&native.session);
            let bus = buses
                .iter()
                .find(|bus| bus.kind == "can" && bus.index == ch)
                .expect("CAN bus view");
            assert!(
                bus.can
                    .as_ref()
                    .is_some_and(|can| can.nodes.iter().all(|node| node.simulated))
            );
        }
        native.execute_gen_action(GenAction::AllOn { ch, on: false });
        assert!(
            native
                .session
                .snap
                .tx
                .iter()
                .filter(|entry| entry.channel == ch)
                .all(|entry| !entry.active)
        );
        native.execute_gen_action(GenAction::AllOn { ch, on: true });
        assert!(
            native
                .session
                .snap
                .tx
                .iter()
                .filter(|entry| entry.channel == ch)
                .all(|entry| entry.active)
        );
        native.execute_gen_action(GenAction::RemoveEntry { ch, id });
        assert!(!tx_entry_opt(&native, ch, id));

        native
            .session
            .add_replay_block(ch, "Demo".into(), "C:\\logs\\demo.asc".into(), None, None);
        let block_id = native.session.snap.blocks.last().expect("block").id;
        let blocks_index = model::gen_sections(&native.session)
            .iter()
            .position(|section| section.kind == "blocks")
            .expect("blocks section");
        native.execute_gen_action(GenAction::Select(blocks_index));
        native.execute_gen_action(GenAction::BlockToggle {
            id: block_id,
            on: true,
        });
        let failed_block = native
            .session
            .snap
            .blocks
            .iter()
            .find(|block| block.id == block_id)
            .expect("block still listed");
        assert!(
            failed_block.last_error.is_some(),
            "a missing log reports its load failure instead of enabling"
        );
        assert!(!failed_block.enabled);
        let block_count = native.session.snap.blocks.len();
        native.execute_gen_action(GenAction::BlockDuplicate(block_id));
        assert_eq!(native.session.snap.blocks.len(), block_count + 1);
        native.execute_gen_action(GenAction::BlockEdit(block_id));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.edit_block.is_some()
        ));
        native.execute_gen_action(GenAction::StartInput(GenInput::EditBlockIds(block_id)));
        set_input(&mut native, "zz");
        assert!(native.commit_gen_input());
        native.execute_gen_action(GenAction::BlockEditSave(block_id));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state))
                if state
                    .edit_block
                    .as_ref()
                    .is_some_and(|edit| edit.error.contains("无效 ID"))
        ));
        native.execute_gen_action(GenAction::StartInput(GenInput::EditBlockIds(block_id)));
        set_input(&mut native, "100, 3F4x");
        assert!(native.commit_gen_input());
        native.execute_gen_action(GenAction::BlockEditSave(block_id));
        let saved = native
            .session
            .snap
            .blocks
            .iter()
            .find(|block| block.id == block_id)
            .expect("block");
        assert_eq!(saved.ids, vec![(0x100, false), (0x3F4, true)]);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.edit_block.is_none()
        ));
        native.execute_gen_action(GenAction::BlockDraftBusMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == model::can_bus_choices(&native.session).len()),
            "replay block bus opens a dropdown"
        );
        native.ui.close_menu();
        let other_bus = model::can_bus_choices(&native.session)
            .into_iter()
            .map(|(bus, _)| bus)
            .find(|bus| {
                *bus != match &native.ui.modal {
                    Some(Modal::Generator(state)) => state.block_bus,
                    _ => 0,
                }
            });
        if let Some(other_bus) = other_bus {
            native.execute_gen_action(GenAction::BlockDraftSetBus(other_bus));
            assert!(matches!(
                &native.ui.modal,
                Some(Modal::Generator(state)) if state.block_bus == other_bus
            ));
        }
        native.execute_gen_action(GenAction::BlockRemove(block_id));
        assert!(
            !native
                .session
                .snap
                .blocks
                .iter()
                .any(|block| block.id == block_id)
        );

        if let Some(bus) = native.session.add_flexray_bus() {
            let sections = model::gen_sections(&native.session);
            let fr_index = sections
                .iter()
                .position(|section| section.kind == "flexray" && section.index == bus)
                .expect("FR section");
            native.execute_gen_action(GenAction::Select(fr_index));
            native.execute_gen_action(GenAction::OpenAddFrSlot(bus));
            assert!(matches!(
                &native.ui.modal,
                Some(Modal::Generator(state))
                    if state.error.contains("FIBEX") || state.error.contains("cluster")
            ));
        }
    }

    fn tx_entry_opt(native: &NativeApp, ch: u8, id: u32) -> bool {
        native
            .session
            .snap
            .tx
            .iter()
            .any(|entry| entry.channel == ch && entry.id == id)
    }

    #[test]
    fn scripts_editor_wrap_regex_and_multi_cursor_wiring() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            assert!(state.editor.options().soft_wrap, "soft wrap starts on");
            state.editor.set_text("foo foo\nbar 123\n", true);
            state.editor.set_cursor_index(0);
            state.editor.select_range(0, 3);
            assert!(
                state.editor.add_next_occurrence(),
                "multi-cursor next occurrence"
            );
            assert_eq!(state.editor.cursor_count(), 2);
            state.editor.clear_extra_cursors();
            state.editor.open_search(false);
            state.editor.set_search_options(canvat::SearchOptions {
                regex: true,
                ..Default::default()
            });
            state.editor.set_search_query(r"\d+");
            assert_eq!(state.editor.search_matches().len(), 1);
            assert!(state.editor.search_error().is_none());
            state.editor.set_search_query("(");
            assert!(
                state.editor.search_error().is_some(),
                "invalid regex is surfaced by the editor"
            );
        }
        native.execute_scripts_action(ScriptsAction::ToggleWrap);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if !state.editor.options().soft_wrap
        ));
        native.execute_scripts_action(ScriptsAction::ToggleWrap);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.editor.options().soft_wrap
        ));
    }

    #[test]
    fn scripts_modal_manages_nodes_checks_applies_saves_and_removes() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        native.execute_scripts_action(ScriptsAction::ToggleNew);
        native.execute_scripts_action(ScriptsAction::StartInput(
            crate::native::scripts::ScriptsInput::NewName,
        ));
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.input.as_mut().expect("name input").1.set_text("Demo");
        }
        assert!(native.commit_scripts_input());
        native.execute_scripts_action(ScriptsAction::AddNew);
        let node_id = native.session.snap.nodes.last().expect("node added").id;
        assert_eq!(native.session.snap.nodes.last().unwrap().name, "Demo");
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.selected == Some(node_id)
        ));

        native.execute_scripts_action(ScriptsAction::StartInput(
            crate::native::scripts::ScriptsInput::Rename(node_id),
        ));
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.input.as_mut().unwrap().1.set_text("Renamed");
        }
        assert!(native.commit_scripts_input());
        assert_eq!(
            native
                .session
                .snap
                .nodes
                .iter()
                .find(|node| node.id == node_id)
                .unwrap()
                .name,
            "Renamed"
        );
        native.execute_scripts_action(ScriptsAction::ToggleEnabled {
            id: node_id,
            on: true,
        });
        assert!(
            native
                .session
                .snap
                .nodes
                .iter()
                .find(|node| node.id == node_id)
                .unwrap()
                .enabled
        );

        let source = "on start {\n    print(\"hello\");\n}\n";
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.editor.set_text(source, false);
        }
        native.process_scripts_events();
        native.execute_scripts_action(ScriptsAction::Check);
        let node = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.id == node_id)
            .cloned()
            .unwrap();
        assert_eq!(node.checked_source.as_deref(), Some(source));
        assert!(node.check_issue.is_none());
        assert_eq!(
            node.check_summary.as_ref().map(|summary| summary.handlers),
            Some(1)
        );

        // Apply needs a linked .rxcan file.
        native.execute_scripts_action(ScriptsAction::Apply);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.error.contains("另存为")
        ));
        let dir =
            std::env::temp_dir().join(format!("roxy_can_native_script_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("demo.rxcan");
        native.session.send(crate::bus::BusCommand::SetNodeFile {
            id: node_id,
            path: path.to_string_lossy().into_owned(),
            file_source: String::new(),
        });
        native.execute_scripts_action(ScriptsAction::Apply);
        let node = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.id == node_id)
            .cloned()
            .unwrap();
        assert_eq!(node.source, source);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.editing.is_empty() && state.error.is_empty()
        ));

        // Save writes the linked file and refreshes the file snapshot.
        let new_source = "on start {\n    print(\"changed\");\n}\n";
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.editor.set_text(new_source, false);
        }
        native.process_scripts_events();
        native.execute_scripts_action(ScriptsAction::Save);
        assert_eq!(std::fs::read_to_string(&path).expect("written"), new_source);
        let node = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.id == node_id)
            .cloned()
            .unwrap();
        assert_eq!(node.file_source, new_source);

        // Check failure reports its line and blocks Apply.
        let broken = "on start {\n";
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.editor.set_text(broken, false);
        }
        native.process_scripts_events();
        native.execute_scripts_action(ScriptsAction::Check);
        let node = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.id == node_id)
            .cloned()
            .unwrap();
        assert!(node.check_issue.is_some());

        // Breakpoint event updates the per-script map and debugger controls.
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.editor.set_text(source, false);
            state.editor.set_breakpoints(&[]);
        }
        native.process_scripts_events();
        native.execute_scripts_action(ScriptsAction::Check);
        native.execute_scripts_action(ScriptsAction::Apply);
        native.execute_scripts_action(ScriptsAction::DebugArm);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.debug_armed
        ));
        native.execute_scripts_action(ScriptsAction::DebugStop);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if !state.debug_armed
        ));

        native.execute_scripts_action(ScriptsAction::RemoveAsk(node_id));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.confirm_remove == Some(node_id)
        ));
        native.execute_scripts_action(ScriptsAction::RemoveConfirm(node_id));
        assert!(
            native
                .session
                .snap
                .nodes
                .iter()
                .all(|node| node.id != node_id)
        );
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Scripts(state)) if state.selected.is_none()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn variables_modal_edits_sysvars_bands_and_derived() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Variables(Box::new(VariablesModal::new(
            VariablesTab::Values,
        ))));
        native.execute_variables_action(VariablesAction::SysNew);
        let set =
            |native: &mut NativeApp, key: crate::native::variables::VariablesInput, value: &str| {
                native.execute_variables_action(VariablesAction::StartInput(key));
                if let Some(Modal::Variables(state)) = native.ui.modal.as_mut() {
                    state.input.as_mut().expect("input").1.set_text(value);
                }
                assert!(native.commit_variables_input());
            };
        use crate::native::variables::VariablesInput as VI;
        set(&mut native, VI::SysNamespace, "Bench");
        set(&mut native, VI::SysName, "Limit");
        set(&mut native, VI::SysInit, "10");
        set(&mut native, VI::SysMin, "0");
        set(&mut native, VI::SysMax, "100");
        set(&mut native, VI::SysUnit, "rpm");
        set(&mut native, VI::SysComment, "test limit");
        native.execute_variables_action(VariablesAction::SysApply);
        let var = native
            .session
            .snap
            .sysvars
            .iter()
            .find(|view| view.def.namespace == "Bench" && view.def.name == "Limit")
            .cloned()
            .expect("sysvar created");
        assert_eq!(var.def.init, 10.0);
        assert_eq!(var.def.unit, "rpm");
        set(
            &mut native,
            VI::SysValue("Bench".into(), "Limit".into()),
            "42",
        );
        let value = native
            .session
            .snap
            .sysvars
            .iter()
            .find(|view| view.def.name == "Limit")
            .unwrap()
            .value;
        assert_eq!(value, 42.0);
        native.execute_variables_action(VariablesAction::SysEdit("Bench".into(), "Limit".into()));
        native.execute_variables_action(VariablesAction::SysCancel);
        native.execute_variables_action(VariablesAction::SysDelete("Bench".into(), "Limit".into()));
        assert!(native.session.snap.sysvars.is_empty());

        native.execute_variables_action(VariablesAction::Tab(VariablesTab::Bands));
        native.execute_variables_action(VariablesAction::BandNew);
        set(&mut native, VI::BandName, "Zones");
        native.execute_variables_action(VariablesAction::BandAddRow);
        native.execute_variables_action(VariablesAction::BandOpMenu(0));
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 2));
        native.ui.close_menu();
        native.execute_variables_action(VariablesAction::BandSetInclusive(0, true));
        native.execute_variables_action(VariablesAction::BandColorMenu(0));
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 9));
        native.ui.close_menu();
        native.execute_variables_action(VariablesAction::BandSetColor(0, Some(0)));
        native.execute_variables_action(VariablesAction::BandApply);
        assert_eq!(native.session.band_sets.len(), 1);
        assert_eq!(native.session.band_sets[0].name, "Zones");
        let set_id = native.session.band_sets[0].id.clone();
        native.execute_variables_action(VariablesAction::BandDelete(set_id.clone()));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Variables(state)) if state.confirm_delete_band.as_deref() == Some(set_id.as_str())
        ));
        native.execute_variables_action(VariablesAction::BandConfirmDelete(set_id));
        assert!(native.session.band_sets.is_empty());

        native.execute_variables_action(VariablesAction::Tab(VariablesTab::Computed));
        let catalog = model::build_catalog(&native.session);
        let channel = catalog
            .channels
            .iter()
            .find(|channel| channel.kind == "can" && !channel.messages.is_empty())
            .unwrap();
        let message = channel
            .messages
            .iter()
            .find(|message| !message.signals.is_empty())
            .unwrap();
        let signal = &message.signals[0];
        set(&mut native, VI::DerivedName, "Double");
        set(&mut native, VI::DerivedUnit, "u");
        let token = format!("{}:{}:{}", channel.name, message.name, signal.name);
        native.execute_variables_action(VariablesAction::DerivedInsert(token));
        if let Some(Modal::Variables(state)) = native.ui.modal.as_mut() {
            state.derived_expression = format!(
                "[{}] * 2",
                state
                    .derived_expression
                    .trim()
                    .trim_matches(|c| c == '[' || c == ']')
            );
            if !state.derived_expression.contains('[') {
                state.derived_expression = format!(
                    "[{}] * 2",
                    state.derived_expression.trim_end_matches(" * 2")
                );
            }
        }
        let expr = match &native.ui.modal {
            Some(Modal::Variables(state)) => state.derived_expression.clone(),
            _ => unreachable!(),
        };
        let expected = format!("[{}:{}:{}] * 2", channel.name, message.name, signal.name);
        if expr != expected
            && let Some(Modal::Variables(state)) = native.ui.modal.as_mut()
        {
            state.derived_expression = expected;
        }
        native.execute_variables_action(VariablesAction::DerivedSave);
        assert_eq!(native.session.derived_defs.len(), 1);
        assert_eq!(native.session.derived_defs[0].name, "Double");
        assert_eq!(native.session.derived_defs[0].sources.len(), 1);
        native.execute_variables_action(VariablesAction::DerivedRecompute);
        let id = native.session.derived_defs[0].id.clone();
        native.execute_variables_action(VariablesAction::DerivedRemove(id));
        assert!(native.session.derived_defs.is_empty());
    }

    #[test]
    fn triggers_modal_adds_edits_copies_and_rearms_rules() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Triggers(Box::new(TriggersModal::new(
            &native.session,
        ))));
        native.execute_triggers_action(TriggersAction::AddRule);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Triggers(state)) if state.draft.is_some()
        ));
        let set =
            |native: &mut NativeApp, key: crate::native::triggers::TriggerInput, value: &str| {
                native.execute_triggers_action(TriggersAction::StartInput(key));
                if let Some(Modal::Triggers(state)) = native.ui.modal.as_mut() {
                    state.input.as_mut().expect("input").1.set_text(value);
                }
                assert!(native.commit_triggers_input());
            };
        use crate::native::triggers::TriggerInput as TI;
        set(&mut native, TI::Id, "321");
        set(&mut native, TI::Signal, "EngineSpeed");
        set(&mut native, TI::Threshold, "123");
        native.execute_triggers_action(TriggersAction::Save);
        assert_eq!(native.session.snap.triggers.len(), 1);
        assert!(matches!(
            native.session.snap.triggers[0].cond,
            crate::trigger::TriggerCond::SignalCross { id: 0x321, threshold, .. } if (threshold - 123.0).abs() < 1e-9
        ));
        assert!(!native.session.snap.triggers[0].enabled);
        native.execute_triggers_action(TriggersAction::ToggleEnabled(0, true));
        assert!(native.session.snap.triggers[0].enabled);
        native.execute_triggers_action(TriggersAction::Copy(0));
        assert_eq!(native.session.snap.triggers.len(), 2);
        native.execute_triggers_action(TriggersAction::Edit(0));
        if let Some(Modal::Triggers(state)) = native.ui.modal.as_mut()
            && let Some(draft) = state.draft.as_mut()
        {
            draft.action = "set_sysvar";
            draft.sys_var_key = "SysVar::Setpoint".into();
            draft.sys_var_value = "42".into();
            draft.cooldown_ms = "250".into();
            draft.max_fires = "3".into();
            draft.pre_frames = "10".into();
            draft.post_frames = "20".into();
        }
        native.execute_triggers_action(TriggersAction::Save);
        let trigger = &native.session.snap.triggers[0];
        assert_eq!(trigger.cooldown_us, 250_000);
        assert_eq!(trigger.max_fires, 3);
        assert_eq!(trigger.pre_frames, Some(10));
        assert_eq!(trigger.post_frames, Some(20));
        assert!(matches!(
            trigger.action,
            crate::trigger::TriggerAction::SetSysVar { ref key, value }
                if key == "SysVar::Setpoint" && (value - 42.0).abs() < 1e-9
        ));
        native.execute_triggers_action(TriggersAction::Rearm(0));
        native.execute_triggers_action(TriggersAction::RearmAll);
        native.execute_triggers_action(TriggersAction::Remove(0));
        assert_eq!(native.session.snap.triggers.len(), 1);
        native.execute_triggers_action(TriggersAction::AddKindMenu);
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 13),
            "trigger kind opens a dropdown"
        );
        native.ui.close_menu();
        native.execute_triggers_action(TriggersAction::SetAddKind(0));
        native.execute_triggers_action(TriggersAction::AddRule);
        if let Some(Modal::Triggers(state)) = native.ui.modal.as_mut()
            && let Some(draft) = state.draft.as_mut()
        {
            draft.action = "send";
            draft.send_id = "7A0".to_string();
        }
        native.execute_triggers_action(TriggersAction::Save);
        assert!(native.session.snap.triggers.iter().any(|trigger| {
            matches!(
                trigger.action,
                crate::trigger::TriggerAction::Send { id: 0x7A0, .. }
            )
        }));
    }

    #[test]
    fn recorder_is_a_slot_panel_and_deletes_with_slot_fallback() {
        use crate::native::measurement::PageItem;
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let recorder_id = native.session.snap.recorders[0].id;
        let key = PanelKey {
            kind: PanelKind::Recorder,
            id: recorder_id,
        };
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Messages)));
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Panel(key)));
        native.execute_measure_action(MeasureAction::PanelSlotMenu(key));
        assert!(matches!(
            &native.ui.menu,
            Some(menu) if menu.actions.len() == 1
        ));
        native.ui.close_menu();
        native.execute_measure_action(MeasureAction::PanelSetSlot(key, 0));
        assert_eq!(
            native.ui.dock.visible_panel(0),
            Some(PanelRef {
                kind: PanelKind::Recorder,
                id: recorder_id,
            })
        );
        native.execute_measure_action(MeasureAction::Close);

        let render_out = |native: &mut NativeApp| -> String {
            let (w, h) = (120u16, 34u16);
            let mut buffer = canvat::Buffer::new(w, h);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..h {
                for x in 0..w {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            out
        };
        let out = render_out(&mut native);
        assert!(out.contains("录制 1 ▾"), "{out}");
        assert!(out.contains("断开连接"), "{out}");
        assert!(out.contains("状态："), "{out}");
        assert!(out.contains("文件："), "{out}");
        assert!(out.contains("ID/FR"), "{out}");
        assert!(out.contains("已写入："), "{out}");

        native.panel_action(key, PanelAction::RecorderEnable(false));
        let out = render_out(&mut native);
        assert!(out.contains("已断开连接 — 启动前请先建立连接"), "{out}");
        let header = out
            .lines()
            .find(|line| line.contains("录制 1 ▾"))
            .expect("recorder panel header");
        assert!(header.contains("建立连接"), "{header}");
        assert!(!header.contains("断开连接"), "{header}");
        native.panel_action(key, PanelAction::RecorderToggle);
        assert!(
            !native.session.snap.recorders[0].recording,
            "a disconnected recorder does not arm from the panel"
        );
        native.panel_action(key, PanelAction::RecorderEnable(true));
        native.panel_action(key, PanelAction::RecorderToggle);
        assert!(native.session.snap.recorders[0].recording);
        let out = render_out(&mut native);
        assert!(out.contains("录制中"), "{out}");
        assert!(out.contains("停止"), "{out}");
        native.panel_action(key, PanelAction::RecorderToggle);
        assert!(!native.session.snap.recorders[0].recording);

        native.execute_measure_action(MeasureAction::RecorderAdd);
        let second_id = native
            .session
            .snap
            .recorders
            .iter()
            .map(|recorder| recorder.id)
            .max()
            .expect("second recorder");
        native.execute_measure_action(MeasureAction::PanelSetSlot(key, 0));
        native.execute_measure_action(MeasureAction::RecorderDelete(recorder_id));
        let slot = native.ui.dock.visible_panel(0);
        assert_eq!(
            slot,
            Some(PanelRef {
                kind: PanelKind::Recorder,
                id: second_id,
            }),
            "deleting a recorder replaces its slot with the remaining recorder"
        );
        assert_eq!(native.session.snap.recorders.len(), 1);
    }

    #[test]
    fn measurement_modal_edits_recorders_replay_and_pages() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        use crate::native::measurement::{MeasureInput as MI, PageItem};
        let set = |native: &mut NativeApp, key: MI, value: &str| {
            native.execute_measure_action(MeasureAction::StartInput(key));
            if let Some(Modal::Measurement(state)) = native.ui.modal.as_mut() {
                state.input.as_mut().expect("input").1.set_text(value);
            }
            assert!(native.commit_measure_input());
        };
        let first_id = native.session.snap.recorders[0].id;
        set(&mut native, MI::RecorderName(first_id), "Main");
        assert_eq!(native.session.snap.recorders[0].name, "Main");
        let path = std::env::temp_dir().join("roxy_measure_test.asc");
        set(
            &mut native,
            MI::RecorderPath(first_id),
            &path.to_string_lossy(),
        );
        assert_eq!(
            native.session.snap.recorders[0].record_path,
            path.to_string_lossy()
        );
        set(
            &mut native,
            MI::RecorderFilter(first_id),
            "100, CAN1:3F4x, ETH0:0800:vlan=100",
        );
        assert_eq!(
            native.session.snap.recorders[0].filter_text,
            "100, CAN1:3F4x, ETH0:0800:vlan=100"
        );
        assert_eq!(native.session.recorder.filter.eth.len(), 1);
        assert_eq!(native.session.recorder.filter.eth[0].bus, 0);
        assert_eq!(
            native.session.recorder.filter.eth[0].vlan,
            Some(crate::recorder::EthVlanMatch::Id(100))
        );
        native.execute_measure_action(MeasureAction::RecorderEnable(first_id, false));
        assert!(!native.session.snap.recorders[0].enabled);
        native.execute_measure_action(MeasureAction::RecorderEnable(first_id, true));
        assert!(native.session.snap.recorders[0].enabled);
        native.execute_measure_action(MeasureAction::RecorderAdd);
        assert_eq!(native.session.snap.recorders.len(), 2);
        let second_id = native.session.snap.recorders[1].id;
        native.execute_measure_action(MeasureAction::RecorderDelete(second_id));
        assert_eq!(native.session.snap.recorders.len(), 1);

        native.execute_measure_action(MeasureAction::FilterAdd);
        let filter_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => {
                assert_eq!(state.filters.len(), 1);
                state.filters[0].id.clone()
            }
            _ => unreachable!(),
        };
        set(&mut native, MI::FilterName(filter_id.clone()), "Only 100");
        set(&mut native, MI::FilterText(filter_id.clone()), "100");
        native.execute_measure_action(MeasureAction::FilterToggle(filter_id.clone()));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state)) if !state.filters[0].enabled
        ));
        native.execute_measure_action(MeasureAction::FilterToggle(filter_id.clone()));
        let slot_key = {
            let pref = native.ui.dock.visible_panel(0).expect("slot panel");
            PanelKey {
                kind: pref.kind,
                id: pref.id,
            }
        };
        native.execute_measure_action(MeasureAction::PanelFilterMenu(slot_key));
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 2));
        native.ui.close_menu();
        native.execute_measure_action(MeasureAction::PanelSetFilter(slot_key, filter_id.clone()));
        assert_eq!(
            native.ui.window_filters.get(&slot_key).map(String::as_str),
            Some(filter_id.as_str())
        );
        native.execute_measure_action(MeasureAction::PanelToggleDisconnect(slot_key));
        assert!(native.ui.window_disconnected.contains(&slot_key));
        native.execute_measure_action(MeasureAction::PanelToggleDisconnect(slot_key));
        assert!(!native.ui.window_disconnected.contains(&slot_key));

        // Nested filters: a child inherits its ancestors (AND across levels),
        // cannot be nested under its own descendant, and disabling an ancestor
        // disconnects panels and recorders assigned to the branch.
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Filter(
            filter_id.clone(),
        )));
        native.execute_measure_action(MeasureAction::FilterAddChild);
        let child_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => {
                assert_eq!(state.filters.len(), 2);
                assert_eq!(state.filters[1].parent.as_deref(), Some(filter_id.as_str()));
                state.filters[1].id.clone()
            }
            _ => unreachable!(),
        };
        set(&mut native, MI::FilterName(child_id.clone()), "Child");
        set(&mut native, MI::FilterText(child_id.clone()), "CAN1:100");
        native.execute_measure_action(MeasureAction::PanelSetFilter(slot_key, child_id.clone()));
        native.execute_measure_action(MeasureAction::PanelSetFilter(
            PanelKey {
                kind: PanelKind::Recorder,
                id: first_id,
            },
            child_id.clone(),
        ));
        let effective = crate::native::measurement::window_filter(&native.ui, slot_key)
            .expect("effective filter");
        assert!(
            effective.matches(Some(crate::native::measurement::FilterTarget::Can {
                ch: 0,
                id: 0x100,
                ext: false,
            }))
        );
        assert!(
            !effective.matches(Some(crate::native::measurement::FilterTarget::Can {
                ch: 0,
                id: 0x200,
                ext: false,
            }))
        );
        let recorder = native
            .session
            .snap
            .recorders
            .iter()
            .find(|recorder| recorder.id == first_id)
            .expect("recorder");
        assert!(recorder.filter.admits_can(0, 0x100, false));
        assert!(!recorder.filter.admits_can(0, 0x200, false));
        assert_eq!(recorder.filter_text, "100 & CAN1:100");

        native.execute_measure_action(MeasureAction::FilterSetParent(
            filter_id.clone(),
            Some(child_id.clone()),
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state)) if state.error.contains("自身分支")
        ));
        assert_eq!(
            native.ui.modal.as_ref().map(|modal| match modal {
                Modal::Measurement(state) => state
                    .filters
                    .iter()
                    .find(|filter| filter.id == filter_id)
                    .and_then(|filter| filter.parent.clone()),
                _ => None,
            }),
            Some(None)
        );

        native.execute_measure_action(MeasureAction::FilterToggle(filter_id.clone()));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state))
                if !state.filters.iter().find(|filter| filter.id == filter_id).unwrap().enabled
        ));
        assert!(
            crate::native::measurement::window_is_disconnected(&native.ui, slot_key),
            "disabled ancestor disconnects the child-panel branch"
        );
        assert!(
            !native
                .session
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == first_id)
                .unwrap()
                .enabled,
            "disabled ancestor disconnects the child-recorder branch"
        );
        native.execute_measure_action(MeasureAction::FilterToggle(filter_id.clone()));
        assert!(
            native
                .session
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == first_id)
                .unwrap()
                .enabled
        );

        native.execute_measure_action(MeasureAction::PanelFilterMenu(PanelKey {
            kind: PanelKind::Recorder,
            id: first_id,
        }));
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 3));
        native.ui.close_menu();
        native.execute_measure_action(MeasureAction::PanelSetFilter(
            PanelKey {
                kind: PanelKind::Recorder,
                id: first_id,
            },
            String::new(),
        ));
        let workspace = native
            .session
            .project_workspace
            .as_ref()
            .expect("native measurement persisted");
        assert!(
            workspace
                .get(crate::native::measurement::FILTER_FORMAT_KEY)
                .is_some()
        );

        // Deleting a parent promotes its children and moves direct assignments
        // up to the parent level instead of dropping them silently.
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Filter(
            child_id.clone(),
        )));
        native.execute_measure_action(MeasureAction::FilterSetParent(child_id.clone(), None));
        native.execute_measure_action(MeasureAction::FilterSetParent(
            child_id.clone(),
            Some(filter_id.clone()),
        ));
        native.execute_measure_action(MeasureAction::FilterDelete(filter_id.clone()));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state))
                if state.filters.len() == 1
                    && state.filters[0].id == child_id
                    && state.filters[0].parent.is_none()
        ));
        assert_eq!(
            native.ui.window_filters.get(&slot_key).map(String::as_str),
            Some(child_id.as_str())
        );
        native.execute_measure_action(MeasureAction::FilterDelete(child_id));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state)) if state.filters.is_empty()
        ));
        assert!(!native.ui.window_filters.contains_key(&slot_key));
    }

    #[test]
    fn measurement_pages_manage_instances_and_round_trip_nested_filters() {
        use crate::native::measurement::{MeasureInput as MI, PageItem};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = DockLayout::new(&native.session);
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        let set = |native: &mut NativeApp, key: MI, value: &str| {
            native.execute_measure_action(MeasureAction::StartInput(key));
            if let Some(Modal::Measurement(state)) = native.ui.modal.as_mut() {
                state.input.as_mut().expect("input").1.set_text(value);
            }
            assert!(native.commit_measure_input());
        };

        native.execute_measure_action(MeasureAction::FilterAdd);
        let root_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.filters[0].id.clone(),
            _ => unreachable!(),
        };
        set(&mut native, MI::FilterName(root_id.clone()), "Root");
        set(&mut native, MI::FilterText(root_id.clone()), "100");
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Filter(root_id.clone())));
        native.execute_measure_action(MeasureAction::FilterAddChild);
        let child_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.filters[1].id.clone(),
            _ => unreachable!(),
        };
        set(&mut native, MI::FilterName(child_id.clone()), "Child");
        set(&mut native, MI::FilterText(child_id.clone()), "CAN1:100");

        let original_trace_id = panel_instances(&native.session, PanelKind::Trace)[0].0;
        let original_key = PanelKey {
            kind: PanelKind::Trace,
            id: original_trace_id,
        };
        native.execute_measure_action(MeasureAction::PanelDelete(original_key));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state)) if state.error.contains("至少保留一个 报文列表")
        ));
        assert_eq!(panel_instances(&native.session, PanelKind::Trace).len(), 1);

        native.execute_measure_action(MeasureAction::PanelAdd(PanelKind::Trace));
        let instances = panel_instances(&native.session, PanelKind::Trace);
        assert_eq!(instances.len(), 2);
        let new_id = instances
            .iter()
            .map(|(id, _)| *id)
            .find(|id| *id != original_trace_id)
            .expect("new trace id");
        let new_key = PanelKey {
            kind: PanelKind::Trace,
            id: new_id,
        };
        assert!(
            native.session.is_dirty(),
            "adding a window changes the project settings"
        );
        assert!(
            !native
                .ui
                .dock
                .visible_slot_ids()
                .into_iter()
                .any(|id| native
                    .ui
                    .dock
                    .slot(id)
                    .and_then(|slot| slot.panel)
                    .is_some_and(|pref| pref.kind == PanelKind::Trace && pref.id == new_id)),
            "new instances start hidden in the current layout"
        );
        set(&mut native, MI::PanelName(new_key), "Bus overview");
        let title = panel_title(
            &native.session,
            PanelRef {
                kind: PanelKind::Trace,
                id: new_id,
            },
        );
        assert_eq!(title, "Bus overview");
        native.execute_measure_action(MeasureAction::PanelSetSlot(new_key, 0));
        assert_eq!(
            native.ui.dock.visible_panel(0),
            Some(PanelRef {
                kind: PanelKind::Trace,
                id: new_id
            })
        );
        native.execute_measure_action(MeasureAction::PanelSlotMenu(new_key));
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 3));
        native.ui.close_menu();

        let recorder_id = native.session.snap.recorders[0].id;
        native.execute_measure_action(MeasureAction::PageDrop(
            PageItem::Filter(child_id.clone()),
            PageItem::Panel(new_key),
        ));
        native.execute_measure_action(MeasureAction::PageDrop(
            PageItem::Filter(child_id.clone()),
            PageItem::Panel(PanelKey {
                kind: PanelKind::Recorder,
                id: recorder_id,
            }),
        ));
        assert_eq!(
            native.ui.window_filters.get(&new_key).map(String::as_str),
            Some(child_id.as_str())
        );
        let recorder = native
            .session
            .snap
            .recorders
            .iter()
            .find(|recorder| recorder.id == recorder_id)
            .expect("recorder");
        assert!(recorder.filter.admits_can(0, 0x100, false));
        assert!(!recorder.filter.admits_can(1, 0x100, false));
        assert_eq!(recorder.filter_text, "100 & CAN1:100");

        native.execute_measure_action(MeasureAction::PanelDelete(original_key));
        assert_eq!(panel_instances(&native.session, PanelKind::Trace).len(), 1);
        assert!(
            panel_instances(&native.session, PanelKind::Trace)
                .iter()
                .all(|(id, _)| *id == new_id)
        );
        for column in &native.ui.dock.columns {
            for slot in &column.slots {
                assert!(
                    !slot.panel.is_some_and(|pref| {
                        pref.kind == PanelKind::Trace && pref.id == original_trace_id
                    }),
                    "removed instance leaves no dangling slot reference"
                );
            }
        }

        // Saved filters keep the nesting relationship, and loading an older
        // flat project defaults parent=None/enabled=true.
        crate::native::measurement::save_measurement_state(&mut native.session, &native.ui);
        let mut loaded = Ui::new();
        crate::native::measurement::load_measurement_state(&native.session, &mut loaded);
        assert_eq!(loaded.filters.len(), 2);
        assert_eq!(loaded.filters[1].parent.as_deref(), Some(root_id.as_str()));
        assert!(loaded.filters.iter().all(|filter| filter.enabled));
        assert_eq!(
            loaded.window_filters.get(&new_key).map(String::as_str),
            Some(child_id.as_str())
        );
        assert_eq!(
            loaded
                .recorder_filters
                .get(&recorder_id)
                .map(String::as_str),
            Some(child_id.as_str())
        );

        native.session.project_workspace = Some(serde_json::json!({
            "nativeMeasurement": {
                "filters": [{"id": "flat", "name": "Flat", "text": "100"}],
                "windowFilters": {"Trace:9": "flat"}
            }
        }));
        let mut legacy = Ui::new();
        crate::native::measurement::load_measurement_state(&native.session, &mut legacy);
        assert_eq!(legacy.filters.len(), 1);
        assert!(
            legacy.filters[0].enabled,
            "missing enabled defaults to true"
        );
        assert_eq!(legacy.filters[0].parent, None);
        assert_eq!(
            legacy
                .window_filters
                .get(&PanelKey {
                    kind: PanelKind::Trace,
                    id: 9,
                })
                .map(String::as_str),
            Some("flat")
        );
    }

    #[test]
    fn generator_catalog_and_static_pin_support_pure_can_arxml() {
        let path = std::env::temp_dir().join(format!(
            "roxy_can_generator_arxml_{}.arxml",
            std::process::id()
        ));
        std::fs::write(&path, crate::test_assets::CAN_ARXML_SAMPLE).unwrap();
        let mut app = crate::app::App::blank();
        app.send(crate::bus::BusCommand::AddChannel);
        app.load_can_arxml_on_bus(&path.to_string_lossy(), "CanA", 0)
            .expect("pure CAN ARXML binds");
        let mut native = NativeApp::new();
        native.session = app;
        native.ensure_windows();
        native.open_generator_modal();
        let catalog = match &native.ui.modal {
            Some(Modal::Generator(state)) => state.catalog.clone(),
            _ => panic!("generator modal opened"),
        };
        let channel = catalog
            .channels
            .iter()
            .find(|channel| channel.kind == "can" && channel.index == 0)
            .expect("CAN channel in catalog");
        let message = channel
            .messages
            .iter()
            .find(|message| message.id == 0x123)
            .expect("ARXML frame is offered by the generator");
        assert!(
            message.signals.iter().any(|signal| signal.name == "Speed"),
            "ARXML signal is offered for static values: {:?}",
            message.signals
        );
        native.execute_gen_action(GenAction::AddEntry { ch: 0, id: 0x123 });
        native.execute_gen_action(GenAction::AddSource {
            ch: 0,
            id: 0x123,
            name: "Speed".into(),
        });
        let entry = native
            .session
            .snap
            .tx
            .iter()
            .find(|entry| entry.channel == 0 && entry.id == 0x123)
            .expect("ARXML generator entry");
        assert_eq!(
            entry.srcs.len(),
            1,
            "ARXML signal can be driven by a source"
        );
        native.execute_gen_action(GenAction::StartInput(GenInput::Pin {
            ch: 0,
            id: 0x123,
            name: "Speed".into(),
        }));
        if let Some(Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.input.as_mut().unwrap().1.set_text("100");
        }
        assert!(native.commit_gen_input());
        let entry = native
            .session
            .snap
            .tx
            .iter()
            .find(|entry| entry.channel == 0 && entry.id == 0x123)
            .expect("entry");
        assert!(entry.srcs.is_empty(), "static pin clears the source");
        assert_eq!(
            &entry.data_text.split_whitespace().collect::<Vec<_>>()[1..3],
            &["10", "27"],
            "physical Speed=100 encodes through the ARXML model: {}",
            entry.data_text
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn generator_flexray_sources_and_static_values_are_editable() {
        let mut app = crate::app::App::headless();
        app.tx_list.retain(|entry| entry.channel != 0);
        let arxml = crate::test_assets::path("FlexRaySample.arxml");
        let db = crate::fr_db::FrDb::parse(&crate::dbc::text_from_bytes(
            std::fs::read(arxml).expect("FlexRay ARXML asset"),
        ))
        .expect("parses");
        let (slot, signal) = (0..db.frames.len())
            .find_map(|ix| {
                db.frame_sender(ix)?;
                let frame = db.frame_index(ix)?;
                let signal = db.edit_signals(ix).into_iter().find(|sig| sig.size >= 4)?;
                Some((frame.triggering.slot_id as u16, signal.name))
            })
            .expect("a described slot with a signal");
        app.fr_buses.insert(0, std::sync::Arc::new(db));
        app.push_fr_db_to_core();
        app.add_fr_tx(0, slot);
        app.settle();
        let mut native = NativeApp::new();
        native.session = app;
        native.ensure_windows();
        native.open_generator_modal();
        native.execute_gen_action(GenAction::FrOpenAddSource { bus: 0, slot });
        assert!(
            matches!(&native.ui.modal, Some(Modal::Generator(state)) if state.picker.is_some()),
            "FR add-source opens the signal picker"
        );
        native.execute_gen_action(GenAction::PickerCancel);
        native.execute_gen_action(GenAction::FrAddSource {
            bus: 0,
            slot,
            name: signal.clone(),
        });
        let entry = native
            .session
            .snap
            .fr_tx
            .iter()
            .find(|entry| entry.bus == 0 && entry.slot == slot)
            .expect("FR entry");
        assert_eq!(entry.srcs.len(), 1, "FR source added");
        assert_eq!(entry.srcs[0].name, signal);
        native.execute_gen_action(GenAction::FrOpenSourceKind {
            bus: 0,
            slot,
            name: signal.clone(),
        });
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Generator(state)) if state.fr_kind_select.is_some()
        ));
        native.execute_gen_action(GenAction::FrSetSourceKind {
            bus: 0,
            slot,
            name: signal.clone(),
            kind: crate::sim::SrcKind::Sine,
        });
        let entry = native
            .session
            .snap
            .fr_tx
            .iter()
            .find(|entry| entry.bus == 0 && entry.slot == slot)
            .unwrap();
        assert_eq!(entry.srcs[0].kind, crate::sim::SrcKind::Sine);
        let before = entry.data_text.clone();
        native.execute_gen_action(GenAction::StartInput(GenInput::FrPin {
            bus: 0,
            slot,
            name: signal.clone(),
        }));
        if let Some(Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.input.as_mut().unwrap().1.set_text("5");
        }
        assert!(native.commit_gen_input());
        let entry = native
            .session
            .snap
            .fr_tx
            .iter()
            .find(|entry| entry.bus == 0 && entry.slot == slot)
            .unwrap();
        assert!(entry.srcs.is_empty(), "FR static pin clears the source");
        assert_ne!(
            entry.data_text, before,
            "FR static value changes the base payload"
        );
        native.execute_gen_action(GenAction::FrRemoveSource {
            bus: 0,
            slot,
            name: signal,
        });
    }

    #[test]
    fn replay_setup_modal_manages_sources_generators_and_analyze() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_replay_setup_modal();
        native.execute_replay_action(ReplayAction::Analyze);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if state.error.contains("请先选择录制文件")
        ));

        let dir = std::env::temp_dir().join(format!("roxy_replay_setup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("sample.asc");
        std::fs::write(
            &file,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n",
        )
        .expect("temp asc");
        native.apply_replay_folder(dir.to_string_lossy().into_owned());
        assert!(
            native
                .session
                .replay_folders
                .iter()
                .any(|path| path == &dir.to_string_lossy())
        );
        assert!(
            native
                .session
                .replay_scan
                .iter()
                .any(|entry| entry.name == "sample.asc")
        );
        let file_text = file.to_string_lossy().into_owned();
        native.execute_replay_action(ReplayAction::Pick(file_text.clone()));
        assert_eq!(native.session.log_path, file_text);
        native.execute_replay_action(ReplayAction::QueueAddFile);
        assert_eq!(native.session.replay_queue, vec![file_text.clone()]);
        native.execute_replay_action(ReplayAction::QueueAddAll);
        assert_eq!(
            native.session.replay_queue,
            vec![file_text.clone()],
            "duplicates are not appended by + All"
        );
        native.execute_replay_action(ReplayAction::QueueClear);
        assert!(native.session.replay_queue.is_empty());
        assert!(
            !native.session.snap.measuring,
            "picking only parks the source"
        );
        assert!(
            native.session.snap.replay_census_can.is_empty(),
            "the parked recording is not replayed yet"
        );
        native.execute_replay_action(ReplayAction::ToggleGenerators(true));
        assert!(native.session.replay_generators);
        native.execute_replay_action(ReplayAction::Analyze);
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if state.error.is_empty()
        ));
        let Some(analysis) = native.session.snap.replay_analysis.clone() else {
            panic!("small recording analyzed inline");
        };
        assert_eq!(analysis.frames, 1);
        assert_eq!(analysis.can, vec![(0, 1)]);
        native.execute_replay_action(ReplayAction::MapMenu(crate::replay_map::LogBusKind::Can, 0));
        assert!(
            matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 4),
            "channel map opens a dropdown with Same, buses and No replay"
        );
        native.ui.close_menu();
        native.execute_replay_action(ReplayAction::SetMap(
            crate::replay_map::LogBusKind::Can,
            0,
            crate::native::replay::ReplayMapChoice::Bus(1),
        ));
        assert_eq!(
            native
                .session
                .snap
                .replay_map
                .configured(crate::replay_map::LogBusKind::Can),
            vec![(
                0,
                Some(crate::model::ClusterId(
                    native.session.snap.cluster_ids.can[1]
                ))
            )]
        );
        native.execute_replay_action(ReplayAction::RemoveSource(
            dir.to_string_lossy().to_string(),
            true,
        ));
        assert!(native.session.replay_folders.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_double_click_recording_adds_it_to_the_queue() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let dir =
            std::env::temp_dir().join(format!("roxy_replay_double_click_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("double.asc");
        std::fs::write(
            &file,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n",
        )
        .expect("temp asc");
        let file_text = file.to_string_lossy().into_owned();
        native.apply_replay_folder(dir.to_string_lossy().into_owned());
        native.open_replay_setup_modal();
        native.ui.hits.push((
            Rect::new(0, 0, 20, 1),
            Hit::Replay(ReplayAction::Pick(file_text.clone())),
        ));
        native.ui.overlay_hit_start = 0;
        let click = |clicks| MouseEvent {
            x: 1,
            y: 0,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Down(MouseButton::Left),
            clicks,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };

        native.handle_replay_mouse(click(1));
        assert_eq!(native.session.log_path, file_text);
        assert!(
            native.session.replay_queue.is_empty(),
            "single click only previews the recording"
        );

        native.handle_replay_mouse(click(2));
        assert_eq!(native.session.replay_queue, vec![file_text.clone()]);
        assert!(
            matches!(&native.ui.modal, Some(Modal::ReplaySetup(state)) if state.error.is_empty())
        );

        native.handle_replay_mouse(click(2));
        assert_eq!(
            native.session.replay_queue.len(),
            1,
            "double-clicking a queued recording does not duplicate it"
        );
        assert!(
            matches!(&native.ui.modal, Some(Modal::ReplaySetup(state)) if state.error.is_empty())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_bar_play_for_to_and_track_use_the_core() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let dir = std::env::temp_dir().join(format!("roxy_replay_bar_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("bar.asc");
        std::fs::write(
            &file,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n1.000000 1 101 Rx d 2 CC DD\n",
        )
        .expect("temp asc");
        native.open_recording_path(&file, false);
        assert!(!native.session.snap.measuring);
        native
            .session
            .add_to_replay_queue(file.to_string_lossy().into_owned())
            .expect("queue recording");
        native.ui.replay_play_for_us = 5_000_000;
        native.handle_replay_bar_action(ReplayBarAction::PlayFor, 0.0);
        assert!(native.session.snap.measuring, "Play for starts Replay");
        assert!(
            native.session.status.contains("replaying for 5.000s"),
            "{}",
            native.session.status
        );

        native.handle_replay_bar_action(ReplayBarAction::OpenPlayTo, 0.0);
        assert!(matches!(native.ui.modal, Some(Modal::ReplayPlayTo { .. })));
        if let Some(Modal::ReplayPlayTo { input, .. }) = native.ui.modal.as_mut() {
            input.set_text("not-a-time");
        }
        assert!(!native.apply_replay_play_to());
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplayPlayTo { error, .. }) if error.contains("有限")
        ));

        if let Some(Modal::ReplayPlayTo { input, .. }) = native.ui.modal.as_mut() {
            input.set_text("0.500");
        }
        assert!(native.apply_replay_play_to());
        assert!(native.ui.modal.is_none());
        assert!(
            native.session.status.contains("replaying to 0.500s")
                || native.session.status.contains("behind"),
            "{}",
            native.session.status
        );

        native.ui.replay_track = Some((Rect::new(10, 4, 100, 1), 0, 2_000_000));
        native.handle_replay_bar_action(ReplayBarAction::TrackSeek, 60.0);
        assert!(
            native.session.status.contains("replaying to")
                || native.session.status.contains("behind"),
            "{}",
            native.session.status
        );
        native.session.stop();
        let before = native
            .ui
            .chart_views
            .get(&native.session.graphics[0].id)
            .and_then(|view| view.end_s);
        native.handle_replay_bar_action(ReplayBarAction::TrackSeek, 10.0);
        assert!(
            !native.session.snap.measuring,
            "stopped track click only views"
        );
        let after = native
            .ui
            .chart_views
            .get(&native.session.graphics[0].id)
            .and_then(|view| view.end_s);
        assert_ne!(before, after);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panel_add_dropdown_places_widget_kind_by_mouse() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::OpenAddMenu);
        let mut buffer = canvat::Buffer::new(112, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let layout = native
            .ui
            .panel_add_popup
            .expect("the Add dropdown computes a popup layout");
        let add_button = native
            .ui
            .hits
            .iter()
            .find_map(|(rect, hit)| {
                matches!(hit, Hit::Panel(PanelShellAction::OpenAddMenu)).then_some(*rect)
            })
            .expect("the + Add trigger has a hit rect");
        assert_eq!(
            layout.rect.y,
            add_button.y + add_button.h,
            "the menu opens directly below + Add without an extra row"
        );
        let row = layout.list.y + 4;
        let event = MouseEvent {
            x: layout.list.x + 1,
            y: row,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Down(MouseButton::Left),
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.handle_panel_mouse(event);
        assert!(!native.ui.panel_add_select.is_open());
        let page = native.ui.panel_book.active().expect("active page");
        let widget = page.widgets.last().expect("widget added from dropdown");
        assert_eq!(
            crate::native::panel::widget_id(widget),
            "toggle1",
            "row 5 of the dropdown creates a Toggle control directly"
        );
    }

    #[test]
    fn panel_shell_edits_pages_widgets_and_controls() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        assert!(native.ui.panel_edit);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        let id = native.ui.panel_selected.clone().expect("button selected");
        assert!(id.starts_with("button"));
        let set = |native: &mut NativeApp, key: PanelInput, value: &str| {
            native.execute_panel_action(PanelShellAction::StartInput(key));
            if let Some((_, input)) = native.ui.panel_input.as_mut() {
                input.set_text(value);
            }
            assert!(native.commit_panel_input());
        };
        set(&mut native, PanelInput::Label, "Go");
        native.execute_panel_action(PanelShellAction::ButtonActionMenu);
        assert!(matches!(&native.ui.menu, Some(menu) if menu.actions.len() == 3));
        native.ui.close_menu();
        native.execute_panel_action(PanelShellAction::SetButtonAction("script".into()));
        set(&mut native, PanelInput::Script, "Beacon");
        set(&mut native, PanelInput::Argument, "7");
        let page = native.ui.panel_book.active().cloned().unwrap();
        let widget = page
            .widgets
            .iter()
            .find(|w| crate::native::panel::widget_id(w) == id)
            .unwrap();
        assert_eq!(widget.get("label").and_then(|v| v.as_str()), Some("Go"));
        assert_eq!(
            widget.get("action").and_then(|v| v.as_str()),
            Some("script")
        );
        assert_eq!(
            widget.get("script").and_then(|v| v.as_str()),
            Some("Beacon")
        );
        assert!(!native.session.panel_pages.is_empty());
        native.execute_panel_action(PanelShellAction::PageNew);
        assert_eq!(native.ui.panel_book.pages.len(), 2);
        native.execute_panel_action(PanelShellAction::RenamePage);
        set(&mut native, PanelInput::PageName, "Bench");
        assert_eq!(native.ui.panel_book.active().unwrap().name, "Bench");
        native.execute_panel_action(PanelShellAction::PageDuplicate);
        assert_eq!(native.ui.panel_book.pages.len(), 3);
        native.execute_panel_action(PanelShellAction::PageDelete);
        assert_eq!(native.ui.panel_book.pages.len(), 2);

        let sysvar = crate::bus::SysVarDef {
            namespace: "SysVar".into(),
            name: "Flag".into(),
            init: 0.0,
            min: None,
            max: None,
            unit: String::new(),
            comment: String::new(),
            label_sets: Vec::new(),
            band_set_id: None,
            labels: Vec::new(),
        };
        native
            .session
            .send(crate::bus::BusCommand::DefineSysVar(sysvar));
        native.execute_panel_action(PanelShellAction::AddWidgetKind("toggle".into()));
        let toggle_id = native.ui.panel_selected.clone().expect("toggle selected");
        native.execute_panel_action(PanelShellAction::PickSysvar);
        let sysvar_index = native
            .ui
            .picker
            .as_ref()
            .expect("sysvar picker opened")
            .entries
            .iter()
            .position(|entry| entry.sysvar.as_deref() == Some("SysVar::Flag"))
            .expect("defined SysVar is offered");
        native.picker_add(sysvar_index);
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| crate::native::panel::widget_id(widget) == toggle_id)
            .cloned()
            .unwrap();
        assert_eq!(
            widget.get("sysvar").and_then(|v| v.as_str()),
            Some("SysVar::Flag")
        );
        native.execute_panel_action(PanelShellAction::EditToggle);
        assert!(!native.ui.panel_edit);
        native.execute_panel_action(PanelShellAction::WidgetPress(toggle_id.clone()));
        let value = native
            .session
            .snap
            .sysvars
            .iter()
            .find(|view| view.def.name == "Flag")
            .expect("sysvar")
            .value;
        assert_eq!(value, 1.0);
        native.execute_panel_action(PanelShellAction::WidgetPress(toggle_id));
        let value = native
            .session
            .snap
            .sysvars
            .iter()
            .find(|view| view.def.name == "Flag")
            .expect("sysvar")
            .value;
        assert_eq!(value, 0.0);
        native.set_shell_mode(ShellMode::Standard);
        assert_eq!(native.ui.shell_mode, ShellMode::Standard);
    }

    #[test]
    fn every_top_menu_builds_actions() {
        let mut native = NativeApp::new();
        native.session.recent_projects = vec!["C:\\demo.rxproj".into()];
        for index in 0..MENU_TITLES.len() {
            let (items, actions) = native.build_top_menu(index);
            assert_eq!(items.len(), actions.len());
            assert!(!items.is_empty());
            assert!(actions.iter().any(|action| action.is_some()));
        }
        let (project, _) = native.build_top_menu(0);
        let project_labels: Vec<&str> = project.iter().filter_map(|item| item.label()).collect();
        assert!(
            project
                .iter()
                .any(|item| { item.is_section() && item.label() == Some("最近工程") })
        );
        let save_at = project_labels
            .iter()
            .position(|label| *label == "保存")
            .expect("Save entry");
        let recent_at = project_labels
            .iter()
            .position(|label| *label == "最近工程")
            .expect("Recent section");
        assert!(
            save_at < recent_at,
            "frequent Save comes before recent list"
        );
        assert!(
            project.iter().all(|item| {
                !item
                    .label()
                    .is_some_and(|label| label.contains("Open recording"))
            }),
            "recordings are managed by Replay setup"
        );

        let (layout, _) = native.build_top_menu(1);
        let layout_labels: Vec<&str> = layout.iter().filter_map(|item| item.label()).collect();
        assert!(layout_labels.iter().any(|label| label.contains("新列")));
        assert!(layout_labels.iter().any(|label| label.contains("均分列宽")));
        assert!(
            !layout_labels
                .iter()
                .any(|label| label.contains("Main + side")
                    || label.contains("Quad")
                    || label.contains("Reset"))
        );

        let (setup, _) = native.build_top_menu(2);
        for heading in ["总线与回放", "测量", "自动化"] {
            assert!(
                setup
                    .iter()
                    .any(|item| item.is_section() && item.label() == Some(heading))
            );
        }
        assert!(
            setup.iter().all(|item| {
                !matches!(item.label(), Some("清空报文列表" | "清空报文"))
            }),
            "panel Clear buttons own clearing; Setup must not duplicate them"
        );

        let (view, view_actions) = native.build_top_menu(3);
        assert!(
            view.iter()
                .any(|item| item.is_section() && item.label() == Some("工作区"))
        );
        assert!(
            view.iter()
                .any(|item| { item.label().is_some_and(|label| label == "● 标准工作区") })
        );
        assert!(
            view.iter()
                .any(|item| item.label().is_some_and(|label| label == "  面板页"))
        );
        assert!(
            view_actions
                .iter()
                .all(|action| !matches!(action, Some(MenuAction::Help | MenuAction::About))),
            "Help and About live in the Help menu, not View"
        );
        let (help, help_actions) = native.build_top_menu(4);
        let help_labels: Vec<&str> = help.iter().filter_map(|item| item.label()).collect();
        assert_eq!(help_labels, ["帮助", "关于 roxy-can"]);
        assert!(
            help_actions
                .iter()
                .any(|a| matches!(a, Some(MenuAction::Help)))
        );
        assert!(
            help_actions
                .iter()
                .any(|a| matches!(a, Some(MenuAction::About)))
        );
        native.ui.shell_mode = ShellMode::Panel;
        let (view, _) = native.build_top_menu(3);
        assert!(
            view.iter()
                .any(|item| { item.label().is_some_and(|label| label == "  标准工作区") })
        );
        assert!(
            view.iter()
                .any(|item| item.label().is_some_and(|label| label == "● 面板页"))
        );
    }

    #[test]
    fn dropdown_menus_open_without_initial_highlight() {
        let mut native = NativeApp::new();
        let items = vec![MenuItem::action("Simulation"), MenuItem::action("Replay")];
        let actions = vec![
            Some(MenuAction::SetRunMode(crate::app::Mode::Virtual)),
            Some(MenuAction::SetRunMode(crate::app::Mode::Replay)),
        ];
        native.open_menu_at_size(80, 24, Rect::new(10, 1, 12, 1), items, actions);
        let menu = native.ui.menu.as_ref().expect("menu open");
        assert_eq!(menu.dropdown.highlighted(), None);
    }

    #[test]
    fn toolbar_menus_are_scoped_to_their_controls() {
        let native = NativeApp::new();
        let labels = |menu: ToolbarMenu| -> Vec<String> {
            let (items, actions) = native.build_toolbar_menu(menu);
            assert_eq!(items.len(), actions.len());
            items
                .iter()
                .filter_map(|item| item.label().map(str::to_string))
                .collect()
        };

        let mode = labels(ToolbarMenu::RunMode);
        assert_eq!(mode.len(), 2, "{mode:?}");
        assert!(mode.iter().any(|label| label.contains("仿真")));
        assert!(mode.iter().any(|label| label.contains("回放")));
        assert!(mode.iter().all(|label| !label.contains("录制")));

        let speed = labels(ToolbarMenu::ReplaySpeed);
        assert_eq!(speed.len(), 5, "{speed:?}");
        assert!(speed.iter().any(|label| label.contains("快速回放")));
        assert!(speed.iter().all(|label| !label.contains("启动")));

        let play_for = labels(ToolbarMenu::ReplayPlayFor);
        assert_eq!(play_for.len(), super::super::replay::PLAY_FOR_CHOICES.len());
        assert!(play_for.iter().any(|label| label.contains("10 ms")));
        assert!(play_for.iter().any(|label| label.contains("50 ms")));
        assert!(play_for.iter().any(|label| label.contains(".1s")));
        assert!(play_for.iter().any(|label| label.contains(".5s")));
        assert!(play_for.iter().any(|label| label.contains("60 s")));
        assert!(
            play_for
                .iter()
                .all(|label| !label.contains("100 ms") && !label.contains("500 ms"))
        );
    }

    #[test]
    fn menus_support_press_drag_release_and_plain_trigger_click() {
        let mut native = NativeApp::new();
        let items = || {
            vec![
                MenuItem::action("Simulation"),
                MenuItem::action("Replay"),
                MenuItem::action("Disabled").disabled(),
            ]
        };
        let actions = || {
            vec![
                Some(MenuAction::SetRunMode(crate::app::Mode::Virtual)),
                Some(MenuAction::SetRunMode(crate::app::Mode::Replay)),
                Some(MenuAction::SetRunMode(crate::app::Mode::Replay)),
            ]
        };
        let mouse = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let trigger = Rect::new(2, 1, 12, 1);
        native.open_menu_triggered(
            80,
            24,
            trigger,
            items(),
            actions(),
            Some(trigger),
            Some(mouse(
                trigger.x + 1,
                trigger.y,
                MouseKind::Down(MouseButton::Left),
            )),
        );
        let rect = native.ui.menu.as_ref().expect("menu").rect;

        // Plain click on the trigger: releasing keeps the dropdown open.
        let result = native.handle_popup_menu_mouse(mouse(
            trigger.x + 1,
            trigger.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(native.ui.menu.is_some(), "plain click keeps the menu open");
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .is_some_and(|menu| !menu.dropdown.is_trigger_pressed()),
            "plain click ends the trigger press"
        );

        // Press inside the menu highlights without activating; drag to
        // another row and release activates that row.
        let first = mouse(rect.x + 1, rect.y, MouseKind::Down(MouseButton::Left));
        assert!(matches!(
            native.handle_popup_menu_mouse(first),
            Some(PopupMouseResult::Consumed)
        ));
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted()),
            Some(0),
            "press highlights without activating"
        );
        let drag = mouse(rect.x + 1, rect.y + 1, MouseKind::Drag(MouseButton::Left));
        native.handle_popup_menu_mouse(drag);
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted()),
            Some(1)
        );
        // Dragging outside clears highlight but keeps the menu open.
        let outside = mouse(0, 23, MouseKind::Drag(MouseButton::Left));
        native.handle_popup_menu_mouse(outside);
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted()),
            None
        );
        assert!(native.ui.menu.is_some());
        // Back onto row 1 and release activates it.
        native.handle_popup_menu_mouse(drag);
        let up = mouse(rect.x + 1, rect.y + 1, MouseKind::Up(MouseButton::Left));
        let result = native.handle_popup_menu_mouse(up);
        assert!(
            matches!(
                result,
                Some(PopupMouseResult::Activate(MenuAction::SetRunMode(
                    crate::app::Mode::Replay
                )))
            ),
            "release over an enabled item activates it"
        );
        assert!(native.ui.menu.is_none(), "activation closes the menu");

        // Trigger-opened drag capture: no Down inside the menu, only
        // Drag(Left)/Up(Left) forwarded from the trigger press.
        native.open_menu_triggered(
            80,
            24,
            trigger,
            items(),
            actions(),
            Some(trigger),
            Some(mouse(
                trigger.x + 1,
                trigger.y,
                MouseKind::Down(MouseButton::Left),
            )),
        );
        let rect = native.ui.menu.as_ref().expect("menu").rect;
        let drag_row = mouse(rect.x + 1, rect.y + 1, MouseKind::Drag(MouseButton::Left));
        native.handle_popup_menu_mouse(drag_row);
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted()),
            Some(1)
        );
        let result = native.handle_popup_menu_mouse(mouse(
            rect.x + 1,
            rect.y + 1,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(matches!(
            result,
            Some(PopupMouseResult::Activate(MenuAction::SetRunMode(
                crate::app::Mode::Replay
            )))
        ));
        assert!(native.ui.menu.is_none());

        // Press-drag-release that leaves the menu cancels without activating.
        native.open_menu_at_size(80, 24, trigger, items(), actions());
        let rect = native.ui.menu.as_ref().expect("menu").rect;
        native.handle_popup_menu_mouse(mouse(
            rect.x + 1,
            rect.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_popup_menu_mouse(mouse(0, 23, MouseKind::Drag(MouseButton::Left)));
        let result = native.handle_popup_menu_mouse(mouse(0, 23, MouseKind::Up(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(native.ui.menu.is_none(), "release outside cancels the menu");

        // Trigger-opened drag entering the menu then leaving it also cancels.
        native.open_menu_triggered(
            80,
            24,
            trigger,
            items(),
            actions(),
            Some(trigger),
            Some(mouse(
                trigger.x + 1,
                trigger.y,
                MouseKind::Down(MouseButton::Left),
            )),
        );
        let rect = native.ui.menu.as_ref().expect("menu").rect;
        native.handle_popup_menu_mouse(mouse(
            rect.x + 1,
            rect.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        let result = native.handle_popup_menu_mouse(mouse(
            trigger.x + 1,
            trigger.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.is_none(),
            "dragging into the menu then releasing outside cancels"
        );
    }

    #[test]
    fn right_click_outside_open_menu_dismisses_and_lets_new_context_open() {
        let mut native = NativeApp::new();
        let mouse = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let items = || vec![MenuItem::action("One"), MenuItem::action("Two")];
        let actions = || vec![None, None];
        let anchor = Rect::new(4, 4, 1, 1);
        native.open_context_menu_at_size(80, 24, anchor, items(), actions());
        let rect = native.ui.menu.as_ref().expect("menu open").rect;
        // Right-click inside the menu is ignored and keeps it open.
        let inside = mouse(rect.x + 1, rect.y, MouseKind::Down(MouseButton::Right));
        assert!(matches!(
            native.handle_popup_menu_mouse(inside),
            Some(PopupMouseResult::Consumed)
        ));
        assert!(native.ui.menu.is_some());
        // Right-click elsewhere closes the menu and is not consumed, so the
        // host continues dispatching the click to the new target.
        let outside = mouse(
            rect.right().saturating_add(2),
            rect.bottom().saturating_add(2),
            MouseKind::Down(MouseButton::Right),
        );
        assert!(native.handle_popup_menu_mouse(outside).is_none());
        assert!(native.ui.menu.is_none(), "old context menu is dismissed");
        // A fresh context menu can open at the new location immediately.
        let next = Rect::new(30, 12, 1, 1);
        native.open_context_menu_at_size(80, 24, next, items(), actions());
        let menu = native.ui.menu.as_ref().expect("new context menu open");
        assert_eq!(menu.rect.x, next.x);
        assert!(menu.rect.y >= next.y);
    }

    #[test]
    fn slot_header_menu_keeps_full_header_trigger_rect_on_release() {
        let mut native = NativeApp::new();
        let mouse = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let anchor = Rect::new(0, 2, 1, 1);
        let trigger = Rect::new(0, 2, 32, 1);
        native.ui.dock = DockLayout::single(None);
        let slot = native.ui.dock.first_visible_slot().expect("slot");
        native.open_slot_menu_size(
            140,
            40,
            slot,
            anchor,
            trigger,
            Some(mouse(25, 2, MouseKind::Down(MouseButton::Left))),
        );
        let menu = native.ui.menu.as_ref().expect("slot menu open");
        assert!(menu.dropdown.is_open());
        assert!(
            menu.dropdown
                .items()
                .first()
                .and_then(|item| item.label())
                .is_some_and(|label| !label.starts_with("Slot:")),
            "slot menu lists panels directly without a slot heading"
        );
        assert!(
            menu.dropdown
                .items()
                .iter()
                .all(|item| item.label().is_none_or(|label| !label.starts_with("New "))),
            "slot menu only switches existing panels; new panels come from Measurement Setup"
        );
        assert_eq!(menu.dropdown.trigger_rect(), trigger);
        assert!(menu.dropdown.is_trigger_pressed());
        let result = native.handle_popup_menu_mouse(mouse(25, 2, MouseKind::Up(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.is_some(),
            "releasing on the slot header far from the 1x1 anchor keeps the menu open"
        );
    }

    #[test]
    fn long_clamped_menu_does_not_activate_under_plain_trigger_click() {
        let mut native = NativeApp::new();
        let event = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let trigger = Rect::new(4, 4, 20, 1);
        let items = (0..20)
            .map(|i| MenuItem::action(format!("Action {i}")))
            .collect::<Vec<_>>();
        let actions = vec![None; items.len()];
        native.open_menu_triggered(
            40,
            10,
            trigger,
            items,
            actions,
            Some(trigger),
            Some(event(5, 4, MouseKind::Down(MouseButton::Left))),
        );
        let menu = native.ui.menu.as_ref().expect("long menu open");
        assert!(
            menu.rect.contains(5, 4),
            "clamped long menu overlaps the trigger row: {:?}",
            menu.rect
        );
        let result = native.handle_popup_menu_mouse(event(5, 4, MouseKind::Up(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.is_some(),
            "plain trigger release over the overlapping menu keeps it open"
        );
        // Hovering and explicitly clicking the visible item in the overlap
        // must target the popup, not toggle the underlying trigger closed.
        native.handle_popup_menu_mouse(event(5, 4, MouseKind::Move));
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted())
                .is_some(),
            "visible popup item under the pointer is hovered"
        );
        native.handle_popup_menu_mouse(event(5, 4, MouseKind::Down(MouseButton::Left)));
        assert!(
            native.ui.menu.is_some(),
            "pressing the overlapping popup item does not toggle the trigger"
        );
        let result = native.handle_popup_menu_mouse(event(5, 4, MouseKind::Up(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.is_none(),
            "explicit click activates the overlapping popup item"
        );
    }

    #[test]
    fn long_clamped_menu_drag_away_and_back_selects_overlapping_item() {
        let mut native = NativeApp::new();
        let event = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let trigger = Rect::new(4, 4, 20, 1);
        let items = (0..20)
            .map(|i| MenuItem::action(format!("Action {i}")))
            .collect::<Vec<_>>();
        let actions = vec![None; items.len()];
        native.open_menu_triggered(
            40,
            10,
            trigger,
            items,
            actions,
            Some(trigger),
            Some(event(5, 4, MouseKind::Down(MouseButton::Left))),
        );
        assert!(native.ui.menu.is_some());
        let result =
            native.handle_popup_menu_mouse(event(39, 9, MouseKind::Drag(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.as_ref().is_some_and(|menu| {
                menu.dropdown.is_open() && menu.dropdown.highlighted().is_none()
            }),
            "dragging away clears highlight but keeps the menu open"
        );
        native.handle_popup_menu_mouse(event(5, 4, MouseKind::Drag(MouseButton::Left)));
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .and_then(|menu| menu.dropdown.highlighted())
                .is_some(),
            "dragging back over the overlapping item highlights it"
        );
        let result = native.handle_popup_menu_mouse(event(5, 4, MouseKind::Up(MouseButton::Left)));
        assert!(matches!(result, Some(PopupMouseResult::Consumed)));
        assert!(
            native.ui.menu.is_none(),
            "releasing on the item after dragging away and back activates it"
        );
    }

    #[test]
    fn top_menu_hover_switches_open_dropdown() {
        let mut native = NativeApp::new();
        native.ui.menu_bar_rect = Rect::new(14, 0, 100, 1);
        let event = |x: u16, y: u16, kind: MouseKind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let project = native
            .ui
            .menu_bar
            .item_rect(native.ui.menu_bar_rect, 0)
            .expect("Project title");
        assert!(native.handle_menu_bar_mouse(
            140,
            40,
            event(project.x + 1, 0, MouseKind::Down(MouseButton::Left),)
        ));
        assert_eq!(native.ui.menu_bar.active(), Some(0));
        assert!(native.ui.menu.is_some());
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .map(|menu| menu.dropdown.trigger_rect()),
            Some(project),
            "clicking a title records its full trigger rect for plain-click release"
        );
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .is_some_and(|menu| menu.dropdown.is_trigger_pressed())
        );

        let layout = native
            .ui
            .menu_bar
            .item_rect(native.ui.menu_bar_rect, 1)
            .expect("Layout title");
        assert!(native.handle_menu_bar_mouse(140, 40, event(layout.x + 1, 0, MouseKind::Move)));
        assert_eq!(native.ui.menu_bar.active(), Some(1));
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .is_some_and(|menu| menu.dropdown.trigger_rect().is_empty()),
            "hover switching does not invent a trigger rect or click"
        );
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .expect("Layout dropdown")
                .dropdown
                .items()
                .iter()
                .any(|item| item.label().is_some_and(|label| label.contains("新列")))
        );
        assert_eq!(
            native
                .ui
                .menu
                .as_ref()
                .expect("Layout dropdown")
                .dropdown
                .highlighted(),
            None,
            "switching top menus does not flash the first item"
        );

        let project = native
            .ui
            .menu_bar
            .item_rect(native.ui.menu_bar_rect, 0)
            .expect("Project title");
        assert!(native.handle_menu_bar_mouse(140, 40, event(project.x + 1, 0, MouseKind::Move)));
        assert_eq!(native.ui.menu_bar.active(), Some(0));
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .expect("Project dropdown")
                .dropdown
                .items()
                .iter()
                .any(|item| item.label().is_some_and(|label| label.contains("打开工程")))
        );

        let layout = native
            .ui
            .menu_bar
            .item_rect(native.ui.menu_bar_rect, 1)
            .expect("Layout title");
        assert!(native.handle_menu_bar_mouse(
            140,
            40,
            event(layout.x + 1, 0, MouseKind::Down(MouseButton::Left))
        ));
        assert_eq!(native.ui.menu_bar.active(), Some(1));
        assert!(native.handle_menu_bar_mouse(
            140,
            40,
            event(layout.x + 1, 0, MouseKind::Down(MouseButton::Left))
        ));
        assert_eq!(native.ui.menu_bar.active(), None);
        assert!(native.ui.menu.is_none());

        // Hovering a title highlights it; moving off the bar clears it.
        assert!(native.handle_menu_bar_mouse(140, 40, event(project.x + 1, 0, MouseKind::Move)));
        assert_eq!(native.ui.menu_bar.hovered(), Some(0));
        assert!(!native.handle_menu_bar_mouse(140, 40, event(project.x + 1, 5, MouseKind::Move)));
        assert_eq!(native.ui.menu_bar.hovered(), None);
    }

    #[test]
    fn shell_opens_with_double_column_defaults() {
        let app = NativeApp::new();
        assert_eq!(app.ui.dock.columns.len(), 2);
        let left = &app.ui.dock.columns[0].slots;
        let right = &app.ui.dock.columns[1].slots;
        assert_eq!(left.len(), 1);
        assert_eq!(
            left[0].panel.map(|pref| pref.kind),
            Some(PanelKind::Messages)
        );
        assert_eq!(right.len(), 2);
        assert_eq!(right[0].panel.map(|pref| pref.kind), Some(PanelKind::Rate));
        assert_eq!(
            right[1].panel.map(|pref| pref.kind),
            Some(PanelKind::Statistics)
        );
        assert_eq!(app.session.trace_windows.len(), 1);
        assert_eq!(app.session.graphics.len(), 1);
        assert_eq!(app.session.values_windows.len(), 1);
        assert_eq!(app.session.state_trackers.len(), 1);
    }

    #[test]
    fn new_project_starts_blank_workspace_and_keeps_recent_projects() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.recent_projects = vec!["C:\\recent.rxproj".to_string()];
        native.session.project_path = Some(PathBuf::from("C:\\old.rxproj"));
        let (project_items, project_actions) = native.build_top_menu(0);
        assert!(
            project_items
                .iter()
                .any(|item| item.label() == Some("新建工程"))
        );
        assert!(
            project_actions
                .iter()
                .any(|action| matches!(action, Some(MenuAction::NewProject)))
        );

        native.new_project();
        assert_eq!(native.session.snap.channel_count, 0);
        assert!(native.session.project_path.is_none());
        assert_eq!(
            native.session.recent_projects,
            vec!["C:\\recent.rxproj".to_string()]
        );
        assert_eq!(native.session.status, "新建工程");
        assert!(!native.session.is_dirty());
        assert!(!native.session.trace_windows.is_empty());
        assert!(!native.session.msg_windows.is_empty());
        assert_eq!(native.ui.dock.columns.len(), 2);
        assert_eq!(
            native.ui.dock.columns[0].slots[0]
                .panel
                .map(|pref| pref.kind),
            Some(PanelKind::Messages)
        );
    }

    #[test]
    fn workspace_layout_round_trips_through_project_file() {
        let dir = std::env::temp_dir().join(format!("roxy_workspace_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = dir.join("layout.rxproj");

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.new_trace_window();
        let trace_id = native
            .session
            .trace_windows
            .last()
            .expect("second trace window")
            .id;
        let graphic = first_ref(&native.session, PanelKind::Graphic);
        let trace_ref = PanelRef {
            kind: PanelKind::Trace,
            id: trace_id,
        };
        let values = first_ref(&native.session, PanelKind::Values);
        let bus = PanelRef::singleton(PanelKind::Bus);
        let recorder_ref = first_ref(&native.session, PanelKind::Recorder);
        let panel_page_ref = PanelRef {
            kind: PanelKind::PanelPage,
            id: 1,
        };
        let mut dock = DockLayout::blank();
        dock.columns[0].weight = 55;
        dock.columns[1].weight = 85;
        let left = [
            dock.make_slot(Some(trace_ref), 10),
            dock.make_slot(Some(graphic), 12),
            dock.make_slot(Some(panel_page_ref), 7),
        ];
        let right = [
            dock.make_slot(Some(values), 8),
            dock.make_slot(Some(bus), 9),
            dock.make_slot(Some(recorder_ref), 11),
        ];
        let state = first_ref(&native.session, PanelKind::State);
        let extra = dock.make_slot(Some(state), 13);
        dock.columns[0].slots.extend(left);
        dock.columns[1].slots.extend(right);
        dock.columns[0].slots[1].collapsed = true;
        dock.columns.push(DockColumn {
            slots: vec![extra],
            weight: 77,
        });
        native.ui.dock = dock;
        native
            .ui
            .panel_book
            .pages
            .push(crate::native::panel::PanelPage {
                id: "page2".into(),
                name: "Bench".into(),
                width: 80,
                height: 24,
                widgets: Vec::new(),
            });
        native.ui.panel_book.active_id = "page2".into();
        crate::native::panel::save_panel_book(&mut native.session, &native.ui);
        save_workspace_state(&mut native.session, &native.ui);
        assert!(native.session.save_project(Some(project.clone())));

        let mut reopened = NativeApp::new();
        reopened.open_project_path(&project);
        assert_eq!(reopened.ui.dock.columns.len(), 3);
        assert_eq!(reopened.ui.dock.columns[0].weight, 55);
        assert_eq!(reopened.ui.dock.columns[1].weight, 85);
        assert_eq!(reopened.ui.dock.columns[2].weight, 77);
        assert_eq!(reopened.ui.dock.columns[2].slots.len(), 1);
        assert_eq!(reopened.ui.dock.columns[2].slots[0].panel, Some(state));
        assert_eq!(reopened.ui.dock.columns[0].slots.len(), 3);
        assert_eq!(reopened.ui.dock.columns[1].slots.len(), 3);
        assert_eq!(reopened.ui.dock.columns[0].slots[0].panel, Some(trace_ref));
        assert_eq!(reopened.ui.dock.columns[0].slots[1].panel, Some(graphic));
        assert_eq!(
            reopened.ui.dock.columns[0].slots[2].panel,
            Some(panel_page_ref),
            "slot Panel view keeps its selected page index across project load"
        );
        assert!(reopened.ui.dock.columns[0].slots[1].collapsed);
        assert_eq!(reopened.ui.dock.columns[1].slots[0].panel, Some(values));
        assert_eq!(reopened.ui.dock.columns[1].slots[1].panel, Some(bus));
        assert_eq!(
            reopened.ui.dock.columns[1].slots[2].panel,
            Some(recorder_ref),
            "Recorder slot keeps the recorder id across project load"
        );
        assert_eq!(reopened.ui.dock.columns[0].slots[0].weight, 10);
        assert_eq!(reopened.ui.dock.columns[0].slots[1].weight, 12);
        assert_eq!(reopened.ui.dock.columns[0].slots[2].weight, 7);
        assert_eq!(reopened.ui.dock.columns[1].slots[2].weight, 11);
        assert_eq!(reopened.ui.panel_book.active_id, "page2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_workspace_layout_falls_back_to_default_dock() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.project_workspace = Some(serde_json::json!({
            "nativeWorkspace": {
                "layout": "quad",
                "slots": {
                    "quad": [{"kind": "trace", "id": 0}]
                },
                "splits": {"quadX": 54}
            }
        }));
        let mut ui = Ui::new();
        ui.dock = DockLayout::new(&native.session);
        let pages = ui.panel_book.pages.clone();
        load_workspace_state(&native.session, &mut ui, &pages);
        assert_eq!(ui.dock.columns.len(), 2);
        assert_eq!(ui.dock.columns[0].slots.len(), 1);
        assert_eq!(ui.dock.columns[1].slots.len(), 2);
    }

    #[test]
    fn legacy_dock_json_migrates_to_weighted_columns() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.project_workspace = Some(serde_json::json!({
            "nativeWorkspace": {
                "dock": {
                    "mode": "double",
                    "columns": [{"slots": []}, {"slots": []}],
                    "left_width": 55,
                    "next_slot": 1
                }
            }
        }));
        let mut ui = Ui::new();
        ui.dock = DockLayout::new(&native.session);
        let pages = ui.panel_book.pages.clone();
        load_workspace_state(&native.session, &mut ui, &pages);
        assert_eq!(ui.dock.columns.len(), 2);
        assert_eq!(ui.dock.columns[0].weight, 55);
        assert_eq!(ui.dock.columns[1].weight, 85);
        assert_eq!(ui.dock.columns[0].slots.len(), 1);
        assert_eq!(ui.dock.columns[1].slots.len(), 1);
        assert_eq!(ui.dock.visible_slot_ids().len(), 2);

        native.session.project_workspace = Some(serde_json::json!({
            "nativeWorkspace": {
                "dock": {
                    "mode": "single",
                    "columns": [{"slots": []}, {"slots": []}],
                    "left_width": 40,
                    "next_slot": 1
                }
            }
        }));
        let mut ui = Ui::new();
        ui.dock = DockLayout::new(&native.session);
        let pages = ui.panel_book.pages.clone();
        load_workspace_state(&native.session, &mut ui, &pages);
        assert_eq!(ui.dock.columns.len(), 1);
        assert_eq!(ui.dock.columns[0].weight, super::DEFAULT_COLUMN_WEIGHT);
        assert_eq!(ui.dock.columns[0].slots.len(), 1);
    }

    #[test]
    fn wheel_scroll_moves_three_rows_across_lists_and_tables() {
        let mouse = |x: u16, y: u16, kind: MouseKind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        assert_eq!(canvat::ScrollState::WHEEL_STEP, 3);
        assert_eq!(canvat::ListState::WHEEL_STEP, 3);
        let mut scroll = canvat::ScrollState::with_len(20);
        scroll.set_viewport(5);
        assert!(scroll.handle_wheel(mouse(0, 0, MouseKind::ScrollDown)));
        assert_eq!(scroll.offset(), 3);
        assert!(scroll.handle_wheel(mouse(0, 0, MouseKind::ScrollUp)));
        assert_eq!(scroll.offset(), 0);

        let columns = vec![canvat::TableColumn::new("A", 4)];
        let mut table = TableState::new(columns);
        table.set_row_count(20);
        let area = Rect::new(0, 0, 10, 4);
        let _ = table.layout(area);
        assert_eq!(
            table.handle_mouse(area, mouse(1, 1, MouseKind::ScrollDown)),
            Some(TableEvent::Scrolled)
        );
        assert_eq!(table.row_offset(), 3);

        let items = (0..20)
            .map(|index| CommandItem::new(format!("item {index}")))
            .collect();
        let mut palette = CommandPaletteState::new(items);
        palette.set_viewport(5);
        assert!(matches!(
            palette.handle_mouse(Rect::new(0, 0, 20, 5), mouse(1, 1, MouseKind::ScrollDown)),
            PaletteOutcome::Changed
        ));
        assert_eq!(palette.scroll_offset(), 3);

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();

        native.ui.modal = Some(Modal::Variables(Box::new(VariablesModal::new(
            VariablesTab::Values,
        ))));
        if let Some(Modal::Variables(state)) = native.ui.modal.as_mut() {
            state.scroll.set_len(20);
            state.scroll.set_viewport(5);
        }
        native.ui.modal_list = Some(Rect::new(0, 0, 20, 10));
        native.handle_variables_mouse(mouse(1, 1, MouseKind::ScrollDown));
        assert!(
            matches!(&native.ui.modal, Some(Modal::Variables(state)) if state.scroll.offset() == 3)
        );

        native.ui.modal = Some(Modal::Triggers(Box::new(TriggersModal::new(
            &native.session,
        ))));
        if let Some(Modal::Triggers(state)) = native.ui.modal.as_mut() {
            state.list_scroll.set_len(20);
            state.list_scroll.set_viewport(5);
        }
        native.ui.modal_list = Some(Rect::new(0, 0, 20, 10));
        native.handle_triggers_mouse(mouse(1, 1, MouseKind::ScrollDown));
        assert!(
            matches!(&native.ui.modal, Some(Modal::Triggers(state)) if state.list_scroll.offset() == 3)
        );

        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.list_scroll.set_len(20);
            state.list_scroll.set_viewport(5);
        }
        native.ui.modal_list = Some(Rect::new(0, 0, 20, 10));
        native.handle_scripts_mouse(mouse(1, 1, MouseKind::ScrollDown));
        assert!(
            matches!(&native.ui.modal, Some(Modal::Scripts(state)) if state.list_scroll.offset() == 3)
        );

        native.ui.modal = Some(Modal::ReplaySetup(Box::new(ReplayModal::new())));
        if let Some(Modal::ReplaySetup(state)) = native.ui.modal.as_mut() {
            state.sources_rect = Some(Rect::new(0, 0, 20, 10));
            state.sources_scroll.set_len(20);
            state.sources_scroll.set_viewport(5);
            state.recordings_rect = Some(Rect::new(0, 12, 20, 10));
            state.recordings_scroll.set_len(20);
            state.recordings_scroll.set_viewport(5);
        }
        native.handle_replay_mouse(mouse(1, 1, MouseKind::ScrollDown));
        assert!(
            matches!(&native.ui.modal, Some(Modal::ReplaySetup(state)) if state.sources_scroll.offset() == 3)
        );
        native.handle_replay_mouse(mouse(1, 13, MouseKind::ScrollDown));
        assert!(
            matches!(&native.ui.modal, Some(Modal::ReplaySetup(state))
                if state.recordings_scroll.offset() == 3 && state.sources_scroll.offset() == 3),
            "wheel over recordings scrolls recordings, not sources"
        );

        native.ui.modal = None;
        native.ui.modal_list = None;
        native.ui.modal_detail = None;
        native.ui.shell_mode = ShellMode::Panel;
        native.ui.panel_canvas = Some(Rect::new(0, 2, 60, 20));
        native.ui.panel_inspector = Some(Rect::new(45, 2, 15, 20));
        native.ui.panel_scroll.set_len(20);
        native.ui.panel_scroll.set_viewport(5);
        native.handle_panel_mouse(mouse(50, 5, MouseKind::ScrollDown));
        assert_eq!(native.ui.panel_scroll.offset(), 3);
    }

    #[test]
    fn custom_scrollbars_drag_in_standard_panel_picker_and_modal() {
        let mouse = |x: u16, y: u16, kind: MouseKind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };

        // Standard workspace panel scrollbar (Write also disables auto-follow).
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = DockLayout::single(Some(PanelRef::singleton(PanelKind::Write)));
        let mut buffer = canvat::Buffer::new(120, 36);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let geometry = native.ui.dock_geometry.clone().expect("dock geometry");
        let slot_rect = geometry.slots[0].rect;
        let body = Rect::new(
            slot_rect.x,
            slot_rect.y + 1,
            slot_rect.w,
            slot_rect.h.saturating_sub(1),
        );
        assert!(body.w > 4 && body.h > 6);
        let lane = Rect::new(body.right() - 1, body.y, 1, body.h);
        let key = PanelKey {
            kind: PanelKind::Write,
            id: 0,
        };
        native.ui.scroll_rects.insert(key, lane);
        native.ui.auto_follow.insert(key, true);
        {
            let scroll = native.ui.scrolls.entry(key).or_default();
            scroll.set_len(40);
            scroll.set_viewport(body.h.min(4));
            scroll.scroll_to(0);
        }
        assert!(!native.handle_scroll_drag_mouse(mouse(lane.x, lane.y + 1, MouseKind::Move)));
        assert!(
            native
                .ui
                .scrolls
                .get(&key)
                .is_some_and(|scroll| scroll.is_scrollbar_hovered())
        );
        assert!(!native.handle_scroll_drag_mouse(mouse(
            lane.x.saturating_sub(2),
            lane.y + 1,
            MouseKind::Move
        )));
        assert!(
            !native
                .ui
                .scrolls
                .get(&key)
                .is_some_and(|scroll| scroll.is_scrollbar_hovered())
        );
        assert!(native.handle_scroll_drag_mouse(mouse(
            lane.x,
            lane.y + lane.h / 2,
            MouseKind::Down(MouseButton::Left)
        )));
        assert!(
            native
                .ui
                .scrolls
                .get(&key)
                .is_some_and(|scroll| scroll.is_dragging())
        );
        assert_eq!(native.ui.auto_follow.get(&key), Some(&false));
        assert!(native.handle_scroll_drag_mouse(mouse(
            lane.x,
            lane.bottom() + 10,
            MouseKind::Drag(MouseButton::Left)
        )));
        let scroll = native.ui.scrolls.get(&key).unwrap();
        assert_eq!(scroll.offset(), scroll.max_offset());
        assert!(native.handle_scroll_drag_mouse(mouse(
            lane.x,
            lane.bottom() + 10,
            MouseKind::Up(MouseButton::Left)
        )));
        assert!(
            !native
                .ui
                .scrolls
                .get(&key)
                .is_some_and(|scroll| scroll.is_dragging())
        );

        // Picker list scrollbar.
        native.open_picker(PickTarget::Values(0));
        let list = Rect::new(10, 5, 20, 6);
        if let Some(picker) = native.ui.picker.as_mut() {
            picker.layout = Some(PickerLayout {
                rect: Rect::new(8, 3, 30, 14),
                close: Rect::new(32, 3, 5, 1),
                list,
                transfer: None,
            });
            picker.scroll.set_len(30);
            picker.scroll.set_viewport(list.h);
            picker.scroll.scroll_to(0);
        }
        native.handle_picker_mouse(mouse(list.right() - 1, list.y + 1, MouseKind::Move));
        assert!(
            native
                .ui
                .picker
                .as_ref()
                .is_some_and(|picker| picker.scroll.is_scrollbar_hovered())
        );
        native.handle_picker_mouse(mouse(list.x + 1, list.y + 1, MouseKind::Move));
        assert!(
            !native
                .ui
                .picker
                .as_ref()
                .is_some_and(|picker| picker.scroll.is_scrollbar_hovered())
        );
        native.handle_picker_mouse(mouse(
            list.right() - 1,
            list.y + list.h / 2,
            MouseKind::Down(MouseButton::Left),
        ));
        assert!(
            native
                .ui
                .picker
                .as_ref()
                .is_some_and(|picker| picker.scroll.is_dragging())
        );
        native.handle_picker_mouse(mouse(
            list.right() - 1,
            list.bottom() + 10,
            MouseKind::Drag(MouseButton::Left),
        ));
        let picker = native.ui.picker.as_ref().unwrap();
        assert_eq!(picker.scroll.offset(), picker.scroll.max_offset());
        native.handle_picker_mouse(mouse(
            list.right() - 1,
            list.bottom() + 10,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(
            !native
                .ui
                .picker
                .as_ref()
                .is_some_and(|picker| picker.scroll.is_dragging())
        );
        native.ui.picker = None;

        // Modal scrollbar (Replay setup sources).
        native.ui.modal = Some(Modal::ReplaySetup(Box::new(ReplayModal::new())));
        let modal_lane = Rect::new(16, 5, 1, 8);
        if let Some(Modal::ReplaySetup(state)) = native.ui.modal.as_mut() {
            state.sources_rect = Some(Rect::new(0, 5, 20, 8));
            state.sources_lane = Some(modal_lane);
            state.sources_scroll.set_len(30);
            state.sources_scroll.set_viewport(8);
            state.sources_scroll.scroll_to(0);
        }
        native.handle_replay_mouse(mouse(modal_lane.x, modal_lane.y + 1, MouseKind::Move));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if state.sources_scroll.is_scrollbar_hovered()
        ));
        native.handle_replay_mouse(mouse(
            modal_lane.x.saturating_sub(2),
            modal_lane.y + 1,
            MouseKind::Move,
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if !state.sources_scroll.is_scrollbar_hovered()
        ));
        native.handle_replay_mouse(mouse(
            modal_lane.x,
            modal_lane.y + modal_lane.h / 2,
            MouseKind::Down(MouseButton::Left),
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if state.sources_scroll.is_dragging()
        ));
        native.handle_replay_mouse(mouse(
            modal_lane.x,
            modal_lane.bottom() + 10,
            MouseKind::Drag(MouseButton::Left),
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state))
                if state.sources_scroll.offset() == state.sources_scroll.max_offset()
        ));
        native.handle_replay_mouse(mouse(
            modal_lane.x,
            modal_lane.bottom() + 10,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReplaySetup(state)) if !state.sources_scroll.is_dragging()
        ));
    }

    #[test]
    fn dock_geometry_tiles_the_workspace_and_scales_slot_weights() {
        let area = Rect::new(0, 0, 100, 30);
        let mut dock = DockLayout::blank();
        dock.columns[0].weight = 60;
        dock.columns[1].weight = 40;
        let a = dock.make_slot(Some(PanelRef::singleton(PanelKind::Trace)), 10);
        let b = dock.make_slot(Some(PanelRef::singleton(PanelKind::Graphic)), 20);
        let c = dock.make_slot(Some(PanelRef::singleton(PanelKind::Rate)), 1);
        let d = dock.make_slot(Some(PanelRef::singleton(PanelKind::Values)), 3);
        dock.columns[0].slots.extend([a, b]);
        dock.columns[1].slots.extend([c, d]);
        let geometry = compute_dock(&dock, area);
        assert_eq!(geometry.columns.len(), 2);
        assert_eq!(geometry.columns[0], Rect::new(0, 0, 60, 30));
        assert_eq!(geometry.columns[1], Rect::new(60, 0, 40, 30));
        assert_eq!(geometry.slots.len(), 4);
        assert_eq!(
            geometry.slots.iter().map(|slot| slot.rect.h).sum::<u16>(),
            58
        );
        assert_eq!(geometry.column_slots(0)[0].rect.h, 10);
        assert_eq!(geometry.column_slots(0)[1].rect.h, 19);
        assert_eq!(geometry.column_slots(1)[0].rect.h, 7);
        assert_eq!(geometry.column_slots(1)[1].rect.h, 22);
        for slot in &geometry.slots {
            let grip = geometry.grip_rect(slot.id).expect("slot grip");
            assert_eq!((grip.w, grip.h), (3, 1));
            assert_eq!((grip.x, grip.y), (slot.rect.right() - 3, slot.rect.y));
        }

        // Zero weights are legal: no minimum slot height is enforced.
        let mut zero = dock.clone();
        zero.columns[0].slots[0].weight = 0;
        zero.columns[0].slots[1].weight = 30;
        let geometry = compute_dock(&zero, area);
        assert_eq!(geometry.column_slots(0)[0].rect.h, 0);
        assert_eq!(geometry.column_slots(0)[1].rect.y, 1);
        assert_eq!(geometry.column_slots(0)[1].rect.h, 29);

        // Removing the second column leaves the first filling the full width.
        assert!(dock.remove_column(1));
        let geometry = compute_dock(&dock, area);
        assert_eq!(geometry.columns.len(), 1);
        assert_eq!(geometry.slots.len(), 2);
        assert!(geometry.slots.iter().all(|slot| slot.rect.w == 100));
    }

    #[test]
    fn collapsed_slots_reserve_one_row_and_preserve_weight() {
        let area = Rect::new(0, 0, 100, 30);
        let (mut dock, ids) = dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic], 10);
        dock.columns[0].slots[0].weight = 10;
        dock.columns[0].slots[1].weight = 20;
        dock.columns[0].slots[0].collapsed = true;
        let geometry = compute_dock(&dock, area);
        assert_eq!(geometry.column_slots(0)[0].rect.y, 1);
        assert_eq!(geometry.column_slots(0)[0].rect.h, 1);
        assert_eq!(geometry.column_slots(0)[1].rect.y, 2);
        assert_eq!(geometry.column_slots(0)[1].rect.h, 28);
        assert!(set_column_heights(&mut dock, 0, &[1, 29]));
        assert_eq!(dock.columns[0].slots[0].weight, 10);
        assert_eq!(dock.columns[0].slots[1].weight, 29);

        dock.columns[0].slots[1].collapsed = true;
        let geometry = compute_dock(&dock, area);
        assert_eq!(geometry.column_slots(0)[0].rect.h, 1);
        assert_eq!(geometry.column_slots(0)[1].rect.y, 2);
        assert_eq!(geometry.column_slots(0)[1].rect.h, 1);
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn slot_grip_double_click_maximizes_and_right_click_minimizes() {
        let area = Rect::new(0, 3, 120, 31);
        let (dock, ids) = dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic], 10);
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip = geometry.grip_rect(ids[0]).expect("first slot grip");
        let mut double_click = dock_mouse_event(grip.x, grip.y, MouseKind::Down(MouseButton::Left));
        double_click.clicks = 2;
        assert!(native.handle_dock_mouse_test(double_click));
        assert_eq!(native.ui.maximized_slot, Some(ids[0]));
        assert!(native.ui.dock_drag.is_none());

        let mut buffer = canvat::Buffer::new(120, 32);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let max_geometry = native.ui.dock_geometry.clone().expect("maximized geometry");
        let max_grip = max_geometry.grip_rect(ids[0]).expect("maximized grip");
        assert_eq!(buffer.cell(max_grip.x, max_grip.y).ch, ' ');
        assert_eq!(buffer.cell(max_grip.x + 1, max_grip.y).ch, '■');
        assert_eq!(buffer.cell(max_grip.x + 2, max_grip.y).ch, ' ');

        let mut restore_click =
            dock_mouse_event(max_grip.x, max_grip.y, MouseKind::Down(MouseButton::Left));
        restore_click.clicks = 2;
        assert!(native.handle_dock_mouse_test(restore_click));
        assert_eq!(native.ui.maximized_slot, None);

        let geometry = compute_dock(&native.ui.dock, native.ui.workspace);
        native.ui.dock_geometry = Some(geometry.clone());
        let grip = geometry.grip_rect(ids[1]).expect("second slot grip");
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Right),
        )));
        assert!(
            native
                .ui
                .dock
                .slot(ids[1])
                .is_some_and(|slot| slot.collapsed)
        );
        assert!(
            native.ui.menu.is_none(),
            "right click no longer opens a menu"
        );
        let collapsed = compute_dock(&native.ui.dock, native.ui.workspace);
        assert_eq!(collapsed.slot_rect(ids[1]).expect("collapsed rect").h, 1);

        native.ui.dock_geometry = Some(collapsed.clone());
        let grip = collapsed.grip_rect(ids[1]).expect("collapsed grip");
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Right),
        )));
        assert!(
            native
                .ui
                .dock
                .slot(ids[1])
                .is_some_and(|slot| !slot.collapsed)
        );
        let expanded = compute_dock(&native.ui.dock, native.ui.workspace);
        assert!(expanded.slot_rect(ids[1]).expect("expanded rect").h > 1);

        // Double-click maximizes again; right-click on the maximized grip
        // restores the dock and minimizes that slot.
        native.ui.dock_geometry = Some(expanded.clone());
        let grip = expanded.grip_rect(ids[0]).expect("first slot grip");
        let mut maximize = dock_mouse_event(grip.x, grip.y, MouseKind::Down(MouseButton::Left));
        maximize.clicks = 2;
        assert!(native.handle_dock_mouse_test(maximize));
        assert_eq!(native.ui.maximized_slot, Some(ids[0]));
        let max_geometry = compute_dock(&native.ui.dock, native.ui.workspace);
        native.ui.dock_geometry = Some(max_geometry.clone());
        let max_grip = max_geometry.grip_rect(ids[0]).expect("maximized grip");
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            max_grip.x,
            max_grip.y,
            MouseKind::Down(MouseButton::Right),
        )));
        assert_eq!(native.ui.maximized_slot, None);
        assert!(
            native
                .ui
                .dock
                .slot(ids[0])
                .is_some_and(|slot| slot.collapsed)
        );
    }

    #[test]
    fn slot_grip_middle_click_closes_slot() {
        let area = Rect::new(0, 3, 120, 30);
        let (dock, ids) = dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic], 10);
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip = geometry.grip_rect(ids[1]).expect("second slot grip");
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip.x + 1,
            grip.y,
            MouseKind::Down(MouseButton::Middle),
        )));
        assert_eq!(native.ui.dock.columns[0].slots.len(), 1);
        assert_eq!(native.ui.dock.columns[0].slots[0].id, ids[0]);
        assert!(native.ui.menu.is_none());

        let geometry = compute_dock(&native.ui.dock, native.ui.workspace);
        native.ui.dock_geometry = Some(geometry.clone());
        let grip = geometry.grip_rect(ids[0]).expect("last slot grip");
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Middle),
        )));
        assert_eq!(native.ui.dock.columns[0].slots.len(), 1);
        assert_eq!(native.ui.dock.columns[0].slots[0].panel, None);
        assert!(native.ui.dock_drag.is_none());
    }

    #[test]
    fn closed_last_slot_keeps_empty_and_empty_close_is_noop() {
        let mut dock = DockLayout::single(Some(PanelRef::singleton(PanelKind::Trace)));
        let id = dock.first_visible_slot().unwrap();
        assert!(dock.close_slot(id));
        assert_eq!(dock.columns[0].slots.len(), 1);
        assert_eq!(dock.columns[0].slots[0].panel, None);
        assert!(!dock.can_close_slot(id));
        assert!(!dock.close_slot(id));
        assert_eq!(dock.columns[0].slots.len(), 1);
        assert_eq!(dock.columns[0].slots[0].panel, None);
    }

    #[test]
    fn empty_slot_is_not_in_panel_chooser() {
        let mut dock = DockLayout::single(None);
        let id = dock.first_visible_slot().unwrap();
        let added = dock.add_slot(0).unwrap();
        assert_ne!(added, id);
        assert_eq!(dock.columns[0].slots.len(), 2);
        assert_eq!(dock.columns[0].slots[0].panel, None);
        assert_eq!(dock.columns[0].slots[1].panel, None);
    }

    fn dock_mouse_event(x: u16, y: u16, kind: MouseKind) -> MouseEvent {
        MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: u8::from(matches!(kind, MouseKind::Down(_))),
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        }
    }

    fn dock_with_single_column(panels: &[PanelKind], weight: u16) -> (DockLayout, Vec<SlotId>) {
        let mut dock = DockLayout::blank();
        dock.columns.truncate(1);
        let mut ids = Vec::new();
        for kind in panels {
            let slot = dock.make_slot(Some(PanelRef::singleton(*kind)), weight);
            ids.push(slot.id);
            dock.columns[0].slots.push(slot);
        }
        (dock, ids)
    }

    fn dock_with_two_columns(
        left: &[PanelKind],
        right: &[PanelKind],
        right_weights: Option<&[u16]>,
    ) -> (DockLayout, Vec<SlotId>, Vec<SlotId>) {
        let mut dock = DockLayout::blank();
        dock.columns[0].weight = 60;
        dock.columns[1].weight = 40;
        let mut left_ids = Vec::new();
        for kind in left {
            let slot = dock.make_slot(Some(PanelRef::singleton(*kind)), 30);
            left_ids.push(slot.id);
            dock.columns[0].slots.push(slot);
        }
        let mut right_ids = Vec::new();
        for (index, kind) in right.iter().enumerate() {
            let weight = right_weights
                .and_then(|weights| weights.get(index).copied())
                .unwrap_or(10);
            let slot = dock.make_slot(Some(PanelRef::singleton(*kind)), weight);
            right_ids.push(slot.id);
            dock.columns[1].slots.push(slot);
        }
        (dock, left_ids, right_ids)
    }

    fn dock_test_native(dock: DockLayout, area: Rect) -> NativeApp {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Standard;
        native.ui.workspace = area;
        native.ui.dock = dock;
        native.ui.dock_geometry = Some(compute_dock(&native.ui.dock, area));
        native
    }

    #[test]
    fn slot_grip_vertical_resize_changes_previous_slot_and_compensates_self() {
        let area = Rect::new(0, 3, 120, 31);
        let (dock, ids) =
            dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate], 10);
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        assert_eq!(geometry.column_slots(0)[0].rect.h, 10);
        assert_eq!(geometry.column_slots(0)[1].rect.h, 10);
        assert_eq!(geometry.column_slots(0)[2].rect.h, 10);

        let grip_b = geometry.grip_rect(ids[1]).unwrap();
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y,
            MouseKind::Down(MouseButton::Left)
        )));
        assert!(native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y + 5,
            MouseKind::Drag(MouseButton::Left)
        )));
        let resized = compute_dock(&native.ui.dock, area);
        assert_eq!(
            resized.column_slots(0)[0].rect.h,
            15,
            "A grows by drag delta"
        );
        assert_eq!(resized.column_slots(0)[1].rect.h, 5, "B compensates");
        assert_eq!(resized.column_slots(0)[2].rect.h, 10, "C is unchanged");
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y + 5,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(native.ui.dock_drag.is_none());

        // Dragging C's grip changes B's height and leaves A untouched.
        let mut native = dock_test_native(
            dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate], 10).0,
            area,
        );
        let ids = native.ui.dock.visible_slot_ids();
        let grip_c = geometry.grip_rect(ids[2]).unwrap();
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_c.x,
            grip_c.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_c.x,
            grip_c.y + 3,
            MouseKind::Drag(MouseButton::Left),
        ));
        let resized = compute_dock(&native.ui.dock, area);
        assert_eq!(resized.column_slots(0)[0].rect.h, 10, "A is unchanged");
        assert_eq!(resized.column_slots(0)[1].rect.h, 13, "B grows");
        assert_eq!(resized.column_slots(0)[2].rect.h, 7, "C compensates");

        // Extreme drag clamps at zero without panicking or losing total height.
        let grip_b = geometry.grip_rect(ids[1]).unwrap();
        let mut native = dock_test_native(
            dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate], 10).0,
            area,
        );
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            area.y + 2,
            MouseKind::Drag(MouseButton::Left),
        ));
        let resized = compute_dock(&native.ui.dock, area);
        assert_eq!(resized.column_slots(0)[0].rect.h, 1);
        assert_eq!(resized.column_slots(0)[1].rect.h, 19);
        assert_eq!(resized.column_slots(0)[2].rect.h, 10);
    }

    #[test]
    fn top_slot_grip_reorders_with_next_slot_and_restores_when_dragged_back() {
        let area = Rect::new(0, 3, 120, 30);
        let (dock, ids) =
            dock_with_single_column(&[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate], 10);
        let original_b = dock.columns[0].slots[1].clone();
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip_a = geometry.grip_rect(ids[0]).unwrap();
        let boundary_b = geometry.column_slots(0)[1].rect.y;
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_a.x,
            grip_a.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_a.x,
            boundary_b,
            MouseKind::Drag(MouseButton::Left),
        ));
        let order: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(order, vec![ids[1], ids[0], ids[2]]);

        // Drag back above B before release restores the original order and B.
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_a.x,
            grip_a.y + 1,
            MouseKind::Drag(MouseButton::Left),
        ));
        let restored: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(restored, ids);
        assert_eq!(native.ui.dock.columns[0].slots[1], original_b);

        // Crossing again and releasing keeps the swapped order.
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_a.x,
            boundary_b + 4,
            MouseKind::Drag(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_a.x,
            boundary_b + 4,
            MouseKind::Up(MouseButton::Left),
        ));
        let final_order: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(final_order, vec![ids[1], ids[0], ids[2]]);
    }

    #[test]
    fn lower_slot_dragged_onto_previous_header_moves_previous_slot_below() {
        let area = Rect::new(0, 3, 120, 30);
        let (dock, ids) = dock_with_single_column(
            &[PanelKind::Trace, PanelKind::Messages, PanelKind::Rate],
            10,
        );
        let original_a = dock.columns[0].slots[0].clone();
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip_b = geometry.grip_rect(ids[1]).unwrap();
        let a_top = geometry.column_slots(0)[0].rect.y;
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            a_top,
            MouseKind::Drag(MouseButton::Left),
        ));
        let order: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(order, vec![ids[1], ids[0], ids[2]]);
        assert_eq!(
            native.ui.dock.columns[0].slots[1], original_a,
            "Trace keeps its definition and moves below Messages"
        );

        // Dragging back to the original boundary restores the original order
        // and heights before release.
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            grip_b.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        let restored: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(restored, ids);
        let resized = compute_dock(&native.ui.dock, area);
        assert_eq!(resized.column_slots(0)[0].rect.h, 10);
        assert_eq!(resized.column_slots(0)[1].rect.h, 10);

        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            a_top,
            MouseKind::Drag(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_b.x,
            a_top,
            MouseKind::Up(MouseButton::Left),
        ));
        let final_order: Vec<SlotId> = native.ui.dock.columns[0]
            .slots
            .iter()
            .map(|slot| slot.id)
            .collect();
        assert_eq!(final_order, vec![ids[1], ids[0], ids[2]]);
    }

    #[test]
    fn cross_column_drag_splits_target_by_drop_y_and_moves_source_slot() {
        let area = Rect::new(0, 3, 120, 31);
        let right_x = 90;

        // Drop inside C -> [A, B, C, X], A/B heights unchanged.
        let (dock, left_ids, right_ids) = dock_with_two_columns(
            &[PanelKind::Values],
            &[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate],
            None,
        );
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip_x = geometry.grip_rect(left_ids[0]).unwrap();
        let c_rect = geometry.slot_rect(right_ids[2]).unwrap();
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_x.x,
            grip_x.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            right_x,
            c_rect.y + 5,
            MouseKind::Drag(MouseButton::Left),
        ));
        let order: Vec<Option<PanelKind>> = native.ui.dock.columns[1]
            .slots
            .iter()
            .map(|slot| slot.panel.map(|pref| pref.kind))
            .collect();
        assert_eq!(
            order,
            vec![
                Some(PanelKind::Trace),
                Some(PanelKind::Graphic),
                Some(PanelKind::Rate),
                Some(PanelKind::Values),
            ]
        );
        let moved_geometry = compute_dock(&native.ui.dock, area);
        let right_rects: Vec<Rect> = moved_geometry
            .column_slots(1)
            .into_iter()
            .map(|slot| slot.rect)
            .collect();
        assert_eq!(right_rects[0].h, 10);
        assert_eq!(right_rects[1].h, 10);
        assert_eq!(right_rects[2].h, 5);
        assert_eq!(right_rects[3].h, 5);
        assert_eq!(native.ui.dock.columns[0].slots.len(), 1);
        assert_eq!(native.ui.dock.columns[0].slots[0].panel, None);
        native.handle_dock_mouse_test(dock_mouse_event(
            right_x,
            c_rect.y + 5,
            MouseKind::Up(MouseButton::Left),
        ));

        // Drop on A's top boundary/grip -> [X, A, B, C].
        let (dock, left_ids, right_ids) = dock_with_two_columns(
            &[PanelKind::Values],
            &[PanelKind::Trace, PanelKind::Graphic, PanelKind::Rate],
            None,
        );
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip_x = geometry.grip_rect(left_ids[0]).unwrap();
        let a_rect = geometry.slot_rect(right_ids[0]).unwrap();
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_x.x,
            grip_x.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            right_x,
            a_rect.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        let order: Vec<Option<PanelKind>> = native.ui.dock.columns[1]
            .slots
            .iter()
            .map(|slot| slot.panel.map(|pref| pref.kind))
            .collect();
        assert_eq!(
            order,
            vec![
                Some(PanelKind::Values),
                Some(PanelKind::Trace),
                Some(PanelKind::Graphic),
                Some(PanelKind::Rate),
            ]
        );
        assert_eq!(native.ui.dock.columns[0].slots[0].panel, None);
    }

    #[test]
    fn cross_column_drop_on_zero_height_target_is_rejected_without_panic() {
        let area = Rect::new(0, 3, 120, 30);
        let (dock, left_ids, right_ids) = dock_with_two_columns(
            &[PanelKind::Values],
            &[PanelKind::Trace, PanelKind::Graphic],
            Some(&[0, 30]),
        );
        let start = dock.clone();
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        assert_eq!(geometry.slot_rect(right_ids[0]).unwrap().h, 0);
        let grip_x = geometry.grip_rect(left_ids[0]).unwrap();
        native.handle_dock_mouse_test(dock_mouse_event(
            grip_x.x,
            grip_x.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            90,
            area.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            90,
            area.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert_eq!(native.ui.dock, start);
    }

    #[test]
    fn empty_slot_header_chooser_excludes_empty_and_picks_real_panel() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = DockLayout::single(None);
        let slot = native.ui.dock.first_visible_slot().unwrap();
        let anchor = Rect::new(0, 3, 1, 1);
        let trigger = Rect::new(0, 3, 20, 1);
        native.open_slot_menu_size(120, 40, slot, anchor, trigger, None);
        let menu = native.ui.menu.as_ref().expect("empty chooser opens");
        assert!(!menu.dropdown.items().is_empty());
        assert!(
            menu.actions.iter().all(
                |action| action.is_none() || matches!(action, Some(MenuAction::SlotSet { .. }))
            ),
            "chooser lists only group headings and real panels"
        );
        let headings: Vec<&str> = menu
            .dropdown
            .items()
            .iter()
            .filter(|item| item.is_section())
            .filter_map(|item| item.label())
            .collect();
        assert_eq!(
            headings,
            ["报文与总线", "信号与数值", "日志与录制", "工具", "面板页"],
            "slot chooser groups panels under section headings"
        );
        assert!(
            menu.dropdown
                .items()
                .iter()
                .all(|item| item.label().is_some_and(|label| !label.contains("空")))
        );
        assert!(
            menu.dropdown
                .items()
                .iter()
                .any(|item| item.label().is_some_and(|label| label.contains("标定"))),
            "Calibration is a user-selected singleton panel"
        );
        let action = menu
            .actions
            .iter()
            .find_map(|action| action.clone())
            .expect("panel choice");
        native.ui.close_menu();
        match action {
            MenuAction::SlotSet { slot, panel } => native.ui.dock.set_panel(slot, panel),
            other => panic!("unexpected action: {other:?}"),
        }
        assert!(native.ui.dock.visible_panel(0).is_some());
    }

    #[test]
    fn slot_menu_groups_cover_every_panel_kind_with_nonempty_sections() {
        let mut seen = Vec::new();
        for (heading, kinds) in PanelKind::SLOT_GROUPS {
            assert!(!heading.is_empty());
            for kind in kinds {
                assert!(
                    !seen.contains(kind),
                    "{} appears in more than one slot menu group",
                    kind.key()
                );
                seen.push(*kind);
            }
        }
        for kind in PanelKind::ALL {
            assert!(
                seen.contains(&kind),
                "{} is missing from slot menu groups",
                kind.key()
            );
        }
        assert_eq!(seen.len(), PanelKind::ALL.len());
    }

    #[test]
    fn column_header_grip_resizes_reorders_and_commands_add_remove() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let mut buffer = canvat::Buffer::new(120, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let geometry = native.ui.dock_geometry.clone().expect("dock geometry");
        let grip = geometry.column_grip_rect(0).expect("column width grip");
        let before = compute_dock(&native.ui.dock, Rect::new(0, 0, 120, 30)).columns[0].w;
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x.saturating_sub(10),
            grip.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let active_geometry = native.ui.dock_geometry.clone().expect("active geometry");
        let active_grip = active_geometry
            .column_grip_rect(0)
            .expect("active column grip");
        let palette = super::super::theme::palette();
        assert_eq!(buffer.cell(active_grip.x, active_grip.y).ch, ' ');
        assert_eq!(buffer.cell(active_grip.x + 1, active_grip.y).ch, '■');
        assert_eq!(buffer.cell(active_grip.x + 2, active_grip.y).ch, ' ');
        let active_bg = buffer.cell(active_grip.x, active_grip.y).style.bg;
        assert_ne!(
            active_bg, palette.panel_alt,
            "grip strip uses a slightly different backing background"
        );
        for offset in 1..super::DOCK_GRIP_WIDTH {
            assert_eq!(
                buffer.cell(active_grip.x + offset, active_grip.y).style.bg,
                active_bg,
                "all three grip cells share the backing background"
            );
        }
        let center = buffer.cell(active_grip.x + 1, active_grip.y);
        assert_eq!(
            center.style.fg,
            canvat::ResizeGripState::Dragging.fg_on(active_bg),
            "dragging uses canvat's default grip color"
        );
        assert!(
            center.style.mods.contains(canvat::Mods::BOLD),
            "dragging uses canvat's default bold grip"
        );
        let resized = compute_dock(&native.ui.dock, Rect::new(0, 0, 120, 30)).columns[0].w;
        assert_eq!(resized, before - 10);
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x.saturating_sub(10),
            grip.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(native.ui.dock_drag.is_none());

        let column_slots = native.ui.dock.columns[0].slots.len();
        native.execute_column_action(ColumnAction::AddSlot(0));
        assert_eq!(native.ui.dock.columns[0].slots.len(), column_slots + 1);
        assert_eq!(
            native.ui.dock.columns[0]
                .slots
                .last()
                .map(|slot| slot.panel),
            Some(None)
        );
        native.execute_column_action(ColumnAction::AddAfter(1));
        assert_eq!(native.ui.dock.columns.len(), 3);
        native.execute_column_action(ColumnAction::Equalize);
        assert!(
            native
                .ui
                .dock
                .columns
                .iter()
                .all(|column| column.weight == super::DEFAULT_COLUMN_WEIGHT)
        );
        native.execute_column_action(ColumnAction::Close(2));
        assert_eq!(native.ui.dock.columns.len(), 2);
        let _ = buffer.vectors();
    }

    #[test]
    fn column_grip_resizes_last_balances_reorders_and_guards_add() {
        let area = Rect::new(0, 3, 120, 30);
        let (dock, _, _) = dock_with_two_columns(&[PanelKind::Trace], &[PanelKind::Graphic], None);
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let last_grip = geometry.column_grip_rect(1).expect("last column grip");
        let before = geometry.columns[0].w;
        native.handle_dock_mouse_test(dock_mouse_event(
            last_grip.x,
            last_grip.y,
            MouseKind::Down(MouseButton::Left),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            last_grip.x.saturating_sub(10),
            last_grip.y,
            MouseKind::Drag(MouseButton::Left),
        ));
        let resized = compute_dock(&native.ui.dock, area);
        assert!(
            resized.columns[0].w > before,
            "dragging last grip left grows previous"
        );
        assert_eq!(resized.columns[0].w + resized.columns[1].w, area.w);
        native.handle_dock_mouse_test(dock_mouse_event(
            last_grip.x.saturating_sub(10),
            last_grip.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(native.ui.dock_drag.is_none());

        let mut dock = DockLayout::single(Some(PanelRef::singleton(PanelKind::Trace)));
        let inserted = dock.add_column_after(0);
        assert_eq!(inserted, 1);
        dock.columns[inserted].slots[0].panel = Some(PanelRef::singleton(PanelKind::Graphic));
        let last = dock.add_column_after(inserted);
        assert_eq!(last, 2);
        dock.columns[last].slots[0].panel = Some(PanelRef::singleton(PanelKind::Rate));
        let kinds = |dock: &DockLayout| -> Vec<Option<PanelKind>> {
            dock.columns
                .iter()
                .map(|column| column.slots[0].panel.map(|pref| pref.kind))
                .collect()
        };
        let original = kinds(&dock);
        assert_eq!(
            original,
            vec![
                Some(PanelKind::Trace),
                Some(PanelKind::Graphic),
                Some(PanelKind::Rate)
            ]
        );
        let mut native = dock_test_native(dock, area);
        let geometry = compute_dock(&native.ui.dock, area);
        let grip = geometry.column_grip_rect(0).expect("first column grip");
        let target_x = geometry.columns[2].x.saturating_add(5);
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Right),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            target_x,
            grip.y,
            MouseKind::Drag(MouseButton::Right),
        ));
        assert_eq!(
            kinds(&native.ui.dock),
            vec![
                Some(PanelKind::Graphic),
                Some(PanelKind::Rate),
                Some(PanelKind::Trace)
            ]
        );
        native.handle_dock_mouse_test(dock_mouse_event(
            target_x,
            grip.y,
            MouseKind::Up(MouseButton::Right),
        ));
        assert!(native.ui.dock_drag.is_none());
        let order_after_reorder = kinds(&native.ui.dock);
        let geometry = compute_dock(&native.ui.dock, area);
        native.ui.dock_geometry = Some(geometry.clone());
        let grip = geometry.column_grip_rect(0).expect("cancel grip");
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Right),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            geometry.columns[2].x.saturating_add(5),
            grip.y,
            MouseKind::Drag(MouseButton::Right),
        ));
        assert_ne!(kinds(&native.ui.dock), order_after_reorder);
        assert!(native.cancel_dock_drag());
        assert_eq!(kinds(&native.ui.dock), order_after_reorder);
        assert!(native.ui.dock_drag.is_none());

        native.ui.dock.columns[0].weight = 400;
        native.ui.dock.columns[1].weight = 1000;
        native.ui.dock.columns[2].weight = 1600;
        let geometry = compute_dock(&native.ui.dock, area);
        native.ui.dock_geometry = Some(geometry.clone());
        let grip = geometry.column_grip_rect(1).expect("balance grip");
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Right),
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Down(MouseButton::Left),
        ));
        assert!(matches!(
            native.ui.dock_drag,
            Some(DockDrag::ColumnBalance { .. })
        ));
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Up(MouseButton::Right),
        ));
        assert!(native.ui.dock_drag.is_some());
        native.handle_dock_mouse_test(dock_mouse_event(
            grip.x,
            grip.y,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(native.ui.dock_drag.is_none());
        assert!(
            native
                .ui
                .dock
                .columns
                .iter()
                .all(|column| column.weight == super::DEFAULT_COLUMN_WEIGHT)
        );

        let mut narrow = dock_test_native(
            DockLayout::single(Some(PanelRef::singleton(PanelKind::Trace))),
            Rect::new(0, 3, 30, 30),
        );
        narrow.execute_column_action(ColumnAction::AddAfter(0));
        assert_eq!(narrow.ui.dock.columns.len(), 1);
        assert!(narrow.session.status.contains("宽度不足"));
    }

    #[test]
    fn graphic_panel_actions_add_cursor_fit_and_toggle_live() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native
            .session
            .set_node_role(0, "EngineECU", crate::channel::NodeRole::Simulated);
        native.session.send(crate::bus::BusCommand::SetEntryActive {
            ch: 0,
            id: 0x100,
            on: true,
        });
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        let window_id = native.session.graphics[0].id;
        native.panel_action(graphic_key, PanelAction::GraphicAddCursor);
        assert_eq!(
            native
                .ui
                .chart_views
                .get(&window_id)
                .map(|view| view.cursors.len()),
            Some(1)
        );
        native.panel_action(graphic_key, PanelAction::GraphicFit);
        assert!(native.session.graphics[0].time_window_s >= 1.0);
        assert!(
            native
                .ui
                .chart_views
                .get(&window_id)
                .is_some_and(|view| view.end_s.is_none()),
            "fit returns to the live edge"
        );
        native.panel_action(graphic_key, PanelAction::GraphicToggleLive);
        assert!(
            native
                .ui
                .chart_views
                .get(&window_id)
                .is_some_and(|view| view.end_s.is_some()),
            "Hold freezes the current edge"
        );
        native.panel_action(graphic_key, PanelAction::GraphicToggleLive);
        assert!(
            native
                .ui
                .chart_views
                .get(&window_id)
                .is_some_and(|view| view.end_s.is_none()),
            "Live follows again"
        );
        native.panel_action(graphic_key, PanelAction::GraphicSetStack(true));
        assert!(native.session.graphics[0].stacked);
    }

    #[test]
    fn graphic_png_export_writes_an_image() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Graphic)));
        let path =
            std::env::temp_dir().join(format!("roxy_can_chart_export_{}.png", std::process::id()));
        let graphic_key = PanelKey {
            kind: PanelKind::Graphic,
            id: native.session.graphics[0].id,
        };
        native
            .write_chart_png(&path, 120, 34, graphic_key)
            .expect("chart PNG writes");
        let bytes = std::fs::read(&path).expect("PNG file");
        assert!(bytes.len() > 1_000, "PNG has real content: {}", bytes.len());
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reference_offset_modal_validates_and_applies_the_offset() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.session.reference = Some(crate::reference::ReferenceRun {
            name: "reference.asc".to_string(),
            offset_s: 0.0,
            signals: Vec::new(),
        });
        native.open_reference_offset_modal();
        if let Some(Modal::ReferenceOffset { input, .. }) = native.ui.modal.as_mut() {
            input.set_text("not-a-number");
        }
        assert!(!native.apply_reference_offset());
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::ReferenceOffset { error, .. }) if error.contains("有限")
        ));
        if let Some(Modal::ReferenceOffset { input, .. }) = native.ui.modal.as_mut() {
            input.set_text("0.25");
        }
        assert!(native.apply_reference_offset());
        assert!(native.ui.modal.is_none());
        assert_eq!(
            native.session.reference.as_ref().map(|run| run.offset_s),
            Some(0.25)
        );
        assert!(native.session.status.contains("+0.250"));
    }

    #[test]
    fn filter_modal_applies_saves_and_round_trips_through_workspace() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let trace_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Trace),
        );
        native.open_filter_modal(trace_key);
        native.execute_filter_action(FilterAction::AddRule(Vec::new()));
        native.execute_filter_action(FilterAction::EditValue(vec![0]));
        if let Some(Modal::Filter(modal)) = native.ui.modal.as_mut() {
            modal
                .value_input
                .as_mut()
                .expect("value input")
                .1
                .set_text("0x100");
            modal.value_input_changed();
        }
        native.execute_filter_action(FilterAction::Apply);
        let applied = native
            .ui
            .panel_filters
            .get(&trace_key)
            .expect("filter applied");
        assert_eq!(applied.rule_count(), 1);
        assert!(native.ui.modal.is_none());

        native.open_filter_modal(trace_key);
        native.execute_filter_action(FilterAction::FocusSaveName);
        if let Some(Modal::Filter(modal)) = native.ui.modal.as_mut() {
            modal.save_name.set_text("Only 100");
        }
        native.execute_filter_action(FilterAction::Save);
        assert_eq!(native.ui.filter_library.len(), 1);
        assert_eq!(native.ui.filter_library[0].name, "Only 100");
        assert_eq!(
            native.ui.filter_library[0].scope,
            super::super::filter::FilterScope::Trace
        );
        native.execute_filter_action(FilterAction::Close);

        native.session.project_workspace = None;
        save_filter_state(&mut native.session, &native.ui);
        let mut restored = Ui::new();
        load_filter_state(&native.session, &mut restored);
        assert_eq!(restored.filter_library.len(), 1);
        assert_eq!(restored.filter_library[0].name, "Only 100");
        assert_eq!(
            restored
                .panel_filters
                .get(&trace_key)
                .map(FilterGroup::rule_count),
            Some(1)
        );
    }

    #[test]
    fn chart_range_keys_follow_quick_search_and_advanced_filters() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = model::build_catalog(&native.session);
        let signals: Vec<_> = catalog.channels[0].messages[0]
            .signals
            .iter()
            .take(2)
            .map(|signal| signal.key.clone())
            .collect();
        assert_eq!(signals.len(), 2, "sample message has two signals");
        for key in &signals {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                key.clone(),
                true,
            );
        }
        let graphic_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Graphic),
        );
        assert_eq!(native.filtered_chart_keys(graphic_key).len(), 2);
        let first_name = signals[0].name().to_string();
        native.ui.queries.insert(graphic_key, first_name.clone());
        assert_eq!(native.filtered_chart_keys(graphic_key).len(), 1);
        native.ui.queries.remove(&graphic_key);
        let mut filter = FilterGroup::new();
        let second_name = signals[1].name().to_string();
        filter
            .children
            .push(super::super::filter::FilterNode::Rule {
                field: "signal".to_string(),
                op: super::super::filter::FilterOp::Contains,
                value: second_name,
            });
        native.ui.panel_filters.insert(graphic_key, filter);
        let keys = native.filtered_chart_keys(graphic_key);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0], signals[1]);
    }

    #[test]
    fn recent_projects_load_dedup_cap_and_build_menu_items() {
        let dir =
            std::env::temp_dir().join(format!("roxy_recent_projects_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("recent-projects.json");
        let projects: Vec<String> = (0..10)
            .map(|index| format!(r"C:\projects\p{index}.rxproj"))
            .collect();
        save_recent_projects(&file, &projects);
        let loaded = load_recent_projects(&file);
        assert_eq!(loaded.len(), 8, "menu list is capped");
        assert_eq!(loaded[0], projects[0]);
        save_recent_projects(
            &file,
            &[
                "a".to_string(),
                "a".to_string(),
                "  ".to_string(),
                "b".to_string(),
            ],
        );
        assert_eq!(load_recent_projects(&file), vec!["a", "b"]);

        let mut native = NativeApp::new();
        native.session.recent_projects = vec![projects[0].clone(), projects[1].clone()];
        let (items, actions) = native.build_top_menu(0);
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, Some(MenuAction::OpenRecentProject(path)) if path == &projects[0]))
        );
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, Some(MenuAction::ClearRecentProjects)))
        );
        assert!(items.iter().any(|item| item.label() == Some("最近工程")));
        let (label, hint) =
            recent_project_menu_text(r"C:\a\very\long\folder\path\that\keeps\going\demo.rxproj");
        assert_eq!(label, "demo.rxproj");
        assert!(hint.chars().count() <= 36);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_project_updates_the_recent_projects_file() {
        let dir =
            std::env::temp_dir().join(format!("roxy_recent_open_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let store = dir.join("recent-projects.json");
        let mut native = NativeApp::new();
        native.recent_store = Some(store.clone());
        native.open_project_path(&project);
        let expected = project.to_string_lossy().to_string();
        let loaded = load_recent_projects(&store);
        assert_eq!(loaded.first(), Some(&expected));
        native.open_project_path(&project);
        let loaded = load_recent_projects(&store);
        assert_eq!(
            loaded.iter().filter(|entry| *entry == &expected).count(),
            1,
            "reopening moves the project to the front without duplication"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn graphic_view_and_cursors_round_trip_through_project_workspace() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            id,
            ChartView {
                end_s: Some(4.5),
                cursors: vec![
                    ChartCursor {
                        id: 1,
                        t_us: 1_000_000,
                    },
                    ChartCursor {
                        id: 2,
                        t_us: 2_500_000,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: HashMap::new(),
                lane_scroll: 2,
            },
        );
        native.session.project_workspace = None;
        save_graphic_state(&mut native.session, &native.ui);
        assert!(
            native
                .session
                .project_workspace
                .as_ref()
                .and_then(|workspace| workspace.get(GRAPHIC_STATE_KEY))
                .is_some()
        );
        let mut restored = Ui::new();
        load_graphic_state(&native.session, &mut restored);
        let view = restored.chart_views.get(&id).expect("chart state restored");
        assert_eq!(view.end_s, Some(4.5));
        assert_eq!(view.cursors.len(), 2);
        assert_eq!(view.cursors[1].t_us, 2_500_000);
        assert_eq!(view.active_cursor, Some(2));
        assert_eq!(view.next_cursor, 3);
        assert_eq!(view.lane_scroll, 2);
    }

    #[test]
    fn graphic_lane_scroll_tracks_chart_view_and_clamps() {
        let mut native = NativeApp::new();
        native.ui.chart_areas.insert(
            PanelKey {
                kind: PanelKind::Graphic,
                id: 7,
            },
            ChartArea {
                plot: Rect::new(0, 0, 10, 4),
                body: Rect::new(0, 0, 20, 5),
                from_us: 0,
                to_us: 1,
                window_id: 7,
                max_lane_scroll: 2,
            },
        );
        native.scroll_chart_lanes(7, 1);
        assert_eq!(native.ui.chart_views.get(&7).unwrap().lane_scroll, 1);
        native.scroll_chart_lanes(7, 1);
        assert_eq!(native.ui.chart_views.get(&7).unwrap().lane_scroll, 2);
        native.scroll_chart_lanes(7, 1);
        assert_eq!(native.ui.chart_views.get(&7).unwrap().lane_scroll, 2);
        native.scroll_chart_lanes(7, -1);
        assert_eq!(native.ui.chart_views.get(&7).unwrap().lane_scroll, 1);
        native.scroll_chart_lanes(7, -5);
        assert_eq!(native.ui.chart_views.get(&7).unwrap().lane_scroll, 0);
    }

    #[test]
    fn graphic_hover_only_shows_resize_on_cursor_lines() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            ChartView {
                cursors: vec![ChartCursor { id: 1, t_us: 0 }],
                next_cursor: 2,
                active_cursor: Some(1),
                ..Default::default()
            },
        );
        let chart = ChartArea {
            plot: Rect::new(4, 1, 10, 4),
            body: Rect::new(0, 1, 20, 5),
            from_us: 0,
            to_us: 1_000_000,
            window_id,
            max_lane_scroll: 0,
        };
        let mouse = |x: u16, y: u16| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Move,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        assert_eq!(
            native.chart_hover_cursor(&chart, mouse(1, 2)),
            None,
            "legend hover keeps the default arrow"
        );
        assert_eq!(
            native.chart_hover_cursor(&chart, mouse(6, 2)),
            None,
            "plot hover does not show a hand cursor away from cursors"
        );
        assert_eq!(
            native.chart_hover_cursor(&chart, mouse(4, 2)),
            Some(PointerShape::ResizeHorizontal),
            "cursor line keeps the horizontal resize cursor"
        );
    }

    #[test]
    fn text_inputs_support_clipboard_shortcuts_and_search_sync() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = PanelKey {
            kind: PanelKind::Trace,
            id: 1,
        };
        native.ui.active_input = Some((key, TextInputState::with_text("EngineSpeed")));
        native.ui.queries.insert(key, "EngineSpeed".to_string());
        let ctrl = |ch: char| KeyEvent {
            key: Key::Char(ch),
            ctrl: true,
            alt: false,
            shift: false,
        };
        if let Some((_, input)) = native.ui.active_input.as_mut() {
            input.select_range(0, 6);
        }
        let copied = native
            .active_text_clipboard_action(ctrl('c'))
            .expect("Ctrl+C is handled by the focused text input");
        assert!(matches!(copied, TextClipboardAction::Copy(Some(ref text)) if text == "Engine"));
        let cut = native
            .active_text_clipboard_action(ctrl('x'))
            .expect("Ctrl+X is handled by the focused text input");
        assert!(matches!(cut, TextClipboardAction::Cut(Some(ref text)) if text == "Engine"));
        native.sync_active_text_edited();
        assert_eq!(
            native.ui.queries.get(&key).map(String::as_str),
            Some("Speed"),
            "cutting a search query refreshes the live filter immediately"
        );
        assert_eq!(
            native
                .ui
                .active_input
                .as_ref()
                .map(|(_, input)| input.text()),
            Some("Speed")
        );
        assert!(matches!(
            native.active_text_clipboard_action(ctrl('a')),
            Some(TextClipboardAction::SelectAll)
        ));
        assert_eq!(
            native
                .ui
                .active_input
                .as_ref()
                .and_then(|(_, input)| input.selected_text()),
            Some("Speed")
        );
    }

    #[test]
    fn text_input_mouse_selection_routes_clicks_drags_and_double_clicks() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let rect = Rect::new(5, 3, 20, 1);
        let mut input = TextInputState::with_text("hello world");
        {
            let mut buffer = canvat::Buffer::new(40, 10);
            let mut view = buffer.view();
            let _ = input.render(&mut view, rect, 0, &canvat::TextInputOptions::default());
        }
        assert_eq!(input.last_rect(), Some(rect));
        let key = PanelKey {
            kind: PanelKind::Trace,
            id: 1,
        };
        native.ui.active_input = Some((key, input));
        let mouse = |x: u16, y: u16, kind: MouseKind, clicks: u8| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        fn current(native: &NativeApp) -> &TextInputState {
            &native.ui.active_input.as_ref().unwrap().1
        }

        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 2,
                rect.y,
                MouseKind::Down(MouseButton::Left),
                1
            )),
            Some(true),
            "left click inside the active field is consumed with an I-beam"
        );
        assert_eq!(current(&native).cursor(), 2);
        assert!(current(&native).selection().is_none());
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 2,
                rect.y,
                MouseKind::Up(MouseButton::Left),
                0
            )),
            Some(true)
        );
        assert!(!current(&native).is_mouse_dragging());

        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 7,
                rect.y,
                MouseKind::Down(MouseButton::Left),
                2
            )),
            Some(true)
        );
        assert_eq!(current(&native).selected_text(), Some("world"));
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 7,
                rect.y,
                MouseKind::Up(MouseButton::Left),
                0
            )),
            Some(true)
        );
        assert_eq!(current(&native).selected_text(), Some("world"));

        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 1,
                rect.y,
                MouseKind::Down(MouseButton::Left),
                1
            )),
            Some(true)
        );
        assert_eq!(current(&native).cursor(), 1);
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.x + 8,
                rect.y,
                MouseKind::Drag(MouseButton::Left),
                0
            )),
            Some(true)
        );
        assert_eq!(current(&native).selection(), Some((1, 8)));
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.right() + 10,
                rect.y,
                MouseKind::Move,
                0
            )),
            Some(true),
            "dragging keeps receiving movement outside the field"
        );
        assert_eq!(
            current(&native).selection(),
            Some((1, 11)),
            "dragging past the right edge clamps to the line end"
        );
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                rect.right() + 10,
                rect.y,
                MouseKind::Up(MouseButton::Left),
                0
            )),
            Some(false),
            "releasing outside resets the pointer to an arrow"
        );
        assert!(!current(&native).is_mouse_dragging());
        assert_eq!(current(&native).selection(), Some((1, 11)));
        assert_eq!(
            native.route_active_text_input_mouse(mouse(rect.x + 3, rect.y, MouseKind::Move, 0)),
            Some(true)
        );
        assert_eq!(
            current(&native).selection(),
            Some((1, 11)),
            "hovering after a drag does not alter the selection"
        );
    }

    #[test]
    fn panel_and_filter_text_fields_position_the_caret_on_click() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        native.execute_panel_action(PanelShellAction::StartInput(PanelInput::Label));
        if let Some((_, input)) = native.ui.panel_input.as_mut() {
            input.set_text("Engine");
        }
        assert!(native.commit_panel_input());
        let mut buffer = canvat::Buffer::new(140, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let field_rect = native
            .ui
            .hits
            .iter()
            .rev()
            .find_map(|(rect, hit)| {
                matches!(
                    hit,
                    Hit::Panel(PanelShellAction::StartInput(PanelInput::Label))
                )
                .then_some(*rect)
            })
            .expect("panel inspector label field is rendered");
        let mouse = |x: u16, y: u16, kind: MouseKind, clicks: u8| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.ui.pending_text_click = Some(mouse(
            field_rect.x + 2,
            field_rect.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        native.ui.last_hit_rect = Some(field_rect);
        native.execute_panel_action(PanelShellAction::StartInput(PanelInput::Label));
        let input = &native
            .ui
            .panel_input
            .as_ref()
            .expect("panel field started editing")
            .1;
        assert_eq!(
            input.cursor(),
            1,
            "starting a panel field from a click places the caret at the click column"
        );
        assert_eq!(input.text(), "Engine");
        let mut buffer = canvat::Buffer::new(140, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        assert_eq!(
            buffer.cell(field_rect.x + 2, field_rect.y).ch,
            'n',
            "block cursor keeps the character under it visible while blinking on"
        );
        native.ui.ticks = 5;
        let mut buffer = canvat::Buffer::new(140, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        assert_eq!(
            buffer.cell(field_rect.x + 2, field_rect.y).ch,
            'n',
            "character stays visible when the cursor blinks off"
        );
        assert_eq!(
            native.route_active_text_input_mouse(mouse(
                field_rect.x + 2,
                field_rect.y,
                MouseKind::Down(MouseButton::Left),
                2
            )),
            Some(true)
        );
        assert_eq!(
            native
                .ui
                .panel_input
                .as_ref()
                .and_then(|(_, input)| input.selected_text()),
            Some("Engine"),
            "double-clicking an active panel field selects its word"
        );

        let trace_key = panel_key(
            &native.session,
            first_ref(&native.session, PanelKind::Trace),
        );
        native.ui.shell_mode = ShellMode::Standard;
        native.open_filter_modal(trace_key);
        if let Some(Modal::Filter(modal)) = native.ui.modal.as_mut() {
            modal.save_name.set_text("Engine filter");
        }
        let mut buffer = canvat::Buffer::new(140, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let name_rect = native
            .ui
            .hits
            .iter()
            .rev()
            .find_map(|(rect, hit)| {
                matches!(hit, Hit::Filter(FilterAction::FocusSaveName)).then_some(*rect)
            })
            .expect("filter name field is rendered");
        native.ui.pending_text_click = Some(mouse(
            name_rect.x + 3,
            name_rect.y,
            MouseKind::Down(MouseButton::Left),
            1,
        ));
        native.ui.last_hit_rect = Some(name_rect);
        native.execute_filter_action(FilterAction::FocusSaveName);
        match native.ui.modal.as_ref().expect("filter modal stays open") {
            Modal::Filter(modal) => {
                assert!(modal.save_name_active);
                assert_eq!(
                    modal.save_name.cursor(),
                    2,
                    "clicking the persistent filter name input positions its caret"
                );
            }
            _ => panic!("filter modal expected"),
        }
    }

    #[test]
    fn graphic_zoom_uses_exact_log_window_instead_of_sampled_history() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_exact_graphic_{}.asc",
            std::process::id()
        ));
        {
            let mut writer = crate::log::AscWriter::new(&path.to_string_lossy()).unwrap();
            for i in 0..1000u32 {
                let mut frame = CanFrame {
                    t_us: u64::from(i) * 1_000,
                    channel: 0,
                    id: 0x200,
                    extended: false,
                    len: 8,
                    data: [0; MAX_CAN_FD_LEN],
                    dir: Direction::Rx,
                    flags: FrameFlags::NONE,
                };
                frame.data[..2].copy_from_slice(&(i as u16).to_le_bytes());
                writer.write(&frame).unwrap();
            }
            writer.finish().unwrap();
        }
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = crate::observe::SigKey::Can {
            cluster: native.session.can_cluster_ids[0],
            id: 0x200,
            ext: false,
            name: "VehicleSpeed".to_string(),
        };
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Graphic)));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].time_window_s = 0.1;
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            ChartView {
                end_s: Some(0.5),
                cursors: vec![
                    ChartCursor {
                        id: 1,
                        t_us: 420_000,
                    },
                    ChartCursor {
                        id: 2,
                        t_us: 470_000,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: HashMap::new(),
                lane_scroll: 0,
            },
        );
        native.open_recording_path(&path, false);
        let mut status = super::super::exact::ExactPanelStatus::Loading;
        let mut output = String::new();
        for _ in 0..300 {
            let mut buffer = canvat::Buffer::new(160, 36);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            status = native.ui.exact.panel_status(window_id);
            output.clear();
            for y in 0..36u16 {
                for x in 0..160u16 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        output.push(ch);
                    }
                }
                output.push('\n');
            }
            if status == super::super::exact::ExactPanelStatus::Exact {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            status,
            super::super::exact::ExactPanelStatus::Exact,
            "exact window resolved: {output}"
        );
        // The search-row state is drawn before the panel body; render one
        // more frame once the exact window is active to show its final row.
        let mut buffer = canvat::Buffer::new(160, 36);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        output.clear();
        for y in 0..36u16 {
            for x in 0..160u16 {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    output.push(ch);
                }
            }
            output.push('\n');
        }
        assert!(
            !output.contains("EXACT") && !output.contains("loading"),
            "completed exact data needs no badge or loading text: {output}"
        );
        assert!(
            output.contains("平均 4.45") && output.contains("51 点"),
            "A/B analysis uses every exact 1 ms sample, not sampled history: {output}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fast_replay_tick_is_time_sliced_and_requests_the_next_frame() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const FRAMES: u64 = 40_000;
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_fast_drain_{}.asc",
            std::process::id()
        ));
        let mut writer = crate::log::AscWriter::new(&path.to_string_lossy()).expect("asc writer");
        for i in 0..FRAMES {
            let frame = CanFrame {
                t_us: i * 100,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 2,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            };
            writer.write(&frame).expect("write frame");
        }
        writer.finish().expect("finish asc");

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_recording_path(&path, false);
        native.session.set_replay_fast(true);
        native
            .session
            .add_to_replay_queue(path.to_string_lossy().into_owned())
            .expect("queue recording");
        native.session.start_selected();
        assert!(native.session.snap.measuring, "fast replay started");

        let repaints = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&repaints);
        native.repaint = RepaintHandle::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });

        // Zero budget forces exactly one core batch per tick, proving the UI
        // yields instead of draining the whole log in one blocking tick.
        native.tick_with_fast_budget(Duration::ZERO);
        assert!(
            native.session.snap.measuring,
            "one sliced tick leaves Fast replay running: {}",
            native.session.status
        );
        let partial = native.session.snap.frame_counter;
        assert!(
            partial > 0 && partial < FRAMES,
            "partial frame progress={partial} status={}",
            native.session.status
        );
        let mut buffer = canvat::Buffer::new(80, 24);
        {
            let mut view = buffer.view();
            CanvatApp::draw(&mut native, &mut view);
        }
        assert_eq!(
            repaints.load(Ordering::SeqCst),
            1,
            "a running Fast replay requests the next frame after drawing"
        );

        let mut ticks = 1;
        while native.session.snap.measuring && ticks < 10 {
            native.tick_with_fast_budget(Duration::ZERO);
            ticks += 1;
        }
        assert!(
            !native.session.snap.measuring,
            "repeated slices reach EOF: {}",
            native.session.status
        );
        assert!(native.session.status.contains("replay finished"));
        assert!(
            native.session.snap.frame_counter >= FRAMES,
            "frame_counter={} status={}",
            native.session.snap.frame_counter,
            native.session.status
        );
        {
            let mut view = buffer.view();
            CanvatApp::draw(&mut native, &mut view);
        }
        assert_eq!(
            repaints.load(Ordering::SeqCst),
            1,
            "finished Fast replay stops requesting frames"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// Measures the native window's Fast drain against the core/parser
    /// ceiling. Not pass/fail — run it and read the number:
    ///
    /// `cargo test --release perf_native_fast_drain_throughput -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement probe"]
    fn perf_native_fast_drain_throughput() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        const FRAMES: usize = 600_000;
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_fast_perf_{}.asc",
            std::process::id()
        ));
        let mut writer = crate::log::AscWriter::new(&path.to_string_lossy()).expect("asc writer");
        for i in 0..FRAMES as u64 {
            let frame = CanFrame {
                t_us: i * 100,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 2,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            };
            writer.write(&frame).expect("write frame");
        }
        writer.finish().expect("finish asc");

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_recording_path(&path, false);
        native.session.set_replay_fast(true);
        native
            .session
            .add_to_replay_queue(path.to_string_lossy().into_owned())
            .expect("queue recording");
        native.session.start_selected();
        let start = Instant::now();
        let mut ticks = 0usize;
        let mut max_slice = Duration::ZERO;
        while native.session.snap.measuring && ticks < 10_000 {
            let slice_start = Instant::now();
            native.tick();
            max_slice = max_slice.max(slice_start.elapsed());
            ticks += 1;
        }
        let elapsed = start.elapsed();
        let elapsed_s = elapsed.as_secs_f64();
        eprintln!(
            "native Fast drain: {:8.0} frames/s | {:.3} s replay | {} ticks | max {:.1} ms | {}",
            FRAMES as f64 / elapsed_s.max(1e-9),
            elapsed_s,
            ticks,
            max_slice.as_secs_f64() * 1000.0,
            native.session.status
        );
        assert!(!native.session.snap.measuring);
        assert_eq!(native.session.snap.frame_counter, FRAMES as u64);
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn graphic_pause_cursor_drag_and_rapid_live_switches_stay_exact() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Graphics(0),
            key.clone(),
            true,
        );
        native.session.start_virtual();
        // Feed the live subscription directly so the full-rate exact history
        // holds known 100 ms samples with no recording file.
        {
            let sub = native.session.subs.get_mut(&key).expect("subscribed");
            for step in 0..=30u64 {
                let t_us = step * 100_000;
                let value = 10.0 + step as f64;
                sub.latest = value;
                sub.last_update_us = t_us;
                sub.push_sample(t_us, value, 1);
            }
        }
        native.session.advance_clock(3_100_000);
        native.session.tick(3_100_000);
        native.session.refresh_snapshot();
        let window_id = native.session.graphics[0].id;
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Graphic)));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].time_window_s = 2.0;
        native.ui.chart_views.insert(
            window_id,
            ChartView {
                end_s: Some(3.0),
                cursors: vec![
                    ChartCursor {
                        id: 1,
                        t_us: 1_000_000,
                    },
                    ChartCursor {
                        id: 2,
                        t_us: 2_000_000,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: HashMap::new(),
                lane_scroll: 0,
            },
        );
        let graphic_key = PanelKey {
            kind: PanelKind::Graphic,
            id: window_id,
        };
        let render_text =
            |native: &mut NativeApp| -> (String, super::super::exact::ExactPanelStatus) {
                let mut buffer = canvat::Buffer::new(140, 40);
                {
                    let mut view = buffer.view();
                    super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
                }
                let mut out = String::new();
                for y in 0..40u16 {
                    for x in 0..140u16 {
                        let ch = buffer.cell(x, y).ch;
                        if ch != '\0' {
                            out.push(ch);
                        }
                    }
                    out.push('\n');
                }
                (out, native.ui.exact.panel_status(window_id))
            };

        // The search row is drawn before the panel body updates the exact
        // status, so render one priming frame and then the visible frame.
        let _ = render_text(&mut native);
        let (out, status) = render_text(&mut native);
        assert_eq!(
            status,
            super::super::exact::ExactPanelStatus::Exact,
            "{out}"
        );
        assert!(out.contains("保持") && !out.contains("精确"), "{out}");
        assert!(
            out.contains("A/B 分析") && out.contains("点"),
            "live full-rate recent ring feeds exact cursor and A/B readouts: {out}"
        );

        native.set_simulation_paused(true);
        native.session.refresh_snapshot();
        let (out, status) = render_text(&mut native);
        assert_eq!(
            status,
            super::super::exact::ExactPanelStatus::Exact,
            "{out}"
        );
        assert!(out.contains("已暂停") && !out.contains("精确"), "{out}");
        native.set_simulation_paused(false);
        native.session.refresh_snapshot();

        let _ = render_text(&mut native);
        let chart = *native
            .ui
            .chart_areas
            .get(&graphic_key)
            .expect("graphic chart area rendered");
        let plot_w = chart.plot.w.saturating_sub(1).max(1) as f32;
        let span = chart.to_us.saturating_sub(chart.from_us).max(1) as f64;
        let cursor_x = chart.plot.x as f32
            + ((2_000_000u64.saturating_sub(chart.from_us) as f64 / span) as f32 * plot_w);
        assert_eq!(
            native.chart_cursor_at(&chart, cursor_x, chart.plot.y as f32),
            Some(2),
            "hover hit sees cursor B under the pointer"
        );
        let hover = MouseEvent {
            x: cursor_x.round() as u16,
            y: chart.plot.y,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Move,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        assert_eq!(
            native.chart_hover_cursor(&chart, hover),
            Some(PointerShape::ResizeHorizontal)
        );

        native.ui.chart_drag = Some(ChartDrag {
            window_id,
            mode: ChartDragMode::Cursor(2),
        });
        let drag_x = chart.plot.x + (chart.plot.w.saturating_sub(1) * 3 / 4);
        let drag = MouseEvent {
            x: drag_x,
            y: chart.plot.y + 1,
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Drag(MouseButton::Left),
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        assert!(native.handle_chart_drag(drag));
        let moved_to = native.ui.chart_views[&window_id]
            .cursors
            .iter()
            .find(|cursor| cursor.id == 2)
            .map(|cursor| cursor.t_us)
            .expect("cursor B survives the drag");
        assert!(
            moved_to > 2_000_000,
            "cursor B follows the pointer: {moved_to}"
        );
        assert!(
            native.ui.chart_drag.is_some(),
            "drag capture stays until release"
        );
        let mut release = drag;
        release.kind = MouseKind::Up(MouseButton::Left);
        assert!(native.handle_chart_drag(release));
        assert!(
            native.ui.chart_drag.is_none(),
            "release ends cursor drag capture"
        );
        let (out, status) = render_text(&mut native);
        assert_eq!(
            status,
            super::super::exact::ExactPanelStatus::Exact,
            "{out}"
        );

        for (window_s, end_s) in [
            (0.1, 2.05),
            (10.0, 3.0),
            (0.5, 2.5),
            (30.0, 3.0),
            (1.0, 2.0),
        ] {
            native.session.graphics[0].time_window_s = window_s;
            native.ui.chart_views.get_mut(&window_id).unwrap().end_s = Some(end_s);
            let (out, status) = render_text(&mut native);
            assert_eq!(
                status,
                super::super::exact::ExactPanelStatus::Exact,
                "window {window_s}s at {end_s}s: {out}"
            );
            assert!(!out.contains("EXACT"), "{out}");
        }
        // 1280x800 and 1024x768 character grids: no exact badge is added on
        // either size, keeping the status row compact.
        for (w, h) in [(140u16, 40u16), (112u16, 32u16)] {
            let mut buffer = canvat::Buffer::new(w, h);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..h {
                for x in 0..w {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            assert!(
                out.lines().all(|line| !line.contains("EXACT")),
                "no exact badge at {w}x{h}: {out}"
            );
        }
    }

    #[test]
    fn rapid_viewport_switches_settle_on_the_final_exact_log_window() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_rapid_exact_{}.asc",
            std::process::id()
        ));
        {
            let mut writer = crate::log::AscWriter::new(&path.to_string_lossy()).unwrap();
            for i in 0..5_000u32 {
                let mut frame = CanFrame {
                    t_us: u64::from(i) * 1_000,
                    channel: 0,
                    id: 0x200,
                    extended: false,
                    len: 8,
                    data: [0; MAX_CAN_FD_LEN],
                    dir: Direction::Rx,
                    flags: FrameFlags::NONE,
                };
                frame.data[..2].copy_from_slice(&(i as u16).to_le_bytes());
                writer.write(&frame).unwrap();
            }
            writer.finish().unwrap();
        }
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = crate::observe::SigKey::Can {
            cluster: native.session.can_cluster_ids[0],
            id: 0x200,
            ext: false,
            name: "VehicleSpeed".to_string(),
        };
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Graphic)));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].time_window_s = 0.1;
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            ChartView {
                end_s: Some(0.2),
                cursors: Vec::new(),
                next_cursor: 1,
                active_cursor: None,
                y_locks: HashMap::new(),
                lane_scroll: 0,
            },
        );
        native.open_recording_path(&path, false);
        let render_frame = |native: &mut NativeApp| -> String {
            let mut buffer = canvat::Buffer::new(140, 36);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..36u16 {
                for x in 0..140u16 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            out
        };
        // Rapid viewport switches queue several worker requests; each newer
        // one cancels its superseded request for this panel.
        for end_s in [0.2, 0.4, 0.6, 0.8, 0.3, 0.7] {
            native.ui.chart_views.get_mut(&window_id).unwrap().end_s = Some(end_s);
            let _ = render_frame(&mut native);
        }
        {
            let view = native.ui.chart_views.get_mut(&window_id).unwrap();
            view.end_s = Some(1.0);
            view.cursors = vec![
                ChartCursor {
                    id: 1,
                    t_us: 920_000,
                },
                ChartCursor {
                    id: 2,
                    t_us: 950_000,
                },
            ];
            view.active_cursor = Some(2);
        }
        let mut output = String::new();
        let mut status = super::super::exact::ExactPanelStatus::Loading;
        for _ in 0..300 {
            output = render_frame(&mut native);
            status = native.ui.exact.panel_status(window_id);
            if status == super::super::exact::ExactPanelStatus::Exact {
                // The search row is drawn before the body computes the exact
                // status, so paint one more frame after the status settles.
                output = render_frame(&mut native);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            status,
            super::super::exact::ExactPanelStatus::Exact,
            "final viewport resolved after rapid switches: {output}"
        );
        assert!(!output.contains("EXACT"), "{output}");
        assert!(
            output.contains("平均 9.35") && output.contains("31 点"),
            "A/B stats came from the final 920-950 ms window, not an older cancelled request: {output}"
        );
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn spec_rules_editor_lives_in_the_spec_panel_and_validates_applies() {
        let key = |key: Key| KeyEvent {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = DockLayout::single(Some(first_ref(&native.session, PanelKind::Spec)));
        let spec_pref = native.ui.dock.visible_panel(0).expect("spec slot panel");
        let spec_key = panel_key(&native.session, spec_pref);
        // The Setup menu no longer carries Spec rules; the Spec slot header
        // owns the toggle.
        let (items, _) = native.build_top_menu(2);
        assert!(
            items.iter().all(|item| !matches!(
                item,
                canvat::MenuItem::Action { label, .. } if label.contains("Spec")
            )),
            "Spec rules is not a top-level menu action"
        );
        assert!(native.ui.spec_rules.is_none());
        let render = |native: &mut NativeApp| -> (String, canvat::Buffer) {
            let mut buffer = canvat::Buffer::new(112, 32);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..32u16 {
                for x in 0..112u16 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            (out, buffer)
        };
        let (out, _) = render(&mut native);
        assert!(out.contains("规则") && out.contains("清除"), "{out}");
        assert!(
            !out.contains("Setup → Spec rules"),
            "Spec hint does not point at a Setup menu entry: {out}"
        );
        assert!(native.ui.hits.iter().any(|(_, hit)| matches!(
            hit,
            Hit::PanelAction {
                action: PanelAction::SpecRulesToggle,
                ..
            }
        )));

        native.panel_action(spec_key, PanelAction::SpecRulesToggle);
        assert!(native.ui.modal.is_none());
        assert!(matches!(
            native.ui.spec_rules.as_ref(),
            Some(SpecRulesEditor {
                focus: 0,
                editing: true,
                ..
            })
        ));
        let (out, _) = render(&mut native);
        assert!(out.contains("隐藏"), "{out}");
        assert!(out.contains("容差 %") && out.contains("宽限周期"), "{out}");
        assert!(out.contains("应用") && out.contains("取消"), "{out}");
        for index in 0..2usize {
            assert!(
                native.ui.hits.iter().any(|(_, hit)| matches!(
                    hit,
                    Hit::PanelAction {
                        action: PanelAction::SpecRulesFocus(found),
                        ..
                    } if *found == index
                )),
                "both threshold fields are focusable inside the Spec slot"
            );
        }
        if let Some(editor) = native.ui.spec_rules.as_mut() {
            editor.tolerance.set_text("101");
            editor.grace.set_text("3");
            editor.focus = 0;
            editor.error.clear();
        }
        assert!(!native.apply_spec_rules());
        assert_eq!(
            native.session.spec_tol_pct,
            crate::spec::TOLERANCE_PERCENT,
            "an invalid tolerance never changes the project"
        );
        assert!(
            native
                .ui
                .spec_rules
                .as_ref()
                .is_some_and(|editor| editor.error.contains("0 到 100"))
        );
        let (out, _) = render(&mut native);
        assert!(out.contains("0 到 100"), "{out}");
        if let Some(editor) = native.ui.spec_rules.as_mut() {
            editor.tolerance.set_text("25");
            editor.grace.set_text("0");
            editor.error.clear();
        }
        assert!(!native.apply_spec_rules());
        assert!(
            native
                .ui
                .spec_rules
                .as_ref()
                .is_some_and(|editor| editor.error.contains("1 到 1000"))
        );
        if let Some(editor) = native.ui.spec_rules.as_mut() {
            editor.tolerance.set_text("25");
            editor.grace.set_text("8");
            editor.error.clear();
        }
        assert!(native.apply_spec_rules());
        assert_eq!(native.session.spec_tol_pct, 25);
        assert_eq!(native.session.spec_grace, 8);
        assert!(native.ui.spec_rules.is_none());
        assert!(
            native.session.status.contains("容差 25%")
                && native.session.status.contains("宽限 8 个周期"),
            "{}",
            native.session.status
        );
        assert!(
            native.session.is_dirty(),
            "changing rules marks the project dirty"
        );

        // Keyboard editing: Tab switches fields, Enter applies, Esc closes.
        native.panel_action(spec_key, PanelAction::SpecRulesToggle);
        if let Some(editor) = native.ui.spec_rules.as_mut() {
            editor.tolerance.set_text("30");
            editor.grace.set_text("5");
            editor.focus = 0;
        }
        assert!(native.handle_spec_rules_key(key(Key::Tab)));
        assert_eq!(native.ui.spec_rules.as_ref().unwrap().focus, 1);
        assert!(native.handle_spec_rules_key(key(Key::Enter)));
        assert!(native.ui.spec_rules.is_none());
        assert_eq!(native.session.spec_tol_pct, 30);
        assert_eq!(native.session.spec_grace, 5);
        native.panel_action(spec_key, PanelAction::SpecRulesToggle);
        assert!(native.handle_spec_rules_key(key(Key::Esc)));
        assert!(native.ui.spec_rules.is_none());

        // Project save carries the values through the existing SpecCfg path.
        let json = serde_json::to_string(&crate::model::ProjectV2::from_app(&native.session, None))
            .unwrap();
        let mut restored = crate::app::App::headless();
        serde_json::from_str::<crate::model::ProjectV2>(&json)
            .unwrap()
            .apply(&mut restored);
        assert_eq!(restored.spec_tol_pct, 30);
        assert_eq!(restored.spec_grace, 5);
    }

    #[test]
    fn write_panel_wraps_long_lines_and_keeps_original_text_in_hits() {
        use crate::bus::WriteKind;
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let message = format!("start 0x100 {} tail-marker", "abcdefghij".repeat(8));
        native.session.write_push(WriteKind::Info, message.clone());
        native.session.refresh_snapshot();
        let write_ref = first_ref(&native.session, PanelKind::Write);
        let write_key = panel_key(&native.session, write_ref);
        native.ui.dock = DockLayout::single(Some(write_ref));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        let mut buffer = canvat::Buffer::new(60, 30);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let mut out = String::new();
        for y in 0..30u16 {
            for x in 0..60u16 {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    out.push(ch);
                }
            }
            out.push('\n');
        }
        assert!(out.contains("start 0x100"), "{out}");
        assert!(
            out.contains("tail-marker"),
            "wrapped continuation is visible: {out}"
        );
        let hits: Vec<&String> = native
            .ui
            .hits
            .iter()
            .filter_map(|(_, hit)| match hit {
                Hit::WriteLine { key, text } if *key == write_key => Some(text),
                _ => None,
            })
            .collect();
        assert!(hits.len() > 1, "long message occupies several display rows");
        assert!(
            hits.iter().all(|text| **text == message),
            "each wrapped row keeps the full source text for copy/jump/export"
        );
    }

    #[test]
    fn write_panel_filters_exports_and_jumps_to_trace() {
        use crate::bus::WriteKind;
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native
            .session
            .write_push(WriteKind::Info, "system ready".to_string());
        native
            .session
            .write_push(WriteKind::Warning, "bad frame 0x100 from node".to_string());
        native
            .session
            .write_push(WriteKind::Error, "handler failed, \"quoted\"".to_string());
        native
            .session
            .write_push(WriteKind::Script, "node output 0x3F4 value".to_string());
        native.session.refresh_snapshot();
        let write_ref = first_ref(&native.session, PanelKind::Write);
        let write_key = panel_key(&native.session, write_ref);
        native.ui.dock = DockLayout::single(Some(write_ref));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native
            .ui
            .queries
            .insert(write_key, "kind:error".to_string());
        let render = |native: &mut NativeApp| -> String {
            let mut buffer = canvat::Buffer::new(120, 34);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..34u16 {
                for x in 0..120u16 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            out
        };
        let out = render(&mut native);
        assert!(out.contains("kind:error"), "filter query is visible: {out}");
        assert!(out.contains("handler failed"), "{out}");
        assert!(
            !out.contains("system ready") && !out.contains("bad frame 0x100"),
            "classification filter hides other kinds: {out}"
        );
        native.ui.queries.insert(write_key, "kind:warn".to_string());
        let _ = render(&mut native);
        assert!(
            native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                Hit::WriteLine { key, text }
                    if *key == write_key && text.contains("0x100")
            )),
            "Write row is hit-testable for copy/jump/export"
        );
        let (items, actions) = write_context_items(write_key, Some("bad drain 0x100 and 0x3F4"));
        let labels: Vec<String> = items
            .iter()
            .filter_map(|item| item.label().map(str::to_string))
            .collect();
        assert_eq!(
            labels,
            vec![
                "复制行",
                "在报文列表中跳转到 0x100",
                "在报文列表中跳转到 0x3F4",
                "导出输出日志…"
            ]
        );
        assert!(matches!(
            actions.get(1),
            Some(Some(MenuAction::WriteLine {
                action: WriteLineAction::Jump(0x100),
                ..
            }))
        ));
        assert!(matches!(
            actions.last(),
            Some(Some(MenuAction::WriteExport { .. }))
        ));

        native.jump_to_trace_id(0x100);
        let trace_key = PanelKey {
            kind: PanelKind::Trace,
            id: first_ref(&native.session, PanelKind::Trace).id,
        };
        assert_eq!(
            native.ui.queries.get(&trace_key).map(String::as_str),
            Some("id:0x100")
        );
        assert!(
            native.session.status.contains("id:0x100"),
            "{}",
            native.session.status
        );
        assert_eq!(
            native.ui.dock.visible_panel(0).map(|pref| pref.kind),
            Some(PanelKind::Trace),
            "a layout without Trace slots swaps the first slot to Trace so the jump is visible"
        );
        let trace_out = render(&mut native);
        assert!(trace_out.contains("id:0x100"), "{trace_out}");

        native
            .ui
            .queries
            .insert(write_key, "kind:error".to_string());
        let csv =
            std::env::temp_dir().join(format!("roxy_can_write_export_{}.csv", std::process::id()));
        let path = csv.to_string_lossy().into_owned();
        let exported = native
            .write_write_log_to(write_key, &path)
            .expect("filtered Write export");
        assert_eq!(exported, 1);
        let text = std::fs::read_to_string(&csv).expect("export file");
        assert!(text.starts_with("wall_time,kind,text\n"), "{text}");
        assert!(
            text.contains("error,\"handler failed, \"\"quoted\"\"\""),
            "{text}"
        );
        assert!(!text.contains("system ready"), "{text}");
        let _ = std::fs::remove_file(&csv);
        native
            .ui
            .queries
            .insert(write_key, "no-such-token".to_string());
        assert!(
            native
                .write_write_log_to(write_key, &path)
                .expect_err("empty filtered export is an error")
                .contains("未匹配任何行")
        );
    }

    fn wait_native_until(
        native: &mut NativeApp,
        timeout_ms: u64,
        mut done: impl FnMut(&NativeApp) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            native.session.update();
            if done(native) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out; status={} measuring={} channels={}",
                native.session.status,
                native.session.snap.measuring,
                native.session.snap.channel_count
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn threaded_native_opens_sample_renders_and_runs_measurement() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir =
            std::env::temp_dir().join(format!("roxy_can_native_threaded_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::threaded();
        native.open_project_path(&project);
        assert!(native.session.is_threaded());
        assert_eq!(native.session.snap.channels.len(), 1);
        assert!(!native.session.snap.nodes.is_empty());
        assert!(
            crate::exact::capture_context(&native.session).is_some(),
            "threaded snapshots carry the exact decode context"
        );

        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        native.session.set_wake_callback(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        native.session.send(crate::bus::BusCommand::LogStatus {
            kind: crate::bus::WriteKind::Info,
            text: "threaded wake probe".to_string(),
        });
        wait_native_until(&mut native, 2_000, |native| {
            wakes.load(Ordering::SeqCst) > 0
                && native
                    .session
                    .snap
                    .write
                    .iter()
                    .any(|line| line.text == "threaded wake probe")
        });

        let mut buffer = canvat::Buffer::new(128, 40);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let mut text = String::new();
        for y in 0..40u16 {
            for x in 0..128u16 {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    text.push(ch);
                }
            }
            text.push('\n');
        }
        assert!(text.contains("报文列表"), "{}", text);
        assert!(
            crate::native::model::build_catalog(&native.session)
                .channels
                .iter()
                .any(|channel| !channel.messages.is_empty()),
            "CAN catalog comes from the threaded snapshot"
        );

        native.session.start_virtual();
        wait_native_until(&mut native, 3_000, |native| {
            native.session.snap.measuring && native.session.snap.frame_counter > 0
        });
        native.session.send(crate::bus::BusCommand::PanelSendFrame {
            channel: 0,
            id: 0x501,
            extended: false,
            data: vec![1],
            physical: false,
            signals: Default::default(),
        });
        wait_native_until(&mut native, 2_000, |native| {
            native
                .session
                .snap
                .trace
                .iter()
                .any(|frame| frame.id == 0x502 && frame.data[0] == 3)
        });
        native.session.stop();
        wait_native_until(&mut native, 2_000, |native| !native.session.snap.measuring);
        let channels_before = native.session.snap.channels.len();
        native.execute_bus_action(BusHit::AddCan);
        assert_eq!(native.session.snap.channels.len(), channels_before + 1);
        native.new_project();
        assert!(native.session.is_threaded());
        assert_eq!(native.session.snap.channel_count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn threaded_native_fast_replay_completes_on_the_core_thread() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        const FRAMES: u64 = 2_000;

        let dir = std::env::temp_dir().join(format!(
            "roxy_can_native_threaded_replay_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let log = dir.join("fast.asc");
        let mut writer = crate::log::AscWriter::new(&log.to_string_lossy()).expect("asc writer");
        for i in 0..FRAMES {
            writer
                .write(&CanFrame {
                    t_us: i * 100,
                    channel: 0,
                    id: 0x100,
                    extended: false,
                    len: 2,
                    data: [0; MAX_CAN_FD_LEN],
                    dir: Direction::Rx,
                    flags: FrameFlags::NONE,
                })
                .expect("write frame");
        }
        writer.finish().expect("finish asc");

        let mut native = NativeApp::threaded();
        native.open_project_path(&project);
        native
            .session
            .add_to_replay_queue(log.to_string_lossy().into_owned())
            .expect("queue recording");
        native.open_recording_path(&log, false);
        native.session.set_replay_fast(true);
        native.start_or_stop();
        wait_native_until(&mut native, 4_000, |native| {
            !native.session.snap.measuring
                && native.session.snap.frame_counter >= FRAMES
                && (native.session.status.contains("replay finished")
                    || native.session.status.contains("playback queue finished"))
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn threaded_native_script_actions_wait_for_command_results() {
        let dir = std::env::temp_dir().join(format!(
            "roxy_can_native_threaded_scripts_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::threaded();
        native.open_project_path(&project);
        let before = native.session.snap.nodes.len();
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        if let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.new_open = true;
            state.new_name = "Threaded Node".to_string();
        }
        native.execute_scripts_action(ScriptsAction::AddNew);
        assert_eq!(native.session.snap.nodes.len(), before + 1);
        let added = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.name == "Threaded Node")
            .expect("added node visible in snapshot")
            .id;
        native.execute_scripts_action(ScriptsAction::RemoveConfirm(added));
        assert!(
            native
                .session
                .snap
                .nodes
                .iter()
                .all(|node| node.id != added)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
