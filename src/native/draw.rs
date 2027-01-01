//! Immediate-mode rendering for the native Standard workspace.
//!
//! Drawing fills hit regions into [`Ui`] (`hits`, table/chart area maps,
//! split geometry) so mouse handling in `app.rs` can use the last frame's
//! exact layout without recomputing nested split rectangles.

use canvat::{
    Align, BarOrientation, BarStyle, BigTextOptions, Color, CompletionPopupStyle, Fill, Line,
    PopupPlacement, Rect, SortState, Stroke, Style, TableColumn, TableState, TextInputOptions,
    TextInputState, VAlign, View, text_width, wrap_text,
};

use crate::app::App as Session;
use crate::observe::ValueBar;

use super::app::{
    BusHit, BusHwChoice, BusModal, CalibrationAction, ChartArea, DockDrag, GenAction, GenInput,
    GenModal, Hit, MenuAction, MessageDisplay, Modal, ModalAction, PanelAction, PanelKey,
    PanelKind, PanelRef, PickTarget, Picker, PickerLayout, SlotId, SourceField, ToolbarMenu,
    TraceCache, TransferPickerLayout, Ui, ValueRowAction, center_dialog_rect, compute_dock,
    fmt_num, instance_index, message_display_rows, ms_text, panel_queries, panel_title,
    picker_entry_source,
};
use super::chart::{
    MAX_CHART_WINDOW_S, MIN_CHART_WINDOW_S, NiceAxis, axis_tick_label, cursor_label, nice_axis,
    reference_time_us,
};
use super::filter::{
    self, FilterAction, FilterLogic, FilterModal, FilterNode, FilterPath, panel_scope,
};
use super::form;
use super::measurement::{
    FilterTarget, signal_filter_target, window_filter, window_filter_signature,
};
use super::model::{
    self, CatalogSignal, MessageRow, SomeIpRow, SpecRowView, StatsRow, TraceRow, ValueCard,
    WriteRow,
};
use super::replay::ReplayBarAction;
use super::theme::{
    self, Palette, Role, bus_color, bus_kind_color, bus_role, dialog_style, max_label_width,
    menu_bar_style, palette, panel_header_hover_style, panel_header_style, popup_style, role_color,
    role_fill_style, role_style, st, table_style, title_style,
};

pub(super) fn trace_filter_target(row: &TraceRow) -> Option<FilterTarget> {
    match row.kind {
        "can" => Some(FilterTarget::Can {
            ch: row.bus,
            id: row.id,
            ext: row.extended,
        }),
        "fr" => Some(FilterTarget::Fr {
            bus: row.bus,
            slot: row.id as u16,
        }),
        "eth" => row.eth.map(FilterTarget::Eth),
        _ => None,
    }
}

pub(super) fn message_filter_target(row: &MessageRow) -> Option<FilterTarget> {
    match row.kind {
        "can" => Some(FilterTarget::Can {
            ch: row.bus,
            id: row.id,
            ext: row.extended,
        }),
        "fr" => Some(FilterTarget::Fr {
            bus: row.bus,
            slot: row.id as u16,
        }),
        "eth" => row.eth.map(FilterTarget::Eth),
        _ => None,
    }
}

pub(super) fn draw_ui(app: &Session, ui: &mut Ui, view: &mut View<'_>) {
    let w = view.width();
    let h = view.height();
    let p = *palette();
    view.fill_bg(view.rect(), p.background);
    ui.view_width = w;
    ui.view_height = h;
    ui.hits.clear();
    ui.table_areas.clear();
    ui.chart_areas.clear();
    ui.overlay_hit_start = 0;
    ui.modal_list = None;
    ui.modal_detail = None;
    ui.modal_picker = None;
    ui.modal_editor = None;
    ui.picker_layout = None;

    if w < 40 || h < 8 {
        view.print(1, 0, "roxy-can — window too small", st(p.error));
        return;
    }

    let replay_bar = show_replay_bar(app);
    let replay_track = replay_bar && replay_timeline(app).is_some();
    // Row 0 is the top menu; row 1 combines toolbar buttons and live stats;
    // the replay controls (and their inline progress track) use row 2.
    // The status/info strip now sits below those header rows and above the
    // workspace; in double-column mode its dedicated grip resizes the columns.
    let rows_top = 2 + u16::from(replay_bar);
    let status_y = rows_top;
    let workspace_y = rows_top + 1;
    let workspace_h = h.saturating_sub(workspace_y);
    let workspace = Rect::new(0, workspace_y, w, workspace_h);

    draw_top_menu(ui, view, w, &p);
    // The playback toolbar/stats row (and replay row when present) stays
    // visible on both Standard and Panel pages.
    let toolbar_end = draw_toolbar(app, ui, view, 1, w, &p);
    draw_stats_bar(app, ui, view, 1, toolbar_end.saturating_add(1), w, &p);
    if replay_bar {
        draw_replay_bar(app, ui, view, 2, w, &p, replay_track);
    }
    draw_status_bar(app, ui, view, status_y, w, &p);
    ui.workspace = workspace;
    ui.dock_width_grip = None;
    if ui.shell_mode == super::panel::ShellMode::Panel {
        super::panel::draw_panel_shell(app, ui, view, workspace, &p);
        if ui.picker.is_some() {
            draw_picker(app, ui, view, &p);
        }
        if ui.modal.is_some() {
            draw_modal(app, ui, view, &p);
        }
        if let Some(menu) = ui.menu.as_mut() {
            view.cover(menu.rect, Style::new().fg(p.popup).bg(p.popup));
            menu.dropdown.render(view, &popup_style());
        }
        return;
    }

    let geometry = compute_dock(&ui.dock, workspace);
    ui.maximized_slot = ui
        .maximized_slot
        .filter(|slot| geometry.slots.iter().any(|entry| entry.id == *slot));
    if let Some(max_id) = ui.maximized_slot {
        let mut geo = geometry.clone();
        for slot in &mut geo.slots {
            slot.rect = Rect::new(0, 0, 0, 0);
        }
        if let Some(slot) = geo.slots.iter_mut().find(|entry| entry.id == max_id) {
            slot.rect = workspace;
        }
        ui.dock_geometry = Some(geo);
        let panel = ui.dock.slot(max_id).and_then(|slot| slot.panel);
        draw_panel(app, ui, view, max_id, panel, workspace, &p);
        draw_dock_ghost(ui, view, &p);
    } else {
        ui.dock_geometry = Some(geometry.clone());
        for slot in &geometry.slots {
            let panel = ui.dock.slot(slot.id).and_then(|entry| entry.panel);
            draw_panel(app, ui, view, slot.id, panel, slot.rect, &p);
        }
        if let Some(right) = geometry.columns.get(1) {
            view.vline(right.x, workspace.y, workspace.h, Line::thin(p.border));
        }
        for slot in &geometry.slots {
            if let Some(grip) = geometry.grip_rect(slot.id) {
                let active = matches!(
                    &ui.dock_drag,
                    Some(DockDrag::Grip { slot: dragging, .. }) if *dragging == slot.id
                );
                draw_dock_grip(view, grip, active, &p);
            }
        }
        if geometry.columns.len() == 2 {
            let split_x = geometry.columns[1].x;
            let grip = Rect::new(split_x.saturating_sub(1), status_y, 1, 1);
            if grip.x < w {
                let active = matches!(ui.dock_drag, Some(DockDrag::Width { .. }));
                draw_dock_grip(view, grip, active, &p);
                redraw_width_grip_text(app, view, status_y, w, grip.x, &p);
                ui.dock_width_grip = Some(grip);
            }
        }
        draw_dock_ghost(ui, view, &p);
    }

    // Overlays last, topmost interaction first.
    if ui.picker.is_some() {
        draw_picker(app, ui, view, &p);
    }
    if ui.modal.is_some() {
        draw_modal(app, ui, view, &p);
    }
    if let Some(menu) = ui.menu.as_mut() {
        view.cover(menu.rect, Style::new().fg(p.popup).bg(p.popup));
        menu.dropdown.render(view, &popup_style());
        let _ = &menu.actions;
    }
}

/// Status bar content and style shared by the normal draw and the width-grip
/// cell redraw so text underneath the 1x1 square stays readable.
fn status_bar_content(app: &Session, w: u16, p: &Palette) -> (String, Style) {
    let text = if app.status.is_empty() {
        "Ready".to_string()
    } else {
        app.status.clone()
    };
    let lower = text.to_lowercase();
    let color = if lower.contains("fail") || lower.contains("error") || lower.contains("refused") {
        p.error
    } else if lower.contains("needs") || lower.contains("choose") || lower.contains("stopped") {
        p.muted
    } else {
        p.text
    };
    (TableState::clip_text(&text, w.saturating_sub(2)), st(color))
}

/// Keep the character behind the column-width grip visible: the grip cell
/// becomes an accent-colored highlight with the underlying glyph re-drawn in
/// contrasting text.
fn redraw_width_grip_text(
    app: &Session,
    view: &mut View<'_>,
    y: u16,
    w: u16,
    grip_x: u16,
    p: &Palette,
) {
    if grip_x < 1 {
        return;
    }
    let (text, _) = status_bar_content(app, w, p);
    let target = grip_x - 1;
    let mut column = 0u16;
    let mut glyph = None;
    for ch in text.chars() {
        let width = canvat::char_width(ch);
        if width == 0 {
            continue;
        }
        if column == target {
            glyph = Some(ch);
            break;
        }
        if column > target {
            break;
        }
        column = column.saturating_add(width);
    }
    let Some(ch) = glyph else {
        return;
    };
    if ch == ' ' {
        return;
    }
    view.print(
        grip_x,
        y,
        &ch.to_string(),
        Style::new().fg(p.background).bg(p.accent).bold(),
    );
}

fn draw_dock_grip(view: &mut View<'_>, grip: Rect, dragging: bool, p: &Palette) {
    let style = if dragging {
        Style::new().fg(p.background).bg(p.accent).bold()
    } else {
        theme::resize_grip_style(p)
    };
    view.print(grip.x, grip.y, "█", style);
}

fn draw_dock_ghost(ui: &Ui, view: &mut View<'_>, p: &Palette) {
    let Some(DockDrag::Grip {
        slot,
        pointer,
        cross_column,
        start_geometry,
        ..
    }) = &ui.dock_drag
    else {
        return;
    };
    let workspace = ui.workspace;
    if workspace.is_empty() {
        return;
    }
    let track_x = start_geometry
        .grip_rect(*slot)
        .map_or(pointer.0, |grip| grip.x);
    let x = if *cross_column { pointer.0 } else { track_x }
        .clamp(workspace.x, workspace.right().saturating_sub(1));
    let y = pointer
        .1
        .clamp(workspace.y, workspace.bottom().saturating_sub(1));
    view.fill_char(
        Rect::new(x, y, 1, 1),
        '█',
        Style::new().fg(p.background).bg(p.accent).bold(),
    );
}

fn show_replay_bar(app: &Session) -> bool {
    app.snap.run_mode == crate::app::Mode::Replay
        || app.snap.mode == crate::app::Mode::Replay
        || app.snap.replay.is_some()
        || !app.log_path.is_empty()
}

fn draw_top_menu(ui: &mut Ui, view: &mut View<'_>, w: u16, p: &Palette) {
    view.fill_bg(Rect::new(0, 0, w, 1), p.header);
    let bar = Rect::new(1, 0, w.saturating_sub(17), 1);
    ui.menu_bar_rect = bar;
    ui.menu_bar.render(view, bar, &menu_bar_style());
    let x = 1u16.saturating_add(
        ui.menu_bar
            .titles()
            .iter()
            .map(|title| (text_width(title) + 2) as u16)
            .sum::<u16>(),
    );
    // Integrated borderless chrome overlays the window buttons on the
    // top-right of row 0; keep app text left of the reserved controls rect.
    let content_right = view.window_controls_rect().map_or(w, |rect| rect.x.min(w));
    let project = &ui.project_label;
    let dirty = if ui.project_dirty { " *" } else { "" };
    // Mode is already shown in the toolbar Mode dropdown, so the titlebar
    // only carries the project name and dirty marker.
    let right = format!(" {project}{dirty} ");
    let rw = text_width(&right).min(content_right.saturating_sub(x + 2));
    if rw > 0 {
        let clipped = TableState::clip_text(&right, rw);
        view.print_aligned(
            content_right.saturating_sub(rw + 1),
            0,
            rw,
            &clipped,
            Align::Right,
            st(p.muted),
        );
    }
    // Empty row-0 space between the menu titles and the window controls is
    // the draggable window caption (native move, drag-to-top maximize, edge
    // snap, double-click maximize/restore); menu titles stay interactive.
    let drag_x = x.saturating_add(1).min(content_right);
    let drag_w = content_right.saturating_sub(drag_x);
    if drag_w > 0 {
        view.add_window_drag_rect(Rect::new(drag_x, 0, drag_w, 1));
    }
}

fn draw_button(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    hit: Option<Hit>,
) {
    draw_button_enabled(ui, view, rect, label, style, hit, true);
}

fn draw_button_enabled(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    hit: Option<Hit>,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    super::theme::render_button(view, rect, label, style, enabled);
    if enabled && let Some(hit) = hit {
        ui.hits.push((rect, hit));
    }
}

fn draw_toolbar(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    y: u16,
    w: u16,
    p: &Palette,
) -> u16 {
    let rect = Rect::new(0, y, w, 1);
    view.fill_bg(rect, p.panel_alt);
    let measuring = app.snap.measuring;
    let paused = app.snap.trace_paused;
    let mut x = 1u16;
    let normal = Style::new().fg(p.text).bg(p.button);
    let start = role_fill_style(p, Role::StatusOk);
    let stop = role_fill_style(p, Role::StatusWarning);
    let warning = Style::new().fg(p.warning).bg(p.button).bold();
    let danger = role_fill_style(p, Role::StatusError);

    let put = |ui: &mut Ui,
               view: &mut View<'_>,
               x: &mut u16,
               label: &str,
               width: u16,
               style: Style,
               hit: &dyn Fn(Rect) -> Hit| {
        if *x + width > w.saturating_sub(1) {
            return;
        }
        let rect = Rect::new(*x, y, width, 1);
        draw_button(ui, view, rect, label, style, Some(hit(rect)));
        *x += width + 1;
    };
    let symbol_w = 3u16;
    let record_label = "● REC";
    let record_w = max_label_width(&[record_label]) + 2;
    let mode_w = max_label_width(&["Mode: Simulation ▾", "Mode: Replay ▾"]) + 2;
    // Start / Pause / Resume share one symbol button; Stop sits next to it.
    if !measuring {
        put(ui, view, &mut x, "▶", symbol_w, start, &|_| {
            Hit::Toolbar(MenuAction::Start)
        });
    } else if paused {
        put(ui, view, &mut x, "▶", symbol_w, warning, &|_| {
            Hit::Toolbar(MenuAction::SetPaused(false))
        });
    } else {
        put(ui, view, &mut x, "⏸", symbol_w, normal, &|_| {
            Hit::Toolbar(MenuAction::SetPaused(true))
        });
    }
    if x + symbol_w <= w.saturating_sub(1) {
        let rect = Rect::new(x, y, symbol_w, 1);
        draw_button_enabled(
            ui,
            view,
            rect,
            "■",
            stop,
            Some(Hit::Toolbar(MenuAction::Stop)),
            measuring,
        );
        x += symbol_w + 1;
    }
    let replay_mode = app.snap.run_mode == crate::app::Mode::Replay;
    if x + record_w <= w.saturating_sub(1) {
        let record_rect = Rect::new(x, y, record_w, 1);
        draw_button_enabled(
            ui,
            view,
            record_rect,
            record_label,
            if app.snap.recording { danger } else { normal },
            Some(Hit::Toolbar(MenuAction::ToggleRecord)),
            !replay_mode,
        );
        x += record_w + 1;
    }
    let mode_label = format!(
        "Mode: {} ▾",
        match app.snap.run_mode {
            crate::app::Mode::Virtual => "Simulation",
            crate::app::Mode::Replay => "Replay",
        }
    );
    put(ui, view, &mut x, &mode_label, mode_w, normal, &|rect| {
        Hit::ToolbarMenu(ToolbarMenu::RunMode, rect)
    });
    x
}

/// 把统计数值裁进固定宽度并右对齐（前补空格），保证后续字段位置不随数字变化。
fn fit_stat_number(text: &str, width: u16) -> String {
    let clipped = TableState::clip_text(text, width);
    let used = text_width(&clipped);
    let pad = " ".repeat(width.saturating_sub(used) as usize);
    format!("{pad}{clipped}")
}

fn draw_stats_bar(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    y: u16,
    start_x: u16,
    w: u16,
    p: &Palette,
) {
    let snap = &app.snap;
    let trace_len = snap.trace.len() + snap.fr_trace.len() + snap.eth_trace.len();
    let attached = snap.hw.len();
    let bus_mode = if snap.mode == crate::app::Mode::Replay {
        "Wire-free".to_string()
    } else if attached == 0 {
        "Local only".to_string()
    } else if snap.real_bus {
        format!("Real bus · {attached}")
    } else {
        format!("Local only · {attached}")
    };
    let fps = if snap.measuring && !snap.trace_paused {
        ui.fps
    } else {
        0.0
    };
    let frames_text = fit_stat_number(&snap.frame_counter.to_string(), 9);
    let fps_text = fit_stat_number(&format!("{fps:.0}"), 8);
    let trace_text = fit_stat_number(&trace_len.to_string(), 9);
    let sim_text = fit_stat_number(&format!("{:.2}", snap.sim_t_us as f64 / 1e6), 8);
    let items: [(&str, String, &str, Color); 5] = [
        ("Frames", frames_text, "", role_color(p, Role::StatusInfo)),
        ("", fps_text, "f/s", role_color(p, Role::StatusOk)),
        (
            "Trace ring",
            trace_text,
            "",
            role_color(p, Role::ActionPrimary),
        ),
        ("Sim time", sim_text, "s", p.text),
        (
            "Bus mode",
            bus_mode,
            "",
            if snap.mode == crate::app::Mode::Replay {
                role_color(p, Role::StatusInfo)
            } else if snap.real_bus {
                role_color(p, Role::StatusWarning)
            } else {
                p.text
            },
        ),
    ];
    let mut x = start_x;
    for (label, value, unit, color) in items {
        let left = if label.is_empty() {
            String::new()
        } else {
            format!("{label} ")
        };
        let unit = if unit.is_empty() {
            String::new()
        } else {
            format!(" {unit}")
        };
        let right = format!(" {value}{unit}  ");
        let width = text_width(&left) + text_width(&right);
        if x + width > w.saturating_sub(1) {
            break;
        }
        if !label.is_empty() {
            view.print(x, y, &left, st(p.muted));
        }
        view.print(
            x + text_width(&left),
            y,
            &right,
            Style::new().fg(color).bold(),
        );
        x += width;
    }
    if let Some(modal) = &ui.modal {
        let _ = modal;
    }
}

fn replay_timeline(app: &Session) -> Option<(u64, u64)> {
    if let Some((pos, dur)) = app.snap.replay
        && dur > 0
    {
        return Some((pos.min(dur), dur));
    }
    let analysis = app.snap.replay_analysis.as_ref()?;
    if !super::replay::same_path(&analysis.path, &app.log_path) {
        return None;
    }
    analysis
        .duration_us
        .filter(|dur| *dur > 0)
        .map(|dur| (0, dur))
}

const REPLAY_QUEUE_SLOT_W: u16 = 11;
const REPLAY_STATUS_SLOT_W: u16 = 25;

/// 固定宽度时间文本：按总时长位数零填充当前位置和总时长，播放过程中
/// 不会被当前时间数字变化撑宽或缩短。
fn replay_time_text(pos_us: u64, dur_us: u64) -> String {
    let dur_us = dur_us.max(1);
    let pos_us = pos_us.min(dur_us);
    let integer_seconds = dur_us.div_ceil(1_000_000).max(1);
    let digits = integer_seconds.to_string().len().max(2);
    let width = digits + 4;
    let pos = pos_us as f64 / 1e6;
    let dur = dur_us as f64 / 1e6;
    format!("{pos:0width$.3} s / {dur:0width$.3} s")
}

fn draw_replay_bar(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    y: u16,
    w: u16,
    p: &Palette,
    show_track: bool,
) {
    let rect = Rect::new(0, y, w, 1);
    view.fill_bg(rect, p.panel_alt);
    ui.replay_track = None;
    let mut x = 1u16;
    let tag = " Replay ";
    let tw = text_width(tag);
    view.print(x, y, tag, Style::new().fg(p.accent).bg(p.accent_bg).bold());
    x += tw + 1;

    let timeline = replay_timeline(app);
    let text = match (app.snap.replay, app.snap.replay_analysis.as_ref()) {
        (Some((pos, dur)), _) => replay_time_text(pos, dur),
        (None, Some(analysis)) if super::replay::same_path(&analysis.path, &app.log_path) => {
            analysis
                .duration_us
                .map(|dur| replay_time_text(0, dur))
                .unwrap_or_else(|| "no position".to_string())
        }
        _ if app.replay_scan_active() => "analyzing…".to_string(),
        _ if !app.log_path.is_empty() => "loaded · stopped".to_string(),
        _ => "no recording".to_string(),
    };
    let queue_text = if app.replay_queue.is_empty() {
        "queue empty".to_string()
    } else if app.replay_queue_running {
        format!(
            "Queue {}/{}",
            (app.replay_queue_pos + 1).min(app.replay_queue.len()),
            app.replay_queue.len()
        )
    } else {
        format!("Queue -/{}", app.replay_queue.len())
    };

    // Fixed slots keep every control and the timeline track anchored: the queue
    // badge, time digits and markers can change without moving later items.
    if x < w && !queue_text.is_empty() {
        let slot_w = REPLAY_QUEUE_SLOT_W.min(w.saturating_sub(x));
        view.print(
            x,
            y,
            &TableState::clip_text(&queue_text, slot_w),
            st(p.text),
        );
    }
    x = x.saturating_add(REPLAY_QUEUE_SLOT_W + 1);
    if x < w {
        let slot_w = REPLAY_STATUS_SLOT_W.min(w.saturating_sub(x));
        view.print(x, y, &TableState::clip_text(&text, slot_w), st(p.text));
    }
    x = x.saturating_add(REPLAY_STATUS_SLOT_W + 1);

    let can_play = !app.replay_queue.is_empty();
    let put = |ui: &mut Ui,
               view: &mut View<'_>,
               x: &mut u16,
               label: &str,
               width: u16,
               style: Style,
               hit: Hit,
               enabled: bool| {
        if *x + width >= w {
            return;
        }
        let button_rect = Rect::new(*x, y, width, 1);
        draw_button_enabled(ui, view, button_rect, label, style, Some(hit), enabled);
        *x += width + 1;
    };
    let btn = Style::new().fg(p.text).bg(p.button);
    let accent_btn = Style::new().fg(p.accent).bg(p.button).bold();
    let fast = app.replay_fast;
    let speed_label = if fast {
        "Fast ▾".to_string()
    } else {
        format!("{}x ▾", app.replay_speed)
    };
    let speed_w = max_label_width(&["Fast ▾", "0.5x ▾", "1x ▾", "2x ▾", "4x ▾"])
        .max(text_width(&speed_label))
        + 2;
    if x + speed_w < w {
        let speed_rect = Rect::new(x, y, speed_w, 1);
        draw_button(
            ui,
            view,
            speed_rect,
            &speed_label,
            btn,
            Some(Hit::ToolbarMenu(ToolbarMenu::ReplaySpeed, speed_rect)),
        );
        x += speed_w + 1;
    }
    let play_label = format!("▶ {}", super::replay::fmt_play_for(ui.replay_play_for_us));
    // 分体时长按钮的标签已自带符号与空格，宽度取最宽预设文本本身，不再额外加
    // 左右各一格的留白；选中较短时长时也不会把右侧按钮推得太远。
    let play_main_w = super::replay::PLAY_FOR_CHOICES
        .iter()
        .map(|us| text_width(&format!("▶ {}", super::replay::fmt_play_for(*us))))
        .max()
        .unwrap_or(0)
        .max(text_width(&play_label));
    let arrow_w = 3u16;
    let split_w = play_main_w.saturating_add(arrow_w);
    if x + split_w < w {
        let main_rect = Rect::new(x, y, play_main_w, 1);
        draw_button_enabled(
            ui,
            view,
            main_rect,
            &play_label,
            accent_btn,
            Some(Hit::ReplayBar(ReplayBarAction::PlayFor)),
            can_play,
        );
        let arrow_rect = Rect::new(x + play_main_w, y, arrow_w, 1);
        let split_rect = Rect::new(x, y, split_w, 1);
        draw_button_enabled(
            ui,
            view,
            arrow_rect,
            "▾",
            accent_btn,
            Some(Hit::ToolbarMenu(ToolbarMenu::ReplayPlayFor, split_rect)),
            can_play,
        );
        x += split_w + 1;
    }
    let play_to_label = "▶ to…";
    let play_to_w = text_width(play_to_label) + 2;
    put(
        ui,
        view,
        &mut x,
        play_to_label,
        play_to_w,
        btn,
        Hit::ReplayBar(ReplayBarAction::OpenPlayTo),
        can_play,
    );
    let track_rect = (show_track && timeline.is_some())
        .then(|| {
            let avail = w.saturating_sub(x + 2);
            (avail >= 8).then(|| Rect::new(x + 1, y, avail, 1))
        })
        .flatten();
    if let Some(rect) = track_rect {
        if let Some((pos, dur)) = timeline {
            let lane = rect.w as f32;
            let mut segments = vec![canvat::BarSegment::new(
                0.0,
                (pos as f64 / dur as f64).clamp(0.0, 1.0) as f32 * lane,
                Fill::new(p.accent),
            )];
            for &marker in &app.snap.markers {
                if marker <= dur {
                    let at = (marker as f64 / dur as f64).clamp(0.0, 1.0) as f32 * lane;
                    segments.push(canvat::BarSegment::new(
                        (at - 0.08).max(0.0),
                        0.16,
                        Fill::new(p.warning).alpha(0.85),
                    ));
                }
            }
            BarStyle::new(Fill::new(p.border_soft), Fill::new(p.accent))
                .inset(0.28)
                .draw_segments(view, rect, BarOrientation::Horizontal, &segments);
            ui.hits
                .push((rect, Hit::ReplayBar(ReplayBarAction::TrackSeek)));
            ui.replay_track = Some((rect, pos, dur));
        }
    } else {
        let log = std::path::Path::new(&app.log_path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !log.is_empty() && x + 6 < w {
            let info = match &app.log_info {
                Some(info) if !info.is_empty() => format!("{log} [{info}]"),
                _ => log,
            };
            let avail = w.saturating_sub(x + 1);
            view.print(x, y, &TableState::clip_text(&info, avail), st(p.muted));
        }
    }
}

fn draw_status_bar(app: &Session, ui: &mut Ui, view: &mut View<'_>, y: u16, w: u16, p: &Palette) {
    let rect = Rect::new(0, y, w, 1);
    view.fill_bg(rect, p.status_bar);
    let (clip, style) = status_bar_content(app, w, p);
    view.print(1, y, &clip, style);
    if let Some(menu) = &ui.menu {
        let _ = menu;
    }
}

fn panel_has_filter(kind: PanelKind) -> bool {
    matches!(
        kind,
        PanelKind::Trace
            | PanelKind::Messages
            | PanelKind::SomeIp
            | PanelKind::Graphic
            | PanelKind::Values
            | PanelKind::State
            | PanelKind::Statistics
            | PanelKind::Write
    )
}

fn header_button_defs(
    kind: PanelKind,
    app: &Session,
    ui: &Ui,
    key: PanelKey,
    maximized: bool,
) -> Vec<(String, PanelAction, u16, bool)> {
    let text = |label: &str| label.to_string();
    let fixed = |label: &str, action: PanelAction, labels: &[&str]| {
        (
            text(label),
            action,
            max_label_width(labels).max(text_width(label)) + 2,
            true,
        )
    };
    match kind {
        PanelKind::Trace => {
            let trace_len =
                app.snap.trace.len() + app.snap.fr_trace.len() + app.snap.eth_trace.len();
            let has_trace = trace_len > 0;
            let (label, action, width, _) = fixed("Clear", PanelAction::ClearTrace, &["Clear"]);
            vec![(label, action, width, has_trace)]
        }
        PanelKind::Messages => {
            let rows = model::messages(app, "");
            let has_messages = !rows.is_empty();
            let has_signals = rows.iter().any(|row| row.signal_count > 0);
            let has_expanded = !app.expanded_messages.is_empty();
            let mut defs = vec![
                fixed("Expand", PanelAction::ExpandMessages, &["Expand"]),
                fixed("Collapse", PanelAction::CollapseMessages, &["Collapse"]),
                fixed("Clear", PanelAction::ClearMessages, &["Clear"]),
            ];
            defs[0].3 = has_signals;
            defs[1].3 = has_expanded;
            defs[2].3 = has_messages;
            defs
        }
        PanelKind::Values => {
            let window = instance_index(app, kind, key.id).unwrap_or(0);
            let rows = app.values_windows.get(window).map_or(0, |w| w.rows.len());
            let cols = app
                .values_windows
                .get(window)
                .map(|window| window.columns)
                .unwrap_or(1);
            let cols_label = format!("{} col ▾", if cols >= 2 { 2 } else { 1 });
            let mut defs = vec![
                fixed("+ Add", PanelAction::ValuesAdd, &["+ Add"]),
                (
                    cols_label,
                    PanelAction::ValuesColumnsMenu,
                    max_label_width(&["1 col ▾", "2 col ▾"]) + 2,
                    true,
                ),
                fixed("Clear", PanelAction::ValuesClear, &["Clear"]),
            ];
            defs[2].3 = rows > 0;
            defs
        }
        PanelKind::State => {
            let window = instance_index(app, kind, key.id).unwrap_or(0);
            let rows = app
                .state_trackers
                .get(window)
                .map_or(0, |w| w.signals.len());
            let seconds = app
                .state_trackers
                .get(window)
                .map(|window| window.time_window_s)
                .unwrap_or(20.0);
            let label = match seconds as i64 {
                5 => "5 s",
                20 => "20 s",
                60 => "1 min",
                300 => "5 min",
                1800 => "30 min",
                _ => "Window",
            };
            let _ = ui;
            let mut defs = vec![
                fixed("+ Add", PanelAction::StateAdd, &["+ Add"]),
                (
                    format!("{label} ▾"),
                    PanelAction::StateWindowMenu,
                    max_label_width(&[
                        "5 s ▾",
                        "20 s ▾",
                        "1 min ▾",
                        "5 min ▾",
                        "30 min ▾",
                        "Window ▾",
                    ]) + 2,
                    true,
                ),
                fixed("Clear", PanelAction::StateClear, &["Clear"]),
            ];
            defs[2].3 = rows > 0;
            defs
        }
        PanelKind::Graphic => {
            let window = instance_index(app, kind, key.id).unwrap_or(0);
            let cfg = app.graphics.get(window);
            let has_signals = cfg.is_some_and(|cfg| !cfg.signals.is_empty());
            let stack = if cfg.is_some_and(|cfg| cfg.stacked) {
                "Stacked"
            } else {
                "Overlay"
            };
            let held = ui
                .chart_views
                .get(&key.id)
                .is_some_and(|view| view.end_s.is_some());
            let mut defs = vec![
                (
                    format!("{stack} ▾"),
                    PanelAction::GraphicStackMenu,
                    max_label_width(&["Overlay ▾", "Stacked ▾"]) + 2,
                    has_signals,
                ),
                fixed("PNG", PanelAction::GraphicExportPng, &["PNG"]),
                fixed("+ Cur", PanelAction::GraphicAddCursor, &["+ Cur"]),
                fixed("Fit", PanelAction::GraphicFit, &["Fit"]),
                fixed(
                    if held { "Live" } else { "Hold" },
                    PanelAction::GraphicToggleLive,
                    &["Live", "Hold"],
                ),
                fixed("+ Add", PanelAction::GraphicAdd, &["+ Add"]),
                fixed(
                    if maximized { "Restore" } else { "Max" },
                    PanelAction::GraphicToggleMax,
                    &["Restore", "Max"],
                ),
            ];
            for def in &mut defs[1..5] {
                def.3 = has_signals;
            }
            defs
        }
        PanelKind::Spec => {
            let rules = fixed(
                if ui.spec_rules.is_some() {
                    "Hide"
                } else {
                    "Rules"
                },
                PanelAction::SpecRulesToggle,
                &["Rules", "Hide"],
            );
            let clear = fixed("Clear", PanelAction::SpecClear, &["Clear"]);
            vec![
                rules,
                (clear.0, clear.1, clear.2, !model::spec_rows(app).is_empty()),
            ]
        }
        PanelKind::Calibration => {
            let cal = &app.snap.calibration;
            let active_session = cal.connected || cal.connecting;
            let has_values = !cal.values.is_empty();
            let has_selected = ui
                .calibration
                .selected
                .is_some_and(|id| cal.values.iter().any(|value| value.def.id == id));
            let form_open = ui.calibration.form.is_some();
            let mut defs = vec![
                fixed(
                    if active_session {
                        "Disconnect"
                    } else {
                        "Connect"
                    },
                    PanelAction::Calibration(if active_session {
                        CalibrationAction::Disconnect
                    } else {
                        CalibrationAction::Connect
                    }),
                    &["Connect", "Disconnect"],
                ),
                fixed(
                    "Read all",
                    PanelAction::Calibration(CalibrationAction::ReadAll),
                    &["Read all"],
                ),
                fixed(
                    "Restore all",
                    PanelAction::Calibration(CalibrationAction::RestoreAll),
                    &["Restore all"],
                ),
                fixed(
                    "+ Add",
                    PanelAction::Calibration(CalibrationAction::StartAdd),
                    &["+ Add"],
                ),
                fixed(
                    "Edit",
                    PanelAction::Calibration(CalibrationAction::StartEdit),
                    &["Edit"],
                ),
                fixed(
                    "Delete",
                    PanelAction::Calibration(CalibrationAction::Delete),
                    &["Delete"],
                ),
                fixed(
                    "Load A2L…",
                    PanelAction::Calibration(CalibrationAction::LoadA2l),
                    &["Load A2L…"],
                ),
            ];
            defs[1].3 = cal.connected && has_values;
            defs[2].3 = cal.connected
                && cal
                    .values
                    .iter()
                    .any(|value| value.baseline.is_some() && !value.def.read_only);
            defs[3].3 = !form_open;
            defs[4].3 = has_selected && !form_open;
            defs[5].3 = has_selected && !form_open;
            defs
        }
        PanelKind::Recorder => {
            let recorder = app
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == key.id);
            let enabled = recorder.is_some_and(|recorder| recorder.enabled);
            let recording = recorder.is_some_and(|recorder| recorder.recording);
            let mut defs = Vec::new();
            if enabled {
                defs.push((
                    if recording { "Stop" } else { "Start" }.to_string(),
                    PanelAction::RecorderToggle,
                    max_label_width(&["Stop", "Start"]) + 2,
                    true,
                ));
            }
            defs.push((
                if enabled { "Disconnect" } else { "Connect" }.to_string(),
                PanelAction::RecorderEnable(!enabled),
                max_label_width(&["Disconnect", "Connect"]) + 2,
                true,
            ));
            defs
        }
        _ => Vec::new(),
    }
}

fn draw_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    slot: SlotId,
    pref: Option<PanelRef>,
    slot_rect: Rect,
    p: &Palette,
) {
    if slot_rect.is_empty() {
        return;
    }
    let header = Rect::new(slot_rect.x, slot_rect.y, slot_rect.w, 1);
    view.fill_bg(header, p.header);
    if slot_rect.y < slot_rect.bottom() {
        view.hline(
            slot_rect.x,
            slot_rect.y + 1,
            slot_rect.w,
            Line::thin(p.border),
        );
    }
    let hovered = ui.hovered_slot_header == Some(slot);
    let Some(pref) = pref else {
        let title_text = " Empty ▾ ";
        let clip_w = slot_rect.w.saturating_sub(1).max(1);
        let style = if hovered {
            panel_header_hover_style(p)
        } else {
            st(p.muted).bg(p.header)
        };
        view.print(
            slot_rect.x,
            slot_rect.y,
            &TableState::clip_text(title_text, clip_w),
            style,
        );
        ui.hits.push((
            Rect::new(slot_rect.x, slot_rect.y, clip_w, 1),
            Hit::SlotHeader(slot),
        ));
        let body = Rect::new(
            slot_rect.x,
            slot_rect.y.saturating_add(1),
            slot_rect.w,
            slot_rect.h.saturating_sub(1),
        );
        if !body.is_empty() {
            let hint = " Empty panel — click header to choose a panel ";
            let y = body.y + body.h / 2;
            let x = body.x + body.w.saturating_sub(text_width(hint) as u16) / 2;
            view.print(x, y, &TableState::clip_text(hint, body.w), st(p.dim));
        }
        return;
    };
    let key = PanelKey {
        kind: pref.kind,
        id: pref.id,
    };
    let mut title = if pref.kind == PanelKind::PanelPage {
        ui.panel_book
            .pages
            .get(pref.id as usize)
            .map(|page| format!("Panel · {}", page.name))
            .unwrap_or_else(|| "Panel (missing)".to_string())
    } else {
        panel_title(app, pref)
    };
    if pref.kind == PanelKind::Trace {
        let (can_dropped, _) = app.snap.trace.head_loss();
        let dropped = can_dropped.saturating_add(app.snap.fr_trace.dropped());
        if dropped > 0 {
            title = format!("{title} · {dropped} dropped");
        }
    }
    let title_text = format!(" {title} ▾ ");
    let title_w = text_width(&title_text).min(slot_rect.w.saturating_sub(1));
    let maximized = ui.maximized_slot == Some(slot);
    let defs = header_button_defs(pref.kind, app, ui, key, maximized);
    // Header actions sit immediately after the panel name + menu arrow on the
    // left, leaving the right side open except for the slot's 1x1 grip.
    let max_end = slot_rect.right().saturating_sub(2);
    let mut cursor = slot_rect.x.saturating_add(title_w);
    let mut buttons: Vec<(Rect, String, PanelAction, bool)> = Vec::new();
    for (label, action, width, enabled) in defs {
        if width == 0 {
            continue;
        }
        let end = cursor.saturating_add(width);
        if end > max_end {
            break;
        }
        buttons.push((
            Rect::new(cursor, slot_rect.y, width, 1),
            label,
            action,
            enabled,
        ));
        cursor = end;
    }
    let title_clip = TableState::clip_text(&title_text, title_w);
    let title_style = if hovered {
        panel_header_hover_style(p)
    } else {
        panel_header_style(p)
    };
    view.print(slot_rect.x, slot_rect.y, &title_clip, title_style);
    ui.hits.push((
        Rect::new(
            slot_rect.x,
            slot_rect.y,
            title_w.max(1).min(slot_rect.w.saturating_sub(1).max(1)),
            1,
        ),
        Hit::SlotHeader(slot),
    ));
    let hovered_action = ui.hovered_panel_action;
    for (rect, label, action, enabled) in buttons {
        let style = if !enabled {
            Style::new().fg(p.muted).bg(p.header)
        } else if hovered_action == Some((key, action)) {
            panel_header_hover_style(p)
        } else {
            panel_header_style(p)
        };
        view.print_aligned(rect.x, rect.y, rect.w, &label, Align::Center, style);
        if enabled {
            ui.hits.push((rect, Hit::PanelAction { key, action }));
        }
    }

    let body = Rect::new(
        slot_rect.x,
        slot_rect.y.saturating_add(1),
        slot_rect.w,
        slot_rect.h.saturating_sub(1),
    );
    if body.is_empty() || body.w == 0 || body.h == 0 {
        return;
    }
    if !matches!(
        pref.kind,
        PanelKind::Recorder | PanelKind::Calibration | PanelKind::PanelPage
    ) && super::measurement::window_is_disconnected(ui, key)
    {
        let message = " Disconnected — reconnect in Setup → Measurement setup ";
        let y = body.y + body.h / 2;
        view.print(
            body.x + body.w.saturating_sub(text_width(message) as u16) / 2,
            y,
            &TableState::clip_text(message, body.w),
            st(p.muted),
        );
        return;
    }
    let content = if panel_has_filter(pref.kind) {
        if body.h < 2 {
            return;
        }
        let trailing = if pref.kind == PanelKind::Graphic {
            graphic_status_text(app, ui, key, p)
        } else {
            None
        };
        draw_search_row(
            app,
            ui,
            view,
            key,
            Rect::new(body.x, body.y, body.w, 1),
            p,
            trailing
                .as_ref()
                .map(|(text, style)| (text.as_str(), *style)),
        );
        Rect::new(body.x, body.y + 1, body.w, body.h - 1)
    } else {
        body
    };
    if content.is_empty() || content.w == 0 || content.h == 0 {
        return;
    }
    match pref.kind {
        PanelKind::Trace => draw_trace_panel(app, ui, view, key, content, p),
        PanelKind::Messages => draw_messages_panel(app, ui, view, key, content, p),
        PanelKind::Rate => draw_rate_panel(app, ui, view, key, content, p),
        PanelKind::Graphic => draw_graphic_panel(app, ui, view, key, content, p, maximized),
        PanelKind::Values => draw_values_panel(app, ui, view, key, content, p),
        PanelKind::State => draw_state_panel(app, ui, view, key, content, p),
        PanelKind::Statistics => draw_stats_panel(app, ui, view, key, content, p),
        PanelKind::Bus => draw_bus_panel(app, ui, view, key, content, p),
        PanelKind::Spec => draw_spec_panel(app, ui, view, key, content, p),
        PanelKind::SomeIp => draw_someip_panel(app, ui, view, key, content, p),
        PanelKind::Write => draw_write_panel(app, ui, view, key, content, p),
        PanelKind::Recorder => draw_recorder_panel(app, ui, view, key, content, p),
        PanelKind::Calibration => {
            super::calibration::draw_calibration_panel(app, ui, view, key, content, p)
        }
        PanelKind::PanelPage => {
            super::panel::draw_panel_page_slot(app, ui, view, slot, pref.id, content, p)
        }
    }
}

fn draw_recorder_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    content: Rect,
    p: &Palette,
) {
    let Some(recorder) = app
        .snap
        .recorders
        .iter()
        .find(|recorder| recorder.id == key.id)
        .cloned()
    else {
        draw_empty(
            view,
            content,
            "Recorder not found",
            "Open Setup → Measurement setup to manage recorders.",
            p,
        );
        return;
    };
    if content.w < 8 || content.h == 0 {
        return;
    }
    let x = content.x + 1;
    let w = content.w.saturating_sub(2);
    let bottom = content.bottom();
    let warning = Style::new().fg(p.warning).bold();
    let muted = st(p.muted);
    let dim = st(p.dim);
    let mut y = content.y;
    let state = if !recorder.enabled {
        "Disconnected — connect before Start"
    } else if recorder.recording {
        "Recording"
    } else {
        "Connected · idle"
    };
    let state_style = if !recorder.enabled {
        warning
    } else if recorder.recording {
        Style::new().fg(p.error).bold()
    } else {
        Style::new().fg(p.accent).bold()
    };
    let last = if recorder.last_record.is_empty() {
        "nothing written yet"
    } else {
        recorder.last_record.as_str()
    };
    view.print(
        x,
        y,
        &TableState::clip_text(&format!(" State: {state} · Last: {last}"), w),
        state_style,
    );
    y += 1;
    if y < bottom {
        let path = if recorder.record_path.is_empty() {
            "(default file name)"
        } else {
            recorder.record_path.as_str()
        };
        view.print(
            x,
            y,
            &TableState::clip_text(&format!(" File: {path}"), w),
            st(p.text),
        );
        y += 1;
    }
    if y < bottom {
        let filter_id = ui.recorder_filters.get(&key.id).cloned();
        let assigned = filter_id
            .as_deref()
            .map(|id| super::measurement::filter_path_name(&ui.filters, id))
            .unwrap_or_else(|| "none".to_string());
        let branch_off = filter_id
            .as_deref()
            .is_some_and(|id| !super::measurement::filter_branch_enabled(&ui.filters, id));
        let never = if recorder.filter_text.trim().is_empty() {
            "(all frames)"
        } else {
            recorder.filter_text.as_str()
        };
        let line = format!(" Filter: {assigned} · Ids/FR/ETH: {never}");
        view.print(
            x,
            y,
            &TableState::clip_text(&line, w),
            if branch_off || !recorder.enabled {
                warning
            } else {
                muted
            },
        );
        y += 1;
    }
    if y < bottom
        && let Some(filter_id) = ui.recorder_filters.get(&key.id).cloned()
    {
        let effective = super::measurement::filter_branch_text(&ui.filters, &filter_id);
        let effective = if effective.is_empty() {
            "(match everything)".to_string()
        } else {
            effective
        };
        let branch_off = !super::measurement::filter_branch_enabled(&ui.filters, &filter_id);
        view.print(
            x,
            y,
            &TableState::clip_text(&format!(" Effective: {effective}"), w),
            if branch_off { warning } else { muted },
        );
        y += 1;
    }
    if y < bottom {
        let diagnostics = format!(
            " Written: {} · Filtered: {} · Errors: {}{}",
            recorder.frames_written,
            recorder.frames_filtered,
            recorder.write_errors,
            if recorder.last_error.is_empty() {
                String::new()
            } else {
                format!(" · {}", recorder.last_error)
            }
        );
        view.print(
            x,
            y,
            &TableState::clip_text(&diagnostics, w),
            if recorder.write_errors > 0 {
                warning
            } else {
                dim
            },
        );
        y += 1;
    }
    if y < bottom && !recorder.enabled {
        view.print(
            x,
            y,
            &TableState::clip_text(
                " Connect this recorder before starting; it is disconnected.",
                w,
            ),
            dim,
        );
    }
}

fn draw_search_row(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    rect: Rect,
    p: &Palette,
    trailing: Option<(&str, Style)>,
) {
    let _ = app;
    view.fill_bg(rect, p.panel_alt);
    let label = " Search ";
    let label_w = text_width(label) as u16;
    view.print(rect.x, rect.y, label, st(p.muted));
    let scope = panel_scope(key.kind);
    let active_count = ui
        .panel_filters
        .get(&key)
        .map(|filter| filter.rule_count())
        .unwrap_or(0);
    let filter_label = if active_count > 0 {
        format!("Filter {active_count}")
    } else {
        "Filter".to_string()
    };
    let filter_w = if scope.is_some() {
        (text_width(&filter_label) + 2) as u16
    } else {
        0
    };
    let mut right = rect.right();
    if let Some((text, style)) = trailing {
        // Keep one cell of breathing room and never start left of the panel:
        // narrow slots clip the status inside their own search row instead of
        // spilling over the neighbouring panel.
        let max_text_w = rect.w.saturating_sub(1);
        let text_w = (text_width(text) as u16).min(max_text_w);
        if text_w > 0 && right > rect.x.saturating_add(text_w) {
            let x = right.saturating_sub(text_w + 1).max(rect.x);
            view.print(
                x,
                rect.y,
                &TableState::clip_text(text, rect.right().saturating_sub(x)),
                style,
            );
            right = x.saturating_sub(1).max(rect.x);
        }
    }
    let filter_rect = if filter_w > 0 && right > filter_w {
        let x = right.saturating_sub(filter_w);
        right = x.saturating_sub(1);
        Some(Rect::new(x, rect.y, filter_w, 1))
    } else {
        None
    };
    let input_rect = Rect::new(
        rect.x.saturating_add(label_w),
        rect.y,
        right.saturating_sub(rect.x.saturating_add(label_w)),
        1,
    );
    if input_rect.w == 0 {
        return;
    }
    ui.hits.push((input_rect, Hit::Search { key }));
    let query = ui.queries.get(&key).cloned().unwrap_or_default();
    let active = ui
        .active_input
        .as_ref()
        .is_some_and(|(active_key, _)| *active_key == key);
    let options = TextInputOptions::default()
        .styles(
            Style::new().fg(p.text),
            Style::new().fg(p.strong).bg(p.accent_bg),
            Style::new().fg(p.dim),
            Style::new().fg(p.background).bg(p.accent),
        )
        .placeholder(match key.kind {
            PanelKind::Graphic => "filter: name unit bus path",
            PanelKind::Messages => "filter: name id bus data",
            PanelKind::SomeIp => "filter: service method endpoint payload",
            PanelKind::Write => "filter: kind:error 0x100 text",
            PanelKind::Values | PanelKind::State => "filter: signal label bus path unit",
            PanelKind::Statistics => "filter: label bus count avg jitter",
            _ => "filter: id:0x100 name:Engine bus:0 -tx",
        })
        .background(Style::new().fg(p.text).bg(p.input))
        .show_cursor(active);
    if active {
        let (_, input) = ui
            .active_input
            .as_mut()
            .expect("active input checked above");
        input.render(view, input_rect, ui.ticks, &options);
    } else {
        let mut input = TextInputState::with_text(query);
        input.render(view, input_rect, ui.ticks, &options);
    }
    if let Some(filter_rect) = filter_rect {
        let style = if active_count > 0 {
            Style::new().fg(p.background).bg(p.accent).bold()
        } else {
            Style::new().fg(p.text).bg(p.button)
        };
        draw_button(
            ui,
            view,
            filter_rect,
            &filter_label,
            style,
            Some(Hit::PanelFilter { key }),
        );
    }
}

// ---------------------------------------------------------------------------
// Empty state / table helper
// ---------------------------------------------------------------------------

fn draw_empty(view: &mut View<'_>, rect: Rect, title: &str, hint: &str, p: &Palette) {
    if rect.w < 8 || rect.h < 1 {
        return;
    }
    let y = rect.y + rect.h.saturating_sub(2) / 2;
    let title = TableState::clip_text(title, rect.w.saturating_sub(2));
    let tx = rect.x + (rect.w.saturating_sub(text_width(&title) as u16)) / 2;
    view.print(tx, y, &title, Style::new().fg(p.muted).bold());
    if rect.h >= 3 && !hint.is_empty() {
        let hint = TableState::clip_text(hint, rect.w.saturating_sub(2));
        let hx = rect.x + (rect.w.saturating_sub(text_width(&hint) as u16)) / 2;
        view.print(hx, y + 1, &hint, st(p.dim));
    }
}

fn table_columns(kind: PanelKind) -> Vec<TableColumn> {
    let left = |title: &str, width: u16| TableColumn::new(format!(" {title}"), width);
    let right = |title: &str, width: u16| TableColumn::new(format!(" {title}"), width).right();
    match kind {
        PanelKind::Trace => vec![
            right("Time s", 10),
            left("Bus", 5).sortable(false),
            left("ID", 10),
            left("Name", 15),
            left("Dir", 4),
            right("Len", 4),
            left("Data", 25),
        ],
        PanelKind::Messages => vec![
            left("Bus", 5).sortable(false),
            left("Addr", 10),
            left("Name", 16),
            right("Count", 7),
            right("Cycle", 8),
            right("Len", 4),
            // One leading cell plus eight uppercase hex bytes with spaces
            // ("AA BB CC DD EE FF 00 11") = 23 chars, with a spare cell:
            // 25 cells keeps classic 8-byte payloads readable and longer
            // CAN FD payloads visibly truncated.
            left("Data", 25),
        ],
        PanelKind::Statistics => vec![
            left("Label", 20),
            left("Bus", 5),
            right("Count", 7),
            right("Min ms", 7),
            right("Avg ms", 7),
            right("Max ms", 7),
            right("Jitter", 7),
            right("Share", 6),
            right("Len", 4),
        ],
        PanelKind::Spec => vec![
            left("Name", 15),
            left("Addr", 9),
            left("Bus", 5),
            left("Rule", 12),
            right("Declared", 9),
            right("Measured", 9),
            right("Count", 6),
            right("First", 8),
            right("Last", 8),
        ],
        PanelKind::SomeIp => vec![
            right("Time s", 11),
            left("Bus", 5),
            left("Dir", 4),
            left("Service", 8),
            left("Method", 8),
            left("Type", 12),
            left("Endpoint", 20),
            left("Fields", 24),
            left("SD", 16),
        ],
        _ => vec![left("Value", 20)],
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_data_table(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    kind: PanelKind,
    area: Rect,
    row_count: usize,
    cell: &dyn Fn(usize, usize) -> (String, Style),
    span_row: Option<&dyn Fn(usize) -> Option<(String, Style)>>,
    empty_title: &str,
    empty_hint: &str,
    p: &Palette,
) {
    view.fill_bg(area, p.table_row);
    if area.is_empty() {
        return;
    }
    let tstyle = table_style();
    let table = ui
        .tables
        .entry(key)
        .or_insert_with(|| TableState::new(table_columns(kind)));
    table.set_row_count(row_count);
    let layout = table.layout(area);
    let visible_cols = table.visible_columns(&layout);
    let columns = table.columns().to_vec();
    table.render_rows(view, &layout, &tstyle);
    for row in table.visible_rows() {
        if let Some((text, base)) = span_row.and_then(|span| span(row))
            && let Some(span) = table.row_span_rect(&layout, row)
        {
            let padded = format!(" {text}");
            let clipped = TableState::clip_text(&padded, span.w);
            let eff = table.cell_style(row, usize::MAX, base, &tstyle);
            view.print(span.x, span.y, &clipped, eff);
            continue;
        }
        for &col in &visible_cols {
            let Some(cr) = table.cell_rect(&layout, row, col) else {
                continue;
            };
            let (text, base) = cell(row, col);
            let padded = format!(" {text}");
            let clipped = TableState::clip_text(&padded, cr.w);
            let eff = table.cell_style(row, col, base, &tstyle);
            let align = columns
                .get(col)
                .map(|column| column.align)
                .unwrap_or(Align::Left);
            view.print_aligned(cr.x, cr.y, cr.w, &clipped, align, eff);
        }
    }
    table.render_header(view, &layout, &tstyle);
    table.render_scrollbars(view, &layout, &tstyle);
    if row_count == 0 {
        draw_empty(view, layout.body, empty_title, empty_hint, p);
    }
    ui.table_areas.insert(key, area);
}

fn sort_rows<T, F>(rows: &mut [T], sort: Option<SortState>, compare: F)
where
    F: Fn(&T, &T) -> std::cmp::Ordering,
{
    let Some(sort) = sort else {
        return;
    };
    rows.sort_by(|a, b| {
        let order = compare(a, b);
        if sort.ascending {
            order
        } else {
            order.reverse()
        }
    });
}

fn compare_text(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}

fn compare_num(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => a.total_cmp(&b),
        _ => a.cmp(b),
    }
}

// ---------------------------------------------------------------------------
// Trace / Messages / Statistics / Spec / SOME/IP tables
// ---------------------------------------------------------------------------

fn draw_trace_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let query = panel_queries(ui, key);
    let filter_sig = window_filter_signature(ui, key);
    let mfilter = window_filter(ui, key).unwrap_or_default();
    let advanced = ui.panel_filters.get(&key);
    let advanced_key = advanced
        .map(|filter| serde_json::to_string(filter).unwrap_or_default())
        .unwrap_or_default();
    let build_rows = || {
        let mut rows = model::build_trace_rows(app, &query, 50_000);
        if !mfilter.is_empty() {
            rows.retain(|row| mfilter.matches(trace_filter_target(row)));
        }
        if let Some(filter) = advanced {
            rows.retain(|row| filter::matches_trace(filter, row));
        }
        rows
    };
    let mut fingerprint = model::trace_fingerprint(app, &query);
    fingerprint.7 = format!("{}\u{1f}{filter_sig}\u{1f}{advanced_key}", fingerprint.7);
    let mut cache = ui
        .trace_cache
        .remove(&key)
        .filter(|cache| cache.fingerprint == fingerprint)
        .unwrap_or_else(|| TraceCache {
            sort: None,
            fingerprint,
            rows: build_rows(),
        });
    let sort = ui.tables.get(&key).and_then(|table| table.sort());
    if cache.sort != sort {
        match sort {
            Some(sort) => {
                let col = sort.col;
                cache.rows.sort_by(|a, b| {
                    let order = trace_cell_text(a, col).cmp(&trace_cell_text(b, col));
                    if sort.ascending {
                        order
                    } else {
                        order.reverse()
                    }
                });
            }
            None => cache.rows = build_rows(),
        }
        cache.sort = sort;
    }
    let row_count = cache.rows.len();
    let row_data = &cache.rows;
    let cell = |row: usize, col: usize| -> (String, Style) {
        let Some(r) = row_data.get(row) else {
            return (String::new(), st(p.text));
        };
        match col {
            0 => (format!("{:.6}", r.t_us as f64 / 1e6), st(p.muted)),
            1 => (
                r.bus_name.clone(),
                Style::new().fg(bus_kind_color(p, r.kind)),
            ),
            2 => {
                let tag = if r.kind == "can" {
                    if r.fd {
                        if r.brs { " FD·B" } else { " FD" }
                    } else {
                        ""
                    }
                } else {
                    ""
                };
                (format!("{}{}", r.addr, tag), Style::new().fg(p.text).bold())
            }
            3 => (r.name.clone(), st(p.text)),
            4 => (
                r.dir.to_string(),
                st(role_color(
                    p,
                    if r.dir == "Tx" { Role::Tx } else { Role::Rx },
                )),
            ),
            5 => (r.len.to_string(), st(p.text)),
            _ => (r.data.clone(), st(p.muted)),
        }
    };
    let (title, hint) = if query.trim().is_empty() {
        (
            "No frames yet",
            "Open a recording or Start a measurement to fill the Trace.",
        )
    } else {
        (
            "No frames match the filter",
            "Try a different quick query, e.g. id:0x100 name:Engine -tx.",
        )
    };
    draw_data_table(
        ui,
        view,
        key,
        PanelKind::Trace,
        area,
        row_count,
        &cell,
        None,
        title,
        hint,
        p,
    );
    ui.trace_cache.insert(key, cache);
}

fn trace_cell_text(row: &TraceRow, col: usize) -> String {
    match col {
        0 => format!("{:020}", row.t_us),
        1 => row.bus_name.clone(),
        2 => row.addr.clone(),
        3 => row.name.clone(),
        4 => row.dir.to_string(),
        5 => row.len.to_string(),
        _ => row.data.clone(),
    }
}

#[derive(Clone, Copy)]
struct SignalRowLayout {
    name_w: usize,
    value_w: usize,
    unit_w: usize,
    raw_w: usize,
}

fn draw_messages_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let query = panel_queries(ui, key);
    let mut rows = model::messages(app, &query);
    if let Some(mfilter) = window_filter(ui, key)
        && !mfilter.is_empty()
    {
        rows.retain(|row| mfilter.matches(message_filter_target(row)));
    }
    if let Some(filter) = ui.panel_filters.get(&key) {
        rows.retain(|row| filter::matches_message(filter, row));
    }
    let sort = ui.tables.get(&key).and_then(|table| table.sort());
    sort_rows(
        &mut rows,
        sort,
        |a: &MessageRow, b: &MessageRow| match sort {
            Some(s) if s.col == 0 => compare_text(&a.bus_name, &b.bus_name),
            Some(s) if s.col == 1 => compare_text(&a.addr, &b.addr),
            Some(s) if s.col == 2 => compare_text(&a.name, &b.name),
            Some(s) if s.col == 3 => a.count.cmp(&b.count),
            Some(s) if s.col == 4 => a.cycle_ms.total_cmp(&b.cycle_ms),
            Some(s) if s.col == 5 => a.len.cmp(&b.len),
            _ => compare_text(&a.data, &b.data),
        },
    );
    let display: Vec<MessageDisplay> = message_display_rows(app, &rows);
    let row_count = display.len();
    let mut span_layouts = vec![None; display.len()];
    let mut cursor = 0usize;
    while cursor < display.len() {
        let Some(child) = display[cursor].child else {
            cursor += 1;
            continue;
        };
        let _ = child;
        let msg = display[cursor].msg;
        let start = cursor;
        let mut name_w = 1usize;
        let mut value_w = 1usize;
        let mut unit_w = 0usize;
        let mut raw_w = 1usize;
        while cursor < display.len()
            && display[cursor].msg == msg
            && let Some(child) = display[cursor].child
        {
            if let Some(signal) = rows.get(msg).and_then(|row| row.signals.get(child)) {
                name_w = name_w.max(usize::from(text_width(&signal.name)));
                value_w = value_w.max(usize::from(text_width(&signal.value)));
                unit_w = unit_w.max(usize::from(text_width(&signal.unit)));
                raw_w = raw_w.max(signal.raw.to_string().len());
            }
            cursor += 1;
        }
        let layout = SignalRowLayout {
            name_w,
            value_w,
            unit_w,
            raw_w,
        };
        for slot in &mut span_layouts[start..cursor] {
            *slot = Some(layout);
        }
    }
    let span_row = |row: usize| -> Option<(String, Style)> {
        let entry = display.get(row)?;
        let child = entry.child?;
        let signal = rows.get(entry.msg)?.signals.get(child)?;
        let layout = span_layouts.get(row).copied().flatten()?;
        let raw = signal.raw.to_string();
        let mut line = format!(
            "  ↳ {:name_w$} = {:>value_w$} {:unit_w$}  raw {:>raw_w$}",
            signal.name,
            signal.value,
            signal.unit,
            raw,
            name_w = layout.name_w,
            value_w = layout.value_w,
            unit_w = layout.unit_w,
            raw_w = layout.raw_w,
        );
        if let Some(label) = signal
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
        {
            line.push_str("  · ");
            line.push_str(label);
        }
        Some((line, st(p.text)))
    };
    let cell = |row: usize, col: usize| -> (String, Style) {
        let Some(entry) = display.get(row) else {
            return (String::new(), st(p.text));
        };
        if entry.child.is_some() {
            return (String::new(), st(p.text));
        }
        let msg = &rows[entry.msg];
        match col {
            0 => (
                msg.bus_name.clone(),
                Style::new().fg(bus_kind_color(p, msg.kind)),
            ),
            1 => (msg.addr.clone(), Style::new().fg(p.text).bold()),
            2 => {
                let marker = if msg.signal_count == 0 {
                    " "
                } else if app.expanded_messages.contains(&msg.key) {
                    "▾"
                } else {
                    "▸"
                };
                (format!("{marker} {}", msg.name), st(p.text))
            }
            3 => (msg.count.to_string(), st(p.text)),
            4 => (
                if msg.count >= 2 {
                    format!("{:.2}", msg.cycle_ms)
                } else {
                    "-".to_string()
                },
                st(p.text),
            ),
            5 => (msg.len.to_string(), st(p.text)),
            _ => (
                match &msg.e2e {
                    Some(e2e) => format!("{}  {e2e}", msg.data),
                    None => msg.data.clone(),
                },
                st(p.muted),
            ),
        }
    };
    let (title, hint) = if query.trim().is_empty() {
        (
            "No messages yet",
            "Start a measurement to collect per-ID counts, cycle and payload.",
        )
    } else {
        (
            "No messages match the filter",
            "Try a different name, ID, bus or payload substring.",
        )
    };
    draw_data_table(
        ui,
        view,
        key,
        PanelKind::Messages,
        area,
        row_count,
        &cell,
        Some(&span_row),
        title,
        hint,
        p,
    );
    draw_changed_message_bytes(ui, view, key, area, &rows, &display, p);
}

fn push_clipped_span(
    spans: &mut Vec<(String, Style)>,
    remaining: &mut u16,
    text: &str,
    style: Style,
) {
    if *remaining == 0 || text.is_empty() {
        return;
    }
    let clipped = TableState::clip_text(text, *remaining);
    if clipped.is_empty() {
        return;
    }
    let width = text_width(&clipped) as u16;
    *remaining = (*remaining).saturating_sub(width);
    if let Some((last, last_style)) = spans.last_mut()
        && *last_style == style
    {
        last.push_str(&clipped);
    } else {
        spans.push((clipped, style));
    }
}

/// Repaints the Data cell of CAN Messages rows whose latest payload differs
/// from the previous frame, styling changed bytes with the theme accent while
/// preserving the row/selection background, column clipping and E2E suffix.
fn draw_changed_message_bytes(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    rows: &[MessageRow],
    display: &[MessageDisplay],
    p: &Palette,
) {
    let Some(table) = ui.tables.get_mut(&key) else {
        return;
    };
    let layout = table.layout(area);
    let style = table_style();
    let base = st(p.muted);
    for row in table.visible_rows() {
        let Some(entry) = display.get(row) else {
            continue;
        };
        if entry.child.is_some() {
            continue;
        }
        let Some(msg) = rows.get(entry.msg) else {
            continue;
        };
        if msg.kind != "can" || msg.changed_mask == 0 || msg.data.is_empty() {
            continue;
        }
        let Some(cell_rect) = table.cell_rect(&layout, row, 6) else {
            continue;
        };
        if cell_rect.is_empty() {
            continue;
        }
        let eff = table.cell_style(row, 6, base, &style);
        let changed = eff.fg(p.accent).bold();
        let mut spans: Vec<(String, Style)> = Vec::new();
        let mut remaining = cell_rect.w;
        push_clipped_span(&mut spans, &mut remaining, " ", eff);
        for (byte, token) in msg.data.split(' ').enumerate() {
            if byte > 0 {
                push_clipped_span(&mut spans, &mut remaining, " ", eff);
            }
            let byte_style =
                if byte < u64::BITS as usize && (msg.changed_mask & (1u64 << byte)) != 0 {
                    changed
                } else {
                    eff
                };
            push_clipped_span(&mut spans, &mut remaining, token, byte_style);
        }
        if let Some(e2e) = &msg.e2e {
            push_clipped_span(&mut spans, &mut remaining, "  ", eff);
            push_clipped_span(&mut spans, &mut remaining, e2e, eff);
        }
        if spans.is_empty() {
            continue;
        }
        let refs: Vec<(&str, Style)> = spans
            .iter()
            .map(|(text, style)| (text.as_str(), *style))
            .collect();
        let _ = view.print_spans(cell_rect.x, cell_rect.y, &refs);
    }
}

fn draw_stats_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let mut rows = model::stats_rows(app);
    let query = panel_queries(ui, key).trim().to_lowercase();
    if !query.is_empty() {
        rows.retain(|row| {
            row.label.to_lowercase().contains(&query) || row.bus.to_lowercase().contains(&query)
        });
    }
    if let Some(filter) = ui.panel_filters.get(&key) {
        rows.retain(|row| filter::matches_stats(filter, row));
    }
    let sort = ui.tables.get(&key).and_then(|table| table.sort());
    sort_rows(&mut rows, sort, |a: &StatsRow, b: &StatsRow| match sort {
        Some(s) => match s.col {
            0 => compare_text(&a.label, &b.label),
            1 => compare_text(&a.bus, &b.bus),
            2 => a.count.cmp(&b.count),
            3 => compare_num(&a.min_ms, &b.min_ms),
            4 => compare_num(&a.avg_ms, &b.avg_ms),
            5 => compare_num(&a.max_ms, &b.max_ms),
            6 => compare_num(&a.jitter_ms, &b.jitter_ms),
            7 => compare_num(a.share.trim_end_matches('%'), b.share.trim_end_matches('%')),
            _ => a.len.cmp(&b.len),
        },
        None => std::cmp::Ordering::Equal,
    });
    let row_count = rows.len();
    let cell = |row: usize, col: usize| -> (String, Style) {
        let Some(r) = rows.get(row) else {
            return (String::new(), st(p.text));
        };
        match col {
            0 => (r.label.clone(), st(p.text)),
            1 => (r.bus.clone(), st(p.muted)),
            2 => (r.count.to_string(), Style::new().fg(p.strong).bold()),
            3 => (r.min_ms.clone(), st(p.text)),
            4 => (r.avg_ms.clone(), st(p.text)),
            5 => (r.max_ms.clone(), st(p.text)),
            6 => (r.jitter_ms.clone(), st(p.text)),
            7 => (r.share.clone(), st(p.muted)),
            _ => (r.len.to_string(), st(p.muted)),
        }
    };
    draw_data_table(
        ui,
        view,
        key,
        PanelKind::Statistics,
        area,
        row_count,
        &cell,
        None,
        "No message statistics yet",
        "Start a measurement; cycle, jitter and share accumulate per message.",
        p,
    );
}

fn draw_spec_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let mut table_area = area;
    if ui.spec_rules.is_some() && !area.is_empty() {
        let rules_h = 4.min(area.h);
        draw_spec_rules_inline(ui, view, key, Rect::new(area.x, area.y, area.w, rules_h), p);
        table_area = Rect::new(
            area.x,
            area.y.saturating_add(rules_h),
            area.w,
            area.h.saturating_sub(rules_h),
        );
    }
    if table_area.is_empty() {
        return;
    }
    let mut rows = model::spec_rows(app);
    let sort = ui.tables.get(&key).and_then(|table| table.sort());
    sort_rows(
        &mut rows,
        sort,
        |a: &SpecRowView, b: &SpecRowView| match sort {
            Some(s) => match s.col {
                0 => compare_text(&a.name, &b.name),
                1 => compare_text(&a.addr, &b.addr),
                2 => compare_text(&a.bus, &b.bus),
                3 => compare_text(a.rule, b.rule),
                4 => compare_num(&a.declared, &b.declared),
                5 => compare_num(&a.measured, &b.measured),
                6 => a.count.cmp(&b.count),
                7 => compare_text(&a.first, &b.first),
                _ => compare_text(&a.last, &b.last),
            },
            None => std::cmp::Ordering::Equal,
        },
    );
    let row_count = rows.len();
    let cell = |row: usize, col: usize| -> (String, Style) {
        let Some(r) = rows.get(row) else {
            return (String::new(), st(p.text));
        };
        match col {
            0 => (r.name.clone(), Style::new().fg(p.text).bold()),
            1 => (r.addr.clone(), st(p.text)),
            2 => (r.bus.clone(), st(p.muted)),
            3 => (r.rule.to_string(), Style::new().fg(p.warning)),
            4 => (r.declared.clone(), st(p.muted)),
            5 => (r.measured.clone(), st(p.text)),
            6 => (r.count.to_string(), st(p.text)),
            7 => (r.first.clone(), st(p.muted)),
            _ => (r.last.clone(), st(p.muted)),
        }
    };
    let hint = format!(
        "Tolerance {}% · grace {}x · use Rules in the Spec header.",
        app.spec_tol_pct, app.spec_grace
    );
    draw_data_table(
        ui,
        view,
        key,
        PanelKind::Spec,
        table_area,
        row_count,
        &cell,
        None,
        "No violations",
        &hint,
        p,
    );
}

fn draw_spec_rules_inline(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    view.fill_bg(area, p.panel_alt);
    let ticks = ui.ticks;
    let Some(mut editor) = ui.spec_rules.take() else {
        return;
    };
    let labels = [" Tolerance % ", " Grace cycles "];
    for (line, label) in labels.into_iter().enumerate() {
        if line as u16 >= area.h {
            break;
        }
        let y = area.y + line as u16;
        let row = Rect::new(area.x, y, area.w, 1);
        let label_w = text_width(label) as u16;
        view.print(
            row.x,
            row.y,
            &TableState::clip_text(label, row.w),
            st(p.muted),
        );
        if row.w > label_w {
            let input_rect =
                Rect::new(row.x + label_w, row.y, row.w.saturating_sub(label_w + 1), 1);
            let active = editor.editing && editor.focus == line;
            let input = if line == 0 {
                &mut editor.tolerance
            } else {
                &mut editor.grace
            };
            input.set_focused(active);
            let options = TextInputOptions::default()
                .styles(
                    Style::new().fg(p.text),
                    Style::new().fg(p.strong).bg(p.accent_bg),
                    Style::new().fg(p.dim),
                    Style::new().fg(p.background).bg(p.accent),
                )
                .placeholder(if line == 0 { "0..100" } else { "1..1000" })
                .background(Style::new().fg(p.text).bg(p.input));
            input.render(view, input_rect, ticks, &options);
            ui.hits.push((
                input_rect,
                Hit::PanelAction {
                    key,
                    action: PanelAction::SpecRulesFocus(line),
                },
            ));
        }
    }
    if area.h >= 3 {
        let error = editor.error.clone();
        let text = if error.is_empty() {
            " Tolerance %: cycle deviation; Grace cycles: silent periods before Missing."
                .to_string()
        } else {
            format!(" {error}")
        };
        view.print(
            area.x,
            area.y + 2,
            &TableState::clip_text(&text, area.w),
            if error.is_empty() {
                st(p.muted)
            } else {
                Style::new().fg(p.error)
            },
        );
    }
    if area.h >= 4 {
        let y = area.y + 3;
        let mut x = area.right().saturating_sub(1);
        for (label, action, primary) in [
            ("Apply", PanelAction::SpecRulesApply, true),
            ("Cancel", PanelAction::SpecRulesCancel, false),
        ] {
            let btn_w = (text_width(label) + 2) as u16;
            if x < area.x + btn_w {
                break;
            }
            x = x.saturating_sub(btn_w);
            draw_button(
                ui,
                view,
                Rect::new(x, y, btn_w, 1),
                label,
                if primary {
                    Style::new().fg(p.background).bg(p.accent).bold()
                } else {
                    Style::new().fg(p.text).bg(p.button)
                },
                Some(Hit::PanelAction { key, action }),
            );
            x = x.saturating_sub(1);
        }
    }
    ui.spec_rules = Some(editor);
}

fn draw_someip_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let query = panel_queries(ui, key).trim().to_lowercase();
    let mut rows: Vec<SomeIpRow> = model::someip_rows(app);
    if !query.is_empty() {
        rows.retain(|row| {
            format!(
                "eth{} {} {:04X} {:04X} {} {} {} {} {}",
                row.bus,
                row.dir,
                row.service,
                row.method,
                model::someip_kind_label(row.kind),
                row.src,
                row.dst,
                row.fields,
                row.sd
            )
            .to_lowercase()
            .contains(&query)
        });
    }
    let sort = ui.tables.get(&key).and_then(|table| table.sort());
    sort_rows(&mut rows, sort, |a: &SomeIpRow, b: &SomeIpRow| match sort {
        Some(s) => match s.col {
            0 => a.t_us.cmp(&b.t_us),
            1 => a.bus.cmp(&b.bus),
            2 => compare_text(a.dir, b.dir),
            3 => a.service.cmp(&b.service),
            4 => a.method.cmp(&b.method),
            5 => compare_text(
                model::someip_kind_label(a.kind),
                model::someip_kind_label(b.kind),
            ),
            6 => compare_text(
                &format!("{} → {}", a.src, a.dst),
                &format!("{} → {}", b.src, b.dst),
            ),
            7 => compare_text(&a.fields, &b.fields),
            _ => compare_text(&a.sd, &b.sd),
        },
        None => std::cmp::Ordering::Equal,
    });
    let row_count = rows.len();
    let cell = |row: usize, col: usize| -> (String, Style) {
        let Some(r) = rows.get(row) else {
            return (String::new(), st(p.text));
        };
        match col {
            0 => (format!("{:.6}", r.t_us as f64 / 1e6), st(p.muted)),
            1 => (
                format!("ETH{}", r.bus),
                Style::new().fg(bus_kind_color(p, "ethernet")),
            ),
            2 => (
                r.dir.to_string(),
                st(role_color(
                    p,
                    if r.dir == "Tx" { Role::Tx } else { Role::Rx },
                )),
            ),
            3 => (
                format!("0x{:04X}", r.service),
                Style::new().fg(p.text).bold(),
            ),
            4 => (format!("0x{:04X}", r.method), st(p.text)),
            5 => (model::someip_kind_label(r.kind).to_string(), st(p.text)),
            6 => (format!("{} → {}", r.src, r.dst), st(p.muted)),
            7 => (r.fields.clone(), st(p.text)),
            _ => (r.sd.clone(), st(p.muted)),
        }
    };
    let (title, hint) = if query.is_empty() {
        (
            "No SOME/IP traffic yet",
            "Load an Ethernet ARXML and capture or replay SOME/IP traffic.",
        )
    } else {
        (
            "No SOME/IP events match the filter",
            "Try a service, method, endpoint or payload substring.",
        )
    };
    draw_data_table(
        ui,
        view,
        key,
        PanelKind::SomeIp,
        area,
        row_count,
        &cell,
        None,
        title,
        hint,
        p,
    );
}

// ---------------------------------------------------------------------------
// Custom panels: Values / State / Graphic / Rate / Bus load / Write
// ---------------------------------------------------------------------------

fn draw_values_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let window = instance_index(app, PanelKind::Values, key.id).unwrap_or(0);
    let query = panel_queries(ui, key);
    let mut data = model::values_view(app, window, &query);
    if let Some(mfilter) = window_filter(ui, key)
        && !mfilter.is_empty()
    {
        data.rows
            .retain(|card| mfilter.matches(signal_filter_target(app, &card.key)));
    }
    let filtered = !query.trim().is_empty()
        || ui
            .panel_filters
            .get(&key)
            .is_some_and(|filter| filter.is_active())
        || window_filter(ui, key).is_some_and(|filter| !filter.is_empty());
    if let Some(filter) = ui.panel_filters.get(&key) {
        data.rows
            .retain(|card| filter::matches_value_card(filter, card));
    }
    if data.rows.is_empty() {
        if filtered {
            draw_empty(
                view,
                area,
                "No signals match the filter",
                "Clear or adjust the quick search and Filter conditions.",
                p,
            );
        } else {
            draw_empty(
                view,
                area,
                "No signals yet",
                "Click + Add to watch live, raw and scaled values.",
                p,
            );
        }
        return;
    }
    let columns = if data.columns >= 2 && area.w >= 44 {
        2
    } else {
        1
    };
    let card_h = 3;
    let groups: Vec<Vec<(usize, &ValueCard)>> = data
        .rows
        .iter()
        .enumerate()
        .collect::<Vec<_>>()
        .chunks(columns)
        .map(|chunk| chunk.to_vec())
        .collect();
    let scrollbar_w = 1u16;
    let content_w = area.w.saturating_sub(scrollbar_w);
    let (offset, visible, can_scroll) = {
        let scroll = ui.scrolls.entry(key).or_default();
        scroll.set_len(groups.len());
        scroll.set_viewport(area.h / card_h);
        (scroll.offset(), scroll.visible_range(), scroll.can_scroll())
    };
    view.fill_bg(area, p.table_row);
    let col_w = content_w.saturating_sub(columns.saturating_sub(1) as u16) / columns as u16;
    for (row_index, group) in groups
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = area.y + (row_index - offset) as u16 * card_h;
        if y >= area.bottom() {
            break;
        }
        for (col, (card_index, card)) in group.iter().enumerate() {
            let x = area.x + col as u16 * (col_w + 1);
            let card_rect = Rect::new(
                x,
                y,
                col_w.min(area.right().saturating_sub(x)),
                card_h.min(area.bottom().saturating_sub(y)),
            );
            if card_rect.w < 6 || card_rect.h == 0 {
                continue;
            }
            draw_value_card(ui, view, key, *card_index, card, card_rect, p);
        }
    }
    if can_scroll && let Some(scroll) = ui.scrolls.get(&key) {
        scroll.draw_scrollbar(
            view,
            Rect::new(area.right() - 1, area.y, 1, area.h),
            &p.scrollbar_style(),
        );
    }
}

fn draw_value_card(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    card_index: usize,
    card: &ValueCard,
    rect: Rect,
    p: &Palette,
) {
    view.fill_bg(rect, p.panel_alt);
    // Distinct header strip so the label/stats row reads separately from the
    // big value below.
    view.fill_bg(Rect::new(rect.x, rect.y, rect.w, 1), p.header);
    ui.hits.push((
        rect,
        Hit::Row {
            key,
            index: card_index,
        },
    ));
    let label = if card.label.is_empty() {
        &card.name
    } else {
        &card.label
    };
    let value_color = if card.has_value {
        card.band_slot()
            .map(|slot| p.series[slot % p.series.len()])
            .unwrap_or(p.accent)
    } else {
        p.dim
    };
    let value_text = if card.has_value {
        card.value_text.as_str()
    } else {
        "-"
    };
    if rect.h >= 3 {
        // Compact three-row card: header line carries the label plus either
        // raw/min/max with unit or the value bar; the two rows below hold
        // the big number.
        let inner_x = rect.x + 1;
        let inner_w = rect.w.saturating_sub(2);
        let has_bar = card.bar != ValueBar::None && card.has_value;
        let mut label_right = inner_x + inner_w;
        if has_bar {
            let bar_w = (inner_w / 3).clamp(8, 14).min(inner_w.saturating_sub(8));
            if bar_w >= 6 {
                let bar_x = inner_x + inner_w - bar_w;
                draw_value_bar(
                    view,
                    Rect::new(bar_x, rect.y, bar_w, 1),
                    card,
                    value_color,
                    p,
                );
                label_right = bar_x.saturating_sub(1);
            }
            if !card.unit.is_empty() && label_right > inner_x {
                let unit_w = text_width(&card.unit).min(inner_w / 4) as u16;
                let budget = label_right.saturating_sub(inner_x);
                if unit_w > 0 && budget > unit_w + 4 {
                    let unit_x = label_right - unit_w;
                    view.print_aligned(
                        unit_x,
                        rect.y,
                        unit_w,
                        &card.unit,
                        Align::Right,
                        st(p.muted),
                    );
                    label_right = unit_x.saturating_sub(1);
                }
            }
        } else {
            let meta = match card.unit.is_empty() {
                true => format!("raw {}  min {}  max {}", card.raw, card.min, card.max),
                false => format!(
                    "raw {}  min {}  max {}  {}",
                    card.raw, card.min, card.max, card.unit
                ),
            };
            let max_meta = inner_w.saturating_sub(8);
            let meta_w = text_width(&meta).min(max_meta) as u16;
            if meta_w > 0 {
                let meta_x = inner_x + inner_w - meta_w;
                view.print_aligned(
                    meta_x,
                    rect.y,
                    meta_w,
                    &TableState::clip_text(&meta, meta_w),
                    Align::Right,
                    st(p.muted),
                );
                label_right = meta_x.saturating_sub(1);
            }
        }
        let label_w = label_right.saturating_sub(inner_x + 1);
        if label_w > 0 {
            view.print(
                inner_x,
                rect.y,
                &TableState::clip_text(label, label_w),
                Style::new().fg(p.strong).bold(),
            );
        }
        let value_rect = Rect::new(inner_x, rect.y + 1, inner_w, rect.h - 1);
        if value_rect.w > 3 {
            view.big_text(
                value_rect,
                value_text,
                Style::new().fg(value_color).bold(),
                &BigTextOptions::new()
                    .align(Align::Right)
                    .valign(VAlign::Middle),
            );
        }
        return;
    }
    if rect.h == 2 {
        let unit_w = text_width(&card.unit).min(rect.w / 3) as u16;
        let label_w = rect.w.saturating_sub(unit_w + 2);
        view.print(
            rect.x + 1,
            rect.y,
            &TableState::clip_text(label, label_w),
            Style::new().fg(p.strong).bold(),
        );
        if !card.unit.is_empty() && unit_w > 0 {
            view.print_aligned(
                rect.x + rect.w.saturating_sub(unit_w + 1),
                rect.y,
                unit_w,
                &card.unit,
                Align::Right,
                st(p.muted),
            );
        }
        let value = format!("{value_text} {}", card.unit);
        view.print_aligned(
            rect.x,
            rect.y + 1,
            rect.w.saturating_sub(1),
            &TableState::clip_text(&value, rect.w),
            Align::Right,
            Style::new().fg(value_color).bold(),
        );
        return;
    }
    let value = format!("{value_text} {}", card.unit);
    let value_w = text_width(&value) as u16;
    let label_w = rect.w.saturating_sub(value_w + 2);
    if label_w > 0 {
        view.print(
            rect.x + 1,
            rect.y,
            &TableState::clip_text(label, label_w),
            Style::new().fg(p.strong).bold(),
        );
    }
    view.print_aligned(
        rect.x,
        rect.y,
        rect.w.saturating_sub(1),
        &TableState::clip_text(&value, rect.w),
        Align::Right,
        Style::new().fg(value_color).bold(),
    );
}

fn draw_value_bar(view: &mut View<'_>, rect: Rect, card: &ValueCard, color: Color, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let frac = card.frac.clamp(0.0, 1.0) as f32;
    BarStyle::new(Fill::new(p.border_soft), Fill::new(color))
        .inset(0.28)
        .draw_progress(view, rect, BarOrientation::Horizontal, frac);
    let text = format!("{:.0}%", frac * 100.0);
    if usize::from(rect.w) > text.len() + 2 {
        view.print(rect.x + 1, rect.y, &text, Style::new().fg(p.strong).bold());
    }
}

fn draw_state_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let window = instance_index(app, PanelKind::State, key.id).unwrap_or(0);
    let query = panel_queries(ui, key);
    let needle = query.trim().to_lowercase();
    let mut data = model::state_view(app, window);
    if let Some(mfilter) = window_filter(ui, key)
        && !mfilter.is_empty()
    {
        data.rows
            .retain(|row| mfilter.matches(signal_filter_target(app, &row.key)));
    }
    if !needle.is_empty() {
        data.rows.retain(|row| {
            row.name.to_lowercase().contains(&needle)
                || row.bus.to_lowercase().contains(&needle)
                || row.path.to_lowercase().contains(&needle)
                || row.unit.to_lowercase().contains(&needle)
        });
    }
    let filtered = !needle.is_empty()
        || ui
            .panel_filters
            .get(&key)
            .is_some_and(|filter| filter.is_active())
        || window_filter(ui, key).is_some_and(|filter| !filter.is_empty());
    if let Some(filter) = ui.panel_filters.get(&key) {
        data.rows
            .retain(|row| filter::matches_state_row(filter, row));
    }
    if data.rows.is_empty() {
        if filtered {
            draw_empty(
                view,
                area,
                "No signals match the filter",
                "Clear or adjust the quick search and Filter conditions.",
                p,
            );
        } else {
            draw_empty(
                view,
                area,
                "No signals yet",
                "Click + Add to watch a signal's history as state bands.",
                p,
            );
        }
        return;
    }
    let row_h = 2u16;
    let scroll = ui.scrolls.entry(key).or_default();
    scroll.set_len(data.rows.len());
    scroll.set_viewport(area.h / row_h);
    view.fill_bg(area, p.table_row);
    let visible = scroll.visible_range();
    let strip_w = area.w.saturating_sub(1);
    for (index, row) in data
        .rows
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = area.y + (index - visible.start) as u16 * row_h;
        if y >= area.bottom() {
            break;
        }
        let row_rect = Rect::new(area.x, y, area.w, row_h.min(area.bottom() - y));
        ui.hits.push((row_rect, Hit::Row { key, index }));
        let name = format!(" {}  {}", row.name, row.bus);
        let current_w = text_width(&row.current).min(area.w / 3) as u16;
        let name_w = area.w.saturating_sub(current_w + 3);
        view.print(
            area.x,
            y,
            &TableState::clip_text(&name, name_w),
            Style::new().fg(p.strong).bold(),
        );
        view.print_aligned(
            area.x + area.w.saturating_sub(current_w + 1),
            y,
            current_w,
            &row.current,
            Align::Right,
            Style::new().fg(p.accent).bold(),
        );
        if row_rect.h >= 2 && strip_w > 2 {
            let strip = Rect::new(area.x + 1, y + 1, strip_w, 1);
            view.fill_bg(strip, p.state_bg);
            let distinct: std::collections::HashSet<&str> =
                row.bands.iter().map(|band| band.label.as_str()).collect();
            let mut chart = view.vector(strip);
            if distinct.len() > p.state_series.len() {
                chart.fill_rect(0.0, 0.0, strip.w as f32, 1.0, Fill::new(p.state_neutral));
            } else {
                for band in &row.bands {
                    let x = band.start as f32 * strip.w as f32;
                    let bw = ((band.end - band.start) as f32 * strip.w as f32).max(1.0);
                    let color = p.state_series[band.color % p.state_series.len()];
                    chart.fill_rect(
                        x,
                        0.0,
                        bw.min(strip.w as f32 - x).max(1.0),
                        1.0,
                        Fill::new(color).alpha(0.82),
                    );
                }
            }
            for band in &row.bands {
                let start_x = band.start * strip.w as f64;
                let width_cells = (band.end - band.start) * strip.w as f64;
                let label_w = text_width(&band.label) as f64 + 1.0;
                if width_cells >= label_w + 2.0 {
                    view.print(
                        strip.x + start_x as u16 + 1,
                        strip.y,
                        &TableState::clip_text(&band.label, width_cells as u16),
                        p.state_label,
                    );
                }
            }
        }
    }
    if scroll.can_scroll() {
        scroll.draw_scrollbar(
            view,
            Rect::new(area.right() - 1, area.y, 1, area.h),
            &p.scrollbar_style(),
        );
    }
}

fn graphic_status_text(
    app: &Session,
    ui: &Ui,
    key: PanelKey,
    p: &Palette,
) -> Option<(String, Style)> {
    let window = instance_index(app, PanelKind::Graphic, key.id)?;
    let cfg = app.graphics.get(window)?;
    let window_s = super::chart::nearest_chart_window(cfg.time_window_s)
        .clamp(MIN_CHART_WINDOW_S, MAX_CHART_WINDOW_S);
    let held = ui
        .chart_views
        .get(&key.id)
        .is_some_and(|view| view.end_s.is_some());
    let mode = if !app.snap.measuring {
        "STOPPED"
    } else if app.snap.trace_paused {
        "PAUSED"
    } else if held {
        "HOLD"
    } else {
        "LIVE"
    };
    let mut text = format!("{mode} · {}", super::chart::chart_window_label(window_s));
    match ui.exact.panel_status(cfg.id) {
        super::exact::ExactPanelStatus::Loading => text.push_str(" · loading"),
        // 完整精确结果是 Graphic 的默认状态，不再额外显示徽标；只有加载中、
        // 部分覆盖、不可用或失败才在状态行提示。
        super::exact::ExactPanelStatus::Exact => {}
        super::exact::ExactPanelStatus::Partial => text.push_str(" · exact/partial"),
        super::exact::ExactPanelStatus::Unavailable => text.push_str(" · exact unavailable"),
        super::exact::ExactPanelStatus::Failed(error) => {
            text.push_str(" · exact failed");
            if !error.is_empty() {
                text.push_str(": ");
                text.push_str(&TableState::clip_text(&error, 24));
            }
        }
    }
    if let Some(reference) = app.reference.as_ref() {
        text.push_str(&format!(" · REF {:+.3}s", reference.offset_s));
    }
    let style = if mode == "LIVE" {
        Style::new().fg(p.success).bold()
    } else {
        Style::new().fg(p.warning).bold()
    };
    Some((text, style))
}

fn merge_exact_window_into(
    series: &mut [model::ChartSeries],
    window: &crate::exact::ExactWindow,
) -> usize {
    let mut exact_count = 0usize;
    for entry in series.iter_mut() {
        if let Some(exact) = window.series.get(&entry.key) {
            entry.points = exact.points.clone();
            entry.exact_cursor_values = exact.cursor_values.clone();
            entry.exact_stats = exact.stats.clone();
            entry.exact = true;
            exact_count += 1;
        }
    }
    exact_count
}

fn exact_status_for(covered: usize, requested: usize) -> super::exact::ExactPanelStatus {
    if covered == 0 {
        super::exact::ExactPanelStatus::Unavailable
    } else if covered >= requested {
        super::exact::ExactPanelStatus::Exact
    } else {
        super::exact::ExactPanelStatus::Partial
    }
}

fn draw_graphic_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
    maximized: bool,
) {
    let window = instance_index(app, PanelKind::Graphic, key.id).unwrap_or(0);
    let Some(cfg) = app.graphics.get(window) else {
        draw_empty(view, area, "Graphic window missing", "", p);
        return;
    };
    if cfg.signals.is_empty() {
        draw_empty(
            view,
            area,
            "No signals yet",
            "Click + Add to plot live signal curves.",
            p,
        );
        return;
    }
    let query = panel_queries(ui, key).trim().to_lowercase();
    let view_state = ui.chart_views.get(&cfg.id).cloned().unwrap_or_default();
    let live_end_s = app.plot_now_s();
    let window_s = super::chart::nearest_chart_window(cfg.time_window_s)
        .clamp(MIN_CHART_WINDOW_S, MAX_CHART_WINDOW_S);
    let (from_us, to_us) = super::chart::graphic_window_us(live_end_s, view_state.end_s, window_s);

    let full_body = area;
    if full_body.is_empty() || full_body.w < 8 || full_body.h < 3 {
        return;
    }
    let analysis_h = if maximized && full_body.h >= 12 {
        (full_body.h / 3)
            .clamp(6, 9)
            .min(full_body.h.saturating_sub(8))
    } else {
        0
    };
    let body = Rect::new(
        full_body.x,
        full_body.y,
        full_body.w,
        full_body.h.saturating_sub(analysis_h),
    );

    let point_budget = (usize::from(body.w) * 8).clamp(600, 8000);
    let mut series = model::chart_series(app, window);
    if let Some(mfilter) = window_filter(ui, key)
        && !mfilter.is_empty()
    {
        series.retain(|entry| mfilter.matches(signal_filter_target(app, &entry.key)));
    }
    if !query.is_empty() {
        series.retain(|entry| {
            entry.name.to_lowercase().contains(&query)
                || entry.bus.to_lowercase().contains(&query)
                || entry.path.to_lowercase().contains(&query)
                || entry.unit.to_lowercase().contains(&query)
        });
    }
    if let Some(filter) = ui.panel_filters.get(&key) {
        series.retain(|entry| filter::matches_chart_series(filter, entry));
    }
    let visible: Vec<usize> = series
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.plot)
        .map(|(index, _)| index)
        .collect();
    let reads: Vec<usize> = series
        .iter()
        .enumerate()
        .filter(|(_, entry)| !entry.plot)
        .map(|(index, _)| index)
        .collect();
    if visible.is_empty() && reads.is_empty() {
        let filtered = !query.is_empty()
            || ui
                .panel_filters
                .get(&key)
                .is_some_and(|filter| filter.is_active())
            || window_filter(ui, key).is_some_and(|filter| !filter.is_empty());
        let (title, hint) = if filtered {
            (
                "No lanes match the filter",
                "Clear or adjust the quick search, Filter tree and input filter.",
            )
        } else {
            (
                "No visible signals",
                "Right-click a legend row to add/remove signals or use + Add.",
            )
        };
        draw_empty(view, full_body, title, hint, p);
        return;
    }

    let requested_keys: Vec<crate::observe::SigKey> =
        series.iter().map(|entry| entry.key.clone()).collect();
    let cursors: Vec<u64> = view_state
        .cursors
        .iter()
        .map(|cursor| cursor.t_us)
        .collect();
    let stats_range = (view_state.cursors.len() >= 2).then(|| {
        let a = view_state.cursors[0].t_us;
        let b = view_state.cursors[1].t_us;
        (a.min(b), a.max(b))
    });
    // During replay the axis keeps the full window (blank future space early
    // on) but Live exact decoding must stop at the playhead so unplayed frames
    // never appear as if they were already on the curve. A held view is a
    // deliberate historical inspection and queries its visible window.
    let replay_cap_us = (view_state.end_s.is_none()
        && matches!(app.snap.run_mode, crate::app::Mode::Replay))
    .then(|| (live_end_s * 1e6).round().max(0.0) as u64);
    let query_to_us = replay_cap_us.map_or(to_us, |cap| to_us.min(cap));
    let query_from_us = from_us.min(query_to_us);
    let query_cursors: Vec<u64> = cursors
        .iter()
        .map(|&t| replay_cap_us.map_or(t, |cap| t.min(cap)))
        .collect();
    let query_stats_range = match replay_cap_us {
        Some(_) => stats_range.filter(|(_, end)| *end <= query_to_us),
        None => stats_range,
    };
    let log_exact_mode = matches!(app.snap.run_mode, crate::app::Mode::Replay)
        && !app.replay_generators
        && !app.log_path.trim().is_empty()
        && std::path::Path::new(&app.log_path).is_file();
    let exact_context = (!requested_keys.is_empty())
        .then(|| crate::exact::capture_context(app))
        .flatten();
    let mut exact_status = super::exact::ExactPanelStatus::Loading;
    // While a recording is replaying in LIVE follow mode, the playhead moves
    // every frame, so an async log query keyed on the exact window would be
    // superseded continuously and flash loading forever on a large log.
    // The replay pipeline already feeds every played frame into the full-rate
    // recent rings; when those cover the visible window, query them
    // synchronously instead and keep log-backed async queries for HOLD/pan/
    // zoom or when a stream is not covered by the rings.
    let recent_live_replay = log_exact_mode && view_state.end_s.is_none();
    let mut exact_done = false;
    if !log_exact_mode || recent_live_replay {
        let inputs: Vec<crate::exact::RecentWindowInput<'_>> = requested_keys
            .iter()
            .filter_map(|key| {
                let sub = app.snap.subs.iter().find(|sub| &sub.key == key)?;
                Some(crate::exact::RecentWindowInput {
                    key: key.clone(),
                    recent: sub.recent.as_ref(),
                    complete: sub.recent_complete,
                })
            })
            .collect();
        let request = crate::exact::ExactRequest {
            from_us: query_from_us,
            to_us: query_to_us,
            point_budget,
            keys: requested_keys.clone(),
            cursors: query_cursors.clone(),
            stats_range: query_stats_range,
        };
        let window = crate::exact::query_recent_window(&request, &inputs, exact_context.as_deref());
        let covered = requested_keys
            .iter()
            .filter(|key| window.series.contains_key(*key))
            .count();
        if !log_exact_mode || covered >= requested_keys.len() {
            let merged = merge_exact_window_into(&mut series, &window);
            exact_status = exact_status_for(merged, requested_keys.len());
            exact_done = true;
        }
    }
    if !exact_done && log_exact_mode && !requested_keys.is_empty() {
        let (file_len, file_modified_ns) = super::exact::file_stamp(&app.log_path);
        let context_signature = exact_context.as_ref().map_or(0, |ctx| ctx.signature());
        let view_key = super::exact::ExactViewKey {
            scope: cfg.id,
            path: app.log_path.clone(),
            file_len,
            file_modified_ns,
            context_signature,
            from_us: query_from_us,
            to_us: query_to_us,
            point_budget,
            keys: requested_keys.clone(),
            cursors: query_cursors.clone(),
            stats_range: query_stats_range,
        };
        let request = crate::exact::ExactRequest {
            from_us: query_from_us,
            to_us: query_to_us,
            point_budget,
            keys: requested_keys.clone(),
            cursors: query_cursors.clone(),
            stats_range: query_stats_range,
        };
        match ui
            .exact
            .lookup_or_request(view_key, request, exact_context.clone())
        {
            super::exact::ExactLookup::Ready(window) => {
                let mut covered = merge_exact_window_into(&mut series, &window);
                // A log cannot contain runtime-only streams (emit_value,
                // system variables) or a derived chain whose source is one.
                // Fill those columns from the full-rate recent rings when they
                // cover the requested window; older/evicted data stays sampled.
                let missing: Vec<crate::observe::SigKey> = series
                    .iter()
                    .filter(|entry| !entry.exact)
                    .map(|entry| entry.key.clone())
                    .collect();
                if !missing.is_empty() {
                    let inputs: Vec<crate::exact::RecentWindowInput<'_>> = missing
                        .iter()
                        .filter_map(|key| {
                            let sub = app.snap.subs.iter().find(|sub| &sub.key == key)?;
                            Some(crate::exact::RecentWindowInput {
                                key: key.clone(),
                                recent: sub.recent.as_ref(),
                                complete: sub.recent_complete,
                            })
                        })
                        .collect();
                    let fallback = crate::exact::ExactRequest {
                        from_us: query_from_us,
                        to_us: query_to_us,
                        point_budget,
                        keys: missing,
                        cursors: query_cursors.clone(),
                        stats_range: query_stats_range,
                    };
                    let window = crate::exact::query_recent_window(
                        &fallback,
                        &inputs,
                        exact_context.as_deref(),
                    );
                    covered += merge_exact_window_into(&mut series, &window);
                }
                exact_status = exact_status_for(covered, requested_keys.len());
            }
            super::exact::ExactLookup::Loading(stale) => {
                if let Some(stale) = stale {
                    let same_cursors = stale.key.cursors == query_cursors;
                    let same_stats = stale.key.stats_range == query_stats_range;
                    for entry in &mut series {
                        if let Some(exact) = stale.window.series.get(&entry.key) {
                            entry.points = exact.points.clone();
                            entry.exact = true;
                            if same_cursors {
                                entry.exact_cursor_values = exact.cursor_values.clone();
                            }
                            if same_stats {
                                entry.exact_stats = exact.stats.clone();
                            }
                        }
                    }
                }
                exact_status = super::exact::ExactPanelStatus::Loading;
            }
            super::exact::ExactLookup::Failed(error) => {
                exact_status = super::exact::ExactPanelStatus::Failed(error);
            }
        }
    }
    let mark_missing_curves = matches!(
        &exact_status,
        super::exact::ExactPanelStatus::Partial | super::exact::ExactPanelStatus::Unavailable
    );
    ui.exact.set_panel_status(cfg.id, exact_status);
    let display_name = |entry: &model::ChartSeries| -> String {
        if mark_missing_curves && !entry.exact {
            format!("{} [no exact data]", entry.name)
        } else {
            entry.name.clone()
        }
    };

    let stacked = cfg.stacked;
    let axis_h = if body.h >= 3 { 1u16 } else { 0 };
    let chart_h = body.h.saturating_sub(axis_h);
    // Visible lanes occupy the first slots; hidden lanes stay in the legend as
    // Read-mode lanes after them, sharing the same integer-cell layout/scroll.
    let lane_entries = visible.len().saturating_add(reads.len());
    let stacked_lanes = stacked.then(|| super::chart::stacked_lane_layout(chart_h, lane_entries));
    let max_lane_scroll = stacked_lanes.as_ref().map_or(0, |lanes| lanes.max_scroll) as u16;
    let first_lane = stacked_lanes
        .as_ref()
        .map_or(0, |lanes| view_state.lane_scroll.min(lanes.max_scroll));
    if let Some(lanes) = &stacked_lanes
        && let Some(view) = ui.chart_views.get_mut(&cfg.id)
        && view.lane_scroll != first_lane.min(lanes.max_scroll)
    {
        view.lane_scroll = first_lane.min(lanes.max_scroll);
    }
    let scroll_bar_w = u16::from(max_lane_scroll > 0);
    let right_axis_w = if stacked && body.w >= 48 && chart_h >= 6 {
        7u16
    } else {
        0
    };
    let gutter_w = (body.w / 4).clamp(10, 22).min(body.w.saturating_sub(4));
    let plot_w = body
        .w
        .saturating_sub(gutter_w)
        .saturating_sub(right_axis_w)
        .saturating_sub(scroll_bar_w);
    if plot_w < 4 || chart_h < 2 {
        return;
    }
    let plot = Rect::new(body.x + gutter_w, body.y, plot_w, chart_h);
    let axis_row = body.y + chart_h;
    // Use the full plot width: mapping to plot_w - 1 left a blank cell column
    // between the curves/grid and the Y-axis label margin.
    let plot_len = plot_w;
    let plot_h_f = chart_h as f32;

    ui.chart_areas.insert(
        key,
        ChartArea {
            plot,
            body,
            from_us,
            to_us,
            window_id: cfg.id,
            max_lane_scroll,
        },
    );
    view.fill_bg(body, p.panel);
    view.fill_bg(plot, p.table_row);
    let axis_color = p.border_soft;
    let grid_color = p.chart_grid;
    let cursor_colors = [p.warning, p.accent, p.series[4], p.series[5], p.series[6]];
    let span_us = to_us.saturating_sub(from_us).max(1) as f64;
    let map_x = |t_us: u64| -> f32 {
        ((t_us.saturating_sub(from_us) as f64 / span_us) as f32 * plot_len as f32)
            .clamp(0.0, plot_len as f32)
    };

    let data_range = |entry: &model::ChartSeries| -> (f64, f64) {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &(_, value) in &entry.points {
            if value.is_finite() {
                lo = lo.min(value);
                hi = hi.max(value);
            }
        }
        if lo.is_finite() && hi.is_finite() {
            (lo, hi)
        } else {
            entry.declared.or(entry.observed).unwrap_or((0.0, 1.0))
        }
    };
    let mode_for = |entry: &model::ChartSeries| {
        cfg.signals
            .get(entry.color)
            .map(|signal| signal.y_mode)
            .unwrap_or(crate::observe::YMode::Auto)
    };
    let max_ticks_for = |lane_h_cells: u16| -> usize {
        match lane_h_cells {
            0..=2 => 3,
            3..=4 => 4,
            5..=7 => 5,
            8..=12 => 6,
            _ => 7,
        }
    };
    let lane_h_cells = stacked_lanes
        .as_ref()
        .map_or(chart_h, |lanes| lanes.lane_height);
    let max_ticks = max_ticks_for(lane_h_cells);

    let mut axes: Vec<NiceAxis> = Vec::with_capacity(visible.len());
    let mut locks_to_store: Vec<(String, NiceAxis)> = Vec::new();
    if stacked {
        for &index in &visible {
            let entry = &series[index];
            let mode = mode_for(entry);
            let key_text = entry.key.text();
            let axis = match mode {
                crate::observe::YMode::Lock => {
                    if let Some(axis) = view_state.y_locks.get(&key_text) {
                        axis.clone()
                    } else {
                        let (low, high) = data_range(entry);
                        let axis = nice_axis(low, high, max_ticks);
                        locks_to_store.push((key_text, axis.clone()));
                        axis
                    }
                }
                crate::observe::YMode::FitAll => {
                    let (low, high) = entry.observed.unwrap_or_else(|| data_range(entry));
                    nice_axis(low, high, max_ticks)
                }
                crate::observe::YMode::Dbc => {
                    let (low, high) = entry
                        .declared
                        .or(entry.observed)
                        .unwrap_or_else(|| data_range(entry));
                    nice_axis(low, high, max_ticks)
                }
                crate::observe::YMode::Auto => {
                    let (low, high) = data_range(entry);
                    nice_axis(low, high, max_ticks)
                }
            };
            axes.push(axis);
        }
    } else {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &index in &visible {
            let entry = &series[index];
            let key_text = entry.key.text();
            let raw = match mode_for(entry) {
                crate::observe::YMode::Lock => {
                    if let Some(axis) = view_state.y_locks.get(&key_text) {
                        (axis.low, axis.high)
                    } else {
                        let (low, high) = data_range(entry);
                        let axis = nice_axis(low, high, max_ticks);
                        let range = (axis.low, axis.high);
                        locks_to_store.push((key_text, axis));
                        range
                    }
                }
                crate::observe::YMode::FitAll => {
                    entry.observed.unwrap_or_else(|| data_range(entry))
                }
                crate::observe::YMode::Dbc => entry
                    .declared
                    .or(entry.observed)
                    .unwrap_or_else(|| data_range(entry)),
                crate::observe::YMode::Auto => data_range(entry),
            };
            if raw.0.is_finite() && raw.1.is_finite() {
                lo = lo.min(raw.0);
                hi = hi.max(raw.1);
            }
        }
        if !lo.is_finite() || !hi.is_finite() {
            lo = 0.0;
            hi = 1.0;
        }
        axes.push(nice_axis(lo, hi, max_ticks));
    }
    if !locks_to_store.is_empty() {
        let stored = ui.chart_views.entry(cfg.id).or_default();
        for (key_text, axis) in locks_to_store {
            stored.y_locks.insert(key_text, axis);
        }
    }

    let y_axis = |lane: usize| -> &NiceAxis { axes.get(lane).unwrap_or(&axes[0]) };
    let lane_top = |lane: usize| -> f32 {
        if let Some(lanes) = &stacked_lanes {
            let base = i32::from(lanes.tops.get(first_lane).copied().unwrap_or(0));
            let top = i32::from(lanes.tops.get(lane).copied().unwrap_or(0)) - base;
            top as f32
        } else {
            0.0
        }
    };
    let lane_height = |lane: usize| -> f32 {
        if let Some(lanes) = &stacked_lanes {
            lanes.heights.get(lane).copied().unwrap_or(2) as f32
        } else {
            plot_h_f
        }
    };
    let lane_in_view = |lane: usize| -> bool {
        if let Some(lanes) = &stacked_lanes {
            let base = i32::from(lanes.tops.get(first_lane).copied().unwrap_or(0));
            let top = i32::from(lanes.tops.get(lane).copied().unwrap_or(0)) - base;
            let height = i32::from(lanes.heights.get(lane).copied().unwrap_or(2));
            top + height > 0 && top < i32::from(chart_h)
        } else {
            true
        }
    };
    let map_y = |lane: usize, value: f64| -> f32 {
        let axis = y_axis(lane);
        let span = (axis.high - axis.low).max(f64::MIN_POSITIVE);
        let ratio = ((value - axis.low) / span).clamp(0.0, 1.0) as f32;
        let top = lane_top(lane);
        let h = lane_height(lane);
        top + 0.15 + (1.0 - ratio) * (h - 0.3).max(0.1)
    };

    let mut axis_labels: Vec<(u16, u16, String)> = Vec::new();
    let mut cursor_titles: Vec<(u16, String, canvat::Color)> = Vec::new();
    let mut lane_tags: Vec<(u16, u16, String, canvat::Color)> = Vec::new();
    let active_cursor = view_state
        .active_cursor
        .and_then(|id| view_state.cursors.iter().find(|c| c.id == id).copied())
        .or_else(|| view_state.cursors.last().copied());
    let cursor_value =
        |entry: &model::ChartSeries, cursor: super::chart::ChartCursor| -> Option<f64> {
            if entry.exact {
                let index = view_state
                    .cursors
                    .iter()
                    .position(|candidate| candidate.id == cursor.id)?;
                entry.exact_cursor_values.get(index).copied().flatten()
            } else {
                None
            }
        };
    let reference = app.reference.as_ref();

    {
        let mut chart = view.vector(plot);
        // Lane stripe backgrounds.
        if stacked {
            for lane in 1..lane_entries {
                if lane % 2 == 1 && lane_in_view(lane) {
                    let top = lane_top(lane);
                    chart.fill_rect(
                        0.0,
                        top,
                        plot_w as f32,
                        lane_height(lane),
                        Fill::new(p.panel_alt).alpha(0.35),
                    );
                }
            }
        }
        // Time grid: solid vertical rules (dashed cell-length segments looked
        // like half-drawn lines in the native pixel renderer).
        for tick in 0..=4u16 {
            let x = tick as f32 * plot_len as f32 / 4.0;
            chart.line(x, 0.0, x, plot_h_f, Stroke::new(grid_color, 1.0));
        }
        // Trigger markers behind the curves.
        for &marker in &app.snap.markers {
            if marker < from_us || marker > to_us {
                continue;
            }
            let x = map_x(marker);
            chart.dashed_line(
                x,
                0.0,
                x,
                plot_h_f,
                1.5,
                1.5,
                Stroke::new(p.warning, 1.0).alpha(0.6),
            );
        }
        // Lane separators and right-hand Y tick labels. Horizontal tick
        // gridlines are intentionally omitted so lanes stay uncluttered; the
        // right margin labels are the value reference.
        if stacked {
            for lane in 0..lane_entries {
                if !lane_in_view(lane) {
                    continue;
                }
                let top = lane_top(lane);
                if lane > 0 && top >= 0.0 && top < plot_h_f {
                    chart.line(0.0, top, plot_w as f32, top, Stroke::new(axis_color, 1.0));
                }
                if lane >= visible.len() {
                    continue;
                }
                let axis = y_axis(lane);
                let mut last_row: Option<u16> = None;
                for &value in &axis.ticks {
                    let y = map_y(lane, value);
                    if y < 0.0 || y >= plot_h_f {
                        continue;
                    }
                    if right_axis_w > 1 {
                        let row = (plot.y + y.floor() as u16).min(plot.bottom().saturating_sub(1));
                        if last_row != Some(row) {
                            last_row = Some(row);
                            axis_labels.push((
                                plot.right() + 1,
                                row,
                                axis_tick_label(value, axis.step),
                            ));
                        }
                    }
                }
            }
        } else {
            let axis = &axes[0];
            let mut last_row: Option<u16> = None;
            for &value in &axis.ticks {
                let y = map_y(0, value);
                if y < 0.0 || y >= plot_h_f {
                    continue;
                }
                if right_axis_w > 1 {
                    let row = (plot.y + y.floor() as u16).min(plot.bottom().saturating_sub(1));
                    if last_row != Some(row) {
                        last_row = Some(row);
                        axis_labels.push((
                            plot.right() + 1,
                            row,
                            axis_tick_label(value, axis.step),
                        ));
                    }
                }
            }
        }
        // Curves and reference overlays, lane by lane.
        for (lane, &index) in visible.iter().enumerate() {
            if !lane_in_view(lane) {
                continue;
            }
            let entry = &series[index];
            let color = p.series[entry.color % p.series.len()];
            let mut pts: Vec<(f32, f32)> = Vec::with_capacity(entry.points.len());
            for &(t_us, value) in &entry.points {
                if t_us < from_us || t_us > to_us || !value.is_finite() {
                    continue;
                }
                pts.push((map_x(t_us), map_y(lane, value)));
            }
            if pts.len() >= 2 {
                chart.polyline(&pts, Stroke::new(color, 2.0));
            } else if let Some(&(x, y)) = pts.first() {
                chart_square(&mut chart, x, y, 0.6, Fill::new(color));
            }
            if cfg.show_markers && !pts.is_empty() {
                let density = plot_len as f32 / pts.len() as f32;
                if density >= 4.0 {
                    for &(x, y) in &pts {
                        chart_square(&mut chart, x, y, 0.30, Fill::new(color));
                    }
                }
            }
            if let Some(reference) = reference
                && let Some(reference_signal) = reference
                    .signals
                    .iter()
                    .find(|signal| signal.key == entry.key.text())
            {
                let mut previous: Option<(f32, f32)> = None;
                for &[time_s, value] in &reference_signal.points {
                    let Some(t_us) = reference_time_us(time_s, reference.offset_s) else {
                        previous = None;
                        continue;
                    };
                    if !value.is_finite() || t_us < from_us || t_us > to_us {
                        previous = None;
                        continue;
                    }
                    let x = map_x(t_us);
                    let y = map_y(lane, value);
                    if let Some((px, py)) = previous {
                        chart.dashed_line(
                            px,
                            py,
                            x,
                            y,
                            0.35,
                            0.25,
                            Stroke::new(color, 1.4).alpha(0.65),
                        );
                    }
                    previous = Some((x, y));
                }
            }
        }
        // Cursor lines.
        for (index, cursor) in view_state.cursors.iter().enumerate() {
            if cursor.t_us < from_us || cursor.t_us > to_us {
                continue;
            }
            let x = map_x(cursor.t_us);
            let color = cursor_colors[index % cursor_colors.len()];
            let active = view_state.active_cursor == Some(cursor.id);
            chart.line(
                x,
                0.0,
                x,
                plot_h_f,
                Stroke::new(color, if active { 2.0 } else { 1.3 }),
            );
            let cell_x = plot.x + (x.round() as u16).min(plot_w.saturating_sub(1));
            cursor_titles.push((
                cell_x,
                format!("{} {:.3}s", cursor_label(index), cursor.t_us as f64 / 1e6),
                color,
            ));
        }
        // Active-cursor value tags at each lane's intersection.
        if let Some(cursor) = active_cursor {
            for (lane, &index) in visible.iter().enumerate() {
                if !lane_in_view(lane) {
                    continue;
                }
                let entry = &series[index];
                let Some(value) = cursor_value(entry, cursor) else {
                    continue;
                };
                if !value.is_finite() || cursor.t_us < from_us || cursor.t_us > to_us {
                    continue;
                }
                let x = map_x(cursor.t_us);
                let y = map_y(lane, value);
                if y < 0.0 || y >= plot_h_f {
                    continue;
                }
                let row = (plot.y + y.floor() as u16).min(plot.bottom().saturating_sub(1));
                let cell_x =
                    plot.x + (x.floor().clamp(0.0, plot_w.saturating_sub(1) as f32) as u16);
                let label = format!(
                    "{} {}",
                    cursor_label(
                        view_state
                            .cursors
                            .iter()
                            .position(|c| c.id == cursor.id)
                            .unwrap_or(0)
                    ),
                    fmt_axis_value(value)
                );
                let width = text_width(&label) as u16;
                let tag_x = if cell_x + 1 + width <= plot.right() {
                    cell_x + 1
                } else {
                    cell_x.saturating_sub(width + 1).max(plot.x + 1)
                };
                let color = cursor_colors[view_state
                    .cursors
                    .iter()
                    .position(|c| c.id == cursor.id)
                    .unwrap_or(0)
                    % cursor_colors.len()];
                lane_tags.push((tag_x, row, label, color));
            }
        }
    }

    // Value-axis tick labels in the right margin.
    for (x, y, text) in axis_labels {
        let clipped = TableState::clip_text(&text, right_axis_w.saturating_sub(1));
        view.print(x, y, &clipped, st(p.muted));
    }
    // Cursor time titles anchored to the top row of the plot.
    for (x, label, color) in cursor_titles {
        let width = text_width(&label).min(plot_w) as u16;
        let tx = x.min(plot.right().saturating_sub(width)).max(plot.x);
        view.print(
            tx,
            plot.y,
            &label,
            Style::new().fg(color).bg(p.table_row).bold(),
        );
    }
    // Active-cursor value tags.
    for (x, y, label, color) in lane_tags {
        let avail = plot.right().saturating_sub(x).max(1);
        let clipped = TableState::clip_text(&label, avail);
        view.print(
            x,
            y,
            &clipped,
            Style::new().fg(color).bg(p.table_row).bold(),
        );
    }

    // Legend in the left gutter: Plot lanes then Read-only readouts; when
    // stacked lanes scroll vertically the legend follows the visible lanes.
    let legend_value_text = |entry: &model::ChartSeries| -> String {
        let value = if let Some(cursor) = active_cursor {
            cursor_value(entry, cursor).or(entry.latest.map(|(_, v)| v))
        } else {
            entry.latest.map(|(_, v)| v)
        };
        let unit_space = !entry.unit.is_empty();
        value
            .map(|v| {
                format!(
                    "{}{}{}",
                    fmt_axis_value(v),
                    if unit_space { " " } else { "" },
                    if unit_space { entry.unit.as_str() } else { "" }
                )
            })
            .unwrap_or_else(|| "—".to_string())
    };
    if let Some(lanes) = &stacked_lanes {
        // Each stacked lane is at least two rows tall: align the signal name
        // with the top of its lane and put the live value on the second row.
        // Read-mode signals occupy dedicated readout slots after the
        // plotted lanes instead of being scattered into lane whitespace.
        let legend_rows = body.h.saturating_sub(axis_h);
        let text_x = body.x + 2;
        let text_w = gutter_w.saturating_sub(3);
        for (lane, &index) in visible
            .iter()
            .chain(reads.iter())
            .enumerate()
            .skip(first_lane)
            .take(lanes.viewport_lanes)
        {
            let top = lane_top(lane);
            if top < 0.0 || top >= chart_h as f32 {
                continue;
            }
            let row = top.max(0.0).floor() as u16;
            if row >= legend_rows {
                continue;
            }
            let y = body.y + row;
            let entry = &series[index];
            let color = p.series[entry.color % p.series.len()];
            let plotted = lane < visible.len();
            let rows = if row + 1 < legend_rows { 2 } else { 1 };
            view.fill_bg(Rect::new(body.x, y, gutter_w, rows), p.panel);
            view.print(
                body.x + 1,
                y,
                if plotted { "●" } else { "◇" },
                Style::new().fg(color),
            );
            view.print(
                text_x,
                y,
                &TableState::clip_text(&display_name(entry), text_w),
                if plotted { st(p.text) } else { st(p.muted) },
            );
            if rows >= 2 {
                let value_text = legend_value_text(entry);
                view.print_aligned(
                    text_x,
                    y + 1,
                    text_w,
                    &TableState::clip_text(&value_text, text_w),
                    Align::Right,
                    st(p.muted),
                );
            }
            ui.hits.push((
                Rect::new(body.x, y, gutter_w, rows),
                Hit::ChartLegend {
                    key,
                    index: entry.color,
                },
            ));
        }
    } else {
        let legend_entries: Vec<usize> = visible.iter().chain(reads.iter()).copied().collect();
        let capacity = chart_h as usize;
        let overflow = legend_entries.len().saturating_sub(capacity);
        let visible_count = if overflow > 0 {
            capacity.saturating_sub(1)
        } else {
            legend_entries.len()
        };
        for (row, &index) in legend_entries.iter().take(visible_count).enumerate() {
            let entry = &series[index];
            let color = p.series[entry.color % p.series.len()];
            let y = body.y + row as u16;
            view.fill_bg(Rect::new(body.x, y, gutter_w, 1), p.panel);
            view.print(
                body.x + 1,
                y,
                if entry.plot { "●" } else { "◇" },
                Style::new().fg(if entry.plot { color } else { p.muted }),
            );
            let value_text = legend_value_text(entry);
            let value_w = text_width(&value_text).min(gutter_w.saturating_sub(4)) as u16;
            let name_w = gutter_w.saturating_sub(value_w + 4);
            view.print(
                body.x + 2,
                y,
                &TableState::clip_text(&display_name(entry), name_w),
                if entry.plot { st(p.text) } else { st(p.muted) },
            );
            view.print_aligned(
                body.x + gutter_w.saturating_sub(value_w + 1),
                y,
                value_w,
                &value_text,
                Align::Right,
                st(p.muted),
            );
            ui.hits.push((
                Rect::new(body.x, y, gutter_w, 1),
                Hit::ChartLegend {
                    key,
                    index: entry.color,
                },
            ));
        }
        if overflow > 0 && capacity > 0 {
            let y = body.y + (capacity - 1) as u16;
            let hidden = legend_entries.len().saturating_sub(visible_count);
            let marker = format!("… +{hidden} more");
            view.fill_bg(Rect::new(body.x, y, gutter_w, 1), p.panel);
            view.print(
                body.x + 2,
                y,
                &TableState::clip_text(&marker, gutter_w.saturating_sub(3)),
                st(p.muted),
            );
        }
    }

    // Absolute measurement-time labels on the shared time axis.
    if axis_row < body.bottom() && axis_h > 0 {
        let span_s = to_us.saturating_sub(from_us) as f64 / 1e6;
        let from_s = from_us as f64 / 1e6;
        for tick in 0..=4u16 {
            let x = plot.x + tick * plot.w / 4;
            let t = from_s + span_s * f64::from(tick) / 4.0;
            let label = time_axis_label(t, span_s);
            let lw = text_width(&label) as u16;
            let lx = if tick == 0 {
                plot.x
            } else if tick == 4 {
                plot.right().saturating_sub(lw)
            } else {
                x.saturating_sub(lw / 2)
            };
            if lx >= plot.x && lx + lw <= plot.right() && x < area.right() {
                view.print(lx, axis_row, &label, st(p.muted));
            }
        }
    }

    if let Some(lanes) = &stacked_lanes
        && max_lane_scroll > 0
    {
        let mut scroll = canvat::ScrollState::with_len(visible.len());
        scroll.set_viewport(lanes.viewport_lanes as u16);
        scroll.scroll_to(first_lane);
        scroll.draw_scrollbar(
            view,
            Rect::new(body.right().saturating_sub(1), plot.y, 1, chart_h),
            &p.scrollbar_style(),
        );
    }

    if analysis_h > 0 {
        let analysis = Rect::new(full_body.x, full_body.y + body.h, full_body.w, analysis_h);
        draw_cursor_analysis(ui, view, key, &series, &view_state, analysis, p);
    }
}

fn fmt_analysis_value(value: Option<f64>) -> String {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return "—".to_string();
    };
    let magnitude = value.abs();
    if magnitude >= 1000.0 {
        format!("{value:.0}")
    } else if magnitude >= 100.0 {
        format!("{value:.1}")
    } else if magnitude >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.3}")
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cursor_analysis(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    series: &[model::ChartSeries],
    view_state: &super::app::ChartView,
    rect: Rect,
    p: &Palette,
) {
    if rect.is_empty() || rect.w < 12 || rect.h < 2 {
        return;
    }
    view.fill_bg(rect, p.panel);
    view.hline(rect.x, rect.y, rect.w, Line::thin(p.border));
    let paired = view_state.cursors.len() >= 2;
    let cursor_a = view_state.cursors.first().copied();
    let cursor_b = view_state.cursors.get(1).copied();
    let cursor_value =
        |entry: &model::ChartSeries, cursor: super::chart::ChartCursor| -> Option<f64> {
            if entry.exact {
                let index = view_state
                    .cursors
                    .iter()
                    .position(|candidate| candidate.id == cursor.id)?;
                entry.exact_cursor_values.get(index).copied().flatten()
            } else {
                None
            }
        };
    // Every selected Graphic signal is Read (shown in the readout table).
    let read_series: Vec<&model::ChartSeries> = series.iter().collect();
    let single = if paired { None } else { cursor_a };
    let from_us = match (cursor_a, cursor_b) {
        (Some(a), Some(b)) if paired => a.t_us.min(b.t_us),
        _ => 0,
    };
    let to_us = match (cursor_a, cursor_b) {
        (Some(a), Some(b)) if paired => a.t_us.max(b.t_us),
        _ => 0,
    };
    let (title, hint) = if paired {
        let (a, b) = (cursor_a.unwrap(), cursor_b.unwrap());
        (
            " A/B analysis ",
            format!(
                "{:.3} – {:.3} s · A {:.3}s B {:.3}s",
                from_us as f64 / 1e6,
                to_us as f64 / 1e6,
                a.t_us as f64 / 1e6,
                b.t_us as f64 / 1e6
            ),
        )
    } else if let Some(cursor) = single {
        (
            " Cursor values ",
            format!("{:.3} s", cursor.t_us as f64 / 1e6),
        )
    } else {
        let latest = read_series
            .iter()
            .filter_map(|entry| entry.latest.map(|(t, _)| t))
            .max()
            .unwrap_or(0);
        (
            " Live values ",
            if latest > 0 {
                format!("latest {:.3} s", latest as f64 / 1e6)
            } else {
                "no samples".to_string()
            },
        )
    };
    view.print(rect.x + 1, rect.y, title, title_style(p));
    let title_w = text_width(title) as u16;
    let mut export_w = 0u16;
    if paired {
        let label = "Export CSV…";
        export_w = (text_width(label) + 2) as u16;
        if rect.w > title_w + export_w + 6 {
            let btn = Rect::new(rect.right().saturating_sub(export_w), rect.y, export_w, 1);
            draw_button(
                ui,
                view,
                btn,
                label,
                Style::new().fg(p.text).bg(p.button),
                Some(Hit::PanelAction {
                    key,
                    action: PanelAction::GraphicExportRangeCsv,
                }),
            );
        }
    }
    let hint_x = rect.x + 1 + title_w;
    let hint_avail = rect
        .right()
        .saturating_sub(export_w + if export_w > 0 { 1 } else { 0 })
        .saturating_sub(hint_x + 1);
    if hint_avail > 4 {
        view.print(
            hint_x,
            rect.y,
            &TableState::clip_text(&format!(" {hint}"), hint_avail),
            st(p.muted),
        );
    }

    let body = Rect::new(rect.x, rect.y + 1, rect.w, rect.h.saturating_sub(1));
    let row_h = if paired { 2u16 } else { 1u16 };
    // Fullscreen analysis uses two side-by-side table columns so more signals
    // stay visible without scrolling; narrow panels fall back to one column.
    let columns = if body.w >= 88 { 2usize } else { 1usize };
    let row_count = read_series.len().div_ceil(columns);
    let viewport_rows = (body.h / row_h).max(1) as usize;
    let scroll = ui.scrolls.entry(key).or_default();
    scroll.set_len(row_count);
    scroll.set_viewport(viewport_rows as u16);
    let visible_rows = scroll.visible_range();
    let can_scroll = scroll.can_scroll();
    let usable_w = body.w.saturating_sub(u16::from(can_scroll));
    let col_w = if columns == 2 {
        usable_w.saturating_sub(1) / 2
    } else {
        usable_w
    };
    if columns == 2 {
        view.vline(body.x + col_w, body.y, body.h, Line::thin(p.border_soft));
    }
    let mut y = body.y;
    for row_index in visible_rows {
        if y >= body.bottom() {
            break;
        }
        for col in 0..columns {
            let index = row_index * columns + col;
            let Some(entry) = read_series.get(index).copied() else {
                continue;
            };
            let x = if col == 0 { body.x } else { body.x + col_w + 1 };
            let cell_w = col_w.min(body.right().saturating_sub(x));
            if cell_w < 4 {
                continue;
            }
            let unit = if entry.unit.is_empty() {
                String::new()
            } else {
                format!(" [{}]", entry.unit)
            };
            let read = if entry.plot { "" } else { " [Read]" };
            let left = format!(" {}{}{}", entry.name, unit, read);
            let value_a = if paired {
                cursor_a.and_then(|cursor| cursor_value(entry, cursor))
            } else if let Some(cursor) = single {
                cursor_value(entry, cursor)
            } else {
                entry.latest.map(|(_, value)| value)
            };
            let value_b = if paired {
                cursor_b.and_then(|cursor| cursor_value(entry, cursor))
            } else {
                None
            };
            let right = if paired {
                let delta = match (value_a, value_b) {
                    (Some(a), Some(b)) if a.is_finite() && b.is_finite() => {
                        let diff = b - a;
                        if diff >= 0.0 {
                            format!("+{}", fmt_analysis_value(Some(diff)))
                        } else {
                            fmt_analysis_value(Some(diff))
                        }
                    }
                    _ => "—".to_string(),
                };
                format!(
                    "A {}  B {}  Δ {}",
                    fmt_analysis_value(value_a),
                    fmt_analysis_value(value_b),
                    delta
                )
            } else {
                fmt_analysis_value(value_a)
            };
            let right_w = text_width(&right).min(cell_w.saturating_sub(2)) as u16;
            let left_w = cell_w.saturating_sub(right_w + 3);
            view.print(
                x,
                y,
                &TableState::clip_text(&left, left_w),
                Style::new().fg(p.text),
            );
            view.print_aligned(
                x + cell_w.saturating_sub(right_w + 1),
                y,
                right_w,
                &right,
                Align::Right,
                Style::new().fg(p.strong).bold(),
            );
            let stats = if paired && from_us <= to_us {
                entry
                    .exact_stats
                    .as_ref()
                    .map(|stats| (stats.min, stats.avg, stats.max, stats.std, stats.count))
            } else {
                None
            };
            if paired
                && y + 1 < body.bottom()
                && let Some((min, avg, max, std, count)) = stats
            {
                let text = format!(
                    "   min {} · avg {} · max {} · σ {} · {} pts",
                    fmt_analysis_value(Some(min)),
                    fmt_analysis_value(Some(avg)),
                    fmt_analysis_value(Some(max)),
                    fmt_analysis_value(Some(std)),
                    count
                );
                view.print(
                    x,
                    y + 1,
                    &TableState::clip_text(&text, cell_w.saturating_sub(2)),
                    st(p.muted),
                );
            }
        }
        y += row_h;
    }
    if read_series.is_empty() {
        view.print(
            body.x + 1,
            body.y,
            &TableState::clip_text(" No Read signals", body.w.saturating_sub(2)),
            st(p.dim),
        );
    }
    if can_scroll {
        scroll.draw_scrollbar(
            view,
            Rect::new(body.right() - 1, body.y, 1, body.h),
            &p.scrollbar_style(),
        );
    }
}

/// Character cells are roughly 2.75 times taller than they are wide with the
/// default 16 px canvat font; divide the row span by that ratio so marker
/// points stay visually square on screen instead of turning into ovals.
const CHART_CELL_ASPECT: f32 = 2.75;

fn chart_square(
    chart: &mut canvat::VectorCanvas<'_>,
    x: f32,
    y: f32,
    width_cells: f32,
    fill: Fill,
) {
    let height_cells = width_cells / CHART_CELL_ASPECT;
    chart.fill_rect(
        x - width_cells / 2.0,
        y - height_cells / 2.0,
        width_cells,
        height_cells,
        fill,
    );
}

fn time_axis_label(seconds: f64, span_s: f64) -> String {
    let step = span_s.abs() / 4.0;
    let digits = if step >= 10.0 {
        0
    } else if step >= 1.0 {
        1
    } else if step >= 0.1 {
        2
    } else {
        3
    };
    let value = if seconds.abs() < 0.5 * 10f64.powi(-(digits as i32)) {
        0.0
    } else {
        seconds
    };
    format!("{value:.digits$}s")
}
fn fmt_axis_value(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let abs = value.abs();
    if abs >= 1e9 {
        format!("{:.1}G", value / 1e9)
    } else if abs >= 1e6 {
        format!("{:.1}M", value / 1e6)
    } else if abs >= 1e4 {
        format!("{:.1}k", value / 1e3)
    } else if abs >= 100.0 {
        format!("{value:.0}")
    } else if abs >= 1.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

fn draw_rate_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    _key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    view.fill_bg(area, p.table_row);
    if ui.rate_series.is_empty() {
        draw_empty(
            view,
            area,
            "No rate samples yet",
            "Start a measurement to see frame rate and bus load.",
            p,
        );
        return;
    }
    let fps = if app.snap.measuring && !app.snap.trace_paused {
        ui.fps
    } else {
        0.0
    };
    let header = format!(" rate {fps:.0} f/s");
    view.print(area.x, area.y, &header, Style::new().fg(p.strong).bold());
    let snap = &app.snap;
    let mut x = area.x + text_width(&header) as u16 + 2;
    for (index, channel) in snap.channels.iter().enumerate() {
        let rate = snap
            .bus_loads
            .get(index)
            .map(|load| load.frame_rate())
            .unwrap_or(0.0);
        let load = snap
            .bus_loads
            .get(index)
            .map(|load| load.load() * 100.0)
            .unwrap_or(0.0);
        let text = format!("{}: {rate:.0} f/s {load:.1}%  ", channel.name);
        let w = text_width(&text) as u16;
        if x + w > area.right() {
            break;
        }
        let color = bus_color(p, index);
        view.print(x, area.y, &text, Style::new().fg(color));
        x += w;
    }
    if area.h < 4 {
        return;
    }
    let plot = Rect::new(area.x, area.y + 1, area.w, area.h.saturating_sub(2));
    let max_total = ui
        .rate_series
        .iter()
        .map(|point| point.total)
        .fold(0.0f64, f64::max)
        .max(10.0)
        * 1.1;
    let len = ui.rate_series.len();
    {
        let mut chart = view.vector(plot);
        for tick in 0..=3u16 {
            let y = tick as f32 * plot.h as f32 / 3.0;
            chart.dashed_line(
                0.0,
                y,
                plot.w as f32,
                y,
                1.0,
                1.0,
                Stroke::new(p.chart_grid, 1.0),
            );
        }
        let sample_x = |index: usize| -> f32 {
            if len <= 1 {
                0.0
            } else {
                index as f32 / (len - 1) as f32 * plot.w.saturating_sub(1) as f32
            }
        };
        let total_pts: Vec<(f32, f32)> = ui
            .rate_series
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let y = (1.0 - (point.total / max_total).clamp(0.0, 1.0)) as f32 * plot.h as f32;
                (sample_x(index), y)
            })
            .collect();
        if total_pts.len() >= 2 {
            chart.polyline(&total_pts, Stroke::new(p.accent, 2.0));
        }
        let bus_count = snap.channels.len();
        for bus in 0..bus_count {
            let color = bus_color(p, bus);
            let pts: Vec<(f32, f32)> = ui
                .rate_series
                .iter()
                .enumerate()
                .filter_map(|(index, point)| {
                    point.bus_rates.get(bus).map(|rate| {
                        let y = (1.0 - (rate / max_total).clamp(0.0, 1.0)) as f32 * plot.h as f32;
                        (sample_x(index), y)
                    })
                })
                .collect();
            if pts.len() >= 2 {
                chart.polyline(&pts, Stroke::new(color, 1.2));
            }
        }
    }
    let labels = ["-12 s", "-9 s", "-6 s", "-3 s", "now"];
    if area.h >= 3 {
        let y = area.y + area.h - 1;
        for (i, label) in labels.iter().enumerate() {
            let lx = area.x + i as u16 * area.w.saturating_sub(4) / 4;
            if lx + text_width(label) as u16 <= area.right() {
                view.print(lx, y, label, st(p.muted));
            }
        }
    }
}

fn draw_bus_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    let buses = model::bus_stats(app);
    if buses.is_empty() {
        draw_empty(
            view,
            area,
            "No bus statistics yet",
            "Add a bus in Setup → Buses and Start a measurement.",
            p,
        );
        return;
    }
    let mut lines: Vec<(String, Style)> = Vec::new();
    for (index, bus) in buses.iter().enumerate() {
        let color = bus_color(p, index);
        lines.push((
            format!(
                "● {}  {} kbit/s  load {:.2}%",
                bus.name,
                bus.kbps,
                bus.load_now * 100.0
            ),
            Style::new().fg(color).bold(),
        ));
        let spark = sparkline(&bus.load_history, area.w.saturating_sub(10) as usize);
        lines.push((format!("  {spark}"), Style::new().fg(color)));
        for row in &bus.rows {
            let range = if row.min == "-" && row.max == "-" && row.avg == "-" {
                String::new()
            } else {
                format!("  min {} max {} avg {}", row.min, row.max, row.avg)
            };
            lines.push((
                format!("  {:<24} {:>10}{}", row.label, row.current, range),
                st(p.text),
            ));
        }
        lines.push((String::new(), st(p.dim)));
    }
    draw_scrollable_lines(ui, view, key, area, &lines, p, false);
}

fn sparkline(points: &[f64], width: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if points.is_empty() || width == 0 {
        return String::new();
    }
    let peak = points.iter().copied().fold(0.0f64, f64::max).max(0.25);
    let step = (points.len() as f64 / width as f64).max(1.0);
    let mut out = String::new();
    for slot in 0..width {
        let start = (slot as f64 * step) as usize;
        let end = (((slot + 1) as f64 * step) as usize)
            .min(points.len())
            .max(start + 1);
        if start >= points.len() {
            break;
        }
        let peak_bucket = points[start..end.min(points.len())]
            .iter()
            .copied()
            .fold(0.0f64, f64::max);
        let level = ((peak_bucket / peak).clamp(0.0, 1.0) * 7.0).round() as usize;
        out.push(BARS[level.min(7)]);
    }
    out
}

fn draw_write_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    let all_rows: Vec<WriteRow> = model::write_rows(app);
    if all_rows.is_empty() {
        draw_empty(
            view,
            area,
            "Nothing reported yet",
            "Command results, node output and bus events land here.",
            p,
        );
        return;
    }
    let query = panel_queries(ui, key);
    let rows: Vec<&WriteRow> = all_rows
        .iter()
        .filter(|row| model::write_row_matches(row, &query))
        .collect();
    if rows.is_empty() {
        draw_empty(
            view,
            area,
            "No Write lines match the filter",
            "Try kind:error, kind:warn, -script or a 0x address.",
            p,
        );
        ui.hits.push((area, Hit::WriteArea { key }));
        return;
    }
    let mut lines: Vec<(String, Style, usize)> = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let color = match row.kind {
            "error" => p.error,
            "warn" => p.warning,
            "script" => p.accent,
            _ => p.text,
        };
        let style = Style::new().fg(color);
        for line in model::write_wrapped_lines(row.wall_us, &row.text, area.w) {
            lines.push((line, style, row_index));
        }
    }
    let auto = ui.auto_follow.entry(key).or_insert(true);
    let scroll = ui.scrolls.entry(key).or_default();
    scroll.set_len(lines.len());
    scroll.set_viewport(area.h);
    if *auto {
        scroll.scroll_to(scroll.max_offset());
    }
    view.fill_bg(area, p.table_row);
    ui.hits.push((area, Hit::WriteArea { key }));
    let visible = scroll.visible_range();
    let viewport_h = area.h;
    for (index, (text, style, row_index)) in lines
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = area.y + (index - visible.start) as u16;
        let clipped = TableState::clip_text(text, area.w);
        view.print(area.x, y, &clipped, *style);
        ui.hits.push((
            Rect::new(area.x, y, area.w, 1),
            Hit::WriteLine {
                key,
                text: rows[*row_index].text.clone(),
            },
        ));
    }
    if scroll.can_scroll() && viewport_h > 0 {
        scroll.draw_scrollbar(
            view,
            Rect::new(area.right() - 1, area.y, 1, area.h),
            &p.scrollbar_style(),
        );
    }
}

fn draw_scrollable_lines(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    area: Rect,
    lines: &[(String, Style)],
    p: &Palette,
    auto_follow: bool,
) {
    let scroll = ui.scrolls.entry(key).or_default();
    scroll.set_len(lines.len());
    scroll.set_viewport(area.h);
    if auto_follow {
        scroll.scroll_to(scroll.max_offset());
    }
    view.fill_bg(area, p.table_row);
    let visible = scroll.visible_range();
    for (index, (text, style)) in lines
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = area.y + (index - visible.start) as u16;
        view.print(area.x, y, &TableState::clip_text(text, area.w), *style);
    }
    if scroll.can_scroll() {
        scroll.draw_scrollbar(
            view,
            Rect::new(area.right() - 1, area.y, 1, area.h),
            &p.scrollbar_style(),
        );
    }
}

// ---------------------------------------------------------------------------
// Overlays
// ---------------------------------------------------------------------------

fn draw_picker(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let panel_sources = match ui.picker.as_ref().map(|picker| &picker.target) {
        Some(PickTarget::PanelSources(id)) => ui
            .panel_book
            .active()
            .and_then(|page| {
                page.widgets.iter().find(|widget| {
                    widget.get("id").and_then(|value| value.as_str()) == Some(id.as_str())
                })
            })
            .map(super::panel::widget_sources)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let Some(picker) = ui.picker.as_mut() else {
        return;
    };
    picker.completion_layout = None;
    let full = view.rect();
    view.darken(full, 0.45);
    let transfer = picker.target.is_transfer();
    let width = if transfer {
        view.width()
            .saturating_sub(4)
            .clamp(72, 132)
            .min(view.width().saturating_sub(2))
    } else {
        picker_width(view.width()).min(view.width().saturating_sub(2))
    };
    let height = if transfer {
        view.height().saturating_sub(2).min(28)
    } else {
        view.height().saturating_sub(2).min(24)
    };
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let title = format!(" {} ", picker.target.title());
    view.print(rect.x + 1, rect.y, &title, title_style(p));
    let close_rect = Rect::new(rect.right().saturating_sub(6), rect.y, 5, 1);
    super::theme::render_button(
        view,
        close_rect,
        "Esc",
        Style::new().fg(p.text).bg(p.button),
        true,
    );
    if rect.h < 6 {
        return;
    }
    if transfer {
        let graphic_sources = match picker.target {
            PickTarget::Graphic { window } => app
                .graphics
                .get(window)
                .map(|cfg| {
                    cfg.signals
                        .iter()
                        .map(|signal| signal.key.text())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let sources = match picker.target {
            PickTarget::Graphic { .. } => graphic_sources,
            PickTarget::PanelSources(_) => panel_sources,
            _ => Vec::new(),
        };
        draw_transfer_picker(app, ui.ticks, view, p, picker, rect, close_rect, &sources);
        return;
    }
    let search = Rect::new(rect.x + 2, rect.y + 1, rect.w.saturating_sub(4), 1);
    view.fill_bg(search, p.panel_alt);
    view.print(search.x, search.y, " Search ", st(p.muted));
    let input_rect = Rect::new(
        search.x + text_width(" Search ") as u16,
        search.y,
        search.w.saturating_sub(text_width(" Search ") as u16),
        1,
    );
    let options = TextInputOptions::default()
        .styles(
            Style::new().fg(p.text),
            Style::new().fg(p.strong).bg(p.accent_bg),
            Style::new().fg(p.dim),
            Style::new().fg(p.background).bg(p.accent),
        )
        .placeholder("signal, message, bus, ecu or unit")
        .background(Style::new().fg(p.text).bg(p.input));
    picker.input.render(view, input_rect, ui.ticks, &options);
    let popup_anchor = Rect::new(input_rect.x, search.y, 1, 1);
    let popup_bounds = Rect::new(
        rect.x + 1,
        rect.y + 2,
        rect.w.saturating_sub(2),
        rect.h.saturating_sub(3),
    );
    picker.completion_anchor = popup_anchor;
    picker.completion_bounds = popup_bounds;
    let hint_y = rect.y + 2;
    let hint_rect = Rect::new(rect.x + 2, hint_y, rect.w.saturating_sub(4), 1);
    view.fill_bg(hint_rect, p.panel_alt);
    let count = format!("{} / {} ", picker.filtered.len(), picker.entries.len());
    let count_w = text_width(&count) as u16;
    let hint_w = hint_rect.w.saturating_sub(count_w);
    match picker.completion {
        Some(field) => {
            let key = format!(" {}: ", field.key());
            let key_w = text_width(&key).min(hint_w) as u16;
            view.print(
                hint_rect.x,
                hint_rect.y,
                &TableState::clip_text(&key, key_w),
                Style::new().fg(p.accent),
            );
            let completion_count = picker.completion_popup.items().len();
            let values = if completion_count == 0 {
                "no matching values".to_string()
            } else if completion_count == 1 {
                "1 match".to_string()
            } else {
                format!("{completion_count} matches")
            };
            let value_w = hint_w.saturating_sub(key_w);
            view.print(
                hint_rect.x + key_w,
                hint_rect.y,
                &TableState::clip_text(&values, value_w),
                if completion_count == 0 {
                    st(p.muted)
                } else {
                    st(p.text)
                },
            );
        }
        None => {
            view.print(
                hint_rect.x,
                hint_rect.y,
                &TableState::clip_text(" Filter: bus: msg: ecu: sig: unit:", hint_w),
                st(p.muted),
            );
        }
    }
    if hint_rect.w >= count_w {
        view.print(
            hint_rect.x + hint_rect.w.saturating_sub(count_w),
            hint_rect.y,
            &count,
            st(p.muted),
        );
    }
    let list = Rect::new(
        rect.x + 1,
        rect.y + 3,
        rect.w.saturating_sub(2),
        rect.h.saturating_sub(5),
    );
    view.fill_bg(list, p.table_row);
    let rows = list.h;
    picker.scroll.set_viewport(rows);
    let rows_n = rows.max(1) as usize;
    let offset = picker.scroll.offset();
    let selected = picker.selected;
    for row in 0..rows_n {
        let pos = offset + row;
        let Some(&entry_index) = picker.filtered.get(pos) else {
            break;
        };
        let Some(entry) = picker.entries.get(entry_index) else {
            break;
        };
        let y = list.y + row as u16;
        if pos == selected {
            view.fill_bg(Rect::new(list.x, y, list.w, 1), p.selection_row);
        }
        let unit = if entry.clear || entry.signal.unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", entry.signal.unit)
        };
        let unit_w = text_width(&unit).min(list.w / 3) as u16;
        let left_w = list.w.saturating_sub(unit_w + 2);
        let text = picker_entry_line(entry);
        view.print(
            list.x,
            y,
            &TableState::clip_text(&text, left_w),
            if pos == selected {
                Style::new().fg(p.strong).bold()
            } else {
                st(p.text)
            },
        );
        if unit_w > 0 {
            view.print(
                list.x + list.w.saturating_sub(unit_w),
                y,
                &unit,
                st(p.muted),
            );
        }
    }
    if picker.filtered.is_empty() {
        let has_query = !picker.input.text().trim().is_empty();
        let hint = if matches!(picker.target, PickTarget::PanelSysvar(_)) {
            if has_query {
                "Define a SysVar in Setup → Variables or change the filter."
            } else {
                "Define a SysVar in Setup → Variables first."
            }
        } else if has_query {
            "Try bus:, msg:, ecu:, sig: or unit: filters."
        } else {
            "Add a bus database or define a SysVar first."
        };
        let empty_title = if matches!(picker.target, PickTarget::PanelSysvar(_)) {
            "No matching SysVars"
        } else {
            "No matching signals"
        };
        draw_empty(view, list, empty_title, hint, p);
    }
    if rect.h >= 2 {
        let footer = if picker.target.is_panel() {
            " Click row to select"
        } else {
            " Click row to add"
        };
        let y = rect.y + rect.h - 1;
        view.print(
            rect.x + 1,
            y,
            &TableState::clip_text(footer, rect.w.saturating_sub(2)),
            st(p.muted),
        );
    }
    if picker.completion_popup.is_open() {
        let style = CompletionPopupStyle {
            background: Style::new().fg(p.text).bg(p.popup),
            border: Line::thin(p.border),
            selected: Style::new().fg(p.strong).bold().bg(p.selection_row),
            selected_detail: st(p.muted),
            detail: st(p.muted),
        };
        let layout = picker
            .completion_popup
            .render(view, popup_anchor, popup_bounds, &style);
        picker.completion_layout = layout;
    }
    picker.layout = Some(PickerLayout {
        rect,
        close: close_rect,
        list,
        transfer: None,
    });
}

fn picker_entry_line(entry: &super::app::PickerEntry) -> String {
    if entry.clear {
        " — clear source".to_string()
    } else if entry.bus.is_empty() {
        format!(" {}", entry.signal.name)
    } else if entry.ecu.is_empty() {
        format!(" {} · {} · {}", entry.bus, entry.message, entry.signal.name)
    } else {
        format!(
            " {} · {} · {} · {}",
            entry.bus, entry.message, entry.signal.name, entry.ecu
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_transfer_picker(
    app: &Session,
    ticks: u64,
    view: &mut View<'_>,
    p: &Palette,
    picker: &mut Picker,
    rect: Rect,
    close_rect: Rect,
    all_right_sources: &[String],
) {
    let inner_x = rect.x + 1;
    let inner_w = rect.w.saturating_sub(2);
    let middle_w = 8u16;
    let updown_w = 3u16;
    let fixed = 2 + middle_w + 2 + 1 + updown_w;
    let panes_w = inner_w.saturating_sub(fixed);
    let left_w = panes_w / 2;
    let right_w = panes_w - left_w;
    let left_x = inner_x;
    let middle_x = left_x + left_w + 2;
    let right_x = middle_x + middle_w + 2;
    let updown_x = right_x + right_w + 1;
    let filter_y = rect.y + 1;
    let header_y = rect.y + 2;
    let list_y = rect.y + 3;
    let list_h = rect.h.saturating_sub(5);
    let left_list = Rect::new(left_x, list_y, left_w, list_h);
    let right_list = Rect::new(right_x, list_y, right_w, list_h);
    let label = " Filter ";
    let label_w = text_width(label) as u16;
    let left_filter = Rect::new(
        left_x + label_w,
        filter_y,
        left_w.saturating_sub(label_w),
        1,
    );
    let right_filter = Rect::new(
        right_x + label_w,
        filter_y,
        right_w.saturating_sub(label_w),
        1,
    );
    for (x, width, focused) in [
        (
            left_x,
            left_w,
            picker.focus == super::app::PickerFocus::Left,
        ),
        (
            right_x,
            right_w,
            picker.focus == super::app::PickerFocus::Right,
        ),
    ] {
        let row = Rect::new(x, filter_y, width, 1);
        view.fill_bg(row, p.panel_alt);
        view.print(x, filter_y, label, st(p.muted));
        if focused {
            view.hline(x, filter_y, width, Line::thin(p.accent));
        }
    }
    let options = TextInputOptions::default()
        .styles(
            Style::new().fg(p.text),
            Style::new().fg(p.strong).bg(p.accent_bg),
            Style::new().fg(p.dim),
            Style::new().fg(p.background).bg(p.accent),
        )
        .placeholder("filter")
        .background(Style::new().fg(p.text).bg(p.input));
    picker.input.render(view, left_filter, ticks, &options);
    picker
        .right_input
        .render(view, right_filter, ticks, &options);
    let popup_anchor = Rect::new(left_filter.x, filter_y, 1, 1);
    let popup_bounds = Rect::new(left_x, list_y, left_w, list_h);
    picker.completion_anchor = popup_anchor;
    picker.completion_bounds = popup_bounds;

    let graphic = matches!(picker.target, PickTarget::Graphic { .. });
    let graphic_cfg = match picker.target {
        PickTarget::Graphic { window } => app.graphics.get(window),
        _ => None,
    };
    let left_rows = picker.filtered.clone();
    let right_rows = picker.right_filtered_sources(all_right_sources);
    let columns = graphic.then(|| {
        let plot_w = super::theme::checkbox_width("Plot");
        let usable = right_list.w.saturating_sub(1);
        let plot_x = right_list.x + usable.saturating_sub(plot_w);
        (plot_x, plot_w)
    });

    // Pane headers.
    let left_header = Rect::new(left_x, header_y, left_w, 1);
    let right_header = Rect::new(right_x, header_y, right_w, 1);
    view.fill_bg(left_header, p.header);
    view.fill_bg(right_header, p.header);
    let header_style = Style::new().fg(p.strong).bg(p.header).bold();
    view.print(
        left_x + 1,
        header_y,
        &TableState::clip_text(
            &format!("Available ({})", left_rows.len()),
            left_w.saturating_sub(1),
        ),
        header_style,
    );
    let selected_title = format!("Selected ({})", right_rows.len());
    let right_title_w = columns.map_or(right_w, |(plot_x, _)| {
        plot_x.saturating_sub(right_x).saturating_sub(1)
    });
    view.print(
        right_x + 1,
        header_y,
        &TableState::clip_text(&selected_title, right_title_w.saturating_sub(1)),
        header_style,
    );
    if let Some((plot_x, plot_w)) = columns {
        let all_checked = !right_rows.is_empty()
            && right_rows.iter().all(|source| {
                graphic_cfg
                    .and_then(|cfg| {
                        cfg.signals
                            .iter()
                            .find(|signal| signal.key.text() == *source)
                    })
                    .is_some_and(|signal| signal.plot)
            });
        let check_style = Style::new().fg(p.text).bg(p.header);
        super::theme::render_checkbox(
            view,
            Rect::new(plot_x, header_y, plot_w, 1),
            "Plot",
            all_checked,
            check_style,
            true,
        );
    }

    // Left (available) list.
    view.fill_bg(left_list, p.table_row);
    picker.scroll.set_viewport(left_list.h);
    let left_offset = picker.scroll.offset();
    let left_selected = picker.selected;
    for row in 0..left_list.h as usize {
        let pos = left_offset + row;
        let Some(entry_index) = left_rows.get(pos).copied() else {
            break;
        };
        let Some(entry) = picker.entries.get(entry_index) else {
            break;
        };
        let y = left_list.y + row as u16;
        let selected = pos == left_selected;
        if selected {
            view.fill_bg(Rect::new(left_list.x, y, left_list.w, 1), p.selection_row);
        }
        let unit = if entry.signal.unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", entry.signal.unit)
        };
        let unit_w = text_width(&unit).min(left_list.w / 3) as u16;
        let text_w = left_list.w.saturating_sub(unit_w + 2);
        view.print(
            left_list.x,
            y,
            &TableState::clip_text(&picker_entry_line(entry), text_w),
            if selected {
                Style::new().fg(p.strong).bold()
            } else {
                st(p.text)
            },
        );
        if unit_w > 0 {
            view.print(
                left_list.x + left_list.w.saturating_sub(unit_w),
                y,
                &unit,
                st(p.muted),
            );
        }
    }
    if left_rows.is_empty() {
        view.print(
            left_list.x + 1,
            left_list.y,
            &TableState::clip_text("No available signals", left_list.w.saturating_sub(2)),
            st(p.dim),
        );
    }
    if picker.scroll.can_scroll() {
        picker.scroll.draw_scrollbar(
            view,
            Rect::new(left_list.right() - 1, left_list.y, 1, left_list.h),
            &p.scrollbar_style(),
        );
    }

    // Right (selected) list.
    view.fill_bg(right_list, p.table_row);
    picker.right_scroll.set_len(right_rows.len());
    let max_right_offset = right_rows.len().saturating_sub(right_list.h as usize);
    if picker.right_scroll.offset() > max_right_offset {
        picker.right_scroll.scroll_to(max_right_offset);
    }
    picker.right_scroll.set_viewport(right_list.h);
    let right_visible = picker.right_scroll.visible_range();
    let right_offset = picker.right_scroll.offset();
    let selected_source = picker.right_selected.clone();
    let dragging_source = picker.right_drag.clone();
    for row in 0..right_list.h as usize {
        let pos = right_offset + row;
        if pos >= right_visible.end {
            break;
        }
        let Some(source) = right_rows.get(pos) else {
            break;
        };
        let y = right_list.y + row as u16;
        let selected = selected_source.as_deref() == Some(source.as_str());
        let dragging = dragging_source.as_deref() == Some(source.as_str());
        let row_bg = if dragging {
            view.fill_bg(Rect::new(right_list.x, y, right_list.w, 1), p.accent_bg);
            p.accent_bg
        } else if selected {
            view.fill_bg(Rect::new(right_list.x, y, right_list.w, 1), p.selection_row);
            p.selection_row
        } else {
            p.table_row
        };
        let entry = picker
            .entries
            .iter()
            .find(|entry| picker_entry_source(entry) == *source);
        let unit = entry.map_or(String::new(), |entry| {
            if entry.signal.unit.is_empty() {
                String::new()
            } else {
                format!(" [{}]", entry.signal.unit)
            }
        });
        let text_area_w = columns.map_or(right_list.w, |(plot_x, _)| {
            plot_x.saturating_sub(right_list.x).saturating_sub(1)
        });
        let unit_w = text_width(&unit).min(text_area_w / 3) as u16;
        let text_w = text_area_w.saturating_sub(unit_w + 2);
        let text = entry.map_or_else(
            || format!(" {source}"),
            |entry| format!(" {}", entry.signal.name),
        );
        view.print(
            right_list.x,
            y,
            &TableState::clip_text(&text, text_w),
            if selected {
                Style::new().fg(p.strong).bg(row_bg).bold()
            } else {
                Style::new().fg(p.text).bg(row_bg)
            },
        );
        if unit_w > 0 {
            view.print(
                right_list.x + text_area_w.saturating_sub(unit_w),
                y,
                &unit,
                Style::new().fg(p.muted).bg(row_bg),
            );
        }
        if let Some((plot_x, _)) = columns {
            let plotted = graphic_cfg
                .and_then(|cfg| {
                    cfg.signals
                        .iter()
                        .find(|signal| signal.key.text() == *source)
                })
                .is_some_and(|signal| signal.plot);
            let box_style = Style::new().fg(p.text).bg(row_bg);
            super::theme::render_checkbox(
                view,
                Rect::new(plot_x, y, 2, 1),
                "",
                plotted,
                box_style,
                true,
            );
        }
    }
    if right_rows.is_empty() {
        view.print(
            right_list.x + 1,
            right_list.y,
            &TableState::clip_text(
                if picker.right_input.text().trim().is_empty() {
                    "Move or double-click signals from the left"
                } else {
                    "No selected rows match the filter"
                },
                right_list.w.saturating_sub(2),
            ),
            st(p.dim),
        );
    }
    if picker.right_scroll.can_scroll() {
        picker.right_scroll.draw_scrollbar(
            view,
            Rect::new(right_list.right() - 1, right_list.y, 1, right_list.h),
            &p.scrollbar_style(),
        );
    }

    // Middle transfer buttons.
    let button_style = Style::new().fg(p.text).bg(p.button);
    let total_buttons_h = 7u16;
    let start_y = list_y + list_h.saturating_sub(total_buttons_h) / 2;
    let move_right = Rect::new(middle_x, start_y, middle_w, 1);
    let move_left = Rect::new(middle_x, start_y + 2, middle_w, 1);
    let all_right = Rect::new(middle_x, start_y + 4, middle_w, 1);
    let all_left = Rect::new(middle_x, start_y + 6, middle_w, 1);
    let left_has_selected = !left_rows.is_empty() && left_rows.get(left_selected).is_some();
    let selected_right_pos = selected_source
        .as_ref()
        .and_then(|selected| right_rows.iter().position(|source| source == selected));
    for (button, label, enabled) in [
        (move_right, "->", left_has_selected),
        (move_left, "<-", selected_right_pos.is_some()),
        (all_right, ">>", !left_rows.is_empty()),
        (all_left, "<<", !right_rows.is_empty()),
    ] {
        super::theme::render_button(view, button, label, button_style, enabled);
    }
    let move_up = Rect::new(updown_x, list_y, updown_w, 1);
    let move_down = Rect::new(updown_x, list_y + 2, updown_w, 1);
    let up_enabled = selected_right_pos.is_some_and(|pos| pos > 0);
    let down_enabled = selected_right_pos.is_some_and(|pos| pos + 1 < right_rows.len());
    super::theme::render_button(view, move_up, "↑", button_style, up_enabled);
    super::theme::render_button(view, move_down, "↓", button_style, down_enabled);

    // Footer.
    let footer = if graphic {
        " Double-click moves rows · drag right rows to reorder · header ticks select filtered"
    } else {
        " Double-click or arrows move rows · drag right rows to reorder"
    };
    view.print(
        rect.x + 1,
        rect.y + rect.h.saturating_sub(1),
        &TableState::clip_text(footer, rect.w.saturating_sub(2)),
        st(p.muted),
    );

    if picker.completion_popup.is_open() {
        let style = CompletionPopupStyle {
            background: Style::new().fg(p.text).bg(p.popup),
            border: Line::thin(p.border),
            selected: Style::new().fg(p.strong).bold().bg(p.selection_row),
            selected_detail: st(p.muted),
            detail: st(p.muted),
        };
        let layout = picker
            .completion_popup
            .render(view, popup_anchor, popup_bounds, &style);
        picker.completion_layout = layout;
    }
    picker.layout = Some(PickerLayout {
        rect,
        close: close_rect,
        list: left_list,
        transfer: Some(TransferPickerLayout {
            left_filter,
            right_filter,
            left_list,
            right_list,
            move_right,
            move_left,
            all_right,
            all_left,
            move_up,
            move_down,
            plot_column: columns.map(|(plot_x, plot_w)| Rect::new(plot_x, list_y, plot_w, list_h)),
        }),
    });
}

fn picker_width(w: u16) -> u16 {
    w.saturating_sub(8).clamp(40, 88)
}

fn draw_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    ui.overlay_hit_start = ui.hits.len();
    let kind = match ui.modal.as_ref() {
        Some(Modal::Help) => 0,
        Some(Modal::About) => 13,
        Some(Modal::Buses(_)) => 1,
        Some(Modal::Generator(_)) => 2,
        Some(Modal::Scripts(_)) => 3,
        Some(Modal::Variables(_)) => 4,
        Some(Modal::Triggers(_)) => 5,
        Some(Modal::Measurement(_)) => 6,
        Some(Modal::Unsaved { .. }) => 7,
        Some(Modal::Filter(_)) => 8,
        Some(Modal::ReferenceOffset { .. }) => 9,
        Some(Modal::ReplaySetup(_)) => 10,
        Some(Modal::ReplayPlayTo { .. }) => 11,
        Some(Modal::ValueRow(_)) => 12,
        None => return,
    };
    view.darken(view.rect(), 0.45);
    match kind {
        0 => draw_help_modal(view, ui, p),
        1 => draw_buses_modal(app, ui, view, p),
        2 => draw_generator_modal(app, ui, view, p),
        3 => super::scripts::draw_scripts_modal(app, ui, view, p),
        4 => super::variables::draw_variables_modal(app, ui, view, p),
        5 => super::triggers::draw_triggers_modal(app, ui, view, p),
        6 => super::measurement::draw_measurement_modal(app, ui, view, p),
        7 => draw_unsaved_modal(ui, view),
        8 => draw_filter_modal(ui, view, p),
        9 => draw_reference_offset_modal(app, ui, view, p),
        10 => super::replay::draw_replay_modal(app, ui, view, p),
        11 => draw_replay_play_to_modal(ui, view, p),
        12 => draw_value_row_modal(app, ui, view, p),
        13 => draw_about_modal(view, ui, p),
        _ => {}
    }
}

fn wrapped_info_line(line: &str, width: u16) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    let leading = line.chars().take_while(|ch| *ch == ' ').count();
    let indent = " ".repeat(leading);
    wrap_text(line, width.max(8))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            if index == 0 {
                part
            } else {
                format!("{indent}{}", part.trim_start())
            }
        })
        .collect()
}

fn draw_help_modal(view: &mut View<'_>, ui: &mut Ui, p: &Palette) {
    let lines = [
        "",
        "Standard workspace panels",
        "  Trace       raw frames, quick query (id: name: data: dir: bus: kind:), row menu",
        "  Messages    per-ID counts, cycle, payload; double-click or Expand shows signals",
        "  Rate        frame rate and per-bus rate/load, last 12 s",
        "  Graphic     two-pane signal picker (+ Add), A/B cursors, legend menu",
        "  Values      live value cards with big numbers, raw/min/max and optional bar",
        "  State       state bands over a trailing window; window dropdown picks 5 s .. 30 min",
        "  Messages stats / Bus load / Spec / SOME/IP / Write",
        "  Setup menu: Generator (entries, sources, replay blocks) and Buses",
        "",
        "Shortcuts",
        "  Ctrl+N New   Ctrl+O Open   Ctrl+S Save   Ctrl+Shift+S Save as",
        "  Ctrl+Q Quit   Ctrl+T Theme   F1 Help   F5 Start/Stop   F9 Pause/Resume",
        "  Ctrl+C Copy row   Tab Next panel/table   Esc Close/cancel",
        "  Left/Right Switch menu   Up/Down Navigate   Enter Activate/apply",
        "  Shift+Wheel Scroll table columns",
        "",
        "Scripts editor",
        "  Tab Indent/complete   Shift+Tab Outdent   Alt+/ Completions",
        "  Ctrl+/ Comment   Alt+Up/Down Move line   Shift+Alt+Down Copy line",
        "  Ctrl+F Search   F9 Breakpoint   Backspace Remove indent",
        "",
        "  Click a panel name ▾ to choose/move a panel; drag split corner squares to resize",
        "  Right-click rows, chart legend or plot for per-item actions",
    ];
    let width = view.width().saturating_sub(8).clamp(40, 84);
    let content_w = width.saturating_sub(4);
    let display: Vec<(String, bool)> = lines
        .iter()
        .flat_map(|line| {
            let heading = !line.is_empty() && !line.starts_with(' ');
            wrapped_info_line(line, content_w)
                .into_iter()
                .enumerate()
                .map(move |(index, part)| (part, heading && index == 0))
        })
        .collect();
    let height = (display.len() as u16 + 2)
        .min(view.height().saturating_sub(2))
        .min(35);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    view.print(rect.x + 1, rect.y, " Help ", title_style(p));
    let close_w = 5u16;
    draw_button(
        ui,
        view,
        Rect::new(rect.right().saturating_sub(close_w + 1), rect.y, close_w, 1),
        "Esc",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::CloseModal),
    );
    let max_lines = rect.h.saturating_sub(2) as usize;
    for (index, (line, heading)) in display.iter().take(max_lines).enumerate() {
        let style = if *heading {
            Style::new().fg(p.accent).bold()
        } else {
            st(p.text)
        };
        view.print(
            rect.x + 2,
            rect.y + 1 + index as u16,
            &TableState::clip_text(line, content_w),
            style,
        );
    }
    ui.hits.push((rect, Hit::CloseModal));
}

fn draw_about_modal(view: &mut View<'_>, ui: &mut Ui, p: &Palette) {
    let lines: [String; 7] = [
        String::new(),
        format!("roxy-can {}", env!("CARGO_PKG_VERSION")),
        "Lightweight CAN / FlexRay / Ethernet analysis and simple automation.".to_string(),
        String::new(),
        "Native window and widgets: canvat (Direct2D / DirectWrite).".to_string(),
        "License: GPL-3.0.".to_string(),
        "Project files: .rxproj / .rxcan / .rxpanel".to_string(),
    ];
    let width = view.width().saturating_sub(8).clamp(40, 68);
    let content_w = width.saturating_sub(4);
    let display: Vec<(String, bool)> = lines
        .iter()
        .enumerate()
        .flat_map(|(index, line)| {
            wrapped_info_line(line, content_w)
                .into_iter()
                .enumerate()
                .map(move |(part_index, part)| (part, index == 1 && part_index == 0))
        })
        .collect();
    let height = (display.len() as u16 + 2)
        .min(view.height().saturating_sub(2))
        .min(14);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    view.print(rect.x + 1, rect.y, " About ", title_style(p));
    let close_w = 5u16;
    draw_button(
        ui,
        view,
        Rect::new(rect.right().saturating_sub(close_w + 1), rect.y, close_w, 1),
        "Esc",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::CloseModal),
    );
    let max_lines = rect.h.saturating_sub(2) as usize;
    for (index, (line, accent)) in display.iter().take(max_lines).enumerate() {
        let style = if *accent {
            Style::new().fg(p.accent).bold()
        } else {
            st(p.text)
        };
        view.print(
            rect.x + 2,
            rect.y + 1 + index as u16,
            &TableState::clip_text(line, content_w),
            style,
        );
    }
    ui.hits.push((rect, Hit::CloseModal));
}

struct BusDetailLine {
    text: String,
    style: Style,
    hit_all: Option<BusHit>,
    tail: Option<(&'static str, BusHit)>,
    badge: Option<(String, bool)>,
    edit_name: bool,
    dropdown: Option<(String, u16, BusHit)>,
    button: bool,
}

impl BusDetailLine {
    fn plain(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
            hit_all: None,
            tail: None,
            badge: None,
            edit_name: false,
            dropdown: None,
            button: false,
        }
    }

    fn action(mut self, hit: BusHit) -> Self {
        self.hit_all = Some(hit);
        self
    }

    fn tail(mut self, label: &'static str, hit: BusHit) -> Self {
        self.tail = Some((label, hit));
        self
    }

    fn badge(mut self, label: impl Into<String>, active: bool) -> Self {
        self.badge = Some((label.into(), active));
        self
    }

    fn dropdown(mut self, label: impl Into<String>, width: u16, hit: BusHit) -> Self {
        self.dropdown = Some((label.into(), width, hit));
        self
    }

    fn button(mut self, hit: BusHit) -> Self {
        self.hit_all = Some(hit);
        self.button = true;
        self
    }
}

fn sync_bus_hardware_select(state: &mut BusModal, bus: Option<&model::BusView>) {
    let Some(bus) = bus else {
        if !state.hardware_key.is_empty() || !state.hardware_choices.is_empty() {
            state.hardware_key.clear();
            state.hardware_choices.clear();
        }
        return;
    };
    let hw = &state.hardware;
    let mut key = format!("{}:{}", bus.kind, bus.index);
    let mut choices: Vec<BusHwChoice> = Vec::new();
    match bus.kind {
        "can" => {
            let attached = bus.can.as_ref().and_then(|can| can.attached.as_ref());
            if let Some(attached) = attached {
                key.push_str(&format!("|a:{}:{}", attached.driver, attached.adapter));
            }
            key.push_str(&hw.can_error);
            for channel in &hw.can {
                let tag = if channel.driver == "Vector" { "V" } else { "K" };
                let detail = channel
                    .detail
                    .as_ref()
                    .map(|detail| format!(" · {detail}"))
                    .unwrap_or_default();
                let label = format!("[{tag}] ch{} {} {detail}", channel.index, channel.name);
                key.push_str(&format!("|{label}"));
                let selected = attached.is_some_and(|attached| {
                    attached.driver == channel.driver && attached.adapter == channel.index
                });
                choices.push(BusHwChoice {
                    label,
                    selected,
                    action: BusHit::AttachCan {
                        driver: channel.driver.clone(),
                        index: channel.index,
                    },
                });
            }
        }
        "flexray" => {
            let attached = bus.flexray.as_ref();
            if let Some(fr) = attached {
                key.push_str(&format!("|a:{}:{}", fr.attached, fr.channel));
            }
            key.push_str(&hw.fr_error);
            for channel in &hw.fr {
                let detail = channel
                    .detail
                    .as_ref()
                    .map(|detail| format!(" · {detail}"))
                    .unwrap_or_default();
                let label = format!("[V] ch{} {}{detail}", channel.index, channel.name);
                key.push_str(&format!("|{label}"));
                let selected =
                    attached.is_some_and(|fr| fr.attached && fr.channel == channel.index);
                choices.push(BusHwChoice {
                    label,
                    selected,
                    action: BusHit::AttachFr(channel.index),
                });
            }
        }
        "ethernet" => {
            let attached = bus.ethernet.as_ref().and_then(|eth| eth.attached.as_ref());
            if let Some(attached) = attached {
                key.push_str(&format!("|a:{attached}"));
            }
            key.push_str(&hw.eth_error);
            for channel in &hw.eth {
                let label = format!("[N] {}", channel.name);
                key.push_str(&format!("|{label}"));
                let selected = attached.is_some_and(|attached| attached == &channel.device);
                choices.push(BusHwChoice {
                    label,
                    selected,
                    action: BusHit::AttachEth(channel.device.clone()),
                });
            }
        }
        _ => {}
    }
    if key == state.hardware_key {
        return;
    }
    state.hardware_key = key;
    state.hardware_choices = choices;
}

fn push_wrapped_detail(lines: &mut Vec<BusDetailLine>, text: &str, style: Style, width: u16) {
    for row in wrap_text(text, width.max(8)) {
        lines.push(BusDetailLine::plain(format!("  {row}"), style));
    }
}

fn draw_buses_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let width = view.width().saturating_sub(4).clamp(60, 112);
    let height = view.height().saturating_sub(2).clamp(16, 34);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let buses = model::bus_views(app);
    let probing = ui.hardware_probe.is_some();
    let attached = buses.iter().filter(|bus| bus.attached()).count();
    view.print(rect.x + 1, rect.y, " Buses ", title_style(p));
    let summary = format!(
        "{} bus{} · {attached} attached",
        buses.len(),
        if buses.len() == 1 { "" } else { "es" }
    );
    view.print(rect.x + 9, rect.y, &summary, st(p.muted));
    let close_w = 5u16;
    draw_button(
        ui,
        view,
        Rect::new(rect.right().saturating_sub(close_w + 1), rect.y, close_w, 1),
        "Esc",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::Bus(BusHit::Close)),
    );

    // Toolbar row.
    let toolbar_y = rect.y + 1;
    let probe_label = if probing {
        "Probing…"
    } else {
        "Probe hardware"
    };
    let toolbar_buttons: [(&str, BusHit, Option<Role>); 4] = [
        ("+ CAN", BusHit::AddCan, Some(Role::BusCan)),
        ("+ FR", BusHit::AddFr, Some(Role::BusFlexRay)),
        ("+ ETH", BusHit::AddEth, Some(Role::BusEthernet)),
        (probe_label, BusHit::RefreshHardware, None),
    ];
    let mut bx = rect.x + 1;
    for (label, action, role) in toolbar_buttons {
        let bw = (text_width(label) + 2) as u16;
        if bx + bw > rect.right().saturating_sub(1) {
            break;
        }
        let style = match role {
            Some(role) => Style::new().fg(role_color(p, role)).bg(p.button).bold(),
            None => Style::new().fg(p.text).bg(p.button),
        };
        draw_button(
            ui,
            view,
            Rect::new(bx, toolbar_y, bw, 1),
            label,
            style,
            Some(Hit::Bus(action)),
        );
        bx += bw + 1;
    }

    let main_y = rect.y + 2;
    let footer_y = rect.bottom().saturating_sub(2);
    let footer_rule_y = footer_y.saturating_sub(1);
    let main_h = footer_rule_y.saturating_sub(main_y);
    let list_w = 30u16.min(rect.w / 3);
    let list = Rect::new(rect.x + 1, main_y, list_w, main_h);
    let divider_x = list.right() + 1;
    let detail_x = divider_x + 2;
    let detail = Rect::new(
        detail_x,
        main_y,
        rect.right().saturating_sub(detail_x + 1),
        main_h,
    );
    view.vline(divider_x, main_y, main_h, Line::thin(p.border_soft));
    ui.modal_list = Some(list);
    ui.modal_detail = Some(detail);

    let selected = match &ui.modal {
        Some(Modal::Buses(state)) => state.selected.min(buses.len().saturating_sub(1)),
        _ => 0,
    };
    let (scroll_offset, visible_rows, list_can_scroll) = {
        if let Some(Modal::Buses(state)) = ui.modal.as_mut() {
            state.selected = selected;
            state.scroll.set_len(buses.len());
            state.scroll.set_viewport(list.h);
            (
                state.scroll.offset(),
                state.scroll.visible_range(),
                state.scroll.can_scroll(),
            )
        } else {
            (0, 0..0, false)
        }
    };
    view.fill_bg(list, p.table_row);
    if buses.is_empty() {
        draw_empty(
            view,
            list,
            "No buses yet",
            "Use + CAN / + FR / + ETH above.",
            p,
        );
    } else {
        for (index, bus) in buses
            .iter()
            .enumerate()
            .skip(visible_rows.start)
            .take(visible_rows.len())
        {
            let y = list.y + (index - scroll_offset) as u16;
            if y >= list.bottom() {
                break;
            }
            let row_rect = Rect::new(list.x, y, list.w.saturating_sub(1), 1);
            if index == selected {
                view.fill_bg(row_rect, p.selection_row);
            }
            let dot = if bus.attached() { "●" } else { "○" };
            let kind_color = bus_kind_color(p, bus.kind);
            view.print(
                list.x,
                y,
                dot,
                Style::new().fg(if bus.attached() { kind_color } else { p.dim }),
            );
            let text = if bus.label == bus.name {
                format!(" {}", bus.label)
            } else {
                format!(" {}  {}", bus.label, bus.name)
            };
            view.print(
                list.x + 1,
                y,
                &TableState::clip_text(&text, row_rect.w.saturating_sub(1)),
                if index == selected {
                    Style::new().fg(kind_color).bold()
                } else {
                    Style::new().fg(kind_color)
                },
            );
            ui.hits.push((row_rect, Hit::Bus(BusHit::Select(index))));
        }
    }
    if list_can_scroll && let Some(Modal::Buses(state)) = ui.modal.as_ref() {
        state.scroll.draw_scrollbar(
            view,
            Rect::new(list.right() - 1, list.y, 1, list.h),
            &p.scrollbar_style(),
        );
    }

    let selected_bus = buses.get(selected).cloned();
    if let Some(Modal::Buses(state)) = ui.modal.as_mut() {
        sync_bus_hardware_select(state, selected_bus.as_ref());
    }
    let detail_width = detail.w.saturating_sub(3);
    let mut lines: Vec<BusDetailLine> = Vec::new();
    let section_color = selected_bus
        .as_ref()
        .map(|bus| bus_kind_color(p, bus.kind))
        .unwrap_or(p.accent);
    let section = Style::new().fg(section_color).bold();
    let danger = Style::new().fg(p.error).bold();
    let push_header = |lines: &mut Vec<BusDetailLine>, text: String| {
        lines.push(BusDetailLine::plain(text, section));
    };
    if let Some(bus) = &selected_bus {
        let header = if bus.label == bus.name {
            format!(
                " {}  ·  {}  ·  {} frames",
                bus.label,
                bus_kind_label(bus.kind),
                bus.frames
            )
        } else {
            format!(
                " {}  {}  ·  {}  ·  {} frames",
                bus.label,
                bus.name,
                bus_kind_label(bus.kind),
                bus.frames
            )
        };
        lines.push(BusDetailLine::plain(
            header,
            role_style(p, bus_role(bus.kind)),
        ));
        let editing_name = matches!(
            &ui.modal,
            Some(Modal::Buses(state)) if state.edit_name.is_some()
        );
        match bus.kind {
            "can" | "flexray" => {
                if editing_name {
                    lines.push(BusDetailLine {
                        text: "  Name           ".to_string(),
                        style: st(p.text),
                        hit_all: None,
                        tail: None,
                        badge: None,
                        edit_name: true,
                        dropdown: None,
                        button: false,
                    });
                } else {
                    lines.push(
                        BusDetailLine::plain(format!("  Name           {}", bus.name), st(p.text))
                            .tail("Rename", BusHit::RenameStart),
                    );
                }
            }
            _ => {}
        }
        if let Some(can) = &bus.can {
            push_header(&mut lines, " Rates".to_string());
            let bitrate_w = max_label_width(&["1000 kbit/s ▾"]) + 2;
            let fd_rate_w = max_label_width(&["8000 kbit/s ▾"]) + 2;
            lines.push(
                BusDetailLine::plain("  Bitrate        ", st(p.text)).dropdown(
                    format!("{} kbit/s", can.bitrate_kbps),
                    bitrate_w,
                    BusHit::BitrateMenu,
                ),
            );
            lines.push(
                BusDetailLine::plain("  FD data phase  ", st(p.text)).dropdown(
                    format!("{} kbit/s", can.fd_data_kbps),
                    fd_rate_w,
                    BusHit::FdRateMenu,
                ),
            );
        } else if let Some(fr) = &bus.flexray {
            push_header(&mut lines, " FlexRay".to_string());
            lines.push(BusDetailLine::plain(
                format!(
                    "  Cluster        {}",
                    if fr.cluster.is_empty() {
                        "(unnamed)"
                    } else {
                        fr.cluster.as_str()
                    }
                ),
                st(p.text),
            ));
            if fr.cycle_us > 0 {
                lines.push(BusDetailLine::plain(
                    format!("  Cycle          {:.1} ms", fr.cycle_us as f64 / 1000.0),
                    st(p.text),
                ));
            }
        } else if let Some(eth) = &bus.ethernet {
            push_header(&mut lines, " Ethernet".to_string());
            lines.push(BusDetailLine::plain(
                format!(
                    "  {} clusters · {} frames · {} PDUs · {} endpoints",
                    eth.clusters, bus.frames, eth.pdus, eth.endpoints
                ),
                st(p.text),
            ));
        }

        push_header(
            &mut lines,
            format!(" Descriptions ({})", bus.descriptions.len()),
        );
        if bus.descriptions.is_empty() {
            lines.push(BusDetailLine::plain(
                "  None bound; frames stay raw.",
                st(p.dim),
            ));
        }
        for desc in &bus.descriptions {
            let cluster = if desc.cluster.is_empty() {
                String::new()
            } else {
                format!(" · {}", desc.cluster)
            };
            let kind = desc.kind.to_ascii_uppercase();
            lines.push(
                BusDetailLine::plain(
                    format!("  [{kind}] {}{cluster}", desc.file_name()),
                    st(p.text),
                )
                .tail(
                    "Remove",
                    BusHit::RemoveDescription {
                        kind: desc.kind,
                        path: desc.path.clone(),
                        cluster: desc.cluster.clone(),
                    },
                ),
            );
        }
        let pending_here = match &ui.modal {
            Some(Modal::Buses(state)) => state
                .pending
                .as_ref()
                .filter(|pending| pending.bus == bus.index && pending.kind == bus.kind)
                .map(|pending| {
                    (
                        pending.file_name(),
                        pending.clusters.clone(),
                        pending.error.clone(),
                    )
                }),
            _ => None,
        };
        if let Some((file, clusters, error)) = pending_here {
            lines.push(BusDetailLine::plain(
                format!("  Bind {file} to {}: choose cluster", bus.label),
                Style::new().fg(p.warning).bold(),
            ));
            if !error.is_empty() {
                push_wrapped_detail(
                    &mut lines,
                    &format!("error: {error}"),
                    st(p.error),
                    detail_width,
                );
            }
            for (index, cluster) in clusters.iter().enumerate() {
                lines.push(
                    BusDetailLine::plain(format!("  › {cluster}"), Style::new().fg(p.accent))
                        .action(BusHit::BindCluster(index)),
                );
            }
            lines.push(BusDetailLine::plain("  Cancel", st(p.muted)).action(BusHit::CancelPending));
        }
        lines.push(
            BusDetailLine::plain("+ Add description…", st(p.text)).button(BusHit::AddDescription),
        );

        if let Some(can) = &bus.can {
            push_header(&mut lines, " Nodes (click to toggle simulated)".to_string());
            if can.nodes.is_empty() {
                lines.push(BusDetailLine::plain(
                    "  No DBC nodes (bind a DBC).",
                    st(p.dim),
                ));
            }
            for node in &can.nodes {
                let status = if node.simulated { "sim" } else { "off" };
                lines.push(
                    BusDetailLine::plain(
                        format!("{}  ({} entries)", node.name, node.entries),
                        st(p.text),
                    )
                    .badge(status, node.simulated)
                    .action(BusHit::ToggleNode(node.name.clone())),
                );
            }
        }
        if let Some(fr) = &bus.flexray {
            push_header(&mut lines, format!(" ECUs ({})", fr.ecus.len()));
            if fr.ecus.is_empty() {
                lines.push(BusDetailLine::plain(
                    "  No ECUs declared in the cluster description.",
                    st(p.dim),
                ));
            }
            for ecu in &fr.ecus {
                if ecu.frames.is_empty() {
                    lines.push(BusDetailLine::plain(format!("  {}", ecu.name), st(p.text)));
                } else {
                    push_wrapped_detail(
                        &mut lines,
                        &format!(
                            "{} ({}): {}",
                            ecu.name,
                            ecu.frames.len(),
                            ecu.frames.join(", ")
                        ),
                        st(p.text),
                        detail_width,
                    );
                }
            }
        }

        push_header(&mut lines, " Hardware".to_string());
        if let Some(can) = &bus.can {
            match &can.attached {
                Some(attached) => {
                    lines.push(
                        BusDetailLine::plain(
                            format!(
                                "  {} ch{} · {} kbit/s{} · {}{}",
                                attached.driver,
                                attached.adapter,
                                attached.kbps,
                                if attached.fd { " FD" } else { "" },
                                if attached.can_tx { "TX" } else { "RX" },
                                attached
                                    .tx_fail
                                    .as_ref()
                                    .map(|fail| format!(" · {fail}"))
                                    .unwrap_or_default()
                            ),
                            st(p.text),
                        )
                        .tail("Detach", BusHit::DetachCan),
                    );
                }
                None => lines.push(BusDetailLine::plain("  Adapter: none", st(p.dim))),
            }
        } else if let Some(fr) = &bus.flexray {
            if fr.attached {
                lines.push(
                    BusDetailLine::plain(format!("  Watch: ch{}", fr.channel), st(p.text))
                        .tail("Detach", BusHit::DetachFr),
                );
            } else {
                lines.push(BusDetailLine::plain("  Watch: none", st(p.dim)));
            }
        } else if let Some(eth) = &bus.ethernet {
            if let Some(device) = &eth.attached {
                lines.push(
                    BusDetailLine::plain(format!("  Live port: {device}"), st(p.text))
                        .tail("Detach", BusHit::DetachEth),
                );
            } else {
                lines.push(BusDetailLine::plain("  Live port: none", st(p.dim)));
            }
            let header = if app.eth_length_includes_header {
                "  FRAME-LENGTH includes L2 header: yes"
            } else {
                "  FRAME-LENGTH includes L2 header: no"
            };
            lines.push(
                BusDetailLine::plain(header, st(p.text))
                    .action(BusHit::ToggleEthHeader)
                    .tail("Toggle", BusHit::ToggleEthHeader),
            );
        }
        let hardware = match &ui.modal {
            Some(Modal::Buses(state)) => Some(&state.hardware),
            _ => None,
        };
        let hardware_choices = match &ui.modal {
            Some(Modal::Buses(state)) => state.hardware_choices.clone(),
            _ => Vec::new(),
        };
        let hardware_dropdown = |placeholder: &str| {
            let display = hardware_choices
                .iter()
                .find(|choice| choice.selected)
                .map(|choice| choice.label.clone())
                .unwrap_or_else(|| placeholder.to_string());
            let width = hardware_choices
                .iter()
                .map(|choice| text_width(&choice.label))
                .max()
                .unwrap_or(0)
                .max(text_width(&display)) as u16
                + 2;
            (display, width)
        };
        if let Some(hardware) = hardware {
            match bus.kind {
                "can" => {
                    if !hardware.can_error.is_empty() {
                        push_wrapped_detail(
                            &mut lines,
                            &format!("hardware: {}", hardware.can_error),
                            st(p.warning),
                            detail_width,
                        );
                    }
                    if hardware.can.is_empty() {
                        let message = if probing && hardware.can_error.is_empty() {
                            "  Probing CAN hardware…"
                        } else {
                            "  No CAN hardware channels found."
                        };
                        lines.push(BusDetailLine::plain(message, st(p.dim)));
                    } else {
                        let (display, width) = hardware_dropdown("Select CAN hardware…");
                        lines.push(BusDetailLine::plain("  Adapter  ", st(p.text)).dropdown(
                            display,
                            width,
                            BusHit::HardwareMenu,
                        ));
                    }
                }
                "flexray" => {
                    if !hardware.fr_error.is_empty() {
                        push_wrapped_detail(
                            &mut lines,
                            &format!("hardware: {}", hardware.fr_error),
                            st(p.warning),
                            detail_width,
                        );
                    }
                    if hardware.fr.is_empty() {
                        let message = if probing && hardware.fr_error.is_empty() {
                            "  Probing FlexRay hardware…"
                        } else {
                            "  No FlexRay hardware channels found."
                        };
                        lines.push(BusDetailLine::plain(message, st(p.dim)));
                    } else {
                        let (display, width) = hardware_dropdown("Select FlexRay channel…");
                        lines.push(BusDetailLine::plain("  Channel  ", st(p.text)).dropdown(
                            display,
                            width,
                            BusHit::HardwareMenu,
                        ));
                    }
                }
                "ethernet" => {
                    if !hardware.eth_error.is_empty() {
                        push_wrapped_detail(
                            &mut lines,
                            &format!("hardware: {}", hardware.eth_error),
                            st(p.warning),
                            detail_width,
                        );
                    }
                    if hardware.eth.is_empty() {
                        let message = if probing && hardware.eth_error.is_empty() {
                            "  Probing Ethernet interfaces…"
                        } else {
                            "  No Npcap Ethernet interfaces found."
                        };
                        lines.push(BusDetailLine::plain(message, st(p.dim)));
                    } else {
                        let (display, width) = hardware_dropdown("Select Ethernet port…");
                        lines.push(BusDetailLine::plain("  Port     ", st(p.text)).dropdown(
                            display,
                            width,
                            BusHit::HardwareMenu,
                        ));
                    }
                }
                _ => {}
            }
        }
        lines.push(BusDetailLine::plain("", st(p.text)));
        lines.push(BusDetailLine::plain("Remove bus", danger).button(BusHit::RemoveBus));
    } else {
        lines.push(BusDetailLine::plain(
            " No buses in this session.",
            st(p.muted),
        ));
        lines.push(BusDetailLine::plain(
            " Add a CAN, FlexRay or Ethernet bus above.",
            st(p.dim),
        ));
    }

    let (detail_offset, detail_visible, detail_can_scroll) = {
        if let Some(Modal::Buses(state)) = ui.modal.as_mut() {
            state.detail_scroll.set_len(lines.len());
            state.detail_scroll.set_viewport(detail.h);
            (
                state.detail_scroll.offset(),
                state.detail_scroll.visible_range(),
                state.detail_scroll.can_scroll(),
            )
        } else {
            (0, 0..0, false)
        }
    };
    view.fill_bg(detail, p.panel);
    let row_x = detail.x + 1;
    let row_w = detail.w.saturating_sub(2);
    for (index, line) in lines
        .iter()
        .enumerate()
        .skip(detail_visible.start)
        .take(detail_visible.len())
    {
        let y = detail.y + (index - detail_offset) as u16;
        if y >= detail.bottom() {
            break;
        }
        let row_rect = Rect::new(row_x, y, row_w, 1);
        if line.edit_name {
            let prefix = line.text.as_str();
            view.print(row_x, y, prefix, line.style);
            let input_x = row_x + text_width(prefix) as u16;
            let input_rect = Rect::new(
                input_x,
                y,
                row_w.saturating_sub(text_width(prefix) as u16),
                1,
            );
            if input_rect.w > 2
                && let Some(Modal::Buses(state)) = ui.modal.as_mut()
            {
                if let Some(input) = state.edit_name.as_mut() {
                    let options = TextInputOptions::default()
                        .styles(
                            Style::new().fg(p.text),
                            Style::new().fg(p.strong).bg(p.accent_bg),
                            Style::new().fg(p.dim),
                            Style::new().fg(p.background).bg(p.accent),
                        )
                        .placeholder("bus name")
                        .background(Style::new().fg(p.text).bg(p.input));
                    input.render(view, input_rect, ui.ticks, &options);
                }
            } else if input_rect.w > 0 {
                // No input state: show placeholder-free empty field.
                view.fill_bg(input_rect, p.input);
            }
            continue;
        }
        if let Some((label, width, hit)) = &line.dropdown {
            let prefix = line.text.as_str();
            view.print(row_x, y, prefix, line.style);
            let prefix_w = text_width(prefix) as u16;
            let label = format!("{label} ▾");
            let bw = (*width).min(row_w.saturating_sub(prefix_w));
            if bw > 0 {
                draw_button(
                    ui,
                    view,
                    Rect::new(row_x + prefix_w, y, bw, 1),
                    &label,
                    Style::new().fg(p.text).bg(p.button),
                    Some(Hit::Bus(hit.clone())),
                );
            }
            continue;
        }
        if line.button {
            let bw = (text_width(&line.text) as u16 + 2).min(row_w);
            if bw > 0 {
                draw_button(
                    ui,
                    view,
                    Rect::new(row_x, y, bw, 1),
                    &line.text,
                    line.style.bg(p.button),
                    line.hit_all.clone().map(Hit::Bus),
                );
            }
            continue;
        }
        let badge_w = line.badge.as_ref().map_or(0, |_| 5u16);
        let content_x = if let Some((badge, active)) = &line.badge {
            let color = if *active { p.accent } else { p.dim };
            let badge_x = row_x + 2;
            let badge_rect = Rect::new(badge_x, y, badge_w, 1);
            view.outline(badge_rect, Line::thin(color));
            let badge_text_w = text_width(badge) as u16;
            let text_x = badge_x + badge_w.saturating_sub(badge_text_w) / 2;
            view.print(
                text_x,
                y,
                &TableState::clip_text(badge, badge_w),
                Style::new().fg(color).bold(),
            );
            badge_x + badge_w + 1
        } else {
            row_x
        };
        let tail_w = line
            .tail
            .as_ref()
            .map(|(label, _)| text_width(label) as u16 + 3)
            .unwrap_or(0);
        let consumed = content_x.saturating_sub(row_x) + tail_w;
        let text_w = row_w.saturating_sub(consumed);
        view.print(
            content_x,
            y,
            &TableState::clip_text(&line.text, text_w),
            line.style,
        );
        if let Some((label, hit)) = &line.tail {
            let bw = (text_width(label) as u16 + 2).min(row_w);
            let tx = row_x + row_w.saturating_sub(bw);
            let fg = if matches!(hit, BusHit::RemoveDescription { .. }) {
                p.error
            } else {
                p.accent
            };
            draw_button(
                ui,
                view,
                Rect::new(tx, y, bw, 1),
                label,
                Style::new().fg(fg).bg(p.button).bold(),
                Some(Hit::Bus(hit.clone())),
            );
        }
        if let Some(hit) = &line.hit_all {
            ui.hits.push((row_rect, Hit::Bus(hit.clone())));
        }
    }
    if detail_can_scroll && let Some(Modal::Buses(state)) = ui.modal.as_ref() {
        state.detail_scroll.draw_scrollbar(
            view,
            Rect::new(detail.right().saturating_sub(1), detail.y, 1, detail.h),
            &p.scrollbar_style(),
        );
    }

    // Footer: bus mode and persistent inline error/hint.
    let wire_locked = app.snap.run_mode == crate::app::Mode::Replay;
    let real_bus = app.snap.real_bus;
    let mut fx = rect.x + 1;
    view.print(fx, footer_y, " Bus mode ", st(p.muted));
    fx += 10;
    for (label, real, enabled) in [
        ("Local only", false, !wire_locked),
        ("Real bus", true, !wire_locked && !app.snap.hw.is_empty()),
    ] {
        let bw = (text_width(label) + 2) as u16;
        let active = real == real_bus;
        let style = if !enabled {
            Style::new().fg(p.dim).bg(p.button)
        } else if active {
            Style::new().fg(p.background).bg(p.accent).bold()
        } else {
            Style::new().fg(p.text).bg(p.button)
        };
        draw_button_enabled(
            ui,
            view,
            Rect::new(fx, footer_y, bw, 1),
            label,
            style,
            Some(Hit::Bus(BusHit::BusMode(real))),
            enabled,
        );
        fx += bw + 1;
    }
    let hint = if wire_locked {
        "Replay is wire-free; switch Run mode to Simulation to change Bus mode."
    } else if app.snap.hw.is_empty() {
        "Attach an adapter first; adapters stay parked in Local only."
    } else if real_bus {
        "Attached adapters receive and transmit on the wire."
    } else {
        "Adapters stay parked; session traffic only."
    };
    if fx + 4 < rect.right() {
        view.print(
            fx + 1,
            footer_y,
            &TableState::clip_text(hint, rect.right().saturating_sub(fx + 2)),
            st(p.dim),
        );
    }
    form::footer_rule(view, rect, footer_rule_y, p);
    let error = match &ui.modal {
        Some(Modal::Buses(state)) => state.error.clone(),
        _ => String::new(),
    };
    let footer_text_y = rect.bottom().saturating_sub(1);
    if !error.is_empty() {
        form::footer_text(
            view,
            rect,
            footer_text_y,
            &format!("error: {error}"),
            form::footer_error_style(p),
            p,
        );
    } else {
        form::footer_text(
            view,
            rect,
            footer_text_y,
            "Click selects bus · click actions",
            form::footer_hint_style(p),
            p,
        );
    }

    // Confirm remove overlay.
    let confirm = match &ui.modal {
        Some(Modal::Buses(state)) => state
            .confirm_remove
            .as_ref()
            .map(|confirm| (confirm.kind, confirm.bus, confirm.label.clone())),
        _ => None,
    };
    if let Some((kind, _bus, label)) = confirm {
        let box_w = (rect.w.saturating_sub(8)).clamp(32, 54);
        let box_h = 6u16.min(rect.h);
        let box_rect = Rect::new(
            rect.x + rect.w.saturating_sub(box_w) / 2,
            rect.y + rect.h.saturating_sub(box_h) / 2,
            box_w,
            box_h,
        );
        view.cover(box_rect, Style::new().fg(p.text).bg(p.panel));
        view.outline(box_rect, Line::thin(p.error));
        view.print(
            box_rect.x + 1,
            box_rect.y,
            &format!(" Remove {label}? "),
            Style::new().fg(p.strong).bold(),
        );
        let message = if kind == "can" {
            "Its attachments, signals and trace rows are removed."
        } else {
            "The bus is removed from the project."
        };
        view.print(
            box_rect.x + 2,
            box_rect.y + 2,
            &TableState::clip_text(message, box_rect.w.saturating_sub(4)),
            st(p.muted),
        );
        let buttons_w = 10 + 1 + 8;
        let start_x = box_rect.x + box_rect.w.saturating_sub(buttons_w + 2);
        let y = box_rect.y + box_rect.h.saturating_sub(2);
        draw_button(
            ui,
            view,
            Rect::new(start_x, y, 10, 1),
            "Remove",
            Style::new().fg(p.background).bg(p.error).bold(),
            Some(Hit::Bus(BusHit::ConfirmRemove)),
        );
        draw_button(
            ui,
            view,
            Rect::new(start_x + 11, y, 8, 1),
            "Cancel",
            Style::new().fg(p.text).bg(p.button),
            Some(Hit::Bus(BusHit::CancelRemove)),
        );
    }
}

fn bus_kind_label(kind: &str) -> &'static str {
    match kind {
        "can" => "CAN",
        "flexray" => "FlexRay",
        "ethernet" => "Ethernet",
        _ => "bus",
    }
}

struct GenSpan {
    text: String,
    style: Style,
    hit: Option<GenAction>,
    input: Option<GenInput>,
    checkbox: Option<bool>,
    fixed_width: Option<u16>,
}

impl GenSpan {
    fn text(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
            hit: None,
            input: None,
            checkbox: None,
            fixed_width: None,
        }
    }

    fn button(text: impl Into<String>, style: Style, action: GenAction) -> Self {
        Self {
            text: format!(" {} ", text.into()),
            style,
            hit: Some(action),
            input: None,
            checkbox: None,
            fixed_width: None,
        }
    }
}

struct GenLine {
    spans: Vec<GenSpan>,
}

fn gen_line(text: impl Into<String>, style: Style) -> GenLine {
    GenLine {
        spans: vec![GenSpan::text(text, style)],
    }
}

fn gen_wrapped(lines: &mut Vec<GenLine>, text: &str, style: Style, width: u16) {
    for row in wrap_text(text, width.max(8)) {
        lines.push(gen_line(row, style));
    }
}

fn gen_field(text: impl Into<String>, placeholder: bool, p: &Palette, key: GenInput) -> GenSpan {
    GenSpan {
        text: format!(" {}", text.into()),
        style: Style::new()
            .fg(if placeholder { p.dim } else { p.text })
            .bg(p.input),
        hit: Some(GenAction::StartInput(key.clone())),
        input: Some(key),
        checkbox: None,
        fixed_width: None,
    }
}

fn gen_check(label: &str, checked: bool, p: &Palette, action: GenAction) -> GenSpan {
    gen_check_styled(
        label,
        checked,
        if checked {
            Style::new().fg(p.accent).bg(p.button).bold()
        } else {
            Style::new().fg(p.muted).bg(p.button)
        },
        action,
    )
}

fn gen_check_styled(label: &str, checked: bool, style: Style, action: GenAction) -> GenSpan {
    GenSpan {
        text: label.to_string(),
        style,
        hit: Some(action),
        input: None,
        checkbox: Some(checked),
        fixed_width: None,
    }
}

fn gen_file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

struct GenTableRow {
    spans: Vec<GenSpan>,
    selected: bool,
    header: bool,
    row_hit: Option<GenAction>,
}

fn gen_pad(text: &str, width: u16) -> String {
    if width == 0 {
        return String::new();
    }
    let clipped = TableState::clip_text(text, width);
    let used = text_width(&clipped) as u16;
    if used >= width {
        clipped
    } else {
        format!("{clipped}{}", " ".repeat((width - used) as usize))
    }
}

fn gen_cell(text: &str, width: u16, style: Style) -> GenSpan {
    GenSpan::text(gen_pad(text, width), style)
}

fn gen_box_cell(checked: bool, p: &Palette, action: GenAction) -> GenSpan {
    gen_checkbox_cell(
        checked,
        4,
        if checked {
            Style::new().fg(p.accent).bold()
        } else {
            Style::new().fg(p.dim)
        },
        action,
    )
}

fn gen_checkbox_cell(checked: bool, width: u16, style: Style, action: GenAction) -> GenSpan {
    GenSpan {
        text: String::new(),
        style,
        hit: Some(action),
        input: None,
        checkbox: Some(checked),
        fixed_width: Some(width),
    }
}

fn build_gen_table(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    width: u16,
) -> (GenTableRow, Vec<GenTableRow>) {
    match section.kind {
        "can" => build_gen_can_table(app, state, section, p, width),
        "flexray" => build_gen_fr_table(app, state, section, p, width),
        _ => build_gen_block_table(app, state, p, width),
    }
}

fn build_gen_can_table(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    width: u16,
) -> (GenTableRow, Vec<GenTableRow>) {
    let ch = section.index;
    let entries: Vec<_> = app
        .snap
        .tx
        .iter()
        .filter(|entry| entry.channel == ch)
        .collect();
    let (on_w, id_w, cycle_w, fd_w, brs_w, src_w, flag_w) = (4, 7, 10, 3, 4, 4, 2);
    let name_w = width
        .saturating_sub(on_w + id_w + cycle_w + fd_w + brs_w + src_w + flag_w)
        .max(8);
    let h = Style::new().fg(p.muted).bold();
    let header = GenTableRow {
        spans: vec![
            gen_cell("On", on_w, h),
            gen_cell("ID", id_w, h),
            gen_cell("Name", name_w, h),
            gen_cell("Cycle", cycle_w, h),
            gen_cell("FD", fd_w, h),
            gen_cell("BRS", brs_w, h),
            gen_cell("Src", src_w, h),
            gen_cell("!", flag_w, h),
        ],
        selected: false,
        header: true,
        row_hit: None,
    };
    let bold = Style::new().fg(p.strong).bold();
    let warn = Style::new().fg(p.warning).bold();
    let selected = state.entry_selected.min(entries.len().saturating_sub(1));
    let mut rows = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let is_selected = index == selected;
        let hex_id = format!("0x{:03X}", entry.id);
        let name = if entry.name.is_empty() {
            hex_id.as_str()
        } else {
            entry.name.as_str()
        };
        let fd_style = if entry.fd {
            Style::new().fg(p.accent).bold()
        } else {
            Style::new().fg(p.dim)
        };
        let brs_style = if !entry.fd {
            Style::new().fg(p.dim).dim()
        } else if entry.brs {
            Style::new().fg(p.accent).bold()
        } else {
            Style::new().fg(p.muted)
        };
        let flag = if !entry.gate_open {
            "!"
        } else if entry.muted {
            "m"
        } else {
            ""
        };
        let spans = vec![
            gen_box_cell(
                entry.active,
                p,
                GenAction::ToggleEntry {
                    ch,
                    id: entry.id,
                    on: !entry.active,
                },
            ),
            gen_cell(&hex_id, id_w, st(p.muted)),
            gen_cell(name, name_w, if entry.active { bold } else { st(p.text) }),
            gen_cell(
                &format!("{} ms", ms_text(entry.cycle_us)),
                cycle_w,
                st(p.muted),
            ),
            gen_checkbox_cell(
                entry.fd,
                fd_w,
                fd_style,
                GenAction::ToggleFd {
                    ch,
                    id: entry.id,
                    fd: !entry.fd,
                },
            ),
            gen_checkbox_cell(
                entry.brs,
                brs_w,
                brs_style,
                GenAction::ToggleBrs {
                    ch,
                    id: entry.id,
                    brs: !entry.brs,
                },
            ),
            gen_cell(&entry.srcs.len().to_string(), src_w, st(p.muted)),
            gen_cell(flag, flag_w, warn),
        ];
        rows.push(GenTableRow {
            spans,
            selected: is_selected,
            header: false,
            row_hit: Some(GenAction::SelectEntry(index)),
        });
    }
    (header, rows)
}

fn build_gen_fr_table(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    width: u16,
) -> (GenTableRow, Vec<GenTableRow>) {
    let bus = section.index;
    let entries: Vec<_> = app
        .snap
        .fr_tx
        .iter()
        .filter(|entry| entry.bus == bus)
        .collect();
    let bus_cycle = app
        .fr_db(bus)
        .map(|db| (db.params.cycle_time_ms * 1_000.0).round() as u64)
        .unwrap_or(0);
    let (on_w, slot_w, cycle_w, node_w, flag_w) = (4, 6, 10, 10, 8);
    let name_w = width
        .saturating_sub(on_w + slot_w + cycle_w + node_w + flag_w)
        .max(8);
    let h = Style::new().fg(p.muted).bold();
    let header = GenTableRow {
        spans: vec![
            gen_cell("On", on_w, h),
            gen_cell("Slot", slot_w, h),
            gen_cell("Name", name_w, h),
            gen_cell(if bus_cycle > 0 { "Every" } else { "Cycle" }, cycle_w, h),
            gen_cell("Node", node_w, h),
            gen_cell("Flags", flag_w, h),
        ],
        selected: false,
        header: true,
        row_hit: None,
    };
    let bold = Style::new().fg(p.strong).bold();
    let warn = Style::new().fg(p.warning).bold();
    let selected = state.entry_selected.min(entries.len().saturating_sub(1));
    let mut rows = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let is_selected = index == selected;
        let cycle = if bus_cycle > 0 {
            let count = (entry.cycle_us as f64 / bus_cycle as f64).round().max(1.0) as u64;
            format!("{count} cyc")
        } else {
            format!("{} ms", ms_text(entry.cycle_us))
        };
        let flags = if entry.muted && entry.undescribed {
            "muted/undescr"
        } else if entry.muted {
            "muted"
        } else if entry.undescribed {
            "undescribed"
        } else {
            ""
        };
        let name = if entry.name.is_empty() {
            format!("slot {}", entry.slot)
        } else {
            entry.name.clone()
        };
        rows.push(GenTableRow {
            spans: vec![
                gen_box_cell(
                    entry.active,
                    p,
                    GenAction::FrToggle {
                        bus,
                        slot: entry.slot,
                        on: !entry.active,
                    },
                ),
                gen_cell(&entry.slot.to_string(), slot_w, st(p.muted)),
                gen_cell(&name, name_w, if entry.active { bold } else { st(p.text) }),
                gen_cell(&cycle, cycle_w, st(p.muted)),
                gen_cell(&entry.node, node_w, st(p.muted)),
                gen_cell(flags, flag_w, warn),
            ],
            selected: is_selected,
            header: false,
            row_hit: Some(GenAction::SelectEntry(index)),
        });
    }
    (header, rows)
}

fn build_gen_block_table(
    app: &Session,
    state: &GenModal,
    p: &Palette,
    width: u16,
) -> (GenTableRow, Vec<GenTableRow>) {
    let buses = model::can_bus_choices(app);
    let bus_label = |channel: u8| {
        buses
            .iter()
            .find(|(index, _)| *index == channel)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| format!("CAN{}", channel + 1))
    };
    let (on_w, bus_w, node_w, ids_w, frames_w) = (4, 6, 10, 4, 7);
    let file_w = (width / 4).clamp(10, 24);
    let name_w = width
        .saturating_sub(on_w + bus_w + node_w + ids_w + frames_w + file_w)
        .max(8);
    let h = Style::new().fg(p.muted).bold();
    let header = GenTableRow {
        spans: vec![
            gen_cell("On", on_w, h),
            gen_cell("Name", name_w, h),
            gen_cell("Bus", bus_w, h),
            gen_cell("Node", node_w, h),
            gen_cell("IDs", ids_w, h),
            gen_cell("Frames", frames_w, h),
            gen_cell("File", file_w, h),
        ],
        selected: false,
        header: true,
        row_hit: None,
    };
    let bold = Style::new().fg(p.strong).bold();
    let selected = state
        .entry_selected
        .min(app.snap.blocks.len().saturating_sub(1));
    let mut rows = Vec::with_capacity(app.snap.blocks.len());
    for (index, block) in app.snap.blocks.iter().enumerate() {
        let is_selected = index == selected;
        let ids = if block.ids.is_empty() {
            String::new()
        } else {
            block.ids.len().to_string()
        };
        let status = if block.enabled {
            format!("{} f", block.frames)
        } else {
            "off".to_string()
        };
        rows.push(GenTableRow {
            spans: vec![
                gen_box_cell(
                    block.enabled,
                    p,
                    GenAction::BlockToggle {
                        id: block.id,
                        on: !block.enabled,
                    },
                ),
                gen_cell(&block.name, name_w, bold),
                gen_cell(&bus_label(block.channel), bus_w, st(p.muted)),
                gen_cell(
                    block.node_filter.as_deref().unwrap_or("all"),
                    node_w,
                    st(p.muted),
                ),
                gen_cell(&ids, ids_w, st(p.muted)),
                gen_cell(&status, frames_w, st(p.muted)),
                gen_cell(&gen_file_name(&block.path), file_w, st(p.muted)),
            ],
            selected: is_selected,
            header: false,
            row_hit: Some(GenAction::SelectEntry(index)),
        });
    }
    (header, rows)
}

fn gen_section_row_count(app: &Session, section: &model::GenSection) -> usize {
    match section.kind {
        "can" => app
            .snap
            .tx
            .iter()
            .filter(|entry| entry.channel == section.index)
            .count(),
        "flexray" => app
            .snap
            .fr_tx
            .iter()
            .filter(|entry| entry.bus == section.index)
            .count(),
        _ => app.snap.blocks.len(),
    }
}

fn draw_gen_table_row(
    view: &mut View<'_>,
    row: Rect,
    line: &GenTableRow,
    p: &Palette,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let row_bg = if line.header {
        p.panel_alt
    } else if line.selected {
        p.selection_row
    } else {
        p.table_row
    };
    if line.header || line.selected {
        view.fill_bg(row, row_bg);
    }
    if let Some(hit) = &line.row_hit {
        hits.push((row, Hit::Gen(hit.clone())));
    }
    draw_gen_line_spans(view, row, &line.spans, None, None, 0, p, row_bg, hits);
}

fn draw_generator_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let width = view.width().saturating_sub(4).clamp(72, 132);
    let height = view.height().saturating_sub(2).clamp(18, 40);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let ticks = ui.ticks;
    let btn = Style::new().fg(p.text).bg(p.button);
    let accent_btn = Style::new().fg(p.accent).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();

    let title = " Interactive Generator ";
    view.print(rect.x + 1, rect.y, title, title_style(p));
    let close_label = " Esc ";
    let close_w = text_width(close_label) as u16;
    let close_x = rect.right().saturating_sub(close_w + 2);
    let summary = format!(
        "{} entries · {} on",
        app.snap.tx.len(),
        app.snap.tx.iter().filter(|entry| entry.active).count()
    );
    let summary_x = rect.x + 1 + text_width(title) as u16 + 1;
    if close_x > summary_x + 2 {
        view.print(
            summary_x,
            rect.y,
            &TableState::clip_text(&summary, close_x.saturating_sub(summary_x + 1)),
            st(p.muted),
        );
        draw_button(
            ui,
            view,
            Rect::new(close_x, rect.y, close_w, 1),
            close_label.trim(),
            btn,
            Some(Hit::Gen(GenAction::Close)),
        );
    }

    let sections = model::gen_sections(app);
    let selected = if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
        state.selected = state.selected.min(sections.len().saturating_sub(1));
        state.table_rect = None;
        if let Some(picker) = state.kind_select.as_mut() {
            picker.anchor = None;
        }
        if let Some(picker) = state.fr_kind_select.as_mut() {
            picker.anchor = None;
        }
        state.selected
    } else {
        0
    };
    let main_y = rect.y + 1;
    let footer_hint_y = rect.bottom().saturating_sub(2);
    let footer_error_y = rect.bottom().saturating_sub(1);
    let footer_rule_y = footer_hint_y.saturating_sub(1);
    let main_h = footer_rule_y.saturating_sub(main_y);
    let list_w = 25u16.min(rect.w / 3).max(16);
    let list = Rect::new(rect.x + 1, main_y, list_w, main_h);
    let divider_x = list.right() + 1;
    let detail_x = divider_x + 2;
    let detail = Rect::new(
        detail_x,
        main_y,
        rect.right().saturating_sub(detail_x + 1),
        main_h,
    );
    ui.modal_list = Some(list);
    view.vline(divider_x, main_y, main_h, Line::thin(p.border_soft));
    view.fill_bg(list, p.table_row);

    let (scroll_offset, visible_rows, list_can_scroll) = {
        if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
            state.scroll.set_len(sections.len());
            state.scroll.set_viewport(list.h);
            state.scroll.ensure_visible(selected);
            (
                state.scroll.offset(),
                state.scroll.visible_range(),
                state.scroll.can_scroll(),
            )
        } else {
            (0, 0..0, false)
        }
    };
    let mut pending_hits: Vec<(Rect, Hit)> = Vec::new();
    if sections.is_empty() {
        view.print(list.x + 1, list.y, "No generator sections", st(p.dim));
    } else {
        for (index, section) in sections
            .iter()
            .enumerate()
            .skip(visible_rows.start)
            .take(visible_rows.len())
        {
            let y = list.y + (index - scroll_offset) as u16;
            if y >= list.bottom() {
                break;
            }
            let row_rect = Rect::new(list.x, y, list.w.saturating_sub(1), 1);
            if index == selected {
                view.fill_bg(row_rect, p.selection_row);
            }
            let count = format!("{}/{}", section.active, section.entries);
            let count_w = text_width(&count) as u16;
            let count_x = list.x + list.w.saturating_sub(1).saturating_sub(count_w);
            if count_x > list.x + 1 {
                view.print(count_x, y, &count, st(p.muted));
            }
            let label = if section.kind == "blocks" {
                section.label.clone()
            } else if section.name != section.label && !section.name.is_empty() {
                format!("{} {}", section.label, section.name)
            } else {
                section.label.clone()
            };
            view.print(
                list.x + 1,
                y,
                &TableState::clip_text(&label, count_x.saturating_sub(list.x + 2)),
                if index == selected {
                    Style::new().fg(p.strong).bold()
                } else {
                    st(p.text)
                },
            );
            pending_hits.push((row_rect, Hit::Gen(GenAction::Select(index))));
        }
    }
    if list_can_scroll && let Some(Modal::Generator(state)) = ui.modal.as_ref() {
        state.scroll.draw_scrollbar(
            view,
            Rect::new(list.right() - 1, list.y, 1, list.h),
            &p.scrollbar_style(),
        );
    }

    let section = sections.get(selected).cloned();
    let mut detail_body = Rect::new(detail.x, main_y, detail.w, 0);
    let mut detail_lines: Vec<GenLine> = Vec::new();
    if let Some(section) = &section {
        let row_count = gen_section_row_count(app, section);
        if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
            state.entry_selected = state.entry_selected.min(row_count.saturating_sub(1));
        }
        let has_toolbar = section.kind != "blocks";
        let header_y = main_y;
        let content_y = main_y + if has_toolbar { 2 } else { 1 };
        let content_h = main_h.saturating_sub(if has_toolbar { 2 } else { 1 });
        let row_x = detail.x + 1;
        let row_w = detail.w.saturating_sub(2);
        let heading = if section.kind == "blocks" {
            " Replay blocks".to_string()
        } else if section.name != section.label && !section.name.is_empty() {
            format!(" {} ({})", section.name, section.label)
        } else {
            format!(" {}", section.label)
        };
        let heading_spans = vec![
            GenSpan::text(heading, bold),
            GenSpan::text(
                format!("  ·  {} entries · {} on", section.entries, section.active),
                st(p.muted),
            ),
        ];
        draw_gen_line_spans(
            view,
            Rect::new(row_x, header_y, row_w, 1),
            &heading_spans,
            None,
            None,
            ticks,
            p,
            p.panel,
            &mut pending_hits,
        );
        if has_toolbar {
            let toolbar = if section.kind == "can" {
                vec![
                    GenSpan::button(
                        "All on",
                        btn,
                        GenAction::AllOn {
                            ch: section.index,
                            on: true,
                        },
                    ),
                    GenSpan::text(" ", st(p.text)),
                    GenSpan::button(
                        "All off",
                        btn,
                        GenAction::AllOn {
                            ch: section.index,
                            on: false,
                        },
                    ),
                    GenSpan::text(" ", st(p.text)),
                    GenSpan::button(
                        "Simulate nodes",
                        btn,
                        GenAction::SimulateNodes(section.index),
                    ),
                    GenSpan::text(" ", st(p.text)),
                    GenSpan::button(
                        "Add message…",
                        accent_btn,
                        GenAction::OpenAddMessage(section.index),
                    ),
                ]
            } else {
                vec![
                    GenSpan::button(
                        "All on",
                        btn,
                        GenAction::FrAllOn {
                            bus: section.index,
                            on: true,
                        },
                    ),
                    GenSpan::text(" ", st(p.text)),
                    GenSpan::button(
                        "All off",
                        btn,
                        GenAction::FrAllOn {
                            bus: section.index,
                            on: false,
                        },
                    ),
                    GenSpan::text(" ", st(p.text)),
                    GenSpan::button(
                        "Add slot…",
                        accent_btn,
                        GenAction::OpenAddFrSlot(section.index),
                    ),
                ]
            };
            draw_gen_line_spans(
                view,
                Rect::new(row_x, main_y + 1, row_w, 1),
                &toolbar,
                None,
                None,
                ticks,
                p,
                p.panel,
                &mut pending_hits,
            );
        }

        let table_row_w = detail.w.saturating_sub(1);
        let (header, rows) = match &ui.modal {
            Some(Modal::Generator(state)) if table_row_w > 0 => {
                build_gen_table(app, state, section, p, table_row_w)
            }
            _ => return,
        };
        let max_table_h = (content_h * 2 / 5)
            .clamp(3, 8)
            .min(content_h.saturating_sub(3).max(2));
        let table_h = (row_count as u16 + 1)
            .clamp(2, u16::MAX)
            .min(max_table_h)
            .min(content_h)
            .max(1);
        let table = Rect::new(detail.x, content_y, detail.w, table_h);
        ui.modal_detail = None;
        if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
            state.table_rect = Some(table);
        }
        view.fill_bg(table, p.table_row);
        draw_gen_table_row(
            view,
            Rect::new(table.x, table.y, table_row_w, 1),
            &header,
            p,
            &mut pending_hits,
        );
        let table_viewport = table_h.saturating_sub(1);
        let selected_entry = match &ui.modal {
            Some(Modal::Generator(state)) => state.entry_selected,
            _ => 0,
        };
        let (entry_visible, entry_scrollable) =
            if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
                state.entry_scroll.set_len(rows.len());
                state.entry_scroll.set_viewport(table_viewport);
                if !rows.is_empty() {
                    state
                        .entry_scroll
                        .ensure_visible(selected_entry.min(rows.len() - 1));
                }
                (
                    state.entry_scroll.visible_range(),
                    state.entry_scroll.can_scroll(),
                )
            } else {
                (0..0, false)
            };
        if rows.is_empty() {
            if table_viewport > 0 {
                view.print(
                    table.x + 1,
                    table.y + 1,
                    &TableState::clip_text(
                        " No entries — use the toolbar action to add one.",
                        table_row_w.saturating_sub(1),
                    ),
                    st(p.dim),
                );
            }
        } else {
            for (slot, index) in entry_visible.enumerate() {
                let Some(line) = rows.get(index) else {
                    break;
                };
                let y = table.y + 1 + slot as u16;
                if y >= table.bottom() {
                    break;
                }
                draw_gen_table_row(
                    view,
                    Rect::new(table.x, y, table_row_w, 1),
                    line,
                    p,
                    &mut pending_hits,
                );
            }
        }
        if entry_scrollable && let Some(Modal::Generator(state)) = ui.modal.as_ref() {
            state.entry_scroll.draw_scrollbar(
                view,
                Rect::new(table.right() - 1, table.y, 1, table.h),
                &p.scrollbar_style(),
            );
        }
        let separator_y = table.bottom();
        if separator_y < footer_hint_y {
            view.hline(detail.x, separator_y, detail.w, Line::thin(p.border_soft));
        }
        let detail_y = separator_y.saturating_add(1);
        let detail_h = footer_hint_y.saturating_sub(detail_y);
        detail_body = Rect::new(detail.x, detail_y, detail.w, detail_h);
        ui.modal_detail = Some(detail_body);
        detail_lines = match &ui.modal {
            Some(Modal::Generator(state)) => build_gen_lines(app, state, section, p, row_w),
            _ => Vec::new(),
        };
    } else {
        ui.modal_detail = Some(detail_body);
    }
    let body = detail_body;
    let lines = detail_lines;

    let active_key = match &ui.modal {
        Some(Modal::Generator(state)) => state.input.as_ref().map(|(key, _)| key.clone()),
        _ => None,
    };
    let (offset, visible, can_scroll) = {
        if let Some(Modal::Generator(state)) = ui.modal.as_mut() {
            state.detail_scroll.set_len(lines.len());
            state.detail_scroll.set_viewport(body.h);
            (
                state.detail_scroll.offset(),
                state.detail_scroll.visible_range(),
                state.detail_scroll.can_scroll(),
            )
        } else {
            (0, 0..0, false)
        }
    };
    view.fill_bg(body, p.panel);
    let row_x = body.x + 1;
    let row_w = body.w.saturating_sub(2);
    for (index, line) in lines
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = body.y + (index - offset) as u16;
        if y >= body.bottom() {
            break;
        }
        let state = match ui.modal.as_mut() {
            Some(Modal::Generator(state)) => Some(state.as_mut()),
            _ => None,
        };
        draw_gen_line_spans(
            view,
            Rect::new(row_x, y, row_w, 1),
            &line.spans,
            active_key.as_ref(),
            state,
            ticks,
            p,
            p.panel,
            &mut pending_hits,
        );
    }
    if can_scroll && let Some(Modal::Generator(state)) = ui.modal.as_ref() {
        state.detail_scroll.draw_scrollbar(
            view,
            Rect::new(body.right().saturating_sub(1), body.y, 1, body.h),
            &p.scrollbar_style(),
        );
    }

    let error = match &ui.modal {
        Some(Modal::Generator(state)) => state.error.clone(),
        _ => String::new(),
    };
    let hint = match section.as_ref().map(|section| section.kind) {
        Some("can") => {
            "Entries transmit only when On and their DBC node is Simulated. Cycle 0 is event-triggered."
        }
        Some("flexray") => {
            "FlexRay entries transmit only when On; the slot's sender is fixed by the description."
        }
        _ => "Replay a recorded ASC/BLF into a simulated bus; blocks start off.",
    };
    form::footer_rule(view, rect, footer_rule_y, p);
    form::footer_text(
        view,
        rect,
        footer_hint_y,
        hint,
        form::footer_hint_style(p),
        p,
    );
    if !error.is_empty() {
        form::footer_text(
            view,
            rect,
            footer_error_y,
            &format!("error: {error}"),
            form::footer_error_style(p),
            p,
        );
    }

    if let Some(Modal::Generator(state)) = ui.modal.as_mut()
        && state.picker.is_some()
    {
        let popup_w = rect.w.saturating_sub(10).clamp(36, 78);
        let popup_h = rect.h.saturating_sub(8).clamp(9, 18);
        let popup = Rect::new(
            rect.x + rect.w.saturating_sub(popup_w) / 2,
            rect.y + rect.h.saturating_sub(popup_h) / 2,
            popup_w,
            popup_h,
        );
        ui.modal_picker = Some(popup);
        view.cover(popup, Style::new().fg(p.text).bg(p.popup));
        view.outline(popup, Line::thin(p.accent));
        if let Some(picker) = state.picker.as_mut() {
            view.print(
                popup.x + 1,
                popup.y,
                &format!(" {} ", picker.title),
                Style::new().fg(p.strong).bg(p.popup).bold(),
            );
            let count = format!(
                " {} / {} ",
                picker.palette.filtered().len(),
                picker.palette.items().len()
            );
            let count_w = text_width(&count) as u16;
            if popup.right() > count_w + 2 {
                view.print(
                    popup.right().saturating_sub(count_w + 1),
                    popup.y,
                    &count,
                    st(p.muted),
                );
            }
            let query_rect = Rect::new(popup.x + 2, popup.y + 1, popup.w.saturating_sub(4), 1);
            if !query_rect.is_empty() {
                let options = TextInputOptions::default()
                    .styles(
                        Style::new().fg(p.text),
                        Style::new().fg(p.strong).bg(p.accent_bg),
                        Style::new().fg(p.dim),
                        Style::new().fg(p.background).bg(p.accent),
                    )
                    .placeholder("Type to filter…")
                    .background(Style::new().fg(p.text).bg(p.input));
                picker
                    .palette
                    .input_mut()
                    .render(view, query_rect, ticks, &options);
            }
            let list_h = popup.h.saturating_sub(4);
            let popup_list = Rect::new(popup.x + 2, popup.y + 2, popup.w.saturating_sub(4), list_h);
            let total = picker.palette.filtered().len();
            picker.palette.set_viewport(popup_list.h);
            let offset = picker.palette.scroll_offset();
            let selected = picker.palette.selected();
            let row_w = popup_list.w.saturating_sub(1);
            if total == 0 {
                view.print(popup_list.x, popup_list.y, " No matching items", st(p.dim));
            } else {
                for row in 0..popup_list.h {
                    let pos = offset + row as usize;
                    let Some(&entry_index) = picker.palette.filtered().get(pos) else {
                        break;
                    };
                    let Some(entry) = picker.entries.get(entry_index) else {
                        continue;
                    };
                    let y = popup_list.y + row;
                    let row_rect = Rect::new(popup_list.x, y, row_w, 1);
                    if pos == selected {
                        view.fill_bg(row_rect, p.selection_row);
                    }
                    view.print(
                        popup_list.x,
                        y,
                        &TableState::clip_text(&format!(" {}", entry.label), row_w),
                        if pos == selected {
                            Style::new().fg(p.strong).bold()
                        } else {
                            st(p.text)
                        },
                    );
                }
            }
        }
    }

    if let Some(Modal::Generator(state)) = ui.modal.as_mut()
        && let Some(picker) = state.kind_select.as_mut()
        && picker.select.is_open()
        && let Some(anchor) = picker.anchor
    {
        let bounds = Rect::new(0, 0, view.width(), view.height());
        let layout = picker.select.popup_layout(
            anchor,
            bounds,
            crate::sim::KINDS.len() as u16,
            PopupPlacement::Below,
            1,
        );
        picker.popup = Some(layout);
        view.cover(layout.rect, Style::new().fg(p.text).bg(p.popup));
        picker
            .select
            .render_popup(view, layout.rect, &popup_style());
    }
    if let Some(Modal::Generator(state)) = ui.modal.as_mut()
        && let Some(picker) = state.fr_kind_select.as_mut()
        && picker.select.is_open()
        && let Some(anchor) = picker.anchor
    {
        let bounds = Rect::new(0, 0, view.width(), view.height());
        let layout = picker.select.popup_layout(
            anchor,
            bounds,
            crate::sim::KINDS.len() as u16,
            PopupPlacement::Below,
            1,
        );
        picker.popup = Some(layout);
        view.cover(layout.rect, Style::new().fg(p.text).bg(p.popup));
        picker
            .select
            .render_popup(view, layout.rect, &popup_style());
    }

    ui.hits.extend(pending_hits);
}

#[allow(clippy::too_many_arguments)]
fn draw_gen_line_spans(
    view: &mut View<'_>,
    row: Rect,
    spans: &[GenSpan],
    active: Option<&GenInput>,
    mut state: Option<&mut GenModal>,
    ticks: u64,
    p: &Palette,
    row_bg: Color,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let mut x = row.x;
    let max_x = row.right();
    for span in spans {
        if x >= max_x {
            break;
        }
        let avail = max_x - x;
        if let Some(checked) = span.checkbox {
            let width = span
                .fixed_width
                .unwrap_or_else(|| theme::checkbox_width(&span.text));
            if width == 0 {
                continue;
            }
            let clipped = width > avail;
            let draw_w = width.min(avail);
            if draw_w > 0 {
                let mut style = span.style;
                if style.bg == Color::Reset {
                    style.bg = row_bg;
                }
                let rect = Rect::new(x, row.y, draw_w, 1);
                theme::render_checkbox(view, rect, &span.text, checked, style, true);
                if let Some(hit) = &span.hit {
                    hits.push((rect, Hit::Gen(hit.clone())));
                }
                x += draw_w;
            }
            if clipped {
                break;
            }
            continue;
        }
        if let Some(input_key) = &span.input
            && active.is_some_and(|key| key == input_key)
        {
            if let Some(state_box) = state.as_mut() {
                let state: &mut GenModal = state_box;
                if let Some((key, input)) = state.input.as_mut()
                    && key == input_key
                {
                    let input_rect = Rect::new(x, row.y, avail, 1);
                    let options = TextInputOptions::default()
                        .styles(
                            Style::new().fg(p.text),
                            Style::new().fg(p.strong).bg(p.accent_bg),
                            Style::new().fg(p.dim),
                            Style::new().fg(p.background).bg(p.accent),
                        )
                        .background(Style::new().fg(p.text).bg(p.input));
                    input.render(view, input_rect, ticks, &options);
                    hits.push((
                        input_rect,
                        Hit::Gen(GenAction::StartInput(input_key.clone())),
                    ));
                }
            }
            break;
        }
        let width = text_width(&span.text) as u16;
        if width == 0 {
            continue;
        }
        let clipped = width > avail;
        let draw_w = width.min(avail);
        let text = TableState::clip_text(&span.text, draw_w);
        view.print(x, row.y, &text, span.style);
        if let Some(hit) = &span.hit {
            let hit_rect = Rect::new(x, row.y, draw_w, 1);
            if let Some(state) = state.as_deref_mut() {
                if let Some(picker) = state.kind_select.as_mut()
                    && let GenAction::OpenSourceKind { ch, id, name } = hit
                    && picker.ch == *ch
                    && picker.id == *id
                    && picker.name == *name
                {
                    picker.anchor = Some(hit_rect);
                }
                if let Some(picker) = state.fr_kind_select.as_mut()
                    && let GenAction::FrOpenSourceKind { bus, slot, name } = hit
                    && picker.bus == *bus
                    && picker.slot == *slot
                    && picker.name == *name
                {
                    picker.anchor = Some(hit_rect);
                }
            }
            hits.push((hit_rect, Hit::Gen(hit.clone())));
        }
        x += width;
        if clipped {
            break;
        }
    }
}

fn build_gen_lines(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    width: u16,
) -> Vec<GenLine> {
    match section.kind {
        "can" => build_gen_can_lines(app, state, section, p, width),
        "flexray" => build_gen_fr_lines(app, state, section, p, width),
        _ => build_gen_block_lines(app, state, p, width),
    }
}

fn build_gen_can_lines(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    width: u16,
) -> Vec<GenLine> {
    let ch = section.index;
    let bold = Style::new().fg(p.strong).bold();
    let warn = Style::new().fg(p.warning).bold();
    let btn = Style::new().fg(p.text).bg(p.button);
    let on_btn = Style::new().fg(p.background).bg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let accent_btn = Style::new().fg(p.accent).bg(p.button);
    let entries: Vec<_> = app
        .snap
        .tx
        .iter()
        .filter(|entry| entry.channel == ch)
        .collect();
    let mut lines = Vec::new();
    if entries.is_empty() {
        lines.push(gen_line(
            " No generator entries on this bus. Add a DBC message above.",
            st(p.dim),
        ));
        return lines;
    }
    let channel_catalog = state
        .catalog
        .channels
        .iter()
        .find(|channel| channel.kind == "can" && channel.index == ch);
    let selected = state.entry_selected.min(entries.len().saturating_sub(1));
    for (index, entry) in entries.into_iter().enumerate() {
        if index != selected {
            continue;
        }
        let hex_id = format!("0x{:03X}", entry.id);
        let name = if entry.name.is_empty() {
            hex_id.clone()
        } else {
            entry.name.clone()
        };
        let mut spans = vec![
            gen_check(
                "On",
                entry.active,
                p,
                GenAction::ToggleEntry {
                    ch,
                    id: entry.id,
                    on: !entry.active,
                },
            ),
            GenSpan::text(" ", st(p.text)),
            GenSpan::text(name, bold),
            GenSpan::text(format!("  {hex_id}"), st(p.muted)),
        ];
        if !entry.node.is_empty() {
            spans.push(GenSpan::text(format!("  {}", entry.node), st(p.muted)));
        }
        if !entry.gate_open {
            spans.push(GenSpan::text("  node not simulated", warn));
        }
        if entry.muted {
            spans.push(GenSpan::text("  muted", warn));
        }
        spans.push(GenSpan::text("  ", st(p.text)));
        spans.push(GenSpan::button(
            "Remove",
            danger,
            GenAction::RemoveEntry { ch, id: entry.id },
        ));
        lines.push(GenLine { spans });

        let brs_style = if !entry.fd {
            Style::new().fg(p.dim).bg(p.button)
        } else if entry.brs {
            Style::new().fg(p.accent).bg(p.button).bold()
        } else {
            Style::new().fg(p.muted).bg(p.button)
        };
        let open = state.sources_open.contains(&(ch, entry.id));
        let sources_label = if entry.srcs.is_empty() {
            "Sources".to_string()
        } else {
            format!("Sources {}", entry.srcs.len())
        };
        let sources_label = format!("{sources_label:<9}");
        lines.push(GenLine {
            spans: vec![
                GenSpan::text("Cycle ", st(p.muted)),
                gen_field(
                    ms_text(entry.cycle_us),
                    false,
                    p,
                    GenInput::CanCycle { ch, id: entry.id },
                ),
                GenSpan::text(" ms  ", st(p.muted)),
                gen_check(
                    "FD",
                    entry.fd,
                    p,
                    GenAction::ToggleFd {
                        ch,
                        id: entry.id,
                        fd: !entry.fd,
                    },
                ),
                GenSpan::text("  ", st(p.text)),
                gen_check_styled(
                    "BRS",
                    entry.brs,
                    brs_style,
                    GenAction::ToggleBrs {
                        ch,
                        id: entry.id,
                        brs: !entry.brs,
                    },
                ),
                GenSpan::text("  ", st(p.text)),
                GenSpan::button(
                    sources_label,
                    if open { on_btn } else { btn },
                    GenAction::ToggleSources { ch, id: entry.id },
                ),
            ],
        });
        lines.push(GenLine {
            spans: vec![
                GenSpan::text("Hex ", st(p.muted)),
                gen_field(
                    entry.data_text.clone(),
                    entry.data_text.is_empty(),
                    p,
                    GenInput::CanHex { ch, id: entry.id },
                ),
            ],
        });
        if entry.sent_text != entry.data_text {
            lines.push(gen_line(format!("  sent {}", entry.sent_text), st(p.muted)));
        }
        if open {
            let signals = channel_catalog
                .and_then(|channel| {
                    channel
                        .messages
                        .iter()
                        .find(|message| message.id == entry.id)
                })
                .map(|message| message.signals.as_slice())
                .unwrap_or(&[]);
            let driven: std::collections::HashSet<&str> =
                entry.srcs.iter().map(|src| src.name.as_str()).collect();
            for src in &entry.srcs {
                let source_key = |field: SourceField| GenInput::Source {
                    ch,
                    id: entry.id,
                    name: src.name.clone(),
                    field,
                };
                let kind_open = state.kind_select.as_ref().is_some_and(|picker| {
                    picker.ch == ch && picker.id == entry.id && picker.name == src.name
                });
                lines.push(GenLine {
                    spans: vec![
                        GenSpan::text("  ", st(p.text)),
                        GenSpan::text(src.name.clone(), bold),
                        GenSpan::text("  ", st(p.text)),
                        GenSpan::button(
                            format!("{:<8} ▾", src.kind.label()),
                            if kind_open { on_btn } else { btn },
                            GenAction::OpenSourceKind {
                                ch,
                                id: entry.id,
                                name: src.name.clone(),
                            },
                        ),
                        GenSpan::text(" ", st(p.text)),
                        GenSpan::button(
                            "×",
                            danger,
                            GenAction::RemoveSource {
                                ch,
                                id: entry.id,
                                name: src.name.clone(),
                            },
                        ),
                    ],
                });
                lines.push(GenLine {
                    spans: vec![
                        GenSpan::text("   lo ", st(p.muted)),
                        gen_field(fmt_num(src.lo), false, p, source_key(SourceField::Lo)),
                        GenSpan::text("  hi ", st(p.muted)),
                        gen_field(fmt_num(src.hi), false, p, source_key(SourceField::Hi)),
                        GenSpan::text("  period ", st(p.muted)),
                        gen_field(
                            ms_text(src.period_us),
                            false,
                            p,
                            source_key(SourceField::Period),
                        ),
                        GenSpan::text(" ms", st(p.muted)),
                    ],
                });
                let mut phase = vec![
                    GenSpan::text("   phase ", st(p.muted)),
                    gen_field(
                        ms_text(src.phase_us),
                        false,
                        p,
                        source_key(SourceField::Phase),
                    ),
                    GenSpan::text(" ms", st(p.muted)),
                ];
                if src.kind == crate::sim::SrcKind::Random {
                    phase.push(GenSpan::text("  redraw ", st(p.muted)));
                    phase.push(gen_field(
                        ms_text(src.redraw_us),
                        false,
                        p,
                        source_key(SourceField::Redraw),
                    ));
                    phase.push(GenSpan::text(" ms", st(p.muted)));
                }
                lines.push(GenLine { spans: phase });
                if src.kind == crate::sim::SrcKind::Step {
                    let seq_text = if src.seq.is_empty() {
                        "—".to_string()
                    } else {
                        src.seq
                            .iter()
                            .map(|value| fmt_num(*value))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    lines.push(GenLine {
                        spans: vec![
                            GenSpan::text("   seq ", st(p.muted)),
                            gen_field(
                                seq_text,
                                src.seq.is_empty(),
                                p,
                                source_key(SourceField::Seq),
                            ),
                        ],
                    });
                }
            }
            if signals.is_empty() {
                lines.push(gen_line(
                    "  Load a DBC for this message to drive its signals.",
                    st(p.dim),
                ));
            } else {
                let available: Vec<&CatalogSignal> = signals
                    .iter()
                    .filter(|signal| !driven.contains(signal.name.as_str()))
                    .collect();
                if available.is_empty() {
                    lines.push(gen_line("  All signals driven.", st(p.dim)));
                } else {
                    lines.push(gen_line("  Static values", st(p.muted)));
                    for signal in available {
                        let value = signal.initial.unwrap_or(signal.min);
                        let unit = if signal.unit.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", signal.unit)
                        };
                        lines.push(GenLine {
                            spans: vec![
                                GenSpan::text(format!("   {} ", signal.name), st(p.text)),
                                gen_field(
                                    fmt_num(value),
                                    false,
                                    p,
                                    GenInput::Pin {
                                        ch,
                                        id: entry.id,
                                        name: signal.name.clone(),
                                    },
                                ),
                                GenSpan::text(unit, st(p.muted)),
                                GenSpan::text(
                                    format!("  ({}..{})", fmt_num(signal.min), fmt_num(signal.max)),
                                    st(p.dim),
                                ),
                            ],
                        });
                    }
                    lines.push(GenLine {
                        spans: vec![GenSpan::button(
                            "+ Add source…",
                            accent_btn,
                            GenAction::OpenAddSource { ch, id: entry.id },
                        )],
                    });
                }
            }
        }
        lines.push(gen_line("", st(p.text)));
    }
    let _ = width;
    lines
}

fn build_gen_fr_lines(
    app: &Session,
    state: &GenModal,
    section: &model::GenSection,
    p: &Palette,
    _width: u16,
) -> Vec<GenLine> {
    let bus = section.index;
    let bold = Style::new().fg(p.strong).bold();
    let warn = Style::new().fg(p.warning).bold();
    let btn = Style::new().fg(p.text).bg(p.button);
    let on_btn = Style::new().fg(p.background).bg(p.accent).bold();
    let accent_btn = Style::new().fg(p.accent).bg(p.button);
    let danger = Style::new().fg(p.error).bg(p.button);
    let entries: Vec<_> = app
        .snap
        .fr_tx
        .iter()
        .filter(|entry| entry.bus == bus)
        .collect();
    let mut lines = Vec::new();
    if entries.is_empty() {
        lines.push(gen_line(
            " No FlexRay entries on this bus. Add a slot the description schedules above.",
            st(p.dim),
        ));
        return lines;
    }
    let bus_cycle = app
        .fr_db(bus)
        .map(|db| (db.params.cycle_time_ms * 1_000.0).round() as u64)
        .unwrap_or(0);
    let selected = state.entry_selected.min(entries.len().saturating_sub(1));
    for (index, entry) in entries.into_iter().enumerate() {
        if index != selected {
            continue;
        }
        let name = if entry.name.is_empty() {
            format!("slot {}", entry.slot)
        } else {
            entry.name.clone()
        };
        let mut spans = vec![
            gen_check(
                "On",
                entry.active,
                p,
                GenAction::FrToggle {
                    bus,
                    slot: entry.slot,
                    on: !entry.active,
                },
            ),
            GenSpan::text(" ", st(p.text)),
            GenSpan::text(name, bold),
            GenSpan::text(format!("  slot {}", entry.slot), st(p.muted)),
        ];
        if !entry.node.is_empty() {
            spans.push(GenSpan::text(format!("  {}", entry.node), st(p.muted)));
        }
        if entry.muted {
            spans.push(GenSpan::text("  muted", warn));
        }
        if entry.undescribed {
            spans.push(GenSpan::text("  undescribed", warn));
        }
        spans.push(GenSpan::text("  ", st(p.text)));
        spans.push(GenSpan::button(
            "Remove",
            danger,
            GenAction::FrRemove {
                bus,
                slot: entry.slot,
            },
        ));
        lines.push(GenLine { spans });
        let cycle_spans = if bus_cycle > 0 {
            let count = (entry.cycle_us as f64 / bus_cycle as f64).round().max(1.0) as u64;
            vec![
                GenSpan::text("Every ", st(p.muted)),
                gen_field(
                    count.to_string(),
                    false,
                    p,
                    GenInput::FrCycle {
                        bus,
                        slot: entry.slot,
                    },
                ),
                GenSpan::text(
                    format!(" cycles ({:.3} ms each)", bus_cycle as f64 / 1000.0),
                    st(p.muted),
                ),
            ]
        } else {
            vec![
                GenSpan::text("Cycle ", st(p.muted)),
                gen_field(
                    ms_text(entry.cycle_us),
                    false,
                    p,
                    GenInput::FrCycle {
                        bus,
                        slot: entry.slot,
                    },
                ),
                GenSpan::text(" ms", st(p.muted)),
            ]
        };
        lines.push(GenLine { spans: cycle_spans });
        lines.push(GenLine {
            spans: vec![
                GenSpan::text("Hex ", st(p.muted)),
                gen_field(
                    entry.data_text.clone(),
                    entry.data_text.is_empty(),
                    p,
                    GenInput::FrHex {
                        bus,
                        slot: entry.slot,
                    },
                ),
            ],
        });
        if entry.sent_text != entry.data_text {
            lines.push(gen_line(format!("  sent {}", entry.sent_text), st(p.muted)));
        }
        let open = state.fr_sources_open.contains(&(bus, entry.slot));
        let sources_label = if entry.srcs.is_empty() {
            "Sources".to_string()
        } else {
            format!("Sources {}", entry.srcs.len())
        };
        lines.push(GenLine {
            spans: vec![GenSpan::button(
                format!("{sources_label:<9}"),
                if open { on_btn } else { btn },
                GenAction::FrToggleSources {
                    bus,
                    slot: entry.slot,
                },
            )],
        });
        if open {
            let signals = state
                .catalog
                .channels
                .iter()
                .find(|channel| channel.kind == "fr" && channel.index == bus)
                .and_then(|channel| {
                    channel
                        .messages
                        .iter()
                        .find(|message| message.id == u32::from(entry.slot))
                })
                .map(|message| message.signals.as_slice())
                .unwrap_or(&[]);
            let driven: std::collections::HashSet<&str> =
                entry.srcs.iter().map(|src| src.name.as_str()).collect();
            for src in &entry.srcs {
                let source_key = |field: SourceField| GenInput::FrSource {
                    bus,
                    slot: entry.slot,
                    name: src.name.clone(),
                    field,
                };
                let kind_open = state.fr_kind_select.as_ref().is_some_and(|picker| {
                    picker.bus == bus && picker.slot == entry.slot && picker.name == src.name
                });
                lines.push(GenLine {
                    spans: vec![
                        GenSpan::text("  ", st(p.text)),
                        GenSpan::text(src.name.clone(), bold),
                        GenSpan::text("  ", st(p.text)),
                        GenSpan::button(
                            format!("{:<8} ▾", src.kind.label()),
                            if kind_open { on_btn } else { btn },
                            GenAction::FrOpenSourceKind {
                                bus,
                                slot: entry.slot,
                                name: src.name.clone(),
                            },
                        ),
                        GenSpan::text(" ", st(p.text)),
                        GenSpan::button(
                            "×",
                            danger,
                            GenAction::FrRemoveSource {
                                bus,
                                slot: entry.slot,
                                name: src.name.clone(),
                            },
                        ),
                    ],
                });
                lines.push(GenLine {
                    spans: vec![
                        GenSpan::text("   lo ", st(p.muted)),
                        gen_field(fmt_num(src.lo), false, p, source_key(SourceField::Lo)),
                        GenSpan::text("  hi ", st(p.muted)),
                        gen_field(fmt_num(src.hi), false, p, source_key(SourceField::Hi)),
                        GenSpan::text("  period ", st(p.muted)),
                        gen_field(
                            ms_text(src.period_us),
                            false,
                            p,
                            source_key(SourceField::Period),
                        ),
                        GenSpan::text(" ms", st(p.muted)),
                    ],
                });
                let mut phase = vec![
                    GenSpan::text("   phase ", st(p.muted)),
                    gen_field(
                        ms_text(src.phase_us),
                        false,
                        p,
                        source_key(SourceField::Phase),
                    ),
                    GenSpan::text(" ms", st(p.muted)),
                ];
                if src.kind == crate::sim::SrcKind::Random {
                    phase.push(GenSpan::text("  redraw ", st(p.muted)));
                    phase.push(gen_field(
                        ms_text(src.redraw_us),
                        false,
                        p,
                        source_key(SourceField::Redraw),
                    ));
                    phase.push(GenSpan::text(" ms", st(p.muted)));
                }
                lines.push(GenLine { spans: phase });
                if src.kind == crate::sim::SrcKind::Step {
                    let seq_text = if src.seq.is_empty() {
                        "—".to_string()
                    } else {
                        src.seq
                            .iter()
                            .map(|value| fmt_num(*value))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    lines.push(GenLine {
                        spans: vec![
                            GenSpan::text("   seq ", st(p.muted)),
                            gen_field(
                                seq_text,
                                src.seq.is_empty(),
                                p,
                                source_key(SourceField::Seq),
                            ),
                        ],
                    });
                }
            }
            if signals.is_empty() {
                lines.push(gen_line(
                    "  Load a FIBEX/ARXML description for this slot to drive its signals.",
                    st(p.dim),
                ));
            } else {
                let available: Vec<&CatalogSignal> = signals
                    .iter()
                    .filter(|signal| !driven.contains(signal.name.as_str()))
                    .collect();
                if available.is_empty() {
                    lines.push(gen_line("  All signals driven.", st(p.dim)));
                } else {
                    lines.push(gen_line("  Static values", st(p.muted)));
                    for signal in available {
                        let value = signal.initial.unwrap_or(signal.min);
                        let unit = if signal.unit.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", signal.unit)
                        };
                        lines.push(GenLine {
                            spans: vec![
                                GenSpan::text(format!("   {} ", signal.name), st(p.text)),
                                gen_field(
                                    fmt_num(value),
                                    false,
                                    p,
                                    GenInput::FrPin {
                                        bus,
                                        slot: entry.slot,
                                        name: signal.name.clone(),
                                    },
                                ),
                                GenSpan::text(unit, st(p.muted)),
                                GenSpan::text(
                                    format!("  ({}..{})", fmt_num(signal.min), fmt_num(signal.max)),
                                    st(p.dim),
                                ),
                            ],
                        });
                    }
                    lines.push(GenLine {
                        spans: vec![GenSpan::button(
                            "+ Add source…",
                            accent_btn,
                            GenAction::FrOpenAddSource {
                                bus,
                                slot: entry.slot,
                            },
                        )],
                    });
                }
            }
        }
        lines.push(gen_line("", st(p.text)));
    }
    lines
}

fn build_gen_block_lines(app: &Session, state: &GenModal, p: &Palette, width: u16) -> Vec<GenLine> {
    let bold = Style::new().fg(p.strong).bold();
    let btn = Style::new().fg(p.text).bg(p.button);
    let on_btn = Style::new().fg(p.background).bg(p.accent).bold();
    let accent_btn = Style::new().fg(p.accent).bg(p.button);
    let accent = Style::new().fg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let error_style = Style::new().fg(p.error).bold();
    let buses = model::can_bus_choices(app);
    let bus_label = |channel: u8| {
        buses
            .iter()
            .find(|(index, _)| *index == channel)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| format!("CAN{}", channel + 1))
    };
    let mut lines = Vec::new();
    if app.snap.blocks.is_empty() {
        gen_wrapped(
            &mut lines,
            " Replay a recorded ASC/BLF into a simulated bus, optionally filtering to the frames one DBC node sends.",
            st(p.dim),
            width,
        );
    }
    let selected_block = state
        .entry_selected
        .min(app.snap.blocks.len().saturating_sub(1));
    for (index, block) in app.snap.blocks.iter().enumerate() {
        if index != selected_block {
            continue;
        }
        let editing = state
            .edit_block
            .as_ref()
            .is_some_and(|edit| edit.id == block.id);
        lines.push(GenLine {
            spans: vec![
                gen_check(
                    "On",
                    block.enabled,
                    p,
                    GenAction::BlockToggle {
                        id: block.id,
                        on: !block.enabled,
                    },
                ),
                GenSpan::text(" ", st(p.text)),
                GenSpan::text(block.name.clone(), bold),
                GenSpan::text("  ", st(p.text)),
                GenSpan::button("Copy", btn, GenAction::BlockDuplicate(block.id)),
                GenSpan::text(" ", st(p.text)),
                GenSpan::button(
                    format!("{:<5}", if editing { "Close" } else { "Edit" }),
                    if editing { on_btn } else { btn },
                    if editing {
                        GenAction::BlockEditClose
                    } else {
                        GenAction::BlockEdit(block.id)
                    },
                ),
                GenSpan::text(" ", st(p.text)),
                GenSpan::button("Remove", danger, GenAction::BlockRemove(block.id)),
            ],
        });
        let ids = if block.ids.is_empty() {
            String::new()
        } else {
            format!(
                " · {} id{}",
                block.ids.len(),
                if block.ids.len() == 1 { "" } else { "s" }
            )
        };
        let status = if block.enabled {
            format!("{} frames", block.frames)
        } else {
            "off".to_string()
        };
        let info = format!(
            "  {} · {}{} · {} · {}",
            bus_label(block.channel),
            block.node_filter.as_deref().unwrap_or("all nodes"),
            ids,
            status,
            gen_file_name(&block.path)
        );
        lines.push(gen_line(info, st(p.muted)));
        if let Some(error) = &block.last_error {
            gen_wrapped(
                &mut lines,
                &format!("  load failed: {error}"),
                error_style,
                width,
            );
        }
        if editing && let Some(edit) = state.edit_block.as_ref() {
            lines.push(GenLine {
                spans: vec![
                    GenSpan::text("  Name ", st(p.muted)),
                    gen_field(
                        if edit.name.is_empty() {
                            "block name"
                        } else {
                            &edit.name
                        },
                        edit.name.is_empty(),
                        p,
                        GenInput::EditBlockName(edit.id),
                    ),
                    GenSpan::text("  Bus ", st(p.muted)),
                    GenSpan::button(
                        format!("{} ▾", bus_label(edit.bus)),
                        btn,
                        GenAction::BlockEditBusMenu(edit.id),
                    ),
                ],
            });
            lines.push(GenLine {
                spans: vec![
                    GenSpan::text("  Node ", st(p.muted)),
                    gen_field(
                        if edit.node.is_empty() {
                            "optional"
                        } else {
                            &edit.node
                        },
                        edit.node.is_empty(),
                        p,
                        GenInput::EditBlockNode(edit.id),
                    ),
                ],
            });
            lines.push(GenLine {
                spans: vec![
                    GenSpan::text("  IDs  ", st(p.muted)),
                    gen_field(
                        if edit.ids.is_empty() {
                            "100, 3F4x; empty = all"
                        } else {
                            &edit.ids
                        },
                        edit.ids.is_empty(),
                        p,
                        GenInput::EditBlockIds(edit.id),
                    ),
                ],
            });
            let log_name = if edit.path.is_empty() {
                "(no log chosen)".to_string()
            } else {
                gen_file_name(&edit.path)
            };
            lines.push(GenLine {
                spans: vec![
                    GenSpan::text("  Log  ", st(p.muted)),
                    GenSpan::text(log_name, st(p.text)),
                    GenSpan::text("  ", st(p.text)),
                    GenSpan::button(
                        "Replace log…",
                        accent_btn,
                        GenAction::BlockEditPickLog(edit.id),
                    ),
                ],
            });
            let mut spans = vec![
                GenSpan::text("  ", st(p.text)),
                GenSpan::button("Cancel", btn, GenAction::BlockEditClose),
                GenSpan::text(" ", st(p.text)),
                GenSpan::button("Save", on_btn, GenAction::BlockEditSave(edit.id)),
            ];
            if !edit.error.is_empty() {
                spans.push(GenSpan::text(format!("  {}", edit.error), error_style));
            }
            lines.push(GenLine { spans });
        }
    }
    lines.push(gen_line("", st(p.text)));
    lines.push(gen_line(" Add replay block", accent));
    lines.push(GenLine {
        spans: vec![
            GenSpan::text("  Name ", st(p.muted)),
            gen_field(
                if state.block_name.is_empty() {
                    "block name"
                } else {
                    &state.block_name
                },
                state.block_name.is_empty(),
                p,
                GenInput::NewBlockName,
            ),
            GenSpan::text("  Bus ", st(p.muted)),
            GenSpan::button(
                format!("{} ▾", bus_label(state.block_bus)),
                btn,
                GenAction::BlockDraftBusMenu,
            ),
        ],
    });
    lines.push(GenLine {
        spans: vec![
            GenSpan::text("  Node ", st(p.muted)),
            gen_field(
                if state.block_node.is_empty() {
                    "optional"
                } else {
                    &state.block_node
                },
                state.block_node.is_empty(),
                p,
                GenInput::NewBlockNode,
            ),
            GenSpan::text("  ", st(p.text)),
            GenSpan::button("Add from log…", accent_btn, GenAction::BlockDraftPickLog),
        ],
    });
    lines
}

struct FilterDisplayRow {
    path: FilterPath,
    depth: usize,
    group: bool,
}

fn flatten_filter(group: &super::filter::FilterGroup, rows: &mut Vec<FilterDisplayRow>) {
    rows.push(FilterDisplayRow {
        path: Vec::new(),
        depth: 0,
        group: true,
    });
    for (index, child) in group.children.iter().enumerate() {
        let mut path = vec![index];
        flatten_filter_node(child, &mut path, 1, rows);
    }
}

fn flatten_filter_node(
    node: &FilterNode,
    path: &mut FilterPath,
    depth: usize,
    rows: &mut Vec<FilterDisplayRow>,
) {
    match node {
        FilterNode::Rule { .. } => rows.push(FilterDisplayRow {
            path: path.clone(),
            depth,
            group: false,
        }),
        FilterNode::Group { children, .. } => {
            rows.push(FilterDisplayRow {
                path: path.clone(),
                depth,
                group: true,
            });
            for (index, child) in children.iter().enumerate() {
                path.push(index);
                flatten_filter_node(child, path, depth + 1, rows);
                path.pop();
            }
        }
    }
}

fn draw_filter_modal(ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let Some(Modal::Filter(boxed)) = ui.modal.take() else {
        return;
    };
    let mut modal: FilterModal = *boxed;
    let width = view.width().saturating_sub(8).clamp(72, 92);
    let height = view.height().saturating_sub(4).clamp(16, 26);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let title = format!(" Filter — {} ", modal.scope.label());
    view.print(rect.x + 1, rect.y, &title, title_style(p));
    view.print(
        rect.x + 2,
        rect.y + 1,
        &TableState::clip_text(
            "Quick search is ANDed with this tree. Blank rules and empty groups are ignored.",
            rect.w.saturating_sub(4),
        ),
        st(p.muted),
    );

    let body_y = rect.y + 2;
    let button_y = rect.y + rect.h.saturating_sub(2);
    let error_y = rect.y + rect.h.saturating_sub(3);
    let name_y = rect.y + rect.h.saturating_sub(4);
    let left_w = (rect.w / 3).clamp(22, 28);
    let left_x = rect.x + 1;
    let right_x = rect.x + 1 + left_w + 2;
    let right_w = rect.right().saturating_sub(1).saturating_sub(right_x);
    for y in body_y..button_y {
        view.print(rect.x + 1 + left_w, y, "│", st(p.border_soft));
    }
    view.print(
        left_x,
        body_y,
        &TableState::clip_text(" SAVED FILTERS", left_w),
        st(p.muted),
    );
    let saved: Vec<(String, String)> = ui
        .filter_library
        .iter()
        .filter(|entry| entry.scope == modal.scope)
        .map(|entry| (entry.id.clone(), entry.name.clone()))
        .collect();
    let list_y = body_y + 1;
    let list_end = name_y.saturating_sub(1);
    let list_rows = list_end.saturating_sub(list_y) as usize;
    if saved.is_empty() {
        view.print(
            left_x,
            list_y,
            &TableState::clip_text("  (none saved)", left_w),
            st(p.dim),
        );
    }
    for (row, (id, name)) in saved.iter().take(list_rows).enumerate() {
        let y = list_y + row as u16;
        let selected = modal.library_selected.as_deref() == Some(id.as_str());
        let row_rect = Rect::new(left_x, y, left_w, 1);
        if selected {
            view.fill_bg(row_rect, p.selection_row);
        }
        view.print(
            left_x,
            y,
            &format!(" {}", TableState::clip_text(name, left_w.saturating_sub(2))),
            if selected {
                Style::new().fg(p.strong).bg(p.selection_row).bold()
            } else {
                st(p.text)
            },
        );
        ui.hits
            .push((row_rect, Hit::Filter(FilterAction::SelectSaved(id.clone()))));
    }
    if saved.len() > list_rows && list_rows > 0 && list_end > 0 {
        let more = format!(" +{} more", saved.len() - list_rows);
        view.print(
            left_x,
            list_end.saturating_sub(1),
            &TableState::clip_text(&more, left_w),
            st(p.dim),
        );
    }

    // Save-name input in the left pane.
    view.print(left_x, name_y, "Name", st(p.muted));
    let name_rect = Rect::new(left_x + 5, name_y, left_w.saturating_sub(5), 1);
    if name_rect.w > 0 {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                Style::new().fg(p.background).bg(p.accent),
            )
            .placeholder("filter name")
            .background(Style::new().fg(p.text).bg(p.input))
            .show_cursor(modal.save_name_active);
        modal.save_name.render(view, name_rect, ui.ticks, &options);
        ui.hits
            .push((name_rect, Hit::Filter(FilterAction::FocusSaveName)));
    }

    // Left footer: Save / Delete.
    let left_btn_y = button_y;
    let mut lx = left_x;
    let save_w = (text_width("Save") + 2) as u16;
    draw_button(
        ui,
        view,
        Rect::new(lx, left_btn_y, save_w, 1),
        "Save",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::Filter(FilterAction::Save)),
    );
    lx += save_w + 1;
    if lx + 8 < left_x + left_w {
        draw_button(
            ui,
            view,
            Rect::new(lx, left_btn_y, (text_width("Delete") + 2) as u16, 1),
            "Delete",
            Style::new().fg(p.error).bg(p.button),
            if modal.library_selected.is_some() {
                Some(Hit::Filter(FilterAction::DeleteSaved))
            } else {
                None
            },
        );
    }

    // Error / hint line.
    if modal.error.is_empty() {
        view.print(
            rect.x + 2,
            error_y,
            &TableState::clip_text("Click a value to edit", rect.w.saturating_sub(4)),
            st(p.dim),
        );
    } else {
        view.print(
            rect.x + 2,
            error_y,
            &TableState::clip_text(&modal.error, rect.w.saturating_sub(4)),
            Style::new().fg(p.error),
        );
    }

    // Footer right: Clear / Apply / Esc.
    let mut rx = rect.right().saturating_sub(1);
    for (label, action) in [
        ("Esc", FilterAction::Close),
        ("Apply", FilterAction::Apply),
        ("Clear", FilterAction::Clear),
    ] {
        let btn_w = (text_width(label) + 2) as u16;
        if rx < right_x + btn_w {
            break;
        }
        rx = rx.saturating_sub(btn_w);
        let style = if label == "Apply" {
            Style::new().fg(p.background).bg(p.accent).bold()
        } else {
            Style::new().fg(p.text).bg(p.button)
        };
        draw_button(
            ui,
            view,
            Rect::new(rx, button_y, btn_w, 1),
            label,
            style,
            Some(Hit::Filter(action)),
        );
        rx = rx.saturating_sub(1);
    }

    // Right pane: tree editor.
    let rows = {
        let mut rows = Vec::new();
        flatten_filter(&modal.draft, &mut rows);
        rows
    };
    let tree_y = body_y;
    let tree_h = error_y.saturating_sub(tree_y);
    modal.scroll.set_len(rows.len());
    modal.scroll.set_viewport(tree_h.max(1));
    let visible = modal.scroll.visible_range();
    let fields = modal.scope.fields();
    let mut y = tree_y;
    for row in rows.iter().skip(visible.start).take(visible.len()) {
        if y >= tree_y + tree_h {
            break;
        }
        let indent = (row.depth * 2) as u16;
        let x0 = right_x + indent.min(right_w.saturating_sub(8));
        if row.group {
            let mut x = x0;
            let logic = match &row.path[..] {
                [] => modal.draft.op,
                path => match super::filter::node_at(&modal.draft, path) {
                    Some(FilterNode::Group { op, .. }) => *op,
                    _ => FilterLogic::And,
                },
            };
            let negate = match &row.path[..] {
                [] => modal.draft.negate,
                path => match super::filter::node_at(&modal.draft, path) {
                    Some(FilterNode::Group { negate, .. }) => *negate,
                    _ => false,
                },
            };
            let logic_label = format!("{} ▾", logic.label());
            let logic_w = max_label_width(&["AND ▾", "OR ▾"]) + 2;
            draw_button(
                ui,
                view,
                Rect::new(x, y, logic_w, 1),
                &logic_label,
                Style::new().fg(p.accent).bg(p.button).bold(),
                Some(Hit::Filter(FilterAction::LogicMenu(row.path.clone()))),
            );
            x += logic_w + 1;
            let not_label = "NOT";
            let not_w = theme::checkbox_width(not_label);
            let not_rect = Rect::new(x, y, not_w, 1);
            theme::render_checkbox(
                view,
                not_rect,
                not_label,
                negate,
                Style::new()
                    .fg(if negate { p.accent } else { p.muted })
                    .bg(p.panel),
                true,
            );
            ui.hits.push((
                not_rect,
                Hit::Filter(FilterAction::ToggleNegate(row.path.clone())),
            ));
            x += not_w + 1;
            for (label, action) in [
                ("+Rule", Some(FilterAction::AddRule(row.path.clone()))),
                (
                    "+Group",
                    (row.path.len() < super::filter::MAX_GROUP_DEPTH)
                        .then(|| FilterAction::AddGroup(row.path.clone())),
                ),
            ] {
                let w = (text_width(label) + 2) as u16;
                if x + w <= right_x + right_w {
                    draw_button(
                        ui,
                        view,
                        Rect::new(x, y, w, 1),
                        label,
                        Style::new().fg(p.text).bg(p.button),
                        action.map(Hit::Filter),
                    );
                    x += w + 1;
                }
            }
            if !row.path.is_empty() && x + 3 <= right_x + right_w {
                draw_button(
                    ui,
                    view,
                    Rect::new(x, y, 3, 1),
                    "×",
                    Style::new().fg(p.error).bg(p.button),
                    Some(Hit::Filter(FilterAction::Remove(row.path.clone()))),
                );
            }
        } else {
            let Some(FilterNode::Rule { field, op, value }) =
                super::filter::node_at(&modal.draft, &row.path)
            else {
                y += 1;
                continue;
            };
            let spec = fields
                .iter()
                .find(|spec| spec.key == *field)
                .unwrap_or(&fields[0]);
            let mut x = x0;
            let field_w = 14u16.min(right_w.saturating_sub(x.saturating_sub(right_x) + 12));
            let field_w = field_w.max(4);
            let field_label = format!(
                "{} ▾",
                TableState::clip_text(spec.label, field_w.saturating_sub(2))
            );
            draw_button(
                ui,
                view,
                Rect::new(x, y, field_w, 1),
                &field_label,
                Style::new().fg(p.text).bg(p.button),
                Some(Hit::Filter(FilterAction::FieldMenu(row.path.clone()))),
            );
            x += field_w + 1;
            let op_w = 14u16;
            if x + op_w + 4 <= right_x + right_w {
                let op_label = format!(
                    "{} ▾",
                    TableState::clip_text(op.label(), op_w.saturating_sub(2))
                );
                draw_button(
                    ui,
                    view,
                    Rect::new(x, y, op_w, 1),
                    &op_label,
                    Style::new().fg(p.text).bg(p.button),
                    Some(Hit::Filter(FilterAction::OpMenu(row.path.clone()))),
                );
            }
            x += op_w + 1;
            let remove_w = 3u16;
            let value_w = (right_x + right_w)
                .saturating_sub(x)
                .saturating_sub(remove_w + 1);
            if value_w >= 4 {
                let value_rect = Rect::new(x, y, value_w, 1);
                let options = TextInputOptions::default()
                    .styles(
                        Style::new().fg(p.text),
                        Style::new().fg(p.strong).bg(p.accent_bg),
                        Style::new().fg(p.dim),
                        Style::new().fg(p.background).bg(p.accent),
                    )
                    .placeholder(if spec.numeric { "number" } else { "value" })
                    .background(Style::new().fg(p.text).bg(p.input))
                    .show_cursor(
                        modal
                            .value_input
                            .as_ref()
                            .is_some_and(|(path, _)| *path == row.path),
                    );
                if let Some((path, input)) = modal.value_input.as_mut()
                    && *path == row.path
                {
                    input.render(view, value_rect, ui.ticks, &options);
                } else {
                    let mut input = TextInputState::with_text(value.clone());
                    input.render(view, value_rect, ui.ticks, &options);
                }
                ui.hits.push((
                    value_rect,
                    Hit::Filter(FilterAction::EditValue(row.path.clone())),
                ));
                x += value_w + 1;
            }
            if x + remove_w <= right_x + right_w {
                draw_button(
                    ui,
                    view,
                    Rect::new(x, y, remove_w, 1),
                    "×",
                    Style::new().fg(p.error).bg(p.button),
                    Some(Hit::Filter(FilterAction::Remove(row.path.clone()))),
                );
            }
        }
        y += 1;
    }
    if modal.scroll.can_scroll() && tree_h > 0 {
        modal.scroll.draw_scrollbar(
            view,
            Rect::new(right_x + right_w, tree_y, 1, tree_h),
            &p.scrollbar_style(),
        );
    }
    ui.modal = Some(Modal::Filter(Box::new(modal)));
}

fn draw_reference_offset_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let Some(Modal::ReferenceOffset { mut input, error }) = ui.modal.take() else {
        return;
    };
    let width = view.width().saturating_sub(8).clamp(44, 64);
    let height = view.height().saturating_sub(4).clamp(8, 10);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    view.print(rect.x + 1, rect.y, " Reference offset ", title_style(p));
    let source = app
        .reference
        .as_ref()
        .map(|reference| format!(" Reference: {}", reference.name))
        .unwrap_or_else(|| " No reference loaded".to_string());
    view.print(
        rect.x + 2,
        rect.y + 2,
        &TableState::clip_text(&source, rect.w.saturating_sub(4)),
        st(p.text),
    );
    view.print(
        rect.x + 2,
        rect.y + 3,
        &TableState::clip_text(
            " Reference time + offset is matched to live time (seconds).",
            rect.w.saturating_sub(4),
        ),
        st(p.muted),
    );
    let label = " Offset ";
    view.print(rect.x + 2, rect.y + 4, label, st(p.muted));
    let input_rect = Rect::new(
        rect.x + 2 + text_width(label) as u16,
        rect.y + 4,
        rect.w.saturating_sub(4 + text_width(label) as u16),
        1,
    );
    if input_rect.w > 0 {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                Style::new().fg(p.background).bg(p.accent),
            )
            .placeholder("seconds")
            .background(Style::new().fg(p.text).bg(p.input))
            .show_cursor(true);
        input.render(view, input_rect, ui.ticks, &options);
    }
    let error_y = rect.y + 5;
    if !error.is_empty() {
        view.print(
            rect.x + 2,
            error_y,
            &TableState::clip_text(&error, rect.w.saturating_sub(4)),
            Style::new().fg(p.error),
        );
    }
    let y = rect.y + rect.h.saturating_sub(2);
    let mut x = rect.right().saturating_sub(1);
    for (label, action) in [
        ("Esc", ModalAction::ReferenceOffsetCancel),
        ("Apply", ModalAction::ReferenceOffsetApply),
    ] {
        let btn_w = (text_width(label) + 2) as u16;
        if x < rect.x + btn_w {
            break;
        }
        x = x.saturating_sub(btn_w);
        draw_button(
            ui,
            view,
            Rect::new(x, y, btn_w, 1),
            label,
            if matches!(action, ModalAction::ReferenceOffsetApply) {
                Style::new().fg(p.background).bg(p.accent).bold()
            } else {
                Style::new().fg(p.text).bg(p.button)
            },
            Some(Hit::ModalAction(action)),
        );
        x = x.saturating_sub(1);
    }
    ui.modal = Some(Modal::ReferenceOffset { input, error });
}

fn draw_value_row_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let (label, digits, band_set_id, error) = match ui.modal.as_ref() {
        Some(Modal::ValueRow(state)) => (
            state.label.clone(),
            state.digits.min(3),
            state.band_set_id.clone(),
            state.error.clone(),
        ),
        _ => return,
    };
    let width = view.width().saturating_sub(4).clamp(54, 76);
    let height = view.height().saturating_sub(2).clamp(8, 10);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let title = format!(
        " Values row — {} ",
        TableState::clip_text(&label, rect.w.saturating_sub(16))
    );
    view.print(rect.x + 1, rect.y, &title, title_style(p));
    draw_button(
        ui,
        view,
        Rect::new(rect.right().saturating_sub(6), rect.y, 5, 1),
        "Esc",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::ValueRow(ValueRowAction::Cancel)),
    );

    let field_x = rect.x + 2;
    let field_label_w = form::INSPECTOR_LABEL_W;
    view.print(
        field_x,
        rect.y + 2,
        &TableState::clip_text(
            "Pick a project BandSet for this row's colour, or keep the numeric value.",
            rect.w.saturating_sub(4),
        ),
        st(p.muted),
    );
    let bands_y = rect.y + 4;
    view.print(field_x, bands_y, "Bands", st(p.muted));
    let selected = band_set_id
        .as_deref()
        .and_then(|id| app.band_sets.iter().find(|set| set.id == id));
    let band_label = match (&band_set_id, selected) {
        (Some(_id), Some(set)) => set.name.clone(),
        (Some(id), None) => format!("missing: {id}"),
        (None, _) => "No bands".to_string(),
    };
    let btn_w = 28.min(rect.right().saturating_sub(field_x + field_label_w + 2));
    let btn_text = format!(
        "{} ▾",
        TableState::clip_text(&band_label, btn_w.saturating_sub(4))
    );
    draw_button(
        ui,
        view,
        Rect::new(field_x + field_label_w, bands_y, btn_w, 1),
        &btn_text,
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::ValueRow(ValueRowAction::BandSetMenu)),
    );
    let summary = selected
        .map(|set| format!("{} bands · {}", set.bands.len(), set.id))
        .unwrap_or_else(|| match &band_set_id {
            Some(id) => format!("[{id}]"),
            None => "plain value".into(),
        });
    let summary_x = field_x + field_label_w + btn_w + 2;
    if summary_x < rect.right().saturating_sub(2) {
        view.print(
            summary_x,
            bands_y,
            &TableState::clip_text(&summary, rect.right().saturating_sub(summary_x + 2)),
            st(p.dim),
        );
    }

    let digits_y = rect.y + 5;
    view.print(field_x, digits_y, "Decimals", st(p.muted));
    let mut dx = field_x + field_label_w;
    for digit in 0u8..=3 {
        let active = digits == digit;
        draw_button(
            ui,
            view,
            Rect::new(dx, digits_y, 3, 1),
            &digit.to_string(),
            if active {
                Style::new().fg(p.background).bg(p.accent).bold()
            } else {
                Style::new().fg(p.text).bg(p.button)
            },
            Some(Hit::ValueRow(ValueRowAction::SetDigits(digit))),
        );
        dx += 4;
    }

    let footer_y = rect.bottom().saturating_sub(1);
    form::footer_rule(view, rect, footer_y.saturating_sub(1), p);
    if rect.h >= 10 {
        let info = if error.is_empty() {
            "Bands use < or ≤ upper bounds; edit sets in Variables → Band sets.".to_string()
        } else {
            format!("error: {error}")
        };
        view.print(
            field_x,
            footer_y.saturating_sub(2),
            &TableState::clip_text(&info, rect.w.saturating_sub(4)),
            if error.is_empty() {
                form::footer_hint_style(p)
            } else {
                form::footer_error_style(p)
            },
        );
    }
    let cancel_w = (text_width("Cancel") + 2) as u16;
    let apply_w = (text_width("Apply") + 2) as u16;
    let cancel_x = rect.right().saturating_sub(cancel_w + 1);
    let apply_x = cancel_x.saturating_sub(apply_w + 1);
    draw_button(
        ui,
        view,
        Rect::new(apply_x, footer_y, apply_w, 1),
        "Apply",
        Style::new().fg(p.background).bg(p.accent).bold(),
        Some(Hit::ValueRow(ValueRowAction::Apply)),
    );
    draw_button(
        ui,
        view,
        Rect::new(cancel_x, footer_y, cancel_w, 1),
        "Cancel",
        Style::new().fg(p.text).bg(p.button),
        Some(Hit::ValueRow(ValueRowAction::Cancel)),
    );
}

fn draw_replay_play_to_modal(ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let Some(Modal::ReplayPlayTo { mut input, error }) = ui.modal.take() else {
        return;
    };
    let width = view.width().saturating_sub(8).clamp(44, 64);
    let height = view.height().saturating_sub(4).clamp(8, 10);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    view.print(rect.x + 1, rect.y, " ▶ to time ", title_style(p));
    view.print(
        rect.x + 2,
        rect.y + 2,
        &TableState::clip_text(
            "Jump the replay to a target time (seconds).",
            rect.w.saturating_sub(4),
        ),
        st(p.muted),
    );
    let label = " Time ";
    view.print(rect.x + 2, rect.y + 4, label, st(p.muted));
    let label_w = text_width(label) as u16;
    let input_rect = Rect::new(
        rect.x + 2 + label_w,
        rect.y + 4,
        rect.w.saturating_sub(4 + label_w),
        1,
    );
    if input_rect.w > 0 {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                Style::new().fg(p.background).bg(p.accent),
            )
            .placeholder("seconds")
            .background(Style::new().fg(p.text).bg(p.input))
            .show_cursor(true);
        input.render(view, input_rect, ui.ticks, &options);
    }
    if !error.is_empty() {
        view.print(
            rect.x + 2,
            rect.y + 5,
            &TableState::clip_text(&error, rect.w.saturating_sub(4)),
            Style::new().fg(p.error),
        );
    }
    let y = rect.y + rect.h.saturating_sub(2);
    let mut x = rect.right().saturating_sub(1);
    for (label, action) in [
        ("Play", ModalAction::ReplayPlayToApply),
        ("Cancel", ModalAction::ReplayPlayToCancel),
    ] {
        let btn_w = (text_width(label) + 2) as u16;
        if x < rect.x + btn_w {
            break;
        }
        x = x.saturating_sub(btn_w);
        draw_button(
            ui,
            view,
            Rect::new(x, y, btn_w, 1),
            label,
            if matches!(action, ModalAction::ReplayPlayToApply) {
                Style::new().fg(p.background).bg(p.accent).bold()
            } else {
                Style::new().fg(p.text).bg(p.button)
            },
            Some(Hit::ModalAction(action)),
        );
        x = x.saturating_sub(1);
    }
    ui.modal = Some(Modal::ReplayPlayTo { input, error });
}

fn draw_unsaved_modal(ui: &mut Ui, view: &mut View<'_>) {
    let bounds = view.rect();
    let Some(Modal::Unsaved { dialog, .. }) = ui.modal.as_mut() else {
        return;
    };
    let rect = center_dialog_rect(dialog, bounds.w, bounds.h);
    let style = dialog_style();
    view.cover(rect, style.background);
    dialog.render(view, rect, &style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::native::app::{NativeApp, PanelKey, PanelKind};
    use canvat::Buffer;

    #[test]
    fn stats_bar_uses_fixed_numeric_slots_without_frame_rate_label() {
        let mut native = NativeApp::new();
        native.session = App::headless();
        native.ensure_windows();
        let render = |native: &mut NativeApp, frames: u64, fps: f64, sim_us: u64| -> String {
            native.ui.fps = fps;
            {
                let snap = std::sync::Arc::make_mut(&mut native.session.snap);
                snap.measuring = true;
                snap.trace_paused = false;
                snap.frame_counter = frames;
                snap.sim_t_us = sim_us;
            }
            let mut buffer = Buffer::new(160, 2);
            {
                let mut view = buffer.view();
                let p = palette();
                draw_stats_bar(&native.session, &mut native.ui, &mut view, 1, 1, 160, p);
            }
            (0..160u16).map(|x| buffer.cell(x, 1).ch).collect()
        };

        let small = render(&mut native, 1, 2.0, 0);
        let large = render(&mut native, 987_654_321, 12_345.0, 99_999_999_000);
        for line in [&small, &large] {
            assert!(
                !line.contains("Frame rate") && !line.contains("Frame Rate"),
                "{line}"
            );
            assert!(line.contains("Frames") && line.contains("f/s"), "{line}");
            assert!(
                line.contains("Trace ring") && line.contains("Sim time"),
                "{line}"
            );
            assert!(line.contains("Bus mode"), "{line}");
        }
        for label in ["Frames", "f/s", "Trace ring", "Sim time", "Bus mode"] {
            assert_eq!(
                small.find(label),
                large.find(label),
                "{label} moved between digit widths:\n{small}\n{large}"
            );
        }
        for (value, width) in [("1", 9), ("1234567890", 9), ("0.00", 8), ("123456.78", 8)] {
            assert_eq!(text_width(&fit_stat_number(value, width)), width);
        }
    }

    #[test]
    fn graphic_status_trailing_text_clips_inside_a_narrow_search_row() {
        let mut native = NativeApp::new();
        native.session = App::headless();
        let key = PanelKey {
            kind: PanelKind::Graphic,
            id: 1,
        };
        let p = palette();
        for (x, w) in [(0u16, 28u16), (5, 28), (40, 28)] {
            let mut buffer = Buffer::new(80, 4);
            {
                let mut view = buffer.view();
                view.fill_bg(Rect::new(0, 0, 80, 4), p.background);
                view.print(0, 1, &"X".repeat(80), Style::default());
                draw_search_row(
                    &native.session,
                    &mut native.ui,
                    &mut view,
                    key,
                    Rect::new(x, 1, w, 1),
                    p,
                    Some((
                        "PAUSED · 100 ms · exact failed: a very long cannot fit error message",
                        Style::new().fg(p.error),
                    )),
                );
            }
            for cx in 0..80u16 {
                if cx < x || cx >= x + w {
                    assert_eq!(
                        buffer.cell(cx, 1).ch,
                        'X',
                        "status text must stay inside panel x={x} w={w}, leaked at {cx}"
                    );
                }
            }
            let text: String = (x..x + w).map(|cx| buffer.cell(cx, 1).ch).collect();
            assert!(text.contains("PAUSED"), "{text:?}");
        }
    }

    #[test]
    fn graphic_status_shows_loading_but_not_a_completed_exact_badge() {
        let mut native = NativeApp::new();
        native.session = App::headless();
        native.ensure_windows();
        let id = native.session.graphics[0].id;
        let key = PanelKey {
            kind: PanelKind::Graphic,
            id,
        };
        let p = palette();
        let (loading, _) = graphic_status_text(&native.session, &native.ui, key, p)
            .expect("graphic header status");
        assert!(loading.contains("loading"), "{loading}");
        assert!(!loading.contains("EXACT"), "{loading}");

        native
            .ui
            .exact
            .set_panel_status(id, crate::native::exact::ExactPanelStatus::Exact);
        let (done, _) = graphic_status_text(&native.session, &native.ui, key, p)
            .expect("graphic header status");
        assert!(!done.contains("loading"), "{done}");
        assert!(!done.contains("EXACT"), "{done}");
        assert!(done.contains("STOPPED"), "{done}");
    }
}
