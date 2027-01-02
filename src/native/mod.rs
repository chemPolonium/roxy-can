//! Native canvat window for the roxy-can Standard workspace.
//!
//! The main observation panels (Trace / Messages / Rate / Graphic / Values /
//! State / Statistics / Bus load / Spec / SOME/IP / Write), the Buses window,
//! the Interactive Generator, Measurement Setup, Replay setup, Variables,
//! Triggers, Scripts, the Panel operation page, and the primary
//! transport/project actions live here. This is the only UI host.

mod app;
mod calibration;
pub(crate) mod chart;
mod draw;
mod exact;
mod filter;
mod form;
mod measurement;
mod model;
mod panel;
mod replay;
mod scripts;
mod scripts_language;
mod theme;
mod triggers;
mod variables;

use std::path::PathBuf;
use std::time::Duration;

const TITLE: &str = "roxy-can — 原生标准工作区";
/// Periodic GUI tick. 100 ms = 10 Hz readout refresh so rapidly changing
/// numbers stay readable; the bus core runs on its own `bus-core` thread and
/// wakes the window through `RepaintHandle` for command results and Fast
/// replay frames. Input events still repaint immediately.
const UI_TICK: Duration = Duration::from_millis(100);

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .filter(|dir| !dir.is_empty())
    {
        return PathBuf::from(dir).join("roxy-can");
    }
    // Never fall back to a compile-time source path: a copied exe must not
    // try to write into the build machine's checkout. The system temp dir is
    // always writable and resolves independently on every machine.
    std::env::temp_dir().join("roxy-can")
}

fn window_state_path() -> PathBuf {
    data_dir().join("window.state")
}

pub(super) fn recent_projects_path() -> PathBuf {
    data_dir().join("recent-projects.json")
}

/// Hidden helper-process mode for the isolated hardware probe. Returns one
/// JSON-encoded `model::HardwareView` for the requested vendor target.
pub(crate) fn probe_hardware_child(target: &str) -> String {
    serde_json::to_string(&model::probe_hardware_target(target)).unwrap_or_default()
}

/// Run the native window on the main thread.
pub fn run(args: &[String]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let state_path = window_state_path();
        // Restore the theme before constructing/drawing the app so the first
        // frame already uses the persisted Roxy/Orange/Dark preset; the same
        // window.state file also holds the window placement.
        let persisted = canvat::PersistedState::load(&state_path);
        if let Some(value) = persisted.value(theme::THEME_STATE_KEY) {
            theme::restore_theme(value);
        }
        let native = app::NativeApp::with_args(args)?;
        // build.rs embeds roxy-can.ico as resource id 1; loading from the
        // compile-time manifest path would fail on every other machine.
        let config = canvat::WindowConfig::new(TITLE, app::DEFAULT_W, app::DEFAULT_H)
            .min_size(96, 26)
            .borderless(true)
            .borderless_chrome(canvat::BorderlessChrome::Integrated)
            .icon_resource(1)
            .state_path(state_path)
            .background(theme::palette().background)
            .tick_rate(UI_TICK);
        canvat::run_window_with(native, config).map_err(|error| format!("原生窗口已停止：{error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err("原生 canvat 窗口目前仅支持 Windows。".into())
    }
}

#[cfg(test)]
mod tests {
    use super::app::{NativeApp, PanelKind};
    use canvat::{App, Buffer};

    fn render(native: &mut NativeApp, w: u16, h: u16) -> Buffer {
        let mut buffer = Buffer::new(w, h);
        {
            let mut view = buffer.view();
            native.draw(&mut view);
        }
        buffer
    }

    fn text(buffer: &Buffer, w: u16, h: u16) -> String {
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
    }

    #[test]
    fn shell_draws_all_standard_panels_at_two_desktop_sizes() {
        let mut native = NativeApp::new();
        for (w, h) in [(140u16, 40u16), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(
                !out.contains("roxy-can"),
                "top-left brand title is removed: {out}"
            );
            assert!(out.contains("工程"), "{out}");
            assert!(out.contains("模式：仿真"), "{out}");
            assert!(out.contains("报文"), "{out}");
            assert!(out.contains("速率"), "{out}");
            assert!(out.contains("报文统计"), "{out}");
            let toolbar = out
                .lines()
                .find(|line| line.contains("模式：仿真"))
                .expect("toolbar row");
            assert!(
                toolbar.contains('▶') && toolbar.contains('■'),
                "Start/Pause/Resume and Stop use pure symbol buttons: {toolbar}"
            );
            assert!(
                !toolbar.contains("暂停")
                    && !toolbar.contains("继续")
                    && !toolbar.contains("启动")
                    && !toolbar.contains("停止"),
                "toolbar playback controls no longer repeat text labels: {toolbar}"
            );
            assert!(out.contains("展开"), "{out}");
            assert!(
                !out.contains("(F5)") && !out.contains("Ctrl+"),
                "keyboard shortcut hints belong in Help, not the workspace: {out}"
            );
            assert!(
                !out.contains("Layout:"),
                "toolbar must not duplicate the Layout menu: {out}"
            );
            assert!(
                !out.contains("Buses"),
                "Buses lives in Setup, not the run toolbar: {out}"
            );
        }
    }

    #[test]
    fn trace_panel_header_has_no_pause_control() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Trace,
        )));
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        let header = out
            .lines()
            .find(|line| line.contains("报文列表 1 ▾"))
            .expect("trace panel header");
        assert!(header.contains("清除"), "{header}");
        assert!(
            !header.contains("暂停") && !header.contains("继续"),
            "whole-simulation pause belongs in toolbar/Run/F9, not the Trace header: {header}"
        );
    }

    #[test]
    fn panel_header_menu_follows_name_and_bolds_only_on_hover() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let pref = super::app::first_ref(&native.session, PanelKind::Trace);
        let title = super::app::panel_title(&native.session, pref);
        native.ui.dock = super::app::DockLayout::single(Some(pref));
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(
            out.lines().any(|line| line.contains(&format!("{title} ▾"))),
            "panel menu indicator follows {title}: {out}"
        );
        assert!(
            !out.lines().any(|line| line.contains(&format!("▾ {title}"))),
            "panel menu indicator no longer precedes the panel name: {out}"
        );
        let (rect, slot) = native
            .ui
            .hits
            .iter()
            .find_map(|(rect, hit)| match hit {
                super::app::Hit::SlotHeader(slot) => Some((*rect, *slot)),
                _ => None,
            })
            .expect("slot header hit");
        let (title_x, title_y) = (rect.x + 1, rect.y);
        let cell = buffer.cell(title_x, title_y);
        assert_eq!(cell.ch, '报');
        let p = super::theme::palette();
        assert!(
            !cell.style.mods.contains(canvat::Mods::BOLD),
            "panel header menu is regular weight at rest"
        );
        assert_eq!(cell.style.fg, p.text);
        assert_eq!(cell.style.bg, p.header);

        let mouse = |x, y, kind| canvat::MouseEvent {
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
        native.update_slot_header_hover(mouse(title_x, title_y, canvat::MouseKind::Move));
        assert_eq!(native.ui.hovered_slot_header, Some(slot));
        let buffer = render(&mut native, 120, 34);
        let cell = buffer.cell(title_x, title_y);
        assert!(
            cell.style.mods.contains(canvat::Mods::BOLD),
            "hovering the panel header menu bolds it"
        );
        assert_eq!(cell.style.fg, p.strong);
        assert_eq!(
            cell.style.bg, p.header,
            "hovering the panel header menu uses no special background"
        );

        native.update_slot_header_hover(mouse(0, 33, canvat::MouseKind::Move));
        assert_eq!(native.ui.hovered_slot_header, None);
        let buffer = render(&mut native, 120, 34);
        assert!(
            !buffer
                .cell(title_x, title_y)
                .style
                .mods
                .contains(canvat::Mods::BOLD),
            "leaving the panel header menu restores regular weight"
        );
    }

    #[test]
    fn panel_header_actions_follow_menu_on_left_and_bold_only_on_hover() {
        use super::app::{Hit, PanelAction};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = "can:0:256:false".to_string();
        native.session.expanded_messages.insert(key);
        native.session.snap = std::sync::Arc::new(crate::bus::Snapshot {
            aggs: vec![crate::aggregate::MessageAgg {
                id: 0x100,
                extended: false,
                channel: 0,
                dir: crate::can::frame::Direction::Rx,
                count: 2,
                rx: 2,
                tx: 0,
                last_t_us: 10_000,
                cycle_us: 10_000.0,
                min_us: 10_000.0,
                max_us: 10_000.0,
                jitter_us: 0.0,
                len: 4,
                data: [0; crate::can::frame::MAX_CAN_FD_LEN],
                changed_mask: 0,
                flags: crate::can::frame::FrameFlags::NONE,
            }],
            model_frames: std::collections::BTreeMap::from([(
                (0, 0x100, false),
                crate::bus::ModelFrameView {
                    name: "Msg".into(),
                    signal_count: 1,
                },
            )]),
            measuring: true,
            ..Default::default()
        });
        let pref = super::app::first_ref(&native.session, PanelKind::Messages);
        let key = super::app::panel_key(&native.session, pref);
        native.ui.dock = super::app::DockLayout::single(Some(pref));
        let buffer = render(&mut native, 120, 30);
        let out = text(&buffer, 120, 30);
        let header = out
            .lines()
            .find(|line| line.contains("报文 1 ▾"))
            .expect("messages header");
        assert!(
            header.contains("报文 1 ▾") && header.contains("展开"),
            "Expand follows the menu arrow: {header}"
        );
        assert!(
            header.contains("折叠") && header.contains("清除"),
            "{header}"
        );
        let title_rect = native
            .ui
            .hits
            .iter()
            .find_map(|(rect, hit)| matches!(hit, Hit::SlotHeader(_)).then_some(*rect))
            .expect("title hit");
        let action_rect = |action: PanelAction| {
            native
                .ui
                .hits
                .iter()
                .find_map(|(rect, hit)| match hit {
                    Hit::PanelAction { key: k, action: a } if *k == key && *a == action => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing header action {action:?}"))
        };
        let expand = action_rect(PanelAction::ExpandMessages);
        let collapse = action_rect(PanelAction::CollapseMessages);
        let clear = action_rect(PanelAction::ClearMessages);
        assert_eq!(
            expand.x,
            title_rect.x + title_rect.w,
            "actions start immediately after the title/menu"
        );
        assert_eq!(collapse.x, expand.x + expand.w);
        assert_eq!(clear.x, collapse.x + collapse.w);
        assert!(clear.right() < 60, "actions stay on the left: {clear:?}");

        let p = super::theme::palette();
        let cell = buffer.cell(expand.x + 1, expand.y);
        assert_eq!(cell.ch, '展');
        assert_eq!(cell.style.fg, p.text);
        assert_eq!(
            cell.style.bg, p.header,
            "action label has no special background"
        );
        assert!(
            !cell.style.mods.contains(canvat::Mods::BOLD),
            "action label is regular weight at rest"
        );

        let mouse = |x, y| canvat::MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind: canvat::MouseKind::Move,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.update_slot_header_hover(mouse(expand.x + 1, expand.y));
        assert_eq!(
            native.ui.hovered_panel_action,
            Some((key, PanelAction::ExpandMessages))
        );
        let buffer = render(&mut native, 120, 30);
        let cell = buffer.cell(expand.x + 1, expand.y);
        assert!(cell.style.mods.contains(canvat::Mods::BOLD));
        assert_eq!(cell.style.fg, p.strong);
        assert_eq!(cell.style.bg, p.header);

        native.update_slot_header_hover(mouse(0, 29));
        assert_eq!(native.ui.hovered_panel_action, None);
    }

    #[test]
    fn messages_expanded_signal_rows_use_full_body_width() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = "can:0:256:false".to_string();
        native.session.expanded_messages.insert(key.clone());
        native.session.snap = std::sync::Arc::new(crate::bus::Snapshot {
            aggs: vec![crate::aggregate::MessageAgg {
                id: 0x100,
                extended: false,
                channel: 0,
                dir: crate::can::frame::Direction::Rx,
                count: 2,
                rx: 2,
                tx: 0,
                last_t_us: 20_000,
                cycle_us: 10_000.0,
                min_us: 10_000.0,
                max_us: 10_000.0,
                jitter_us: 0.0,
                len: 2,
                data: [0; crate::can::frame::MAX_CAN_FD_LEN],
                changed_mask: 0,
                flags: crate::can::frame::FrameFlags::NONE,
            }],
            expanded_signals: std::collections::BTreeMap::from([(
                key,
                vec![
                    crate::bus::ExpandedSignal {
                        name: "EngineSpeed".into(),
                        value: "4000.00".into(),
                        raw: 16000,
                        unit: "rpm".into(),
                        label: Some("engine speed label".into()),
                    },
                    crate::bus::ExpandedSignal {
                        name: "TPS".into(),
                        value: "  50.0".into(),
                        raw: 200,
                        unit: "%".into(),
                        label: Some("throttle".into()),
                    },
                ],
            )]),
            measuring: true,
            ..Default::default()
        });
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Messages,
        )));
        let buffer = render(&mut native, 64, 16);
        let out = text(&buffer, 64, 16);
        assert!(
            out.contains("↳ EngineSpeed = 4000.00 rpm 原始 16000  · engine speed label"),
            "expanded signal row spans the full table width: {out}"
        );
        let signal_lines: Vec<&str> = out.lines().filter(|line| line.contains("↳")).collect();
        assert_eq!(signal_lines.len(), 2, "{out}");
        let equals: Vec<usize> = signal_lines
            .iter()
            .map(|line| line.find('=').expect("equals column"))
            .collect();
        assert_eq!(equals[0], equals[1], "equals signs align: {out}");
        let units: Vec<usize> = signal_lines
            .iter()
            .map(|line| {
                line.find("rpm")
                    .or_else(|| line.find('%'))
                    .expect("unit column")
            })
            .collect();
        assert_eq!(units[0], units[1], "units align: {out}");
        assert_eq!(
            signal_lines[0].find("原始"),
            signal_lines[1].find("原始"),
            "raw keyword aligns: {out}"
        );
    }

    #[test]
    fn column_and_slot_grips_render_at_top_right_corners() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let buffer = render(&mut native, 140, 40);
        let geometry = native
            .ui
            .dock_geometry
            .clone()
            .expect("dock geometry after draw");
        assert!(!geometry.slots.is_empty());
        for slot in &geometry.slots {
            let grip = geometry.grip_rect(slot.id).expect("slot grip");
            assert_eq!((grip.w, grip.h), (3, 1));
            assert_eq!(
                buffer.cell(grip.x, grip.y).ch,
                ' ',
                "slot {:?} grip left cell is blank",
                slot.id
            );
            assert_eq!(
                buffer.cell(grip.x + 1, grip.y).ch,
                '■',
                "slot {:?} grip center is the single-cell square",
                slot.id
            );
            assert_eq!(buffer.cell(grip.x + 2, grip.y).ch, ' ');
            let bg = buffer.cell(grip.x, grip.y).style.bg;
            assert_eq!(buffer.cell(grip.x + 1, grip.y).style.bg, bg);
            assert_eq!(buffer.cell(grip.x + 2, grip.y).style.bg, bg);
            assert_ne!(bg, buffer.cell(grip.x - 1, grip.y).style.bg);
            assert!(
                buffer.vectors().iter().all(|layer| layer.rect() != grip),
                "grip is plain characters, not a vector layer"
            );
        }
        for column in 0..geometry.columns.len() {
            let grip = geometry.column_grip_rect(column).expect("column grip");
            assert_eq!((grip.w, grip.h), (3, 1));
            assert_eq!(buffer.cell(grip.x, grip.y).ch, ' ');
            assert_eq!(buffer.cell(grip.x + 1, grip.y).ch, '■');
            assert_eq!(buffer.cell(grip.x + 2, grip.y).ch, ' ');
            let bg = buffer.cell(grip.x, grip.y).style.bg;
            assert_eq!(buffer.cell(grip.x + 1, grip.y).style.bg, bg);
            assert_eq!(buffer.cell(grip.x + 2, grip.y).style.bg, bg);
            assert_ne!(bg, buffer.cell(grip.x - 1, grip.y).style.bg);
        }
        let out = text(&buffer, 140, 40);
        assert!(
            out.contains("列 1")
                && out.contains("新列")
                && out.contains("新槽位")
                && out.contains("均分")
        );
        let column_actions: Vec<super::app::ColumnAction> = native
            .ui
            .hits
            .iter()
            .filter_map(|(_, hit)| match hit {
                super::app::Hit::ColumnCommand(action) => Some(*action),
                _ => None,
            })
            .collect();
        assert!(column_actions.contains(&super::app::ColumnAction::AddAfter(0)));
        assert!(column_actions.contains(&super::app::ColumnAction::AddSlot(0)));
        assert!(column_actions.contains(&super::app::ColumnAction::Equalize));
        assert!(column_actions.contains(&super::app::ColumnAction::Close(0)));
        let mut slot_closes: Vec<super::app::SlotId> = native
            .ui
            .hits
            .iter()
            .filter_map(|(_, hit)| match hit {
                super::app::Hit::SlotClose(slot) => Some(*slot),
                _ => None,
            })
            .collect();
        slot_closes.sort_by_key(|slot| slot.0);
        let mut slot_ids: Vec<super::app::SlotId> =
            geometry.slots.iter().map(|slot| slot.id).collect();
        slot_ids.sort_by_key(|slot| slot.0);
        assert_eq!(
            slot_closes, slot_ids,
            "every slot header has a close button"
        );

        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("关闭"), "disabled close label stays visible");
        assert!(
            native
                .ui
                .hits
                .iter()
                .any(|(_, hit)| matches!(hit, super::app::Hit::SlotClose(_))),
            "single panel slot is closable from its header"
        );
        assert!(
            !native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                super::app::Hit::ColumnCommand(super::app::ColumnAction::Close(_))
            )),
            "last column cannot be closed"
        );
    }

    #[test]
    fn slot_close_button_follows_header_actions_and_uses_button_hover_style() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        let geometry = native.ui.dock_geometry.clone().expect("dock geometry");
        let slot = geometry.slots[0];
        let grip = geometry.grip_rect(slot.id).expect("slot grip");
        let close_rect = native
            .ui
            .hits
            .iter()
            .find_map(|(rect, hit)| match hit {
                super::app::Hit::SlotClose(id) if *id == slot.id => Some(*rect),
                _ => None,
            })
            .expect("slot close hit rect");
        for (rect, hit) in &native.ui.hits {
            if matches!(hit, super::app::Hit::PanelAction { .. }) {
                assert!(
                    rect.right() <= close_rect.x,
                    "close button follows every header action: {rect:?} vs {close_rect:?}"
                );
            }
        }
        assert!(close_rect.x > slot.rect.x, "close button follows the title");
        assert!(
            close_rect.right() < grip.x,
            "on a wide header close sits with the left-side actions, not against the right grip: {close_rect:?} / {grip:?}"
        );
        let p = super::theme::palette();
        let normal = buffer.cell(close_rect.x + 1, close_rect.y);
        assert_eq!(normal.ch, '关');
        assert_eq!(normal.style.fg, p.text);
        assert_eq!(normal.style.bg, p.header);
        assert!(!normal.style.mods.contains(canvat::Mods::BOLD));

        native.update_slot_header_hover(canvat::MouseEvent {
            x: close_rect.x,
            y: close_rect.y,
            x_frac: 0,
            y_frac: 0,
            kind: canvat::MouseKind::Move,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        });
        assert_eq!(native.ui.hovered_slot_close, Some(slot.id));
        let hovered = render(&mut native, 140, 40);
        let cell = hovered.cell(close_rect.x + 1, close_rect.y);
        assert_eq!(cell.style.fg, p.strong);
        assert_eq!(cell.style.bg, p.header);
        assert!(cell.style.mods.contains(canvat::Mods::BOLD));
    }

    #[test]
    fn lone_empty_slot_close_is_disabled_and_status_sits_at_bottom() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = super::app::DockLayout::single(None);
        native.session.status = "底部状态行".to_string();
        let buffer = render(&mut native, 120, 32);
        assert!(
            !native
                .ui
                .hits
                .iter()
                .any(|(_, hit)| matches!(hit, super::app::Hit::SlotClose(_))),
            "the last remaining empty slot cannot be closed"
        );
        let row = text(&buffer, 120, 32)
            .lines()
            .nth(31)
            .expect("bottom row")
            .to_string();
        assert!(row.contains("底部状态行"), "status sits at bottom: {row:?}");
        assert!(
            text(&buffer, 120, 32)
                .lines()
                .take(3)
                .all(|line| !line.contains("底部状态行")),
            "status row no longer sits above the workspace"
        );
    }

    #[test]
    fn messages_highlights_changed_can_bytes_in_data_column() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.snap = std::sync::Arc::new(crate::bus::Snapshot {
            aggs: vec![crate::aggregate::MessageAgg {
                id: 0x100,
                extended: false,
                channel: 0,
                dir: crate::can::frame::Direction::Rx,
                count: 2,
                rx: 2,
                tx: 0,
                last_t_us: 10_000,
                cycle_us: 10_000.0,
                min_us: 10_000.0,
                max_us: 10_000.0,
                jitter_us: 0.0,
                len: 4,
                data: {
                    let mut data = [0; crate::can::frame::MAX_CAN_FD_LEN];
                    data[..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
                    data
                },
                changed_mask: (1 << 1) | (1 << 3),
                flags: crate::can::frame::FrameFlags::NONE,
            }],
            measuring: true,
            ..Default::default()
        });
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Messages,
        )));
        let buffer = render(&mut native, 120, 30);
        let out = text(&buffer, 120, 30);
        let (row, line) = out
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("11 22 33 44"))
            .expect("message row with payload");
        let start = line.find("11 22 33 44").expect("payload column");
        let p = super::theme::palette();
        let changed = |offset: usize| {
            let cell = buffer.cell((start + offset) as u16, row as u16);
            assert_eq!(cell.style.fg, p.accent, "changed byte color at +{offset}");
            assert!(
                cell.style.mods.contains(canvat::Mods::BOLD),
                "changed byte is bold at +{offset}"
            );
        };
        let unchanged = |offset: usize| {
            let cell = buffer.cell((start + offset) as u16, row as u16);
            assert_ne!(
                cell.style.fg, p.accent,
                "unchanged byte keeps base color at +{offset}"
            );
            assert!(
                !cell.style.mods.contains(canvat::Mods::BOLD),
                "unchanged byte stays regular at +{offset}"
            );
        };
        unchanged(0);
        unchanged(1);
        changed(3);
        changed(4);
        unchanged(6);
        unchanged(7);
        changed(9);
        changed(10);
    }

    #[test]
    fn messages_and_trace_tables_only_reserve_hbar_when_columns_overflow() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        for kind in [PanelKind::Messages, PanelKind::Trace] {
            let pref = super::app::first_ref(&native.session, kind);
            let key = super::app::PanelKey { kind, id: pref.id };
            native.ui.dock = super::app::DockLayout::single(Some(pref));
            let _ = render(&mut native, 112, 32);
            let table = native.ui.tables.get(&key).expect("table state");
            assert_eq!(
                table.columns().last().expect("data column").width,
                25,
                "{kind:?} Data column"
            );
            assert!(
                table.last_layout().hbar.is_empty(),
                "{kind:?} fitting columns reclaim the horizontal scrollbar row"
            );
            let _ = render(&mut native, 40, 20);
            let table = native.ui.tables.get(&key).expect("table state");
            assert!(
                !table.last_layout().hbar.is_empty(),
                "{kind:?} overflowing columns reserve the horizontal scrollbar row"
            );
        }
    }

    #[test]
    fn every_panel_kind_renders_without_panicking() {
        let mut native = NativeApp::new();
        for kind in PanelKind::ALL {
            let pref = super::app::first_ref(&native.session, kind);
            let title = super::app::panel_title(&native.session, pref);
            native.ui.dock = super::app::DockLayout::single(Some(pref));
            let buffer = render(&mut native, 120, 34);
            let out = text(&buffer, 120, 34);
            assert!(
                out.contains(&title),
                "panel {} header missing",
                kind.label()
            );
        }
    }

    #[test]
    fn picker_overlay_and_help_render() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_picker(super::app::PickTarget::Values(0));
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("向数值添加信号"), "{out}");
        assert!(out.contains("过滤器：bus: msg: ecu: sig: unit:"), "{out}");
        let picker = native.ui.picker.as_mut().expect("picker opens");
        picker.input.set_text("bus:");
        picker.refilter();
        let first_bus = picker.completion_popup.items()[0].label.clone();
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("bus:"), "{out}");
        assert!(out.contains(&first_bus), "{out}");
        assert!(
            native
                .ui
                .picker
                .as_ref()
                .is_some_and(|picker| picker.completion_layout.is_some()),
            "completion popup has a mouse hit rectangle"
        );
        native.ui.picker = None;
        native.ui.modal = Some(super::app::Modal::Help);
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("快捷键"), "{out}");
        assert!(out.contains("Ctrl+N 新建"), "{out}");
        assert!(out.contains("Ctrl+O 打开"), "{out}");
        assert!(out.contains("F9 暂停/继续"), "{out}");
        assert!(out.contains("Alt+/ 补全"), "{out}");
        let region = |buffer: &canvat::Buffer, x0: u16, x1: u16| -> String {
            let mut text = String::new();
            for y in 0..34u16 {
                for x in x0..x1 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        text.push(ch);
                    }
                }
                text.push('\n');
            }
            text
        };
        let modal_out = region(&buffer, 20, 100);
        let normalized = modal_out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            normalized.contains("点击面板名称 ▾ 选择/移动面板；拖动分割角上的方块调整大小"),
            "long help lines wrap instead of clipping: {modal_out}"
        );
        assert!(
            normalized.contains("状态 滑动窗口内的状态色带；窗口下拉可选 5 s .. 30 min"),
            "wrapped panel help keeps its full text: {modal_out}"
        );

        native.ui.modal = Some(super::app::Modal::About);
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("关于"), "{out}");
        assert!(
            out.contains(&format!("roxy-can {}", env!("CARGO_PKG_VERSION"))),
            "{out}"
        );
        assert!(out.contains("GPL-3.0"), "{out}");
        let about_out = region(&buffer, 28, 92);
        let normalized = about_out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            normalized.contains("轻量级 CAN / FlexRay / Ethernet 分析与简单自动化工具。"),
            "about text wraps instead of clipping: {about_out}"
        );
    }

    #[test]
    fn sample_project_live_data_renders_main_panels() {
        let dir = std::env::temp_dir().join(format!("roxy_can_native_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.open_project_path(&project);
        assert!(!native.session.is_dirty(), "opening stays clean");

        let catalog = super::model::build_catalog(&native.session);
        let first = &catalog.channels[0].messages[0].signals[0];
        native.session.set_win_signal(
            crate::workspace::PopupTarget::State(0),
            first.key.clone(),
            true,
        );
        native.session.start_virtual();
        for step in 1..=12u64 {
            let now = step * 50_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let values = super::model::values_view(&native.session, 0, "");
        assert_eq!(values.rows.len(), 3);
        assert!(
            values.rows[0].has_value,
            "the sample generator feeds the row"
        );
        assert!(values.rows[0].value_text != "-");
        if let Some(row) = native
            .session
            .values_windows
            .get_mut(0)
            .and_then(|window| window.rows.first_mut())
        {
            row.bar = crate::observe::ValueBar::Range;
        }
        let states = super::model::state_view(&native.session, 0);
        assert_eq!(states.rows.len(), 1);
        assert!(!states.rows[0].bands.is_empty());
        assert!(!super::model::build_trace_rows(&native.session, "", 1000).is_empty());
        assert!(!super::model::messages(&native.session, "").is_empty());
        assert!(!super::model::stats_rows(&native.session).is_empty());
        assert!(!super::model::bus_stats(&native.session).is_empty());

        // Feed one synthetic rate sample so the Rate panel draws its chart.
        native.ui.rate_series.push_back(super::model::RatePoint {
            total: 120.0,
            bus_rates: vec![70.0, 50.0],
        });
        for kind in PanelKind::ALL {
            let pref = super::app::first_ref(&native.session, kind);
            let title = super::app::panel_title(&native.session, pref);
            native.ui.dock = super::app::DockLayout::single(Some(pref));
            let buffer = render(&mut native, 140, 40);
            let out = text(&buffer, 140, 40);
            assert!(out.contains(&title), "{} panel", kind.label());
            if kind == PanelKind::Values {
                assert!(
                    buffer
                        .big_texts()
                        .iter()
                        .any(|layer| !layer.text().is_empty()),
                    "Values uses the big-text layer for live numbers"
                );
                assert!(
                    !buffer.vectors().is_empty(),
                    "Values Bar uses the vector BarStyle progress bar"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layouts_and_overlays_draw_at_1024x768() {
        let mut native = NativeApp::new();
        for columns in 1..=3usize {
            let mut dock = super::app::DockLayout::new(&native.session);
            while dock.columns.len() < columns {
                let last = dock.columns.len().saturating_sub(1);
                dock.add_column_after(last);
            }
            dock.columns.truncate(columns);
            native.ui.dock = dock;
            let buffer = render(&mut native, 112, 40);
            let out = text(&buffer, 112, 40);
            assert!(out.contains(" ▾ "), "{out}");
        }
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Buses(Box::new(
            super::app::BusModal::new(Default::default()),
        )));
        if let Some(super::app::Modal::Buses(state)) = native.ui.modal.as_mut() {
            state.hardware.can = vec![
                super::model::HwChannelView {
                    driver: "Kvaser".into(),
                    index: 0,
                    name: "Kvaser 0".into(),
                    detail: None,
                },
                super::model::HwChannelView {
                    driver: "Kvaser".into(),
                    index: 1,
                    name: "Kvaser 1".into(),
                    detail: None,
                },
            ];
            state.hardware_key.clear();
        }
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("总线"), "{out}");
        assert!(out.contains("新描述"), "{out}");
        assert!(out.contains("波特率"), "{out}");
        assert!(out.contains("描述"), "{out}");
        assert!(out.contains("硬件"), "{out}");
        assert!(out.contains("选择 CAN 硬件"), "{out}");
        assert!(out.contains("重命名") && !out.contains("[重命名]"), "{out}");
        assert!(out.contains("仿真") && !out.contains("[仿真]"), "{out}");
        assert!(
            out.contains("移除总线") && !out.contains("[移除总线]"),
            "{out}"
        );
        assert!(
            !out.contains("[remove]"),
            "remove action has no brackets: {out}"
        );
        assert!(
            !out.contains("[K] ch0"),
            "hardware channels live in the dropdown, not as a full list: {out}"
        );
    }

    #[test]
    fn generator_modal_renders_entries_sources_blocks_and_picker() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let channel = catalog
            .channels
            .iter()
            .find(|channel| {
                channel.kind == "can"
                    && channel
                        .messages
                        .iter()
                        .any(|message| message.signals.len() >= 2)
            })
            .expect("sample CAN catalog with signals");
        let message = channel
            .messages
            .iter()
            .find(|message| message.signals.len() >= 2)
            .expect("message with signals");
        let ch = channel.index;
        let id = message.id;
        native.session.add_tx(ch, id);
        native
            .session
            .send(crate::bus::BusCommand::SetEntryActive { ch, id, on: true });
        let signal = &message.signals[0];
        let src = crate::sim::ValueSrc::new(
            &signal.name,
            crate::sim::SrcKind::Step,
            signal.min,
            signal.max,
        );
        native
            .session
            .send(crate::bus::BusCommand::SetEntrySource { ch, id, src });
        native
            .session
            .add_replay_block(ch, "Demo".into(), "C:\\logs\\demo.asc".into(), None, None);
        native.open_generator_modal();
        if let Some(super::app::Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.sources_open.insert((ch, id));
        }
        for (w, h) in [(112u16, 40u16), (140, 40), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(out.contains("交互式发生器"), "{out}");
            assert!(out.contains("添加报文"), "{out}");
            assert!(out.contains("回放块"), "{out}");
            assert!(out.contains("周期"), "{out}");
            assert!(out.contains("FD"), "{out}");
            assert!(out.contains("BRS"), "{out}");
            assert!(out.contains("来源"), "{out}");
            assert!(out.contains("静态值"), "{out}");
            assert!(out.contains("新来源"), "{out}");
            assert!(out.contains("阶跃"), "{out}");
            assert!(out.contains("序列"), "{out}");
            assert!(
                !out.contains('▸'),
                "selected generator row uses its highlight without a triangle marker: {out}"
            );
        }

        // Active generator fields stay bounded and leave following spans visible.
        let signal_name = signal.name.clone();
        let field_x = |buffer: &Buffer, needle: &str| -> Option<(u16, u16)> {
            for y in 0..buffer.height() {
                let mut row = String::new();
                let mut cols = Vec::new();
                for x in 0..buffer.width() {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        row.push(ch);
                        cols.push(x);
                    }
                }
                if let Some(offset) = row.find(needle) {
                    let char_index = row[..offset].chars().count();
                    return Some((cols[char_index], y));
                }
            }
            None
        };
        let inactive = render(&mut native, 112, 40);
        let (upper_x, upper_y) = field_x(&inactive, "上限").expect("upper label");
        native.execute_gen_action(super::app::GenAction::StartInput(
            super::app::GenInput::Source {
                ch,
                id,
                name: signal_name,
                field: super::app::SourceField::Lo,
            },
        ));
        let active = render(&mut native, 112, 40);
        assert_eq!(
            field_x(&active, "上限"),
            Some((upper_x, upper_y)),
            "active lower-bound input must not cover the upper-bound span"
        );
        let active_row = text(&active, 112, 40)
            .lines()
            .nth(upper_y as usize)
            .expect("row with source limits")
            .to_string();
        assert!(active_row.contains("周期"), "{active_row}");
        assert!(active_row.contains("ms"), "{active_row}");
        native.execute_gen_action(super::app::GenAction::CancelInput);

        let block_id = native.session.snap.blocks[0].id;
        let blocks_index = super::model::gen_sections(&native.session)
            .iter()
            .position(|section| section.kind == "blocks")
            .expect("blocks section");
        if let Some(super::app::Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.selected = blocks_index;
            state.edit_block = Some(super::app::GenBlockEdit {
                id: block_id,
                name: "Demo".into(),
                node: String::new(),
                bus: ch,
                path: "C:\\logs\\demo.asc".into(),
                ids: "100, 3F4x".into(),
                error: String::new(),
            });
        }
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("回放块"), "{out}");
        assert!(out.contains("帧数"), "{out}");
        assert!(out.contains("文件"), "{out}");
        assert!(out.contains("替换日志"), "{out}");
        assert!(out.contains("ID"), "{out}");
        assert!(out.contains("3F4x"), "{out}");
        assert!(out.contains("Demo"), "{out}");
        assert!(
            !out.contains('▸'),
            "selected replay block row uses its highlight without a triangle marker: {out}"
        );

        if let Some(super::app::Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.edit_block = None;
            state.picker = Some(super::app::GenPicker {
                title: "向 CAN1 添加报文 (CAN1)".into(),
                entries: vec![super::app::GenPickerEntry {
                    label: "0x7A0 TestMessage  （2 个信号）".into(),
                    search: "7a0 test".into(),
                    action: super::app::GenAction::AddEntry { ch, id: 0x7A0 },
                }],
                palette: canvat::CommandPaletteState::new(vec![canvat::CommandItem::new(
                    "7a0 test",
                )]),
            });
        }
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("向 CAN1 添加报文"), "{out}");
        assert!(out.contains("0x7A0 TestMessage"), "{out}");
        assert!(out.contains("输入以过滤…"), "{out}");
    }

    #[test]
    fn scripts_modal_renders_editor_actions_and_overlays() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.session.send(crate::bus::BusCommand::AddNode {
            name: "ClockNode".into(),
            channel: 0,
            attached: None,
        });
        native.ui.modal = Some(super::app::Modal::Scripts(Box::new(
            super::scripts::ScriptsModal::new(),
        )));
        let id = native.session.snap.nodes[0].id;
        native
            .session
            .send(crate::bus::BusCommand::SetNodeEnabled { id, on: true });
        let source = "on timer 100 {\n    // tick\n    print(\"tick\");\n}\n";
        native
            .session
            .send(crate::bus::BusCommand::CheckNodeSource {
                id,
                source: source.into(),
            });
        if let Some(super::app::Modal::Scripts(state)) = native.ui.modal.as_mut() {
            state.editor.set_text(source, false);
            state.editing.insert(id);
            state.drafts.insert(id, source.to_string());
        }
        native.process_scripts_events();
        for (w, h) in [(112u16, 40u16), (140, 40), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(out.contains("节点脚本"), "{out}");
            assert!(out.contains("ClockNode"), "{out}");
            assert!(out.contains("检查"), "{out}");
            assert!(out.contains("应用"), "{out}");
            assert!(out.contains("另存为"), "{out}");
            assert!(out.contains("调试"), "{out}");
            assert!(out.contains("on timer 100"), "{out}");
        }
        native.session.send(crate::bus::BusCommand::SetNodeName {
            id,
            name: "RenamedNode".into(),
        });
        native.execute_scripts_action(super::scripts::ScriptsAction::ToggleHelp);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("编辑器帮助"), "{out}");
        assert!(out.contains("检查只编译并报告诊断信息"), "{out}");
        native.execute_scripts_action(super::scripts::ScriptsAction::ToggleHelp);
        native.execute_scripts_action(super::scripts::ScriptsAction::RemoveAsk(id));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("移除"), "{out}");
        assert!(out.contains("取消"), "{out}");

        // Expanded mode starts below the title/menu row so its Collapse
        // button does not overlap the window controls.
        native.execute_scripts_action(super::scripts::ScriptsAction::RemoveAsk(id));
        native.ui.modal = Some(super::app::Modal::Scripts(Box::new(
            super::scripts::ScriptsModal::new(),
        )));
        native.execute_scripts_action(super::scripts::ScriptsAction::ToggleFullscreen);
        let buffer = render(&mut native, 112, 32);
        let out = text(&buffer, 112, 32);
        let mut lines = out.lines();
        let first = lines.next().unwrap_or("");
        let second = lines.next().unwrap_or("");
        assert!(!first.contains("收起"), "{out}");
        assert!(second.contains("收起"), "{out}");
        assert!(
            native.ui.hits.iter().any(|(rect, hit)| matches!(
                hit,
                super::app::Hit::Scripts(super::scripts::ScriptsAction::ToggleFullscreen)
            ) && rect.y == 1),
            "Collapse sits on row 1 below the title bar"
        );
    }

    #[test]
    fn selector_dropdowns_render_above_modal_forms() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Triggers(Box::new(
            super::triggers::TriggersModal::new(&native.session),
        )));
        native.execute_triggers_action(super::triggers::TriggersAction::AddRule);
        render(&mut native, 112, 40);
        let kind_hit = native
            .ui
            .hits
            .iter()
            .find(|(_, hit)| {
                matches!(
                    hit,
                    super::app::Hit::Triggers(super::triggers::TriggersAction::KindMenu)
                )
            })
            .map(|(rect, _)| *rect)
            .expect("condition selector hit");
        let click = canvat::MouseEvent {
            x: kind_hit.x + 1,
            y: kind_hit.y,
            x_frac: 0,
            y_frac: 0,
            kind: canvat::MouseKind::Down(canvat::MouseButton::Left),
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.handle_triggers_mouse(click);
        assert_eq!(native.ui.last_hit_rect, Some(kind_hit));
        assert!(
            native
                .ui
                .menu
                .as_ref()
                .is_some_and(|menu| menu.rect.y >= kind_hit.y),
            "dropdown anchors below the clicked selector"
        );
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("负载匹配"), "{out}");
        assert!(out.contains("Ethernet 流"), "{out}");
        native.ui.close_menu();
        native.execute_triggers_action(super::triggers::TriggersAction::SetKind(0));

        native.ui.modal = Some(super::app::Modal::Measurement(Box::new(
            super::measurement::MeasurementModal::new(&native.ui),
        )));
        let first_id = native
            .session
            .snap
            .recorders
            .first()
            .map(|recorder| recorder.id)
            .expect("default recorder");
        native.execute_measure_action(super::measurement::MeasureAction::PanelFilterMenu(
            super::app::PanelKey {
                kind: PanelKind::Recorder,
                id: first_id,
            },
        ));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("无"), "{out}");
        assert!(out.contains("过滤器 1") || out.contains("无"), "{out}");
    }

    #[test]
    fn variables_modal_renders_all_tabs() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Variables(Box::new(
            super::variables::VariablesModal::new(super::variables::VariablesTab::Values),
        )));
        native.execute_variables_action(super::variables::VariablesAction::SysNew);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("变量"), "{out}");
        assert!(out.contains("系统变量"), "{out}");
        assert!(out.contains("派生通道"), "{out}");
        assert!(out.contains("色段集"), "{out}");
        assert!(
            !out.contains('▸'),
            "active tab uses its background highlight without a triangle marker: {out}"
        );
        assert!(out.contains("新建变量"), "{out}");
        assert!(out.contains("NS"), "{out}");
        native.execute_variables_action(super::variables::VariablesAction::Tab(
            super::variables::VariablesTab::Bands,
        ));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("新色段集"), "{out}");
        native.execute_variables_action(super::variables::VariablesAction::BandNew);
        native
            .execute_variables_action(super::variables::VariablesAction::BandSetColor(0, Some(2)));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("应用"), "{out}");
        assert!(
            out.contains("琥珀色"),
            "band colours use readable names: {out}"
        );
        assert!(!out.contains("c2"), "raw colour slots are not shown: {out}");
        native.execute_variables_action(super::variables::VariablesAction::BandColorMenu(0));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        for name in [
            "蓝色",
            "绿色",
            "琥珀色",
            "红色",
            "紫色",
            "青色",
            "品红",
            "灰色",
        ] {
            assert!(
                out.contains(name),
                "colour {name} is offered by name: {out}"
            );
        }
        assert!(!out.contains("c0"), "raw colour slots are gone: {out}");
        native.ui.close_menu();
        native.execute_variables_action(super::variables::VariablesAction::Tab(
            super::variables::VariablesTab::Computed,
        ));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("派生通道"), "{out}");
        assert!(out.contains("信号（点击插入"), "{out}");
    }

    #[test]
    fn values_row_settings_modal_renders_band_binding() {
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
        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Values(0), key.clone(), true);
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Values,
        )));
        native.ui.modal = Some(super::app::Modal::ValueRow(Box::new(
            super::app::ValueRowModal {
                window: 0,
                key,
                label: "EngineSpeed".into(),
                digits: 2,
                band_set_id: Some("zones".into()),
                error: String::new(),
            },
        )));
        for (w, h) in [(140u16, 40u16), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(out.contains("数值行"), "{out}");
            assert!(out.contains("色段"), "{out}");
            assert!(out.contains("Zones"), "{out}");
            assert!(out.contains("小数位"), "{out}");
            assert!(out.contains("应用"), "{out}");
            assert!(out.contains("取消"), "{out}");
        }
    }

    #[test]
    fn triggers_modal_renders_list_form_and_limits() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Triggers(Box::new(
            super::triggers::TriggersModal::new(&native.session),
        )));
        native.execute_triggers_action(super::triggers::TriggersAction::AddRule);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("触发器"), "{out}");
        assert!(out.contains("添加"), "{out}");
        assert!(out.contains("全部重置"), "{out}");
        assert!(out.contains("导出"), "{out}");
        assert!(out.contains("条件"), "{out}");
        assert!(out.contains("动作"), "{out}");
        assert!(out.contains("前置"), "{out}");
        native.execute_triggers_action(super::triggers::TriggersAction::Save);
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("信号越限"), "{out}");
        assert!(out.contains("插入标记"), "{out}");
        assert!(out.contains("触发"), "{out}");
    }

    #[test]
    fn measurement_modal_renders_unified_measurements() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Measurement(Box::new(
            super::measurement::MeasurementModal::new(&native.ui),
        )));
        native.execute_measure_action(super::measurement::MeasureAction::FilterAdd);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("测量设置"), "{out}");
        assert!(out.contains("新过滤器"), "{out}");
        assert!(out.contains("新录制器"), "{out}");
        assert!(out.contains("仿真 / 回放"), "{out}");
        assert!(out.contains("过滤器 1"), "{out}");
        assert!(out.contains("报文列表 1"), "{out}");
        assert!(out.contains("录制 1"), "{out}");
        assert!(!out.contains("Pages & filters"), "{out}");
        assert!(!out.contains("Open in Recorders"), "{out}");
        let recorder_id = native.session.snap.recorders[0].id;
        let recorder_key = super::app::PanelKey {
            kind: PanelKind::Recorder,
            id: recorder_id,
        };
        native.execute_measure_action(super::measurement::MeasureAction::PageSelect(
            super::measurement::PageItem::Panel(recorder_key),
        ));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("录制器 · 录制 1"), "{out}");
        assert!(out.contains("ID/FR/ETH"), "{out}");
        assert!(out.contains("已写入:"), "{out}");
        assert!(out.contains("槽位"), "{out}");
        assert!(out.contains("断开连接"), "{out}");
        native.execute_measure_action(super::measurement::MeasureAction::RecorderAdd);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("录制 2"), "{out}");
        assert!(out.contains("录制器 · 录制 2"), "{out}");

        native.execute_measure_action(super::measurement::MeasureAction::PageSelect(
            super::measurement::PageItem::Filter(match &native.ui.modal {
                Some(super::app::Modal::Measurement(state)) => state.filters[0].id.clone(),
                _ => unreachable!(),
            }),
        ));
        native.execute_measure_action(super::measurement::MeasureAction::FilterAddChild);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("过滤器 2"), "{out}");
        assert!(out.contains("过滤器 1 / 过滤器 2"), "{out}");
        assert!(out.contains("├─") || out.contains("└─"), "{out}");
        let pref = native
            .ui
            .dock
            .first_visible_slot()
            .and_then(|id| native.ui.dock.slot(id))
            .and_then(|slot| slot.panel)
            .expect("slot panel");
        let key = super::app::PanelKey {
            kind: pref.kind,
            id: pref.id,
        };
        native.execute_measure_action(super::measurement::MeasureAction::PanelToggleDisconnect(
            key,
        ));
        let buffer = render(&mut native, 112, 32);
        let out = text(&buffer, 112, 32);
        assert!(out.contains("重新连接"), "{out}");
        assert!(out.contains("已断开"), "{out}");
    }

    #[test]
    fn pages_drag_shows_target_feedback_and_reattaches_module_under_filter() {
        use super::app::{Modal, PanelKey};
        use super::measurement::{MeasureAction, MeasurementModal, PageItem, page_item_key};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        native.execute_measure_action(MeasureAction::FilterAdd);
        let filter_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.filters[0].id.clone(),
            _ => unreachable!(),
        };
        let panel_ref = super::app::first_ref(&native.session, PanelKind::Messages);
        let key = PanelKey {
            kind: panel_ref.kind,
            id: panel_ref.id,
        };

        let row_rect = |native: &NativeApp, item: &PageItem| -> canvat::Rect {
            let Some(Modal::Measurement(state)) = &native.ui.modal else {
                panic!("measurement modal");
            };
            let layout = *state.tree.last_layout();
            let index = state
                .tree
                .row_index(page_item_key(item))
                .unwrap_or_else(|| panic!("row index for {item:?}"));
            state
                .tree
                .row_rect(&layout, index)
                .unwrap_or_else(|| panic!("visible row for {item:?}"))
        };
        let far_right_x = |native: &NativeApp| -> u16 {
            let Some(Modal::Measurement(state)) = &native.ui.modal else {
                panic!("measurement modal");
            };
            let layout = *state.tree.last_layout();
            layout.body.right().saturating_sub(1).max(layout.area.x)
        };
        let mouse = |x: u16, y: u16, kind| canvat::MouseEvent {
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
        let _ = render(&mut native, 140, 40);
        let panel_rect = row_rect(&native, &PageItem::Panel(key));
        let filter_rect = row_rect(&native, &PageItem::Filter(filter_id.clone()));
        // Whole-row hit testing: even the far right of the tree pane targets
        // the row, not only the label/checkbox cells.
        let source_x = far_right_x(&native);
        native.handle_measurement_mouse(mouse(
            source_x,
            panel_rect.y,
            canvat::MouseKind::Down(canvat::MouseButton::Left),
        ));
        native.handle_measurement_mouse(mouse(
            source_x,
            filter_rect.y,
            canvat::MouseKind::Drag(canvat::MouseButton::Left),
        ));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("拖动"), "{out}");
        assert!(
            out.contains("分配给"),
            "drag banner names the target: {out}"
        );
        let target_line = out
            .lines()
            .find(|line| line.contains("过滤器 1") && line.contains("分配"))
            .unwrap_or_else(|| panic!("hovered filter row shows drop badge: {out}"));
        assert!(target_line.contains("过滤器 1"), "{out}");
        native.handle_measurement_mouse(mouse(
            source_x,
            filter_rect.y,
            canvat::MouseKind::Up(canvat::MouseButton::Left),
        ));
        assert_eq!(
            native.ui.window_filters.get(&key).map(String::as_str),
            Some(filter_id.as_str())
        );
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(
            out.contains("└─") || out.contains("├─"),
            "assigned panel moves under the filter branch: {out}"
        );
        // Nesting a filter under its own descendant is outlined as blocked
        // with the reason in the banner and no assignment changes on release.
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Filter(
            filter_id.clone(),
        )));
        native.execute_measure_action(MeasureAction::FilterAddChild);
        let child_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.filters[1].id.clone(),
            _ => unreachable!(),
        };
        let _ = render(&mut native, 140, 40);
        let parent_rect = row_rect(&native, &PageItem::Filter(filter_id.clone()));
        let child_rect = row_rect(&native, &PageItem::Filter(child_id));
        let source_x = far_right_x(&native);
        native.handle_measurement_mouse(mouse(
            source_x,
            parent_rect.y,
            canvat::MouseKind::Down(canvat::MouseButton::Left),
        ));
        native.handle_measurement_mouse(mouse(
            source_x,
            child_rect.y,
            canvat::MouseKind::Drag(canvat::MouseButton::Left),
        ));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(
            out.contains("不能嵌套到自身分支内"),
            "blocked drag explains why: {out}"
        );
        assert!(
            out.lines()
                .any(|line| line.contains("过滤器 2") && line.contains("禁止")),
            "blocked target shows its badge: {out}"
        );
        native.handle_measurement_mouse(mouse(
            source_x,
            child_rect.y,
            canvat::MouseKind::Up(canvat::MouseButton::Left),
        ));
        assert!(matches!(
            &native.ui.modal,
            Some(Modal::Measurement(state)) if state.error.contains("自身分支")
        ));

        // Dropping an assigned module on the source detaches it to a direct row.
        let _ = render(&mut native, 140, 40);
        let panel_rect = row_rect(&native, &PageItem::Panel(key));
        let root_rect = row_rect(&native, &PageItem::Root);
        let source_x = far_right_x(&native);
        native.handle_measurement_mouse(mouse(
            source_x,
            panel_rect.y,
            canvat::MouseKind::Down(canvat::MouseButton::Left),
        ));
        native.handle_measurement_mouse(mouse(
            source_x,
            root_rect.y,
            canvat::MouseKind::Drag(canvat::MouseButton::Left),
        ));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("设为直属"), "{out}");
        native.handle_measurement_mouse(mouse(
            source_x,
            root_rect.y,
            canvat::MouseKind::Up(canvat::MouseButton::Left),
        ));
        assert!(!native.ui.window_filters.contains_key(&key));
    }

    #[test]
    fn observation_plan_surfaces_filter_issues_in_setup_and_write_ring() {
        use super::app::Modal;
        use super::measurement::{MeasureAction, MeasureInput, MeasurementModal};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        native.execute_measure_action(MeasureAction::FilterAdd);
        let filter_id = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.filters[0].id.clone(),
            _ => unreachable!(),
        };
        native.execute_measure_action(MeasureAction::StartInput(MeasureInput::FilterText(
            filter_id,
        )));
        if let Some(Modal::Measurement(state)) = native.ui.modal.as_mut() {
            state
                .input
                .as_mut()
                .expect("input")
                .1
                .set_text("bad-token, 100");
        }
        assert!(native.commit_measure_input());
        assert!(native.ui.observation_plan.errors() >= 1);
        assert!(native.ui.observation_plan.warnings() >= 1);
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("计划:"), "{out}");
        assert!(out.contains("无效过滤器 token"), "{out}");

        native.execute_measure_action(MeasureAction::PageSelect(
            super::measurement::PageItem::Root,
        ));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("计划:"), "{out}");
        assert!(out.contains("错误"), "{out}");
        assert!(out.contains("警告"), "{out}");

        let (errors, warnings) = native.prepare_observation_plan();
        assert!(errors >= 1 && warnings >= 1);
        let written: String = crate::native::model::write_rows(&native.session)
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(written.contains("观测:"), "{written}");
        assert!(written.contains("无效过滤器 token"), "{written}");
    }

    #[test]
    fn pages_tree_auto_scrolls_while_dragging_at_the_pane_edge() {
        use super::app::Modal;
        use super::measurement::{MeasureAction, MeasurementModal, PageItem};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(Modal::Measurement(Box::new(MeasurementModal::new(
            &native.ui,
        ))));
        for _ in 0..30 {
            native.execute_measure_action(MeasureAction::FilterAdd);
        }
        native.execute_measure_action(MeasureAction::PageSelect(PageItem::Root));
        let _ = render(&mut native, 112, 32);
        let (source_y, bottom_y, x) = match &native.ui.modal {
            Some(Modal::Measurement(state)) => {
                let layout = *state.tree.last_layout();
                let source = state
                    .tree
                    .rows()
                    .iter()
                    .position(|row| row.depth == 1)
                    .and_then(|index| state.tree.row_rect(&layout, index))
                    .expect("first child row");
                (
                    source.y,
                    layout.body.bottom().saturating_sub(1),
                    layout.body.x + 2,
                )
            }
            _ => unreachable!(),
        };
        let mouse = |y: u16, kind| canvat::MouseEvent {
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
        native.handle_measurement_mouse(mouse(
            source_y,
            canvat::MouseKind::Down(canvat::MouseButton::Left),
        ));
        native.handle_measurement_mouse(mouse(
            bottom_y,
            canvat::MouseKind::Drag(canvat::MouseButton::Left),
        ));
        let offset_after_drag = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.tree.scroll_offset(),
            _ => unreachable!(),
        };
        assert!(
            offset_after_drag >= 1,
            "dragging to the bottom edge scrolls the tree"
        );
        native.ui.ticks = 10;
        native.measurement_drag_scroll_tick();
        let offset_after_tick = match &native.ui.modal {
            Some(Modal::Measurement(state)) => state.tree.scroll_offset(),
            _ => unreachable!(),
        };
        assert!(
            offset_after_tick > offset_after_drag,
            "holding at the edge keeps auto-scrolling on ticks"
        );
    }

    #[test]
    fn unsaved_modal_renders_canvat_confirm_dialog() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Unsaved {
            pending: super::app::PendingAction::Close,
            dialog: canvat::ConfirmDialog::new(
                "未保存的更改",
                "demo.rxproj 有未保存的更改。请先保存、放弃更改或取消操作。",
            )
            .buttons(["保存", "放弃", "取消"])
            .danger(1),
        });
        let buffer = render(&mut native, 112, 32);
        let out = text(&buffer, 112, 32);
        assert!(out.contains("未保存的更改"), "{out}");
        assert!(out.contains("保存"), "{out}");
        assert!(out.contains("放弃"), "{out}");
        assert!(out.contains("取消"), "{out}");
    }

    #[test]
    fn replay_setup_modal_renders_sources_recordings_and_channel_map() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_replay_setup_modal();
        for (w, h) in [(140u16, 40u16), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(out.contains("回放设置"), "{out}");
            assert!(out.contains("添加文件"), "{out}");
            assert!(out.contains("添加文件夹"), "{out}");
            assert!(out.contains("播放队列"), "{out}");
            assert!(out.contains("录制文件"), "{out}");
            assert!(out.contains("来源"), "{out}");
            assert!(out.contains("分析"), "{out}");
            assert!(out.contains("回放时运行发生器"), "{out}");
            assert!(out.contains("通道映射"), "{out}");
            assert!(!out.contains("Selected"), "{out}");
        }
        native.session.replay_scan = (0..40)
            .map(|index| crate::app::ReplaySourceFile {
                path: format!("C:/logs/recording_{index:02}.asc"),
                name: format!("recording_{index:02}.asc"),
                source: 1,
                size: 1024,
                modified_ms: 0,
            })
            .collect();
        let _buffer = render(&mut native, 112, 32);
        assert!(
            matches!(
                &native.ui.modal,
                Some(super::app::Modal::ReplaySetup(state)) if state.recordings_scroll.can_scroll()
            ),
            "long recording lists get a scroll viewport"
        );
        native.session.replay_scan.clear();
        let mut snap = (*native.session.snap).clone();
        snap.replay_analyzing = true;
        snap.replay_progress = Some(0.42);
        snap.measuring = true;
        native.session.snap = std::sync::Arc::new(snap);
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("分析中… 42%"), "{out}");
        assert!(
            !buffer.vectors().is_empty(),
            "Analyze progress uses the BarStyle vector bar"
        );
    }

    #[test]
    fn replay_bar_renders_controls_and_vector_timeline() {
        let dir = std::env::temp_dir().join(format!("roxy_replay_bar_ui_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("bar.asc");
        std::fs::write(
            &file,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n1.000000 1 101 Rx d 2 CC DD\n",
        )
        .expect("temp asc");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_recording_path(&file, false);
        native.session.send(crate::bus::BusCommand::AnalyzeReplay {
            path: native.session.log_path.clone(),
        });
        assert!(
            native.session.snap.replay_analysis.is_some(),
            "the small loss is analyzed inline"
        );
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("队列为空"), "{out}");
        assert!(
            !native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                super::app::Hit::ToolbarMenu(super::app::ToolbarMenu::ReplayPlayFor, _)
            )),
            "Play controls are disabled while the playback queue is empty"
        );
        native
            .session
            .add_to_replay_queue(file.to_string_lossy().into_owned())
            .expect("queue recording");
        for (w, h) in [(140u16, 40u16), (112, 32)] {
            let buffer = render(&mut native, w, h);
            let out = text(&buffer, w, h);
            assert!(out.contains("回放"), "{out}");
            assert!(out.contains("1x"), "{out}");
            assert!(out.contains("▶ 1 s"), "{out}");
            assert!(!out.contains("Play 1 s"), "{out}");
            assert!(out.contains("▶ 播放到…"), "{out}");
            assert!(!out.contains("Play to…"), "{out}");
            assert!(
                !out.contains("回放设置"),
                "Replay setup lives in the Setup menu, not the replay bar: {out}"
            );
            assert!(
                !out.contains("Speed:"),
                "replay speed shows only the rate and arrow: {out}"
            );
            assert!(
                native.ui.hits.iter().any(|(_, hit)| matches!(
                    hit,
                    super::app::Hit::ToolbarMenu(super::app::ToolbarMenu::ReplayPlayFor, _)
                )),
                "the split Play arrow opens the duration menu"
            );
            assert!(
                !buffer.vectors().is_empty(),
                "the Replay timeline uses BarStyle segments at {w}x{h}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_bar_slots_stay_fixed_across_queue_time_and_marker_states() {
        use canvat::Rect;
        use std::sync::Arc;
        #[derive(Debug)]
        struct BarRects {
            track: Rect,
            speed: Rect,
            play_split: Option<Rect>,
            play_for: Option<Rect>,
            play_to: Option<Rect>,
            line: String,
        }

        impl BarRects {
            fn same_controls(&self, other: &Self) -> bool {
                self.track == other.track
                    && self.speed == other.speed
                    && self.play_split == other.play_split
                    && self.play_for == other.play_for
                    && self.play_to == other.play_to
            }
        }

        let dir =
            std::env::temp_dir().join(format!("roxy_replay_bar_stable_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("stable.asc");
        std::fs::write(
            &file,
            "base hex  timestamps absolute\n0.000000 1 100 Rx d 2 AA BB\n1.000000 1 101 Rx d 2 CC DD\n",
        )
        .expect("temp asc");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_recording_path(&file, false);
        native.session.send(crate::bus::BusCommand::AnalyzeReplay {
            path: native.session.log_path.clone(),
        });
        native
            .session
            .add_to_replay_queue(file.to_string_lossy().into_owned())
            .expect("queue recording");

        let snapshot = |native: &mut NativeApp, w: u16, h: u16| -> (String, BarRects) {
            let mut buffer = Buffer::new(w, h);
            {
                let mut view = buffer.view();
                super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let out = text(&buffer, w, h);
            let mut rects = BarRects {
                track: native
                    .ui
                    .replay_track
                    .expect("replay timeline track is visible")
                    .0,
                speed: Rect::new(0, 0, 0, 0),
                play_split: None,
                play_for: None,
                play_to: None,
                line: out.lines().nth(2).unwrap_or("").to_string(),
            };
            for (rect, hit) in &native.ui.hits {
                match hit {
                    super::app::Hit::ToolbarMenu(super::app::ToolbarMenu::ReplaySpeed, _) => {
                        rects.speed = *rect
                    }
                    super::app::Hit::ToolbarMenu(super::app::ToolbarMenu::ReplayPlayFor, _) => {
                        rects.play_split = Some(*rect)
                    }
                    super::app::Hit::ReplayBar(super::replay::ReplayBarAction::PlayFor) => {
                        rects.play_for = Some(*rect)
                    }
                    super::app::Hit::ReplayBar(super::replay::ReplayBarAction::OpenPlayTo) => {
                        rects.play_to = Some(*rect)
                    }
                    _ => {}
                }
            }
            (out, rects)
        };

        for (w, h) in [(140u16, 40u16), (112u16, 32u16)] {
            native.session.replay_queue.clear();
            native
                .session
                .add_to_replay_queue(file.to_string_lossy().into_owned())
                .expect("queue recording");
            native.session.replay_queue_running = false;
            native.session.replay_queue_pos = 0;
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.replay = None;
                snap.markers.clear();
            }
            let (base_out, base) = snapshot(&mut native, w, h);
            assert!(base_out.contains("队列 -/1"), "{base_out}");
            assert!(base.speed.w > 0, "speed hit exists");
            assert!(base.play_split.is_some(), "split play hit exists");
            assert!(base.line.contains("▶ 1 s"), "{}", base.line);
            assert!(base.line.contains("▶ 播放到…"), "{}", base.line);
            let play_col = canvat::text_width(
                &base.line[..base.line.find("▶ 1 s").expect("play label column")],
            ) as usize;
            let to_col = canvat::text_width(
                &base.line[..base.line.find("▶ 播放到…").expect("play-to label column")],
            ) as usize;

            // Queue running, early progress.
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.replay = Some((0, 2_000_000));
                snap.markers.clear();
                native.session.replay_queue_running = true;
                native.session.replay_queue_pos = 0;
            }
            let (out, state) = snapshot(&mut native, w, h);
            assert!(out.contains("队列 1/1"), "{out}");
            assert!(
                state.same_controls(&base),
                "early queue playback keeps every rect at {w}x{h}: {state:?} vs {base:?}"
            );

            // Longer durations exercise different digit widths while queued.
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.replay = Some((1_234_567, 60_000_000));
            }
            let (out, state) = snapshot(&mut native, w, h);
            assert!(out.contains("01.235 s / 60.000 s"), "{out}");
            assert!(
                state.same_controls(&base),
                "time digits do not move the track at {w}x{h}: {state:?} vs {base:?}"
            );

            // Queue finished: the badge disappears but its slot stays reserved.
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.replay = Some((60_000_000, 60_000_000));
                native.session.replay_queue_running = false;
            }
            let (out, state) = snapshot(&mut native, w, h);
            assert!(!out.contains("队列 1/1"), "{out}");
            assert!(out.contains("队列 -/1"), "{out}");
            assert!(
                state.same_controls(&base),
                "queue end keeps every rect at {w}x{h}: {state:?} vs {base:?}"
            );

            // Markers only add track segments; removing the trigger nav buttons
            // leaves no extra row controls to shift the layout.
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.markers = vec![10_000_000];
            }
            let (markers_out, markers) = snapshot(&mut native, w, h);
            assert!(
                markers.same_controls(&base),
                "{w}x{h}: {markers:?} vs {base:?}"
            );
            assert!(!markers_out.contains('◀'), "{markers_out}");

            // Empty queue disables Play / Play to and shows `queue empty` in its
            // fixed slot, still without moving the track or label columns.
            {
                let snap = Arc::make_mut(&mut native.session.snap);
                snap.replay = None;
                snap.markers.clear();
                native.session.replay_queue.clear();
            }
            let (out, empty) = snapshot(&mut native, w, h);
            assert!(out.contains("队列为空"), "{out}");
            assert_eq!(empty.track, base.track, "track width stable at {w}x{h}");
            assert_eq!(empty.speed, base.speed);
            assert!(empty.play_for.is_none() && empty.play_to.is_none());
            let empty_play = canvat::text_width(
                &empty.line[..empty.line.find("▶ 1 s").expect("play label column")],
            ) as usize;
            let empty_to = canvat::text_width(
                &empty.line[..empty.line.find("▶ 播放到…").expect("play-to label column")],
            ) as usize;
            assert_eq!(empty_play, play_col, "{}", empty.line);
            assert_eq!(empty_to, to_col, "{}", empty.line);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn graphic_panel_renders_smart_axis_cursors_and_status() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        native.session.graphics[0].stacked = true;
        let window_id = native.session.graphics[0].id;
        let view = super::app::ChartView {
            cursors: vec![
                super::chart::ChartCursor {
                    id: 1,
                    t_us: 500_000,
                },
                super::chart::ChartCursor {
                    id: 2,
                    t_us: 5_000_000,
                },
            ],
            next_cursor: 3,
            active_cursor: Some(2),
            ..Default::default()
        };
        native.ui.chart_views.insert(window_id, view);
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        let search_line = out
            .lines()
            .find(|line| line.contains("过滤器") && line.contains("实时"))
            .unwrap_or_else(|| panic!("实时/时间间隔位于过滤器右侧: {out}"));
        assert!(search_line.contains("10 s"), "{search_line}");
        assert!(
            !out.contains("Drag to pan"),
            "the separate Graphic hint/status row is removed: {out}"
        );
        assert!(out.contains("A 0.500s"), "{out}");
        assert!(out.contains("B 5.000s"), "{out}");
        assert!(out.contains("0.0s"), "{out}");
        assert!(out.contains("10.0s"), "{out}");
        assert!(out.contains("堆叠"), "{out}");
        assert!(out.contains("适配"), "{out}");
    }

    #[test]
    fn graphic_live_window_grows_right_then_scrolls_without_going_before_zero() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.session.start_virtual();
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        native.session.graphics[0].time_window_s = 10.0;
        let graphic_key = super::app::PanelKey {
            kind: PanelKind::Graphic,
            id: native.session.graphics[0].id,
        };
        let bounds_after = |native: &mut NativeApp| -> (u64, u64) {
            let _ = render(native, 140, 40);
            let chart = *native
                .ui
                .chart_areas
                .get(&graphic_key)
                .expect("graphic chart rendered");
            (chart.from_us, chart.to_us)
        };
        // Early in a live run the window stays 0..10 s so the curve grows
        // from the left with empty future space after it.
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        assert_eq!(bounds_after(&mut native), (0, 10_000_000));
        // Once the playhead passes the window, the right edge follows it and
        // the left edge scrolls left-to-right.
        for step in 21..=125u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        assert_eq!(bounds_after(&mut native), (2_500_000, 12_500_000));
        // A short total replay does not shrink the window or force-fit the
        // curve across the full width: the axis still spans the preset.
        native.session.graphics[0].time_window_s = 30.0;
        native
            .ui
            .chart_views
            .entry(graphic_key.id)
            .or_default()
            .end_s = Some(3.0);
        assert_eq!(bounds_after(&mut native), (0, 30_000_000));
    }

    #[test]
    fn graphic_replay_live_window_does_not_decode_past_the_playhead() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_replay_playhead_{}.asc",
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
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].time_window_s = 10.0;
        let window_id = native.session.graphics[0].id;
        native.open_recording_path(&path, false);
        // Simulate a live replay paused at 2 s with the 10 s window open and
        // an uncovered recent ring, forcing the log-backed fallback.
        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.mode = crate::app::Mode::Replay;
        snap.run_mode = crate::app::Mode::Replay;
        snap.measuring = true;
        snap.replay = Some((2_000_000, 5_000_000));
        for sub in &mut snap.subs {
            sub.recent_complete = false;
        }
        let graphic_key = super::app::PanelKey {
            kind: PanelKind::Graphic,
            id: window_id,
        };
        let mut status = super::exact::ExactPanelStatus::Loading;
        for _ in 0..300 {
            let _ = render(&mut native, 140, 40);
            status = native.ui.exact.panel_status(window_id);
            if status == super::exact::ExactPanelStatus::Exact {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            status,
            super::exact::ExactPanelStatus::Exact,
            "exact replay window resolved"
        );
        let chart = *native
            .ui
            .chart_areas
            .get(&graphic_key)
            .expect("graphic chart rendered");
        assert_eq!(
            (chart.from_us, chart.to_us),
            (0, 10_000_000),
            "short replay keeps the full 10 s axis and leaves the future blank"
        );
        let ready = native
            .ui
            .exact
            .last_ready_window(window_id)
            .expect("exact window cached");
        let mut points = 0usize;
        for series in ready.series.values() {
            for &(t_us, _) in &series.points {
                points += 1;
                assert!(
                    t_us <= 2_000_000,
                    "replay exact query must stop at the 2 s playhead, got {t_us}"
                );
            }
        }
        assert!(points > 0, "played samples still render");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn replay_live_graphic_uses_recent_rings_without_loading_flicker() {
        use crate::bus::SubView;
        use crate::observe::SampleCache;
        let path = std::env::temp_dir().join(format!(
            "roxy_can_native_replay_live_recent_{}.asc",
            std::process::id()
        ));
        std::fs::write(&path, "Date Thu Jan 01 00:00:00.000 2026\n").expect("write log");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let key = crate::observe::SigKey::Can {
            cluster: native.session.can_cluster_ids[0],
            id: 0x200,
            ext: false,
            name: "VehicleSpeed".to_string(),
        };
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Graphics(0),
            key.clone(),
            true,
        );
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        native.session.graphics[0].time_window_s = 10.0;
        let window_id = native.session.graphics[0].id;
        native.open_recording_path(&path, false);

        let make_recent = |end_us: u64| {
            let mut cache = SampleCache::default();
            let points: Vec<(u64, f64)> = (0..=end_us / 10_000)
                .map(|step| {
                    let t = step * 10_000;
                    (t, 28.0 + (t as f64 / 1_000_000.0) * 0.1)
                })
                .collect();
            cache.merge(&points, 1);
            cache
        };
        let install_recent = |native: &mut NativeApp, end_us: u64| {
            let cache = make_recent(end_us);
            let snap = std::sync::Arc::make_mut(&mut native.session.snap);
            snap.mode = crate::app::Mode::Replay;
            snap.run_mode = crate::app::Mode::Replay;
            snap.measuring = true;
            snap.replay = Some((end_us, 5_000_000));
            snap.subs = vec![SubView {
                key: key.clone(),
                latest: 28.2,
                last_raw: 0,
                unit: "km/h".to_string(),
                label: None,
                type_tag: "u16".to_string(),
                min: 28.0,
                max: 28.3,
                history: std::sync::Arc::new(cache.clone()),
                recent: std::sync::Arc::new(cache),
                recent_complete: true,
            }];
        };

        // Two consecutive live frames at different playheads must both resolve
        // exact synchronously from the full-rate rings, never queueing a
        // moving-viewport log query that cancels itself every frame.
        for end_us in [2_000_000u64, 2_100_000] {
            install_recent(&mut native, end_us);
            let _ = render(&mut native, 140, 40);
            let buffer = render(&mut native, 140, 40);
            let out = text(&buffer, 140, 40);
            assert_eq!(
                native.ui.exact.panel_status(window_id),
                super::exact::ExactPanelStatus::Exact,
                "live replay exact stays exact at {end_us} us: {out}"
            );
            assert!(out.contains("实时"), "{out}");
            assert!(!out.contains("精确"), "{out}");
            assert!(!out.contains("加载中"), "{out}");
            assert!(
                native.ui.exact.last_ready_window(window_id).is_none(),
                "live tail is served from recent rings, not an async log job"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn stacked_graphic_legend_aligns_names_with_lane_tops_in_two_rows() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let signals = &catalog.channels[0].messages[0].signals;
        assert!(signals.len() >= 2, "sample message needs two signals");
        let first = signals[0].clone();
        let second = signals[1].clone();
        for signal in [&first, &second] {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                signal.key.clone(),
                true,
            );
        }
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        native.session.graphics[0].stacked = true;
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        let area = *native
            .ui
            .chart_areas
            .values()
            .next()
            .expect("graphic chart area");
        let plot = area.plot;
        assert_eq!(
            buffer.cell(area.body.x + 1, plot.y).ch,
            '●',
            "legend colour dot sits one cell in from the panel edge"
        );
        assert_ne!(
            buffer.cell(area.body.x, plot.y).ch,
            '●',
            "legend dot moves right one cell"
        );
        let lines: Vec<&str> = out.lines().collect();
        let find_row = |name: &str| -> usize {
            lines
                .iter()
                .position(|line| line.contains(name))
                .unwrap_or_else(|| panic!("legend name {name} missing: {out}"))
        };
        let first_row = find_row(&first.name);
        assert_eq!(
            first_row as u16, plot.y,
            "first signal name shares the top row of the plot: {out}"
        );
        let second_top = plot.h.div_ceil(2);
        let second_row = find_row(&second.name);
        assert_eq!(
            second_row as u16,
            plot.y + second_top,
            "second signal name starts on its own lane top: {out}"
        );
        let first_value = lines[first_row + 1];
        assert!(
            !first_value.trim().is_empty() && !first_value.contains(&first.name),
            "value/magnitude sits on the second legend row: {first_value:?}"
        );
    }

    #[test]
    fn stacked_graphic_hidden_lanes_use_read_only_slots_after_plotted_lanes() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let mut keys = Vec::new();
        for key in catalog
            .channels
            .iter()
            .flat_map(|channel| &channel.messages)
            .flat_map(|message| &message.signals)
            .map(|signal| signal.key.clone())
        {
            if !keys.contains(&key) {
                keys.push(key);
            }
            if keys.len() == 3 {
                break;
            }
        }
        assert_eq!(keys.len(), 3, "catalog needs three distinct signals");
        for key in &keys {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                key.clone(),
                true,
            );
        }
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        native.session.graphics[0].stacked = true;
        native.session.graphics[0].signals[2].plot = false;
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        let area = *native
            .ui
            .chart_areas
            .values()
            .next()
            .expect("graphic chart area");
        let lanes = super::chart::stacked_lane_layout(area.plot.h, 3);
        let lines: Vec<&str> = out.lines().collect();
        let names: Vec<String> = native.session.graphics[0]
            .signals
            .iter()
            .map(|signal| signal.key.name().to_string())
            .collect();
        for (slot, name) in names.iter().enumerate() {
            let expected = area.plot.y + lanes.tops[slot];
            let row = lines
                .iter()
                .position(|line| line.contains(name))
                .unwrap_or_else(|| panic!("legend name {name} missing: {out}"));
            assert_eq!(
                row as u16, expected,
                "slot {slot} ({name}) aligns with its lane/read-only slot: {out}"
            );
        }
        assert_eq!(
            buffer.cell(area.body.x + 1, area.plot.y + lanes.tops[2]).ch,
            '◇',
            "hidden signal gets the read-only marker in its own slot"
        );
        assert_ne!(
            buffer.cell(area.body.x + 1, area.plot.y + 1).ch,
            '◇',
            "read-only rows are not scattered into a plotted lane's spare row"
        );
    }

    #[test]
    fn stacked_graphic_overflow_scrollbar_renders_offscreen() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let mut keys = Vec::new();
        for key in catalog
            .channels
            .iter()
            .flat_map(|channel| &channel.messages)
            .flat_map(|message| &message.signals)
            .map(|signal| signal.key.clone())
        {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        assert!(
            keys.len() >= 6,
            "sample catalog needs enough lanes to overflow"
        );
        for key in &keys {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                key.clone(),
                true,
            );
        }
        native.session.graphics[0].stacked = true;
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 120, 16);
        let area = *native
            .ui
            .chart_areas
            .values()
            .next()
            .expect("graphic chart area");
        assert!(
            area.max_lane_scroll > 0,
            "small chart height must overflow with {} lanes",
            keys.len()
        );
        let bar = canvat::Rect::new(area.body.right() - 1, area.plot.y, 1, area.plot.h);
        assert!(
            buffer.vectors().iter().any(|layer| layer.rect() == bar),
            "overflowing stacked lanes draw the vector scrollbar offscreen"
        );
    }

    #[test]
    fn overlay_graphic_legend_shows_overflow_marker_when_space_runs_out() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let mut keys = Vec::new();
        for channel in &catalog.channels {
            for message in &channel.messages {
                for signal in &message.signals {
                    if !keys.iter().any(|key| key == &signal.key) {
                        keys.push(signal.key.clone());
                    }
                }
            }
        }
        assert!(keys.len() >= 6, "sample catalog needs several signals");
        for key in &keys {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                key.clone(),
                true,
            );
        }
        native.session.graphics[0].stacked = false;
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 120, 10);
        let out = text(&buffer, 120, 10);
        let plot = native
            .ui
            .chart_areas
            .values()
            .next()
            .expect("graphic chart area")
            .plot;
        assert!(keys.len() > plot.h as usize, "test needs legend overflow");
        let hidden = keys.len() - (plot.h as usize - 1);
        assert!(
            out.contains(&format!("… 另有 {hidden} 项")),
            "overlay legend ends with an overflow marker: {out}"
        );
    }

    #[test]
    fn disabled_actions_hide_hits_and_explain_replay_record_state() {
        use super::app::{Hit, MenuAction, PanelAction, ToolbarMenu};
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let has_panel = |native: &NativeApp, action: PanelAction| {
            native.ui.hits.iter().any(|(_, hit)| {
                matches!(hit, Hit::PanelAction { action: found, .. } if *found == action)
            })
        };

        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Values,
        )));
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("暂无信号"), "{out}");
        assert!(
            !has_panel(&native, PanelAction::ValuesClear),
            "empty Values Clear button must not accept clicks"
        );
        assert!(has_panel(&native, PanelAction::ValuesAdd));

        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Messages,
        )));
        let _ = render(&mut native, 140, 40);
        assert!(!has_panel(&native, PanelAction::ClearMessages));
        assert!(!has_panel(&native, PanelAction::ExpandMessages));
        assert!(!has_panel(&native, PanelAction::CollapseMessages));

        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let _ = render(&mut native, 140, 40);
        assert!(!has_panel(&native, PanelAction::GraphicExportPng));
        assert!(!has_panel(&native, PanelAction::GraphicFit));
        assert!(has_panel(&native, PanelAction::GraphicAdd));

        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        let _ = render(&mut native, 140, 40);
        assert!(
            has_panel(&native, PanelAction::GraphicExportPng),
            "Graphic actions re-enable once the window has a signal"
        );

        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.run_mode = crate::app::Mode::Replay;
        snap.mode = crate::app::Mode::Replay;
        snap.measuring = true;
        snap.trace_paused = false;
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(!out.contains("Replay mode: recording off"), "{out}");
        assert!(out.contains("队列为空"), "{out}");
        assert!(
            !native
                .ui
                .hits
                .iter()
                .any(|(_, hit)| matches!(hit, Hit::Toolbar(MenuAction::ToggleRecord))),
            "Record does not accept clicks in Replay mode"
        );
        assert!(
            !native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                Hit::ToolbarMenu(ToolbarMenu::ReplayPlayFor, _)
                    | Hit::ReplayBar(super::replay::ReplayBarAction::PlayFor)
                    | Hit::ReplayBar(super::replay::ReplayBarAction::OpenPlayTo)
            )),
            "Play controls do not accept clicks while the playback queue is empty"
        );
    }

    #[test]
    fn dark_theme_two_desktop_sizes_and_dialog_footers_audit() {
        use canvat::Theme;
        let previous = super::theme::active_theme();
        super::theme::set_theme(super::theme::UiTheme::Dark);
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Graphics(0),
            key.clone(),
            true,
        );
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Values(0), key, true);
        native.session.start_virtual();
        for step in 1..=10u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let sizes = [(140u16, 40u16), (112, 32)];
        for (w, h) in sizes {
            for columns in 1..=3usize {
                let mut dock = super::app::DockLayout::new(&native.session);
                while dock.columns.len() < columns {
                    let last = dock.columns.len().saturating_sub(1);
                    dock.add_column_after(last);
                }
                dock.columns.truncate(columns);
                native.ui.dock = dock;
                let buffer = render(&mut native, w, h);
                let out = text(&buffer, w, h);
                assert!(
                    out.contains("工程") && out.contains("模式：仿真"),
                    "dark {w}x{h} columns={columns}: {out}"
                );
            }
        }

        let p = Theme::dark().palette;
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let buffer = render(&mut native, 140, 40);
        assert_eq!(
            buffer.cell(0, 3).style.bg,
            p.header,
            "dark Graphic title bar uses the neutral theme header surface"
        );
        assert_eq!(
            buffer.cell(0, 3).style.fg,
            p.text,
            "dark panel header menu uses regular body text at rest"
        );
        assert!(
            !buffer.cell(0, 3).style.mods.contains(canvat::Mods::BOLD),
            "dark panel header menu is not bold until hovered"
        );
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Values,
        )));
        let buffer = render(&mut native, 140, 40);
        assert_eq!(
            buffer.cell(1, 5).style.bg,
            p.header,
            "dark Values card header keeps its distinct strip"
        );
        assert_eq!(
            buffer.cell(1, 6).style.bg,
            p.panel_alt,
            "dark Values card body stays on panel_alt"
        );

        for (w, h) in sizes {
            native.ui.modal = None;
            native.open_generator_modal();
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("交互式发生器"), "{out}");
            native.ui.modal = None;
            native.open_replay_setup_modal();
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("回放设置"), "{out}");

            let modal =
                super::app::Modal::Buses(Box::new(super::app::BusModal::new(Default::default())));
            native.ui.modal = Some(modal);
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("总线"), "{out}");

            let modal = super::app::Modal::Measurement(Box::new(
                super::measurement::MeasurementModal::new(&native.ui),
            ));
            native.ui.modal = Some(modal);
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("测量设置"), "{out}");

            let modal = super::app::Modal::Variables(Box::new(
                super::variables::VariablesModal::new(super::variables::VariablesTab::Values),
            ));
            native.ui.modal = Some(modal);
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("变量"), "{out}");

            let modal = super::app::Modal::Triggers(Box::new(super::triggers::TriggersModal::new(
                &native.session,
            )));
            native.ui.modal = Some(modal);
            let out = text(&render(&mut native, w, h), w, h);
            assert!(out.contains("触发器"), "{out}");
        }
        native.ui.modal = None;
        super::theme::set_theme(previous);
    }

    #[test]
    fn filter_modal_and_maximized_graphic_analysis_render() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), key, true);
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            super::app::ChartView {
                end_s: None,
                cursors: vec![
                    super::chart::ChartCursor {
                        id: 1,
                        t_us: 500_000,
                    },
                    super::chart::ChartCursor {
                        id: 2,
                        t_us: 1_200_000,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: Default::default(),
                lane_scroll: 0,
            },
        );
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("A/B 分析"), "{out}");
        assert!(out.contains("导出 CSV"), "{out}");
        assert!(out.contains("还原"), "{out}");

        native.ui.maximized_slot = None;
        native.open_filter_modal(super::app::PanelKey {
            kind: PanelKind::Graphic,
            id: window_id,
        });
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("过滤器 — 信号"), "{out}");
        assert!(out.contains("新规则"), "{out}");
        assert!(out.contains("已保存过滤器"), "{out}");
    }

    #[test]
    fn maximized_graphic_analysis_uses_two_columns_and_marks_read_signals() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        let catalog = super::model::build_catalog(&native.session);
        let mut keys = Vec::new();
        let mut names = Vec::new();
        for signal in catalog
            .channels
            .iter()
            .flat_map(|channel| &channel.messages)
            .flat_map(|message| &message.signals)
        {
            if !keys.contains(&signal.key) {
                keys.push(signal.key.clone());
                names.push(signal.name.clone());
            }
            if keys.len() == 4 {
                break;
            }
        }
        assert_eq!(keys.len(), 4, "catalog needs four distinct signals");
        for key in &keys {
            native.session.set_win_signal(
                crate::workspace::PopupTarget::Graphics(0),
                key.clone(),
                true,
            );
        }
        native.session.graphics[0].signals[3].plot = false;
        native.session.start_virtual();
        for step in 1..=20u64 {
            let now = step * 100_000;
            native.session.advance_clock(now);
            native.session.tick(now);
        }
        let window_id = native.session.graphics[0].id;
        native.ui.chart_views.insert(
            window_id,
            super::app::ChartView {
                end_s: None,
                cursors: vec![
                    super::chart::ChartCursor {
                        id: 1,
                        t_us: 500_000,
                    },
                    super::chart::ChartCursor {
                        id: 2,
                        t_us: 1_200_000,
                    },
                ],
                next_cursor: 3,
                active_cursor: Some(2),
                y_locks: Default::default(),
                lane_scroll: 0,
            },
        );
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        let lines: Vec<&str> = out.lines().collect();
        let title_row = lines
            .iter()
            .position(|line| line.contains("A/B 分析"))
            .unwrap_or_else(|| panic!("A/B analysis title missing: {out}"));
        let analysis = &lines[title_row..];
        assert!(
            analysis
                .iter()
                .any(|line| line.contains(&names[0]) && line.contains(&names[1])),
            "first two signals share one analysis row as two columns: {out}"
        );
        assert!(
            analysis.iter().any(|line| line.contains(&names[2])
                && line.contains(&names[3])
                && line.contains("[只读]")),
            "second row holds the other two signals and tags Read mode: {out}"
        );
        assert!(out.contains('◇'), "legend uses the Read marker: {out}");
    }

    #[test]
    fn top_menu_registers_window_drag_area_after_menu_titles() {
        let mut native = NativeApp::new();
        let buffer = render(&mut native, 140, 40);
        let drags = buffer.window_drag_rects();
        assert_eq!(drags.len(), 1, "{drags:?}");
        let drag = drags[0];
        assert_eq!((drag.y, drag.h), (0, 1));
        let bar = native.ui.menu_bar_rect;
        for index in 0..native.ui.menu_bar.len() {
            let title = native
                .ui
                .menu_bar
                .item_rect(bar, index)
                .expect("menu title rect");
            assert!(
                title.intersect(drag).is_empty(),
                "drag area must not cover menu title {index}: {title:?} vs {drag:?}"
            );
        }
        assert_eq!(
            drag.right(),
            140,
            "offscreen rendering has no controls overlay, so the drag strip reaches the right edge"
        );
    }

    #[test]
    fn toggling_button_labels_keeps_layout_stable() {
        use super::app::{Hit, MenuAction, PanelAction, ToolbarMenu};
        use canvat::Rect;

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let catalog = super::model::build_catalog(&native.session);
        let signal_key = catalog.channels[0].messages[0].signals[0].key.clone();
        native
            .session
            .set_win_signal(crate::workspace::PopupTarget::Graphics(0), signal_key, true);

        let find = |native: &NativeApp, pred: &dyn Fn(&Hit) -> bool| -> Rect {
            native
                .ui
                .hits
                .iter()
                .find_map(|(rect, hit)| pred(hit).then_some(*rect))
                .expect("expected hit rect")
        };
        let header_rects = |native: &mut NativeApp| -> [Rect; 3] {
            let _ = render(native, 140, 40);
            let panel_hit = |action: PanelAction| {
                find(
                    native,
                    &|hit| matches!(hit, Hit::PanelAction { action: found, .. } if *found == action),
                )
            };
            [
                panel_hit(PanelAction::GraphicToggleMax),
                panel_hit(PanelAction::GraphicToggleLive),
                panel_hit(PanelAction::GraphicStackMenu),
            ]
        };
        native.ui.maximized_slot = native.ui.dock.first_visible_slot();
        let before = header_rects(&mut native);
        native.session.graphics[0].stacked = true;
        native.session.graphics[0].time_window_s = 3600.0;
        let id = native.session.graphics[0].id;
        native.ui.chart_views.entry(id).or_default().end_s = Some(1.0);
        let after = header_rects(&mut native);
        assert_eq!(
            before, after,
            "toggling panel header labels must not move sibling buttons"
        );

        let toolbar_rects = |native: &mut NativeApp| -> (Rect, Rect, Rect) {
            let _ = render(native, 140, 40);
            let mode = find(native, &|hit| {
                matches!(hit, Hit::ToolbarMenu(ToolbarMenu::RunMode, _))
            });
            let play = find(native, &|hit| {
                matches!(
                    hit,
                    Hit::Toolbar(MenuAction::Start | MenuAction::SetPaused(_))
                )
            });
            let stop = find(native, &|hit| matches!(hit, Hit::Toolbar(MenuAction::Stop)));
            (mode, play, stop)
        };
        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.measuring = true;
        let before = toolbar_rects(&mut native);
        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.trace_paused = true;
        snap.recording = true;
        snap.run_mode = crate::app::Mode::Replay;
        let after = toolbar_rects(&mut native);
        assert_eq!(
            before, after,
            "toolbar label and color changes must not resize buttons"
        );
    }

    #[test]
    fn toolbar_merges_start_pause_resume_and_keeps_separate_stop() {
        use super::app::{Hit, MenuAction, PanelKind};

        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.dock = super::app::DockLayout::single(Some(super::app::first_ref(
            &native.session,
            PanelKind::Graphic,
        )));
        let has = |native: &NativeApp, pred: &dyn Fn(&MenuAction) -> bool| -> bool {
            native
                .ui
                .hits
                .iter()
                .any(|(_, hit)| matches!(hit, Hit::Toolbar(action) if pred(action)))
        };
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("● 录制"), "Record always shows REC: {out}");
        assert!(!out.contains("● Record"), "{out}");
        assert!(has(&native, &|action| matches!(action, MenuAction::Start)));
        assert!(
            !has(&native, &|action| matches!(action, MenuAction::Stop)),
            "Stop is disabled while simulation/replay is stopped"
        );
        assert!(
            out.lines()
                .find(|line| line.contains("模式：仿真"))
                .is_some_and(|line| line.contains('■')),
            "disabled Stop keeps its symbol: {out}"
        );
        assert!(!has(&native, &|action| matches!(
            action,
            MenuAction::SetPaused(_)
        )));

        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.measuring = true;
        snap.trace_paused = false;
        let buffer = render(&mut native, 140, 40);
        let toolbar = text(&buffer, 140, 40);
        let toolbar = toolbar
            .lines()
            .find(|line| line.contains("模式：仿真"))
            .expect("toolbar row");
        assert!(
            toolbar.contains("● 录制"),
            "Record always shows REC: {toolbar}"
        );
        assert!(!toolbar.contains("● Record"), "{toolbar}");
        assert!(
            has(&native, &|action| matches!(
                action,
                MenuAction::SetPaused(true)
            )),
            "running state shows Pause"
        );
        assert!(!has(&native, &|action| matches!(action, MenuAction::Start)));
        assert!(has(&native, &|action| matches!(action, MenuAction::Stop)));

        let snap = std::sync::Arc::make_mut(&mut native.session.snap);
        snap.measuring = true;
        snap.trace_paused = true;
        let _ = render(&mut native, 140, 40);
        assert!(
            has(&native, &|action| matches!(
                action,
                MenuAction::SetPaused(false)
            )),
            "paused state shows Resume"
        );
        assert!(!has(&native, &|action| matches!(action, MenuAction::Start)));
        assert!(has(&native, &|action| matches!(action, MenuAction::Stop)));
    }

    #[test]
    fn panel_shell_renders_canvas_widgets_and_inspector() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = super::panel::ShellMode::Panel;
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        let toolbar = out
            .lines()
            .find(|line| line.contains("模式：仿真"))
            .expect("Panel page keeps the playback toolbar row");
        assert!(
            toolbar.contains('▶') && toolbar.contains('■'),
            "Panel page toolbar keeps symbol playback controls: {toolbar}"
        );
        assert!(out.contains("总览"), "{out}");
        assert!(out.contains("新页面"), "{out}");
        assert!(out.contains("编辑"), "{out}");
        assert!(!out.contains("Panel  ·"), "{out}");
        assert!(
            !out.contains("[OPERATE]") && !out.contains("[EDIT]"),
            "{out}"
        );
        assert!(!out.contains("Prev") && !out.contains("Next"), "{out}");
        assert!(!out.contains("Standard"), "{out}");
        assert!(out.contains("空面板页"), "{out}");
        native.execute_panel_action(super::panel::PanelShellAction::EditToggle);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("新控件 ▾"), "{out}");
        assert!(out.contains("撤销") && out.contains("重做"), "{out}");
        assert!(
            !native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                super::app::Hit::Panel(
                    super::panel::PanelShellAction::CopyWidget
                        | super::panel::PanelShellAction::PasteWidget
                        | super::panel::PanelShellAction::PageDuplicate
                        | super::panel::PanelShellAction::RenamePage
                        | super::panel::PanelShellAction::PageDelete
                )
            )),
            "page and copy/paste actions live in context menus, not the toolbar"
        );
        native.execute_panel_action(super::panel::PanelShellAction::OpenAddMenu);
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("按钮"), "{out}");
        assert!(out.contains("设定值"), "{out}");
        native.execute_panel_action(super::panel::PanelShellAction::AddWidgetKind(
            "button".into(),
        ));
        native.execute_panel_action(super::panel::PanelShellAction::AddWidgetKind(
            "value".into(),
        ));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("检查器"), "{out}");
        assert!(out.contains("标签"), "{out}");
        assert!(out.contains("数值"), "{out}");
        assert!(out.contains("操作"), "{out}");
        assert!(out.contains("总览"), "{out}");
        native.execute_panel_action(super::panel::PanelShellAction::EditToggle);
        let buffer = render(&mut native, 140, 40);
        let out = text(&buffer, 140, 40);
        assert!(out.contains("画布 80×24 字符格"), "{out}");
        assert!(out.contains("按钮"), "{out}");
    }
}
