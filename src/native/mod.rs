//! Native canvat window for the roxy-can Standard workspace.
//!
//! The main observation panels (Trace / Messages / Rate / Graphic / Values /
//! State / Statistics / Bus load / Spec / SOME/IP / Write), the Buses window,
//! the Interactive Generator, and the primary transport/project actions live
//! here. The browser host remains available through `--web` until the
//! remaining tool dialogues (Triggers, Variables, Scripts, Panel pages) are
//! migrated.

mod app;
mod draw;
mod model;
mod theme;

use std::path::PathBuf;
use std::time::Duration;

const TITLE: &str = "roxy-can — Native Standard workspace";

fn window_state_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA")) {
        return PathBuf::from(dir).join("roxy-can").join("window.state");
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("roxy-can.window-state")
}

/// Run the native window on the main thread.
pub fn run(args: &[String]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let native = app::NativeApp::with_args(args)?;
        let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("roxy-can.ico");
        let config = canvat::WindowConfig::new(TITLE, app::DEFAULT_W, app::DEFAULT_H)
            .min_size(96, 26)
            .icon_path(icon)
            .state_path(window_state_path())
            .tick_rate(Duration::from_millis(50));
        canvat::run_window_with(native, config)
            .map_err(|error| format!("Native window stopped: {error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err("The native canvat window is currently built on Windows.".into())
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
            assert!(out.contains("roxy-can"), "{out}");
            assert!(out.contains("Project"), "{out}");
            assert!(out.contains("Messages"), "{out}");
            assert!(out.contains("Rate"), "{out}");
            assert!(out.contains("Messages stats"), "{out}");
        }
    }

    #[test]
    fn every_panel_kind_renders_without_panicking() {
        let mut native = NativeApp::new();
        for kind in PanelKind::ALL {
            native.ui.layout = super::app::LayoutId::Focus;
            native.ui.slots[0][0] = super::app::first_ref(&native.session, kind);
            let buffer = render(&mut native, 120, 34);
            let out = text(&buffer, 120, 34);
            assert!(
                out.contains(kind.label()),
                "panel {} header missing",
                kind.label()
            );
        }
    }

    #[test]
    fn picker_overlay_and_help_render() {
        let mut native = NativeApp::new();
        native.open_picker(super::app::PickTarget::Values(0));
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("Add signal to Values"), "{out}");
        native.ui.picker = None;
        native.ui.modal = Some(super::app::Modal::Help);
        let buffer = render(&mut native, 120, 34);
        let out = text(&buffer, 120, 34);
        assert!(out.contains("Shortcuts"), "{out}");
    }

    #[test]
    fn sample_project_live_data_renders_main_panels() {
        let dir = std::env::temp_dir().join(format!("roxy_can_native_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::web::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.open_project_path(&project);
        assert!(!native.session.is_dirty(), "opening stays clean");

        let catalog = super::model::build_catalog(&native.session);
        let first = &catalog.channels[0].messages[0].signals[0];
        native.session.set_win_signal(
            crate::workspace::PopupTarget::Values(0),
            first.key.clone(),
            true,
        );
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
        assert_eq!(values.rows.len(), 1);
        assert!(
            values.rows[0].has_value,
            "the sample generator feeds the row"
        );
        assert!(values.rows[0].value_text != "-");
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
            native.ui.layout = super::app::LayoutId::Focus;
            native.ui.slots[0][0] = super::app::first_ref(&native.session, kind);
            let buffer = render(&mut native, 140, 40);
            let out = text(&buffer, 140, 40);
            assert!(out.contains(kind.label()), "{} panel", kind.label());
            if kind == PanelKind::Values {
                assert!(
                    buffer
                        .big_texts()
                        .iter()
                        .any(|layer| !layer.text().is_empty()),
                    "Values uses the big-text layer for live numbers"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layouts_and_overlays_draw_at_1024x768() {
        let mut native = NativeApp::new();
        for layout in super::app::LayoutId::ALL {
            native.ui.layout = layout;
            let buffer = render(&mut native, 112, 40);
            let out = text(&buffer, 112, 40);
            assert!(out.contains(layout.label()) || out.contains(" ▾ "), "{out}");
        }
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.modal = Some(super::app::Modal::Buses(Box::new(
            super::app::BusModal::new(),
        )));
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("Buses"), "{out}");
        assert!(out.contains("Add description"), "{out}");
        assert!(out.contains("Bitrate"), "{out}");
        assert!(out.contains("Descriptions"), "{out}");
        assert!(out.contains("Hardware"), "{out}");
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
            assert!(out.contains("Interactive Generator"), "{out}");
            assert!(out.contains("Add message"), "{out}");
            assert!(out.contains("Replay blocks"), "{out}");
            assert!(out.contains("Sources"), "{out}");
            assert!(out.contains("Static values"), "{out}");
            assert!(out.contains("Add source"), "{out}");
            assert!(out.contains("Step"), "{out}");
            assert!(out.contains("seq"), "{out}");
        }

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
        assert!(out.contains("Replay blocks"), "{out}");
        assert!(out.contains("Replace log"), "{out}");
        assert!(out.contains("IDs"), "{out}");
        assert!(out.contains("3F4x"), "{out}");
        assert!(out.contains("Demo"), "{out}");

        if let Some(super::app::Modal::Generator(state)) = native.ui.modal.as_mut() {
            state.edit_block = None;
            state.picker = Some(super::app::GenPicker {
                title: "Add message to CAN1".into(),
                query: canvat::TextInputState::new(),
                entries: vec![super::app::GenPickerEntry {
                    label: "0x7A0 TestMessage  (2 signals)".into(),
                    search: "7a0 test".into(),
                    action: super::app::GenAction::AddEntry { ch, id: 0x7A0 },
                }],
                filtered: vec![0],
                selected: 0,
                scroll: canvat::ScrollState::new(),
            });
        }
        let buffer = render(&mut native, 112, 40);
        let out = text(&buffer, 112, 40);
        assert!(out.contains("Add message to CAN1"), "{out}");
        assert!(out.contains("0x7A0 TestMessage"), "{out}");
        assert!(out.contains("Type to filter"), "{out}");
    }
}
