//! Native canvat theme selection for the roxy-can shell and panels.
//!
//! All raw colors now come from `canvat::Theme` / `ThemePalette`; this module
//! only selects the active Roxy/Orange/Dark preset and exposes its table/popup
//! styles to the shell. Domain-specific mappings (Tx/Rx, bus/monitor slots)
//! are thin views over the shared framework palette.

use canvat::{
    ButtonState, CheckboxState, Color, ControlStyle, PopupStyle, Style, TableStyle, Theme,
    ThemePalette, View, text_width,
};
use std::cell::Cell;

thread_local! {
    static ACTIVE: Cell<u8> = const { Cell::new(1) };
}

/// Key used for the theme preference in canvat's shared window state file
/// (`WindowConfig::state_path`, same file as window placement).
pub const THEME_STATE_KEY: &str = "theme";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTheme {
    Dark,
    Roxy,
    Orange,
}

impl UiTheme {
    const fn code(self) -> u8 {
        match self {
            Self::Dark => 0,
            Self::Roxy => 1,
            Self::Orange => 2,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Dark,
            1 => Self::Roxy,
            _ => Self::Orange,
        }
    }

    pub const fn state_value(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Roxy => "roxy",
            Self::Orange => "orange",
        }
    }

    pub fn from_state_value(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("dark") {
            Some(Self::Dark)
        } else if value.eq_ignore_ascii_case("roxy") {
            Some(Self::Roxy)
        } else if value.eq_ignore_ascii_case("orange") || value.eq_ignore_ascii_case("light") {
            // `light` was the pre-rename state value for the warm Claude palette.
            Some(Self::Orange)
        } else {
            None
        }
    }
}

pub(super) type Palette = ThemePalette;

const DARK_THEME: Theme = Theme::dark();
const ROXY_THEME: Theme = Theme::roxy();
const ORANGE_THEME: Theme = Theme::orange();

pub fn active_theme() -> UiTheme {
    UiTheme::from_code(ACTIVE.with(Cell::get))
}

pub fn theme() -> &'static Theme {
    match active_theme() {
        UiTheme::Dark => &DARK_THEME,
        UiTheme::Roxy => &ROXY_THEME,
        UiTheme::Orange => &ORANGE_THEME,
    }
}

pub fn palette() -> &'static Palette {
    &theme().palette
}

/// Cycle through the restrained presets in the order Roxy -> Orange -> Dark.
pub fn toggle_theme() -> UiTheme {
    let next = match active_theme() {
        UiTheme::Roxy => UiTheme::Orange,
        UiTheme::Orange => UiTheme::Dark,
        UiTheme::Dark => UiTheme::Roxy,
    };
    set_theme(next);
    next
}

pub fn set_theme(theme: UiTheme) {
    ACTIVE.with(|cell| cell.set(theme.code()));
}

/// Apply a persisted `theme` state value; unknown values leave the current
/// theme untouched and return `false`.
pub fn restore_theme(value: &str) -> bool {
    match UiTheme::from_state_value(value) {
        Some(theme) => {
            set_theme(theme);
            true
        }
        None => false,
    }
}

/// Save the active theme into canvat's shared window state file (written on
/// normal window exit together with `WindowPlacement`).
pub fn persist_theme(ctx: &mut canvat::Context) {
    ctx.set_state_value(THEME_STATE_KEY, active_theme().state_value());
}

pub fn st(fg: Color) -> Style {
    Style::new().fg(fg)
}

pub fn table_style() -> TableStyle {
    theme().table
}

pub fn tree_style() -> canvat::TreeStyle {
    theme().tree
}

pub fn popup_style() -> PopupStyle {
    theme().popup
}

pub fn dialog_style() -> canvat::DialogStyle {
    theme().dialog
}

pub fn menu_bar_style() -> ControlStyle {
    let p = palette();
    let primary = primary_style(p);
    ControlStyle {
        normal: Style::new().fg(p.text).bg(p.header),
        hover: Style::new().fg(p.strong).bg(p.accent_bg).bold(),
        active: primary,
        focused: primary.underline(),
        disabled: Style::new().fg(p.muted).bg(p.header).dim(),
    }
}

/// Restrained panel header menu label: neutral theme header surface with
/// regular body text, matching the top menu bar without a special background.
pub(super) fn panel_header_style(p: &Palette) -> Style {
    Style::new().fg(p.text).bg(p.header)
}

/// Hovered panel header menu label: same header surface, bold strong text.
pub(super) fn panel_header_hover_style(p: &Palette) -> Style {
    Style::new().fg(p.strong).bg(p.header).bold()
}

/// Neutral modal/section title style on panel surfaces.
pub(super) fn title_style(p: &Palette) -> Style {
    Style::new().fg(p.strong).bold()
}

/// Main-action fill: deep ink/navy in the light presets (dark cyan in dark
/// mode) with a contrast-selected foreground so labels keep WCAG AA contrast.
pub(super) fn primary_style(p: &Palette) -> Style {
    Style::new().fg(p.background).bg(p.primary).bold()
}

/// Supporting-action fill: neutral tinted secondary surface with normal body
/// text, used for non-primary actions and active toggles.
pub(super) fn secondary_style(p: &Palette) -> Style {
    Style::new().fg(p.text).bg(p.secondary).bold()
}

/// Fixed, theme-mapped color slots. UI code should normally use [`Role`]
/// instead of selecting a slot directly; the slots keep the number of hues
/// small and let every theme preset map them to readable RGB values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColorSlot {
    Blue,
    Green,
    Amber,
    Red,
    Purple,
    Cyan,
    Magenta,
    Slate,
}

impl ColorSlot {
    pub(super) const ALL: [Self; 8] = [
        Self::Blue,
        Self::Green,
        Self::Amber,
        Self::Red,
        Self::Purple,
        Self::Cyan,
        Self::Magenta,
        Self::Slate,
    ];

    const fn index(self) -> usize {
        match self {
            ColorSlot::Blue => 0,
            ColorSlot::Green => 1,
            ColorSlot::Amber => 2,
            ColorSlot::Red => 3,
            ColorSlot::Purple => 4,
            ColorSlot::Cyan => 5,
            ColorSlot::Magenta => 6,
            ColorSlot::Slate => 7,
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            ColorSlot::Blue => "Blue",
            ColorSlot::Green => "Green",
            ColorSlot::Amber => "Amber",
            ColorSlot::Red => "Red",
            ColorSlot::Purple => "Purple",
            ColorSlot::Cyan => "Cyan",
            ColorSlot::Magenta => "Magenta",
            ColorSlot::Slate => "Slate",
        }
    }
}

pub(super) fn slot_color(p: &Palette, slot: ColorSlot) -> Color {
    p.series[slot.index() % p.series.len()]
}

/// Human-readable palette name for a persisted band/Lamp colour slot.
pub(super) fn color_slot_name(slot: u8) -> &'static str {
    ColorSlot::ALL[usize::from(slot) % ColorSlot::ALL.len()].name()
}

/// Semantic UI roles. Controls and panels ask for a role, never a raw color;
/// the role maps to a fixed slot or a semantic palette token per theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    BusCan,
    BusFlexRay,
    BusEthernet,
    StatusOk,
    StatusWarning,
    StatusError,
    StatusInfo,
    ActionPrimary,
    Tx,
    Rx,
}

pub(super) fn bus_role(kind: &str) -> Role {
    match kind {
        "can" => Role::BusCan,
        "flexray" | "fr" => Role::BusFlexRay,
        _ => Role::BusEthernet,
    }
}

pub(super) fn role_color(p: &Palette, role: Role) -> Color {
    match role {
        Role::BusCan => slot_color(p, ColorSlot::Blue),
        Role::BusFlexRay => slot_color(p, ColorSlot::Purple),
        Role::BusEthernet => slot_color(p, ColorSlot::Cyan),
        Role::StatusOk => p.success,
        Role::StatusWarning | Role::Tx => p.warning,
        Role::StatusError => p.error,
        Role::StatusInfo => p.info,
        Role::ActionPrimary => p.accent,
        Role::Rx => p.success,
    }
}

pub(super) fn role_style(p: &Palette, role: Role) -> Style {
    Style::new().fg(role_color(p, role)).bold()
}

fn srgb_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Pick black or white text for a solid colored background using WCAG
/// relative luminance (threshold where black and white contrast are equal).
pub(super) fn contrast_text_color(bg: Color) -> Color {
    let (r, g, b) = bg.resolve((0, 0, 0));
    let luminance = 0.2126 * srgb_linear(r) + 0.7152 * srgb_linear(g) + 0.0722 * srgb_linear(b);
    if luminance > 0.179 {
        Color::rgb(0, 0, 0)
    } else {
        Color::rgb(255, 255, 255)
    }
}

/// Widest label among a set of toggling button captions. Buttons use this to
/// keep a fixed width when their text changes on click.
pub(super) fn max_label_width(labels: &[&str]) -> u16 {
    labels
        .iter()
        .map(|label| text_width(label))
        .max()
        .unwrap_or(0)
}

pub(super) fn role_fill_style(p: &Palette, role: Role) -> Style {
    let bg = role_color(p, role);
    Style::new().fg(contrast_text_color(bg)).bg(bg).bold()
}

pub(super) fn bus_kind_color(p: &Palette, kind: &str) -> Color {
    role_color(p, bus_role(kind))
}

/// Pick a stable per-instance series color for charts/lists that show
/// several buses of the same kind side by side.
pub(super) fn bus_color(p: &Palette, index: usize) -> Color {
    const SLOTS: [ColorSlot; 4] = [
        ColorSlot::Green,
        ColorSlot::Amber,
        ColorSlot::Purple,
        ColorSlot::Red,
    ];
    slot_color(p, SLOTS[index % SLOTS.len()])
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
    let control = ControlStyle::new(style).disabled(Style::new().fg(p.muted).bg(p.panel_alt).dim());
    state.render(view, rect, label, &control);
}

/// Width in cells for one checkbox glyph plus a label.
/// Shared resize-grip color used by Panel control corners and Standard
/// workspace slot/column grips.
pub(super) fn resize_grip_style(p: &Palette) -> Style {
    Style::new().fg(p.accent).bold()
}

pub(super) fn checkbox_width(label: &str) -> u16 {
    canvat::CHOICE_LABEL_X + text_width(label) as u16
}

/// Render a checkbox through canvat's [`CheckboxState`]. Native/off-screen
/// views draw the vector sharp-cornered square/check in the shared 2-cell slot.
pub(super) fn render_checkbox(
    view: &mut View<'_>,
    rect: canvat::Rect,
    label: &str,
    checked: bool,
    style: Style,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    let mut state = CheckboxState::new();
    let _ = state.set_checked(checked);
    state.set_enabled(enabled);
    let p = palette();
    let normal = if style.bg == Color::Reset {
        style.bg(p.panel)
    } else {
        style
    };
    let control = ControlStyle::new(normal).disabled(Style::new().fg(p.muted).bg(normal.bg).dim());
    state.render(view, rect, label, &control);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color) -> f32 {
        let (r, g, b) = color.resolve((0, 0, 0));
        fn linear(v: u8) -> f32 {
            let s = v as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn theme_state_value_round_trips_and_ignores_unknown() {
        let before = active_theme();
        assert_eq!(UiTheme::Dark.state_value(), "dark");
        assert_eq!(UiTheme::Roxy.state_value(), "roxy");
        assert_eq!(UiTheme::Orange.state_value(), "orange");
        assert!(restore_theme(" DARK "));
        assert_eq!(active_theme(), UiTheme::Dark);
        assert!(restore_theme("Roxy"));
        assert_eq!(active_theme(), UiTheme::Roxy);
        assert!(restore_theme("orange"));
        assert_eq!(active_theme(), UiTheme::Orange);
        // The old persisted light preset is now named Orange.
        assert!(restore_theme("light"));
        assert_eq!(active_theme(), UiTheme::Orange);
        assert!(!restore_theme("sepia"));
        assert_eq!(active_theme(), UiTheme::Orange);
        set_theme(before);
    }

    #[test]
    fn theme_cycle_visits_roxy_orange_and_dark() {
        let before = active_theme();
        set_theme(UiTheme::Roxy);
        assert_eq!(toggle_theme(), UiTheme::Orange);
        assert_eq!(toggle_theme(), UiTheme::Dark);
        assert_eq!(toggle_theme(), UiTheme::Roxy);
        set_theme(before);
    }

    #[test]
    fn contrast_text_switches_between_black_and_white_by_background_luminance() {
        let roxy = Theme::roxy().palette;
        let orange = Theme::orange().palette;
        let dark = Theme::dark().palette;
        assert_eq!(
            contrast_text_color(Color::rgb(0, 0, 0)),
            Color::rgb(255, 255, 255)
        );
        assert_eq!(
            contrast_text_color(Color::rgb(255, 255, 255)),
            Color::rgb(0, 0, 0)
        );
        for color in roxy
            .series
            .into_iter()
            .chain(orange.series)
            .chain(dark.series)
        {
            let fg = contrast_text_color(color);
            assert!(
                contrast(color, fg) >= 4.5,
                "series color {color:?} with {fg:?} keeps WCAG AA contrast"
            );
        }
        for palette in [roxy, orange, dark] {
            let header = panel_header_style(&palette);
            assert!(
                contrast(header.fg, header.bg) >= 4.5,
                "neutral panel header keeps WCAG AA contrast in {palette:?}"
            );
        }
        // Roxy is a restrained cool pale-blue theme, while Orange keeps the
        // measured warm Claude/Anthropic paper palette.
        let (rr, _, rb) = roxy.background.resolve((0, 0, 0));
        assert!(rb > rr, "Roxy page background leans cool blue");
        let (or, _, ob) = orange.background.resolve((0, 0, 0));
        assert!(or > ob, "Orange page background leans warm");
        for color in orange.series.into_iter().chain(orange.state_series) {
            assert!(
                [
                    0xFAF9F5, 0xFFFFFF, 0xF5F4ED, 0xF0EEE6, 0xE8E6DC, 0xDEDCD1, 0xD1CFC5, 0xB0AEA5,
                    0x87867F, 0x5E5D59, 0x30302E, 0x141413, 0xD97757, 0xC6613F, 0xC46849, 0x6A9BCC,
                    0x788C5D, 0xBF4D43, 0x2C84DB, 0xEBC9B7, 0xBCD1CA, 0xCBCADB, 0x827DBD, 0x629987,
                ]
                .iter()
                .any(|hex| Color::hex(*hex) == color),
                "Orange series color {color:?} comes from the measured Claude system"
            );
        }
    }

    #[test]
    fn semantic_roles_map_to_fixed_slots_and_theme_tokens() {
        let roxy = Theme::roxy().palette;
        let orange = Theme::orange().palette;
        let dark = Theme::dark().palette;
        let slots = [
            ColorSlot::Blue,
            ColorSlot::Green,
            ColorSlot::Amber,
            ColorSlot::Red,
            ColorSlot::Purple,
            ColorSlot::Cyan,
            ColorSlot::Magenta,
            ColorSlot::Slate,
        ];
        assert_eq!(slots, ColorSlot::ALL);
        for palette in [roxy, orange, dark] {
            for (index, slot) in slots.into_iter().enumerate() {
                assert_eq!(
                    slot_color(&palette, slot),
                    palette.series[index],
                    "{palette:?} slot {slot:?}"
                );
            }
            assert_ne!(
                bus_kind_color(&palette, "can"),
                bus_kind_color(&palette, "flexray")
            );
            assert_ne!(
                bus_kind_color(&palette, "flexray"),
                bus_kind_color(&palette, "ethernet")
            );
            assert_eq!(role_color(&palette, Role::StatusOk), palette.success);
            assert_eq!(role_color(&palette, Role::StatusWarning), palette.warning);
            assert_eq!(role_color(&palette, Role::StatusError), palette.error);
            assert_eq!(role_color(&palette, Role::StatusInfo), palette.info);
            let header = panel_header_style(&palette);
            assert_eq!(header.fg, palette.text);
            assert_eq!(header.bg, palette.header);
            assert!(!header.mods.contains(canvat::Mods::BOLD));
            let hover = panel_header_hover_style(&palette);
            assert_eq!(hover.fg, palette.strong);
            assert_eq!(hover.bg, palette.header);
            assert!(hover.mods.contains(canvat::Mods::BOLD));
            let disabled_ratio = contrast(palette.muted, palette.panel_alt);
            assert!(
                disabled_ratio >= 4.5,
                "disabled button text keeps readable contrast in {palette:?}: {disabled_ratio:.2}"
            );
        }
        assert_eq!(color_slot_name(0), "Blue");
        assert_eq!(color_slot_name(7), "Slate");
        assert_eq!(color_slot_name(8), "Blue");
        assert_eq!(bus_role("can"), Role::BusCan);
        assert_eq!(bus_role("fr"), Role::BusFlexRay);
        assert_eq!(bus_role("eth"), Role::BusEthernet);
        let style = role_style(&roxy, Role::StatusInfo);
        assert_eq!(style.fg, role_color(&roxy, Role::StatusInfo));
        assert!(style.mods.contains(canvat::Mods::BOLD));
    }

    #[test]
    fn roxy_theme_is_the_restrained_cool_blue_canvat_preset() {
        let before = active_theme();
        set_theme(UiTheme::Roxy);
        assert_eq!(theme(), &Theme::roxy());
        let p = palette();
        assert_eq!(p.background, Color::hex(0xF4F6FB));
        assert_eq!(p.panel, Color::hex(0xFFFFFF));
        assert_eq!(p.selection_row, Color::hex(0xC9D2E5));
        assert_eq!(p.primary, Color::hex(0x1E2840));
        assert_eq!(p.accent, Color::hex(0x5D6BA8));
        assert_eq!(p.muted, Color::hex(0x4E586C));
        assert!(contrast(p.text, p.background) >= 7.0);
        assert!(contrast(p.muted, p.panel_alt) >= 4.5);
        assert!(contrast(p.muted, p.selection_row) >= 4.5);
        let (r, g, b) = p.accent.resolve((0, 0, 0));
        assert!(b > g && g > r, "Roxy accent is a soft periwinkle blue");
        let chroma = (b - r) as f32 / b.max(1) as f32;
        assert!(
            chroma < 0.5,
            "Roxy accent stays low saturation instead of tech blue: {chroma:.2}"
        );
        set_theme(UiTheme::Orange);
        assert_eq!(theme(), &Theme::orange());
        assert_eq!(palette().background, Color::hex(0xFAF9F5));
        set_theme(before);
    }

    #[test]
    fn scrollbars_use_page_background_previous_track_thumb_and_border() {
        use canvat::Fill;
        for (theme, thumb) in [
            (Theme::roxy(), 0x4E586C),   // previous Roxy track = readable muted
            (Theme::orange(), 0x5E5D59), // previous Orange track = readable muted
            (Theme::dark(), 0x64738C),   // previous Dark track = dim
        ] {
            let p = theme.palette;
            let style = p.scrollbar_style();
            assert_eq!(style.track, Fill::new(p.background));
            assert_eq!(style.thumb, Fill::new(Color::hex(thumb)).alpha(0.40));
            assert_eq!(style.border, Some(Fill::new(p.border)));
            assert_eq!(theme.table.scrollbar_style, style);
            assert_eq!(theme.tree.scrollbar_style, style);
        }
    }

    #[test]
    fn checkboxes_use_canvat_vector_glyphs() {
        let normal = Style::new()
            .fg(Color::rgb(200, 210, 220))
            .bg(Color::rgb(10, 12, 16));
        for (label, checked) in [("On", true), ("Off", false)] {
            let mut buffer = canvat::Buffer::new(12, 1);
            {
                let mut view = buffer.view();
                render_checkbox(
                    &mut view,
                    canvat::Rect::new(0, 0, 12, 1),
                    label,
                    checked,
                    normal,
                    true,
                );
            }
            assert!(
                !buffer.vectors().is_empty(),
                "checkbox uses a vector glyph without character fallback"
            );
            assert_eq!(buffer.cell(0, 0).ch, ' ');
            assert_eq!(buffer.cell(canvat::CHOICE_LABEL_X, 0).ch, 'O');
        }
    }
}
