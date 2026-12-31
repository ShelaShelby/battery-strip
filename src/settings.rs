//! Small key=value settings file in %APPDATA%\battery-strip.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    Stacked,
    #[default]
    Inline,
    Minimal,
}

impl Style {
    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "stacked" => Some(Style::Stacked),
            "inline" => Some(Style::Inline),
            "minimal" | "bars" => Some(Style::Minimal),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Style::Stacked => "stacked",
            Style::Inline => "inline",
            Style::Minimal => "minimal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub show_mouse: bool,
    pub show_headset: bool,
    pub show_controller: bool,
    /// Monitor device names (e.g. \\.\DISPLAY2) where the strip is hidden.
    pub hidden_monitors: Vec<String>,
    /// Fallback placement when the tray rect is unknown: logical px from the
    /// right (or bottom) end of the taskbar, and upward shift.
    pub fallback_offset_x: i32,
    pub fallback_offset_y: i32,
    /// Windows notification when the mouse or headset battery gets low. Off by default.
    pub low_battery_alerts: bool,
    /// Visual layout on the taskbar: stacked, inline, or minimal bars.
    pub style: Style,
    /// Automatically hide a device when it is offline / asleep.
    pub auto_hide_offline: bool,
    /// Pass mouse clicks straight through to the taskbar (disables click flyout).
    pub click_through: bool,
    /// Custom per-monitor logical offsets (from far end of taskbar) saved by drag-to-reposition.
    pub monitor_offsets: Vec<(String, i32, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            show_mouse: true,
            show_headset: true,
            show_controller: true,
            hidden_monitors: vec![],
            fallback_offset_x: 140,
            fallback_offset_y: 0,
            low_battery_alerts: false,
            style: Style::Inline,
            auto_hide_offline: true,
            click_through: false,
            monitor_offsets: vec![],
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_offsets(v: &str) -> Vec<(String, i32, i32)> {
    let mut out = Vec::new();
    for entry in v.split('|') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((name, coords)) = entry.rsplit_once(':') else {
            continue;
        };
        let Some((xs, ys)) = coords.split_once(',') else {
            continue;
        };
        let (Ok(x), Ok(y)) = (xs.trim().parse::<i32>(), ys.trim().parse::<i32>()) else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() {
            out.push((name.to_string(), x.clamp(0, 8000), y.clamp(-500, 500)));
        }
    }
    out
}

fn serialize_offsets(offsets: &[(String, i32, i32)]) -> String {
    offsets
        .iter()
        .map(|(n, x, y)| format!("{}:{},{}", n, x, y))
        .collect::<Vec<_>>()
        .join("|")
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "show_mouse" => s.show_mouse = parse_bool(v).unwrap_or(s.show_mouse),
                "show_headset" => s.show_headset = parse_bool(v).unwrap_or(s.show_headset),
                "show_controller" => s.show_controller = parse_bool(v).unwrap_or(s.show_controller),
                "hidden_monitors" => s.hidden_monitors = v.split('|').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect(),
                "fallback_offset_x" => s.fallback_offset_x = v.parse::<i32>().map(|x| x.clamp(0, 4000)).unwrap_or(s.fallback_offset_x),
                "fallback_offset_y" => s.fallback_offset_y = v.parse::<i32>().map(|x| x.clamp(-500, 500)).unwrap_or(s.fallback_offset_y),
                "low_battery_alerts" => s.low_battery_alerts = parse_bool(v).unwrap_or(s.low_battery_alerts),
                "style" => s.style = Style::parse(v).unwrap_or(s.style),
                "auto_hide_offline" => s.auto_hide_offline = parse_bool(v).unwrap_or(s.auto_hide_offline),
                "click_through" => s.click_through = parse_bool(v).unwrap_or(s.click_through),
                "monitor_offsets" => s.monitor_offsets = parse_offsets(v),
                _ => {}
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        format!(
            "# Battery Strip settings\nshow_mouse={}\nshow_headset={}\nshow_controller={}\nhidden_monitors={}\n# fallback placement if the tray area cannot be read (logical px)\nfallback_offset_x={}\nfallback_offset_y={}\nlow_battery_alerts={}\nstyle={}\nauto_hide_offline={}\nclick_through={}\nmonitor_offsets={}\n",
            self.show_mouse as u8,
            self.show_headset as u8,
            self.show_controller as u8,
            self.hidden_monitors.join("|"),
            self.fallback_offset_x,
            self.fallback_offset_y,
            self.low_battery_alerts as u8,
            self.style.as_str(),
            self.auto_hide_offline as u8,
            self.click_through as u8,
            serialize_offsets(&self.monitor_offsets),
        )
    }

    pub fn monitor_enabled(&self, name: &str) -> bool {
        !self.hidden_monitors.iter().any(|m| m.eq_ignore_ascii_case(name))
    }

    pub fn toggle_monitor(&mut self, name: &str) {
        if self.monitor_enabled(name) {
            self.hidden_monitors.push(name.to_string());
        } else {
            self.hidden_monitors.retain(|m| !m.eq_ignore_ascii_case(name));
        }
    }

    pub fn monitor_offset(&self, name: &str) -> Option<(i32, i32)> {
        self.monitor_offsets
            .iter()
            .find(|(m, _, _)| m.eq_ignore_ascii_case(name))
            .map(|(_, x, y)| (*x, *y))
    }

    pub fn set_monitor_offset(&mut self, name: &str, x: i32, y: i32) {
        let x = x.clamp(0, 8000);
        let y = y.clamp(-500, 500);
        if let Some(slot) = self.monitor_offsets.iter_mut().find(|(m, _, _)| m.eq_ignore_ascii_case(name)) {
            slot.1 = x;
            slot.2 = y;
        } else {
            self.monitor_offsets.push((name.to_string(), x, y));
        }
    }

    pub fn clear_monitor_offsets(&mut self) {
        self.monitor_offsets.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let mut s = Settings {
            show_headset: false,
            fallback_offset_x: 200,
            style: Style::Inline,
            auto_hide_offline: false,
            click_through: true,
            ..Settings::default()
        };
        s.toggle_monitor(r"\\.\DISPLAY2");
        s.set_monitor_offset(r"\\.\DISPLAY1", 240, 2);
        let t = s.serialize();
        assert_eq!(Settings::parse(&t), s);
        assert_eq!(Settings::parse(""), Settings::default());
        assert!(!Settings::default().low_battery_alerts, "alerts are off until turned on");
        let on = Settings {
            low_battery_alerts: true,
            ..Settings::default()
        };
        assert_eq!(Settings::parse(&on.serialize()), on);
        assert!(Settings::parse("low_battery_alerts=1").low_battery_alerts);
        assert_eq!(
            Settings::parse("garbage\nshow_mouse=maybe\nfallback_offset_x=-5"),
            Settings {
                fallback_offset_x: 0,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn monitor_toggle_and_offsets() {
        let mut s = Settings::default();
        assert!(s.monitor_enabled(r"\\.\DISPLAY1"));
        s.toggle_monitor(r"\\.\DISPLAY1");
        assert!(!s.monitor_enabled(r"\\.\display1"));
        s.toggle_monitor(r"\\.\DISPLAY1");
        assert!(s.monitor_enabled(r"\\.\DISPLAY1"));

        assert_eq!(s.monitor_offset(r"\\.\DISPLAY2"), None);
        s.set_monitor_offset(r"\\.\DISPLAY2", 310, 0);
        assert_eq!(s.monitor_offset(r"\\.\display2"), Some((310, 0)));
        s.clear_monitor_offsets();
        assert_eq!(s.monitor_offset(r"\\.\DISPLAY2"), None);
    }
}
