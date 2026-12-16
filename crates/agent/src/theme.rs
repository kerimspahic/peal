//! The colours, corners and type each theme draws with. Pure values: the
//! notch turns them into layers. The closed shape is black in every theme,
//! so nothing here colours the shape itself.

use crate::config::{Accent, Look, Theme};

/// A colour with its alpha, as 0xRRGGBB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fill {
    pub rgb: u32,
    pub alpha: f64,
}

impl From<u32> for Fill {
    fn from(rgb: u32) -> Self {
        solid(rgb)
    }
}

const fn solid(rgb: u32) -> Fill {
    Fill { rgb, alpha: 1.0 }
}

const fn clear(rgb: u32, alpha: f64) -> Fill {
    Fill { rgb, alpha }
}

/// What Allow is filled with: a fixed colour, or the system accent, which
/// is only known at draw time and changes with System Settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
    Fill(Fill),
    SystemAccent,
}

impl From<Fill> for Paint {
    fn from(fill: Fill) -> Self {
        Paint::Fill(fill)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub row: Fill,
    /// The hairline around a card, and between the rows of one.
    pub border: Fill,
    pub row_radius: f64,
    /// A row under the pointer, the one opened, or the keyboard's: the
    /// others lie flat on the panel.
    pub hover: Fill,
    /// The command block inside a waiting row.
    pub well: Fill,
    /// The model and the round buttons, on a row with no fill of its own.
    pub chip: Fill,
    /// Fields, and the empty part of a bar.
    pub inset: Fill,
    /// The selected tab.
    pub raised: Fill,
    pub primary: u32,
    pub secondary: u32,
    pub code: u32,
    pub waiting: u32,
    pub waiting_text: u32,
    pub working: u32,
    pub working_text: u32,
    pub done: u32,
    /// Lines an edit added and removed; a call that failed is `removed` too.
    pub added: u32,
    pub removed: u32,
    /// What the week's hand turns as the week runs out.
    pub used_up: u32,
    pub allow: Paint,
    pub allow_text: u32,
    /// `None` draws Allow and Deny as pills.
    pub button_radius: Option<f64>,
    /// Monospaced type throughout.
    pub mono: bool,
    /// Liquid Glass under the panel, below the camera line.
    pub glass: bool,
}

const HARDWARE: Palette = Palette {
    row: solid(0x1C1C1E),
    border: clear(0xFFFFFF, 0.11),
    row_radius: 12.0,
    hover: clear(0xFFFFFF, 0.08),
    well: clear(0x000000, 0.45),
    chip: clear(0xFFFFFF, 0.12),
    inset: solid(0x2C2C2E),
    raised: solid(0x3A3A3C),
    primary: 0xF5F5F7,
    secondary: 0xAEAEB2,
    code: 0xE5E5EA,
    waiting: 0xE08A66,
    waiting_text: 0xF0A07E,
    working: 0x30D158,
    working_text: 0xD1D1D6,
    done: 0x8E8E93,
    added: 0x7FD99A,
    removed: 0xF2938C,
    used_up: 0xFF453A,
    allow: Paint::Fill(solid(0xF5F5F7)),
    allow_text: 0x000000,
    button_radius: Some(8.0),
    mono: false,
    glass: false,
};

const SYSTEM: Palette = Palette {
    row: solid(0x232326),
    inset: solid(0x1A1A1C),
    raised: solid(0x3A3A3D),
    waiting: 0xFF9F0A,
    waiting_text: 0xFFB340,
    allow: Paint::SystemAccent,
    allow_text: 0xFFFFFF,
    button_radius: Some(7.0),
    ..HARDWARE
};

/// Status reads from shape and weight alone: a filled dot waits, a ring
/// works, a check is done.
const MONO: Palette = Palette {
    row: clear(0x000000, 0.0),
    border: clear(0xFFFFFF, 0.22),
    well: solid(0x141414),
    inset: solid(0x141414),
    raised: solid(0x2C2C2E),
    code: 0xD1D1D6,
    waiting: 0xFFFFFF,
    waiting_text: 0xFFFFFF,
    working: 0xAEAEB2,
    working_text: 0xAEAEB2,
    done: 0x8E8E93,
    added: 0xD1D1D6,
    removed: 0x8E8E93,
    used_up: 0xFFFFFF,
    allow: Paint::Fill(solid(0xFFFFFF)),
    ..HARDWARE
};

const TERMINAL: Palette = Palette {
    row: solid(0x0B100D),
    border: clear(0x5AF78E, 0.16),
    row_radius: 6.0,
    hover: clear(0x5AF78E, 0.09),
    well: solid(0x000000),
    chip: clear(0x5AF78E, 0.14),
    inset: solid(0x000000),
    raised: solid(0x1B241E),
    primary: 0xD7E4DA,
    secondary: 0x8FA394,
    code: 0x5AF78E,
    waiting: 0xFFB86C,
    waiting_text: 0xFFB86C,
    working: 0x5AF78E,
    working_text: 0x5AF78E,
    done: 0x6B7A70,
    added: 0x5AF78E,
    removed: 0xFF8080,
    used_up: 0xFF5555,
    allow: Paint::Fill(solid(0xFFB86C)),
    allow_text: 0x000000,
    button_radius: Some(4.0),
    mono: true,
    glass: false,
};

const GLASS: Palette = Palette {
    row: clear(0xFFFFFF, 0.08),
    row_radius: 16.0,
    well: clear(0x000000, 0.35),
    inset: clear(0x000000, 0.35),
    raised: clear(0xFFFFFF, 0.16),
    primary: 0xFFFFFF,
    secondary: 0xD1D1D8,
    waiting_text: 0xFFC2A6,
    glass: true,
    ..HARDWARE
};

/// Glass falls back to Hardware where there is no Liquid Glass to draw with.
pub fn palette(look: Look, has_glass: bool) -> Palette {
    let mut palette = match look.theme {
        Theme::Hardware => HARDWARE,
        Theme::System => SYSTEM,
        Theme::Mono => MONO,
        Theme::Terminal => TERMINAL,
        Theme::Glass if has_glass => GLASS,
        Theme::Glass => HARDWARE,
    };
    if look.accent == Accent::System {
        palette.allow = Paint::SystemAccent;
        palette.allow_text = 0xFFFFFF;
    }
    palette
}

pub fn name(theme: Theme) -> &'static str {
    match theme {
        Theme::Hardware => "Hardware",
        Theme::System => "System",
        Theme::Mono => "Mono",
        Theme::Terminal => "Terminal",
        Theme::Glass => "Glass",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(theme: Theme, accent: Accent) -> Look {
        Look { theme, accent }
    }

    #[test]
    fn glass_falls_back_to_hardware_without_liquid_glass() {
        assert!(palette(look(Theme::Glass, Accent::Theme), true).glass);
        assert_eq!(
            palette(look(Theme::Glass, Accent::Theme), false),
            palette(Look::default(), false)
        );
    }

    #[test]
    fn the_system_accent_takes_allow_in_any_theme() {
        let terminal = palette(look(Theme::Terminal, Accent::System), false);
        assert_eq!(terminal.allow, Paint::SystemAccent);
        assert!(terminal.mono);
        assert_eq!(
            palette(look(Theme::Hardware, Accent::Theme), false).allow,
            Paint::Fill(solid(0xF5F5F7))
        );
    }

    #[test]
    fn each_status_colour_is_told_apart_from_the_others() {
        for theme in Theme::ALL {
            let p = palette(look(theme, Accent::Theme), true);
            assert_ne!(p.waiting, p.working, "{theme:?}");
            assert_ne!(p.working, p.done, "{theme:?}");
        }
    }
}
