//! Shared modal form and footer layout helpers.
//!
//! Keeps label columns, footer separation rules and clipped hint/error lines
//! consistent across dialogs without changing each dialog's own content.

use canvat::{Line, Rect, Style, TableState, View, text_width};

use super::theme::{Palette, st};

/// Label column used by vertical inspector forms.
pub(super) const INSPECTOR_LABEL_W: u16 = 10;

/// Widest label + one-cell gap, used to align inline form rows.
pub(super) fn label_column_width<'a>(labels: impl IntoIterator<Item = &'a str>) -> u16 {
    labels
        .into_iter()
        .map(|label| text_width(label) as u16)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// Thin separator between a modal body and its footer/hint area.
pub(super) fn footer_rule(view: &mut View<'_>, rect: Rect, rule_y: u16, p: &Palette) {
    if rect.w > 2 && rect.y < rule_y && rule_y < rect.bottom() {
        view.hline(
            rect.x + 1,
            rule_y,
            rect.w.saturating_sub(2),
            Line::thin(p.border_soft),
        );
    }
}

/// Draw one clipped footer line (hint or error) at the modal's footer row.
pub(super) fn footer_text(
    view: &mut View<'_>,
    rect: Rect,
    y: u16,
    text: &str,
    style: Style,
    p: &Palette,
) {
    let width = rect.w.saturating_sub(4);
    if width == 0 || y < rect.y || y >= rect.bottom() {
        return;
    }
    let _ = p;
    view.print(rect.x + 2, y, &TableState::clip_text(text, width), style);
}

pub(super) fn footer_hint_style(p: &Palette) -> Style {
    st(p.dim)
}

pub(super) fn footer_error_style(p: &Palette) -> Style {
    Style::new().fg(p.error).bold()
}
