//! Native canvat theme selection for the roxy-can shell and panels.
//!
//! All raw colors now come from `canvat::Theme` / `ThemePalette`; this module
//! only selects the active light/dark preset and exposes its table/popup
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

/// Key used for the light/dark preference in canvat's shared window state
/// file (`WindowConfig::state_path`, same file as window placement).
pub const THEME_STATE_KEY: &str = "theme";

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

    pub const fn state_value(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_state_value(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("dark") {
            Some(Self::Dark)
        } else if value.eq_ignore_ascii_case("light") {
            Some(Self::Light)
        } else {
            None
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

/// Restrained panel header: neutral theme header surface with strong body text;
/// keeps every panel title readable without a saturated full-width fill.
pub(super) fn panel_header_style(p: &Palette) -> Style {
    Style::new().fg(p.strong).bg(p.header).bold()
}

/// Neutral modal/section title style on panel surfaces.
pub(super) fn title_style(p: &Palette) -> Style {
    Style::new().fg(p.strong).bold()
}

/// Main-action fill: Claude primary orange in light mode (dark cyan in dark
/// mode) with a contrast-selected foreground so labels keep WCAG AA contrast.
pub(super) fn primary_style(p: &Palette) -> Style {
    Style::new().fg(p.background).bg(p.primary).bold()
}

/// Supporting-action fill: Claude secondary blush in light mode with normal
/// body text, used for non-primary actions and active toggles.
pub(super) fn secondary_style(p: &Palette) -> Style {
    Style::new().fg(p.text).bg(p.secondary).bold()
}

/// Fixed, theme-mapped color slots. UI code should normally use [`Role`]
/// instead of selecting a slot directly; the slots keep the number of hues
/// small and let light/dark themes map them to readable RGB values.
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

    #[test]
    fn theme_state_value_round_trips_and_ignores_unknown() {
        let before = active_theme();
        assert_eq!(UiTheme::Dark.state_value(), "dark");
        assert_eq!(UiTheme::Light.state_value(), "light");
        assert!(restore_theme(" DARK "));
        assert_eq!(active_theme(), UiTheme::Dark);
        assert!(restore_theme("light"));
        assert_eq!(active_theme(), UiTheme::Light);
        assert!(!restore_theme("sepia"));
        assert_eq!(active_theme(), UiTheme::Light);
        set_theme(before);
    }

    #[test]
    fn contrast_text_switches_between_black_and_white_by_background_luminance() {
        let light = Theme::light().palette;
        let dark = Theme::dark().palette;
        assert_eq!(
            contrast_text_color(Color::rgb(0, 0, 0)),
            Color::rgb(255, 255, 255)
        );
        assert_eq!(
            contrast_text_color(Color::rgb(255, 255, 255)),
            Color::rgb(0, 0, 0)
        );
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
        for color in light.series.into_iter().chain(dark.series) {
            let fg = contrast_text_color(color);
            assert!(
                contrast(color, fg) >= 4.5,
                "series color {color:?} with {fg:?} keeps WCAG AA contrast"
            );
        }
        for palette in [light, dark] {
            let header = panel_header_style(&palette);
            assert!(
                contrast(header.fg, header.bg) >= 4.5,
                "neutral panel header keeps WCAG AA contrast in {palette:?}"
            );
        }
        // Claude light palette uses only measured Claude/Anthropic colors.
        for color in light.series.into_iter().chain(light.state_series) {
            assert!(
                [
                    0xFAF9F5, 0xFFFFFF, 0xF5F4ED, 0xF0EEE6, 0xE8E6DC, 0xDEDCD1, 0xD1CFC5, 0xB0AEA5,
                    0x87867F, 0x5E5D59, 0x30302E, 0x141413, 0xD97757, 0xC6613F, 0xC46849, 0x6A9BCC,
                    0x788C5D, 0xBF4D43, 0x2C84DB, 0xEBC9B7, 0xBCD1CA, 0xCBCADB, 0x827DBD, 0x629987,
                ]
                .iter()
                .any(|hex| Color::hex(*hex) == color),
                "light series color {color:?} comes from the measured Claude system"
            );
        }
    }

    #[test]
    fn semantic_roles_map_to_fixed_slots_and_theme_tokens() {
        let light = Theme::light().palette;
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
        for (index, slot) in slots.into_iter().enumerate() {
            assert_eq!(slot_color(&light, slot), light.series[index]);
            assert_eq!(slot_color(&dark, slot), dark.series[index]);
        }
        assert_eq!(color_slot_name(0), "Blue");
        assert_eq!(color_slot_name(7), "Slate");
        assert_eq!(color_slot_name(8), "Blue");
        // Bus kinds are distinct and stable across themes.
        assert_ne!(
            bus_kind_color(&light, "can"),
            bus_kind_color(&light, "flexray")
        );
        assert_ne!(
            bus_kind_color(&light, "flexray"),
            bus_kind_color(&light, "ethernet")
        );
        assert_eq!(bus_role("can"), Role::BusCan);
        assert_eq!(bus_role("fr"), Role::BusFlexRay);
        assert_eq!(bus_role("eth"), Role::BusEthernet);
        // Status roles use semantic palette tokens rather than series slots.
        assert_eq!(role_color(&light, Role::StatusOk), light.success);
        assert_eq!(role_color(&dark, Role::StatusWarning), dark.warning);
        assert_eq!(role_color(&light, Role::StatusError), light.error);
        assert_eq!(role_color(&dark, Role::StatusInfo), dark.info);
        // Panel headers use the neutral theme header surface with strong text.
        for p in [light, dark] {
            let header = panel_header_style(&p);
            assert_eq!(header.fg, p.strong);
            assert_eq!(header.bg, p.header);
            let disabled_fg = p.muted;
            let disabled_bg = p.panel_alt;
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
            let ratio = {
                let (a, b) = (luminance(disabled_fg), luminance(disabled_bg));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            assert!(
                ratio >= 4.5,
                "disabled button text keeps readable contrast in {p:?}: {ratio:.2}"
            );
        }
        // Role styles keep the requested foreground and bold emphasis.
        let style = role_style(&light, Role::StatusInfo);
        assert_eq!(style.fg, role_color(&light, Role::StatusInfo));
        assert!(style.mods.contains(canvat::Mods::BOLD));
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
