//! Praat-like palette (light, as in the reference figures).

use iced::widget::container;
use iced::{Color, Theme};

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

pub const PANEL: Color = rgb(0xF3, 0xF3, 0xEA);
pub const PLOT_BG: Color = Color::WHITE;
pub const WAVE: Color = rgb(0x3C, 0x3C, 0x3C);
pub const TEAL: Color = rgb(0x00, 0x6B, 0x84);
pub const TIER_FRAME: Color = rgb(0x3F, 0xC8, 0xE6);
pub const RED: Color = rgb(0xE0, 0x00, 0x00);
pub const BLUE: Color = rgb(0x00, 0x00, 0xE0);
pub const ORANGE: Color = rgb(0xC0, 0x5A, 0x00);
pub const YELLOW: Color = rgb(0xFA, 0xF2, 0x00);
pub const BAR: Color = rgb(0xC4, 0xC4, 0xC4);
pub const BAR_DARK: Color = rgb(0xA8, 0xA8, 0xA8);
pub const BAR_LINE: Color = rgb(0x80, 0x80, 0x80);
pub const TEXT: Color = rgb(0x20, 0x20, 0x20);
pub const SELECTION: Color = rgb(0xFF, 0xDA, 0xDA);
pub const ACTIVE_SELECTED: Color = rgb(0xFF, 0xD2, 0x5A);
pub const PLAYHEAD: Color = rgb(0x1E, 0x5E, 0xFF);

pub fn header(_: &Theme) -> container::Style {
    container::Style {
        background: Some(rgb(0x26, 0x26, 0x26).into()),
        text_color: Some(Color::WHITE),
        ..container::Style::default()
    }
}
