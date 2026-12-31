//! What is shown: device items, colours, and Windows 11 theme palette.

use crate::hidpp::Battery;

pub type Rgb = [u8; 3];

pub const GREEN: Rgb = [0x4C, 0xD9, 0x64];
pub const YELLOW: Rgb = [0xFF, 0xB9, 0x00];
pub const RED: Rgb = [0xFF, 0x45, 0x3A];
pub const BLUE: Rgb = [0x3F, 0x9B, 0xFF];
pub const GREY: Rgb = [0x8E, 0x8E, 0x93];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn fg(self) -> Rgb {
        match self {
            Theme::Dark => [0xF5, 0xF5, 0xF7],
            Theme::Light => [0x1C, 0x1C, 0x1E],
        }
    }

    pub fn muted(self) -> Rgb {
        match self {
            Theme::Dark => [0x9A, 0x9A, 0xA2],
            Theme::Light => [0x6E, 0x6E, 0x76],
        }
    }

    pub fn track(self) -> Rgb {
        match self {
            Theme::Dark => [0xFF, 0xFF, 0xFF],
            Theme::Light => [0x00, 0x00, 0x00],
        }
    }

    /// Accent colour tuned slightly for readability on light taskbars.
    pub fn accent(self, b: Option<&Battery>) -> Rgb {
        match (self, b) {
            (_, None) => GREY,
            (Theme::Light, Some(b)) if b.charging => [0x00, 0x67, 0xC0],
            (Theme::Dark, Some(b)) if b.charging => BLUE,
            (Theme::Light, Some(b)) if b.percent > 50 => [0x10, 0x89, 0x3E],
            (Theme::Dark, Some(b)) if b.percent > 50 => GREEN,
            (Theme::Light, Some(b)) if b.percent >= 20 => [0xC6, 0x7C, 0x00],
            (Theme::Dark, Some(b)) if b.percent >= 20 => YELLOW,
            (Theme::Light, Some(_)) => [0xD1, 0x24, 0x2F],
            (Theme::Dark, Some(_)) => RED,
        }
    }
}

/// Green above 50 %, yellow 20..=50 %, red below 20 %, blue while charging,
/// grey when unknown / disconnected / asleep.
#[cfg_attr(not(test), allow(dead_code))]
pub fn colour(b: Option<&Battery>) -> Rgb {
    Theme::Dark.accent(b)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Mouse,
    Headset,
    Controller,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceItem {
    pub icon: IconKind,
    pub text: String,
    pub percent: Option<u8>,
    pub charging: bool,
    pub approx: bool,
    pub low: bool,
    pub accent: Rgb,
}

pub fn pct_text(b: Option<&Battery>) -> String {
    match b {
        None => "--".into(),
        Some(b) if b.approx => format!("~{}%", b.percent),
        Some(b) => format!("{}%", b.percent),
    }
}

pub fn device_item(icon: IconKind, b: Option<&Battery>, theme: Theme) -> DeviceItem {
    let percent = b.map(|x| x.percent);
    let charging = b.map(|x| x.charging).unwrap_or(false);
    let approx = b.map(|x| x.approx).unwrap_or(false);
    let low = b.map(|x| !x.charging && x.percent < 20).unwrap_or(false);
    DeviceItem {
        icon,
        text: pct_text(b),
        percent,
        charging,
        approx,
        low,
        accent: theme.accent(b),
    }
}

/// Device items to display given toggles, auto-hide, and taskbar theme.
#[allow(clippy::too_many_arguments)]
pub fn items(
    show_mouse: bool,
    mouse: Option<&Battery>,
    show_headset: bool,
    headset: Option<&Battery>,
    show_controller: bool,
    controller: Option<&Battery>,
    auto_hide_offline: bool,
    theme: Theme,
) -> Vec<DeviceItem> {
    let mut v = Vec::new();
    if show_mouse && (!auto_hide_offline || mouse.is_some()) {
        v.push(device_item(IconKind::Mouse, mouse, theme));
    }
    if show_headset && (!auto_hide_offline || headset.is_some()) {
        v.push(device_item(IconKind::Headset, headset, theme));
    }
    if show_controller && (!auto_hide_offline || controller.is_some()) {
        v.push(device_item(IconKind::Controller, controller, theme));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(p: u8, c: bool) -> Battery {
        Battery {
            percent: p,
            approx: false,
            charging: c,
        }
    }

    #[test]
    fn colour_thresholds() {
        assert_eq!(colour(Some(&b(100, false))), GREEN);
        assert_eq!(colour(Some(&b(51, false))), GREEN);
        assert_eq!(colour(Some(&b(50, false))), YELLOW);
        assert_eq!(colour(Some(&b(20, false))), YELLOW);
        assert_eq!(colour(Some(&b(19, false))), RED);
        assert_eq!(colour(Some(&b(0, false))), RED);
        assert_eq!(colour(Some(&b(10, true))), BLUE);
        assert_eq!(colour(Some(&b(90, true))), BLUE);
        assert_eq!(colour(None), GREY);
    }

    #[test]
    fn items_respect_toggles_and_auto_hide() {
        let v = items(true, Some(&b(85, false)), true, None, true, None, true, Theme::Dark);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].icon, IconKind::Mouse);
        assert_eq!(v[0].text, "85%");
        assert!(!v[0].low);

        let v = items(true, Some(&b(85, false)), true, None, true, Some(&b(75, false)), true, Theme::Dark);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].icon, IconKind::Controller);
        assert_eq!(v[1].text, "75%");

        let v = items(true, Some(&b(85, false)), true, None, false, None, false, Theme::Dark);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].text, "--");

        let v = items(false, None, true, Some(&b(12, false)), false, None, true, Theme::Light);
        assert_eq!(v.len(), 1);
        assert!(v[0].low);
        assert_eq!(v[0].text, "12%");
    }
}
