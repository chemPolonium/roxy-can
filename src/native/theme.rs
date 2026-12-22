//! Native canvat theme selection for the roxy-can shell and panels.
//!
//! All raw colors now come from `canvat::Theme` / `ThemePalette`; this module
//! only selects the active light/dark preset and exposes its table/popup
//! styles to the shell. Domain-specific mappings (Tx/Rx, bus/monitor slots)
//! are thin views over the shared framework palette.

use canvat::{
    ButtonState, Color, ControlStyle, PopupStyle, Style, TableStyle, Theme, ThemePalette, View,
};
use std::cell::Cell;

thread_local! {
    static ACTIVE: Cell<u8> = const { Cell::new(1) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTheme {
    Dark,
    Light,
}

impl UiTheme {
    const fn code(self) -> u8 {
        match self {
            Self::Dark => 0,
            Self::Light => 1,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Dark,
            _ => Self::Light,
        }
    }
}

pub(super) type Palette = ThemePalette;

const DARK_THEME: Theme = Theme::dark();
const LIGHT_THEME: Theme = Theme::light();

pub fn active_theme() -> UiTheme {
    UiTheme::from_code(ACTIVE.with(Cell::get))
}

pub fn theme() -> &'static Theme {
    match active_theme() {
        UiTheme::Dark => &DARK_THEME,
        UiTheme::Light => &LIGHT_THEME,
    }
}

pub fn palette() -> &'static Palette {
    &theme().palette
}

pub fn toggle_theme() -> UiTheme {
    let next = match active_theme() {
        UiTheme::Dark => UiTheme::Light,
        UiTheme::Light => UiTheme::Dark,
    };
    ACTIVE.with(|cell| cell.set(next.code()));
    next
}

pub fn st(fg: Color) -> Style {
    Style::new().fg(fg)
}

pub fn table_style() -> TableStyle {
    theme().table
}

pub fn popup_style() -> PopupStyle {
    theme().popup
}

pub fn dialog_style() -> canvat::DialogStyle {
    theme().dialog
}

pub fn menu_bar_style() -> ControlStyle {
    let p = palette();
    ControlStyle {
        normal: Style::new().fg(p.text).bg(p.header),
        hover: Style::new().fg(p.strong).bg(p.accent_bg).bold(),
        active: Style::new().fg(p.background).bg(p.accent).bold(),
        focused: Style::new()
            .fg(p.background)
            .bg(p.accent)
            .bold()
            .underline(),
        disabled: Style::new().fg(p.dim).bg(p.header).dim(),
    }
}

/// Pick a stable CAN/FlexRay/Ethernet bus series color from the framework
/// palette.
pub(super) fn bus_color(p: &Palette, index: usize) -> Color {
    const SLOTS: [usize; 4] = [1, 2, 4, 3];
    p.series[SLOTS[index % SLOTS.len()] % p.series.len()]
}

/// Shared immediate-mode button rendering through canvat's `ButtonState` and
/// `ControlStyle` (normal style supplied by the caller, disabled style from
/// the active theme palette).
pub(super) fn render_button(
    view: &mut View<'_>,
    rect: canvat::Rect,
    label: &str,
    style: Style,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    let mut state = ButtonState::new();
    state.set_enabled(enabled);
    let p = palette();
    let control = ControlStyle::new(style).disabled(Style::new().fg(p.dim).bg(p.button));
    state.render(view, rect, label, &control);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_theme_delegates_to_canvat_and_keeps_buttons_distinct() {
        let t = theme();
        assert_eq!(table_style(), t.table);
        assert!(
            table_style().vertical_lines,
            "header vertical rules are on by default"
        );
        assert!(
            !table_style().vertical_body_lines,
            "table body vertical rules stay off by default"
        );
        assert_eq!(
            table_style().vertical_line,
            canvat::Line::thin(t.palette.border_soft)
        );
        assert_eq!(popup_style(), t.popup);
        assert_eq!(palette(), &t.palette);
        assert_ne!(t.palette.button, t.palette.panel);
        assert_ne!(t.palette.button, t.palette.table_row);
    }
}
