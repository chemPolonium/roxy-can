//! Shared modal form and footer layout helpers.
//!
//! Keeps label columns, footer separation rules and clipped hint/error lines
//! consistent across dialogs without changing each dialog's own content.

use canvat::{Line, Rect, Style, TableState, TextInputOptions, TextInputState, View, text_width};

use super::theme::{Palette, st};

/// Label column used by vertical inspector forms.
pub(super) const INSPECTOR_LABEL_W: u16 = 10;

/// Text area inside a framed input field: one cell of left padding keeps
/// displayed values and active cursors aligned.
pub(super) fn input_text_rect(rect: Rect) -> Rect {
    Rect::new(
        rect.x.saturating_add(1),
        rect.y,
        rect.w.saturating_sub(1),
        rect.h.min(1),
    )
}

fn input_options(p: &Palette) -> TextInputOptions<'static> {
    TextInputOptions::default()
        .styles(
            Style::new().fg(p.text),
            Style::new().fg(p.strong).bg(p.accent_bg),
            Style::new().fg(p.dim),
            Style::new().fg(p.background).bg(p.accent),
        )
        .background(Style::new().fg(p.text).bg(p.input))
}

/// Draw a framed one-row input field. Inactive fields show `display` with one
/// cell of padding; active states render `TextInputState` into the same padded
/// text rectangle and never extend past `rect`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_input_field(
    view: &mut View<'_>,
    rect: Rect,
    input: Option<&mut TextInputState>,
    focused: bool,
    display: &str,
    placeholder: bool,
    hint: Option<&str>,
    p: &Palette,
    ticks: u64,
) {
    if rect.is_empty() {
        return;
    }
    view.fill_char(rect, ' ', Style::new().fg(p.text).bg(p.input));
    let inner = input_text_rect(rect);
    if let Some(input) = input {
        let options = input_options(p).show_cursor(focused);
        input.render(view, inner, ticks, &options);
        if input.text().is_empty()
            && let Some(hint) = hint
            && !hint.is_empty()
        {
            let start = if focused {
                inner.x.saturating_add(1)
            } else {
                inner.x
            };
            let avail = inner.right().saturating_sub(start);
            if avail > 0 {
                view.print(
                    start,
                    inner.y,
                    &TableState::clip_text(hint, avail),
                    Style::new().fg(p.dim).bg(p.input),
                );
            }
        }
    } else {
        let text = format!(" {display}");
        view.print(
            rect.x,
            rect.y,
            &TableState::clip_text(&text, rect.w),
            Style::new()
                .fg(if placeholder { p.dim } else { p.text })
                .bg(p.input),
        );
    }
    view.outline(rect, Line::thin(if focused { p.accent } else { p.border }));
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::theme::palette;
    use canvat::Buffer;

    #[test]
    fn input_field_pads_text_consistently_and_stays_within_bounds() {
        let p = palette();
        let mut buffer = Buffer::new(20, 2);
        {
            let mut view = buffer.view();
            draw_input_field(
                &mut view,
                Rect::new(0, 0, 8, 1),
                None,
                false,
                "500",
                false,
                None,
                p,
                0,
            );
            let mut input = TextInputState::with_text("500");
            draw_input_field(
                &mut view,
                Rect::new(0, 1, 8, 1),
                Some(&mut input),
                true,
                "",
                false,
                None,
                p,
                0,
            );
            view.print(8, 1, "X", Style::new().fg(p.text).bg(p.panel));
        }
        assert_eq!(buffer.cell(1, 0).ch, '5');
        assert_eq!(buffer.cell(1, 1).ch, '5');
        assert_eq!(buffer.cell(0, 0).ch, ' ');
        assert_eq!(buffer.cell(0, 1).ch, ' ');
        assert_eq!(
            buffer.cell(8, 1).ch,
            'X',
            "active input never paints past its field rectangle"
        );
        assert!(
            buffer.horizontal_rule(0, 0).is_some()
                && buffer.vertical_rule(0, 0).is_some()
                && buffer.horizontal_rule(0, 2).is_some(),
            "input fields draw a visible frame"
        );
    }
}
