//! Lightweight in-memory battery history for drain-rate and charge-time
//! estimates. Pure logic, no OS calls.

use crate::hidpp::Battery;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_SAMPLES: usize = 180; // ~3 hours at 1 sample/min
const MIN_DISCHARGE_SECS: u64 = 300; // 5 min before showing discharge ETA
const MIN_CHARGE_SECS: u64 = 180; // 3 min before showing charge ETA
const MAX_ESTIMATE_SECS: f64 = 200.0 * 3600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estimate {
    Discharging(Duration),
    Charging(Duration),
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    at: Instant,
    percent: u8,
    charging: bool,
}

#[derive(Debug, Default)]
pub struct DeviceHistory {
    samples: VecDeque<Sample>,
}

impl DeviceHistory {
    pub fn record(&mut self, at: Instant, b: Option<&Battery>) {
        let Some(b) = b else {
            self.samples.clear();
            return;
        };
        if let Some(last) = self.samples.back() {
            if last.charging != b.charging {
                self.samples.clear();
            } else if last.percent == b.percent && at.saturating_duration_since(last.at) < Duration::from_secs(55) {
                return;
            }
        }
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample {
            at,
            percent: b.percent,
            charging: b.charging,
        });
    }

    pub fn estimate(&self) -> Option<Estimate> {
        let first = self.samples.front()?;
        let last = self.samples.back()?;
        let elapsed = last.at.saturating_duration_since(first.at).as_secs_f64();
        if last.charging {
            if last.percent >= 100 || elapsed < MIN_CHARGE_SECS as f64 {
                return None;
            }
            let gain = last.percent.saturating_sub(first.percent);
            if gain == 0 {
                return None;
            }
            let rem = (100 - last.percent) as f64;
            let secs = (rem / gain as f64 * elapsed).clamp(60.0, MAX_ESTIMATE_SECS);
            Some(Estimate::Charging(Duration::from_secs(secs.round() as u64)))
        } else {
            if last.percent == 0 || elapsed < MIN_DISCHARGE_SECS as f64 {
                return None;
            }
            let drop = first.percent.saturating_sub(last.percent);
            // Require at least 2% drop, or 1% over 10+ minutes, to avoid noisy estimates.
            if drop == 0 || (drop == 1 && elapsed < 600.0) {
                return None;
            }
            let secs = (last.percent as f64 / drop as f64 * elapsed).clamp(60.0, MAX_ESTIMATE_SECS);
            Some(Estimate::Discharging(Duration::from_secs(secs.round() as u64)))
        }
    }
}

#[derive(Debug, Default)]
pub struct Tracker {
    pub mouse: DeviceHistory,
    pub headset: DeviceHistory,
    pub last_poll: Option<Instant>,
}

impl Tracker {
    pub fn record(&mut self, at: Instant, mouse: Option<&Battery>, headset: Option<&Battery>) {
        self.mouse.record(at, mouse);
        self.headset.record(at, headset);
        self.last_poll = Some(at);
    }
}

pub fn format_duration(d: Duration) -> String {
    let mins = (d.as_secs() + 30) / 60;
    if mins < 5 {
        "<5m".into()
    } else if mins < 60 {
        format!("~{}m", mins)
    } else {
        let h = mins / 60;
        let m = (mins % 60 / 5) * 5; // round to nearest 5m for cleaner display
        if m == 0 || h >= 24 {
            format!("~{}h", h)
        } else {
            format!("~{}h {}m", h, m)
        }
    }
}

pub fn status_line(b: Option<&Battery>, est: Option<Estimate>) -> String {
    match (b, est) {
        (None, _) => "Disconnected / asleep".into(),
        (Some(b), _) if b.charging && b.percent >= 100 => "Fully charged".into(),
        (Some(_), Some(Estimate::Charging(d))) => format!("Charging · {} to full", format_duration(d)),
        (Some(_), Some(Estimate::Discharging(d))) => format!("Discharging · {} left", format_duration(d)),
        (Some(b), None) if b.charging && b.approx => "Charging (approx.)".into(),
        (Some(b), None) if b.charging => "Charging · estimating...".into(),
        (Some(b), None) if b.approx => "Connected (approx.)".into(),
        (Some(_), None) => "Connected · estimating...".into(),
    }
}

pub fn format_ago(now: Instant, then: Option<Instant>) -> String {
    let Some(t) = then else {
        return "Waiting for poll...".into();
    };
    let s = now.saturating_duration_since(t).as_secs();
    if s < 5 {
        "Updated just now".into()
    } else if s < 60 {
        format!("Updated {}s ago", s)
    } else {
        format!("Updated {}m ago", s / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(percent: u8, charging: bool) -> Battery {
        Battery {
            percent,
            approx: false,
            charging,
        }
    }

    #[test]
    fn discharge_estimate_requires_window_and_drop() {
        let mut h = DeviceHistory::default();
        let t0 = Instant::now();
        h.record(t0, Some(&b(80, false)));
        // Too soon (2 min)
        h.record(t0 + Duration::from_secs(120), Some(&b(78, false)));
        assert_eq!(h.estimate(), None);
        // 10 min, 2% drop -> 78% left => 390 min = 6h 30m
        h.record(t0 + Duration::from_secs(600), Some(&b(78, false)));
        assert_eq!(h.estimate(), Some(Estimate::Discharging(Duration::from_secs(390 * 60))));
    }

    #[test]
    fn charge_estimate_and_state_flip_resets() {
        let mut h = DeviceHistory::default();
        let t0 = Instant::now();
        h.record(t0, Some(&b(80, false)));
        h.record(t0 + Duration::from_secs(600), Some(&b(70, false)));
        assert!(matches!(h.estimate(), Some(Estimate::Discharging(_))));
        // Plugged in -> resets history
        h.record(t0 + Duration::from_secs(660), Some(&b(70, true)));
        assert_eq!(h.estimate(), None);
        // 5 min later, +10% -> 20% remaining => 10 min
        h.record(t0 + Duration::from_secs(960), Some(&b(80, true)));
        assert_eq!(h.estimate(), Some(Estimate::Charging(Duration::from_secs(600))));
    }

    #[test]
    fn offline_clears_history() {
        let mut h = DeviceHistory::default();
        let t0 = Instant::now();
        h.record(t0, Some(&b(80, false)));
        h.record(t0 + Duration::from_secs(600), Some(&b(75, false)));
        assert!(h.estimate().is_some());
        h.record(t0 + Duration::from_secs(660), None);
        assert_eq!(h.estimate(), None);
    }

    #[test]
    fn coarse_readings_do_not_promise_an_estimate() {
        let mut pad = b(45, false);
        pad.approx = true;
        assert_eq!(status_line(Some(&pad), None), "Connected (approx.)");
        pad.charging = true;
        assert_eq!(status_line(Some(&pad), None), "Charging (approx.)");
    }

    #[test]
    fn formatting() {
        assert_eq!(format_duration(Duration::from_secs(120)), "<5m");
        assert_eq!(format_duration(Duration::from_secs(45 * 60)), "~45m");
        assert_eq!(format_duration(Duration::from_secs(380 * 60)), "~6h 20m");
        assert_eq!(format_duration(Duration::from_secs(30 * 3600)), "~30h");
        assert_eq!(
            status_line(Some(&b(80, false)), Some(Estimate::Discharging(Duration::from_secs(3600)))),
            "Discharging · ~1h left"
        );
        assert_eq!(status_line(None, None), "Disconnected / asleep");
    }
}
