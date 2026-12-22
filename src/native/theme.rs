//! Native palette shared by the roxy-can canvat shell and panels.
//!
//! The native shell defaults to the light palette and keeps the same
//! flat, square surfaces and offers a dark toggle from the View menu.

use canvat::{Color, Line, PopupStyle, Style, TableStyle};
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

#[derive(Clone, Copy)]
pub struct Palette {
    pub status_bg: Color,
    pub bg: Color,
    pub panel: Color,
    pub panel_alt: Color,
    pub table_bg: Color,
    pub table_alt: Color,
    pub header_bg: Color,
    pub input_bg: Color,
    pub border: Color,
    pub border_soft: Color,
    pub text: Color,
    pub bright: Color,
    pub muted: Color,
    pub dim: Color,
    pub accent: Color,
    pub accent_bg: Color,
    pub warn: Color,
    pub error: Color,
    pub tx: Color,
    pub rx: Color,
    pub row_sel: Color,
    pub btn_bg: Color,
    pub popup_bg: Color,
    pub signals: [Color; 8],
    pub buses: [Color; 4],
    pub monitors: [Color; 6],
    pub states: [Color; 8],
    pub state_bg: Color,
    pub state_neutral: Color,
    pub state_label: Color,
    pub chart_grid: Color,
}

const DARK: Palette = Palette {
    bg: Color::hex(0x0a0c10),
    status_bg: Color::hex(0x070a0e),
    panel: Color::hex(0x0f131a),
    panel_alt: Color::hex(0x151b24),
    table_bg: Color::hex(0x0b0f15),
    table_alt: Color::hex(0x10151d),
    header_bg: Color::hex(0x171e28),
    input_bg: Color::hex(0x080b10),
    border: Color::hex(0x2b3543),
    border_soft: Color::hex(0x1c2430),
    text: Color::hex(0xd7dee9),
    bright: Color::hex(0xf5f8fc),
    muted: Color::hex(0x8b97a8),
    dim: Color::hex(0x5d6877),
    accent: Color::hex(0x4c9dff),
    accent_bg: Color::hex(0x1b3555),
    warn: Color::hex(0xf2b45e),
    error: Color::hex(0xef6b6b),
    tx: Color::hex(0xf2b45e),
    rx: Color::hex(0x4c9dff),
    row_sel: Color::hex(0x1d4468),
    btn_bg: Color::hex(0x1e3048),
    popup_bg: Color::hex(0x121821),
    signals: [
        Color::hex(0x4c9dff),
        Color::hex(0x54c08a),
        Color::hex(0xf2b45e),
        Color::hex(0xc77dff),
        Color::hex(0xef6b6b),
        Color::hex(0x4ecdc4),
        Color::hex(0xff9f43),
        Color::hex(0xa3e635),
    ],
    buses: [
        Color::hex(0x54c08a),
        Color::hex(0xf2b45e),
        Color::hex(0xc77dff),
        Color::hex(0xff7b72),
    ],
    monitors: [
        Color::hex(0x4c9dff),
        Color::hex(0x59c48a),
        Color::hex(0xe6b455),
        Color::hex(0xe17171),
        Color::hex(0xb07cf0),
        Color::hex(0x57c8d8),
    ],
    states: [
        Color::hex(0x4c9dff),
        Color::hex(0xe6b455),
        Color::hex(0x59c48a),
        Color::hex(0xe17171),
        Color::hex(0xb07cf0),
        Color::hex(0x57c8d8),
        Color::hex(0xd0d7e2),
        Color::hex(0xc67f4a),
    ],
    state_bg: Color::hex(0x0a0e13),
    state_neutral: Color::hex(0x3a4c62),
    state_label: Color::hex(0x0d141b),
    chart_grid: Color::hex(0x1c2530),
};

const LIGHT: Palette = Palette {
    bg: Color::hex(0xe9edf3),
    status_bg: Color::hex(0xf5f7fa),
    panel: Color::hex(0xffffff),
    panel_alt: Color::hex(0xf7f9fb),
    table_bg: Color::hex(0xffffff),
    table_alt: Color::hex(0xf6f8fb),
    header_bg: Color::hex(0xeef2f7),
    input_bg: Color::hex(0xffffff),
    border: Color::hex(0xc5cfda),
    border_soft: Color::hex(0xdfe5ec),
    text: Color::hex(0x1f2937),
    bright: Color::hex(0x0f172a),
    muted: Color::hex(0x5c6878),
    dim: Color::hex(0x7b8796),
    accent: Color::hex(0x1f6fd0),
    accent_bg: Color::hex(0xe8f1fd),
    warn: Color::hex(0xa16207),
    error: Color::hex(0xc23838),
    tx: Color::hex(0xa15f00),
    rx: Color::hex(0x1f6fd0),
    row_sel: Color::hex(0xcfdfef),
    btn_bg: Color::hex(0xe0e8f4),
    popup_bg: Color::hex(0xffffff),
    signals: [
        Color::hex(0x1f6fd0),
        Color::hex(0x1f8a5b),
        Color::hex(0x9a5a00),
        Color::hex(0x7b3fbf),
        Color::hex(0xc23838),
        Color::hex(0x168c85),
        Color::hex(0xb45309),
        Color::hex(0x4d7c0f),
    ],
    buses: [
        Color::hex(0x1f8a5b),
        Color::hex(0xb27310),
        Color::hex(0x7b3fbf),
        Color::hex(0xc23838),
    ],
    monitors: [
        Color::hex(0x1f6fd0),
        Color::hex(0x1f8a5b),
        Color::hex(0xb27310),
        Color::hex(0xc23838),
        Color::hex(0x7b3fbf),
        Color::hex(0x168c85),
    ],
    states: [
        Color::hex(0x1f6fd0),
        Color::hex(0xb27310),
        Color::hex(0x1f8a5b),
        Color::hex(0xc23838),
        Color::hex(0x7b3fbf),
        Color::hex(0x168c85),
        Color::hex(0x64748b),
        Color::hex(0xa15f00),
    ],
    state_bg: Color::hex(0xf1f4f8),
    state_neutral: Color::hex(0xc4cfdb),
    state_label: Color::hex(0x1f2937),
    chart_grid: Color::hex(0xe2e8f0),
};

pub fn palette() -> &'static Palette {
    match UiTheme::from_code(ACTIVE.with(Cell::get)) {
        UiTheme::Dark => &DARK,
        UiTheme::Light => &LIGHT,
    }
}

pub fn active_theme() -> UiTheme {
    UiTheme::from_code(ACTIVE.with(Cell::get))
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
    let p = palette();
    TableStyle {
        header_style: Style::new().fg(p.muted).bg(p.header_bg).bold(),
        header_sort_style: Style::new().fg(p.accent).bg(p.header_bg).bold(),
        row_style: Style::new().fg(p.text).bg(p.table_bg),
        row_alt_style: Style::new().fg(p.text).bg(p.table_alt),
        selected_row_style: Style::new().fg(p.bright).bg(p.row_sel),
        selected_cell_style: Style::new().fg(p.bright).bold().underline(),
        scrollbar_track_style: Style::new().fg(p.border_soft).bg(p.table_bg),
        scrollbar_thumb_style: Style::new().fg(p.dim),
    }
}

pub fn popup_style() -> PopupStyle {
    let p = palette();
    PopupStyle {
        background: Style::new().fg(p.text).bg(p.popup_bg),
        border: Line::thin(p.border),
        text: Style::new().fg(p.text).bg(p.popup_bg),
        hover: Style::new().fg(p.bright).bg(p.row_sel),
        selected: Style::new().fg(p.bright).bg(p.accent_bg).bold(),
        disabled: Style::new().fg(p.dim).bg(p.popup_bg),
        muted: Style::new().fg(p.muted).bg(p.popup_bg),
        danger: Style::new().fg(p.error).bg(p.popup_bg).bold(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_surface_is_distinct_from_panel_and_table_backgrounds() {
        for p in [DARK, LIGHT] {
            assert_ne!(p.btn_bg, p.panel);
            assert_ne!(p.btn_bg, p.table_bg);
            assert_ne!(p.btn_bg, p.panel_alt);
        }
    }
}
