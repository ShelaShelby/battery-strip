//! Low-battery notification: when to show one. Pure logic, no OS calls.
//!
//! One notification per device each time its battery drops below
//! [`LOW`] (not while charging). It can come again only after the battery
//! was charged (charging, or back at [`RESET`] or more), so a value
//! wobbling around 19/20 % never repeats it.

use crate::hidpp::Battery;

/// Below this the strip already shows red; this is when to notify.
pub const LOW: u8 = 20;
/// The device has been charged again: the next drop below LOW notifies again.
pub const RESET: u8 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Headset,
    Controller,
}

impl Device {
    pub fn name(self) -> &'static str {
        match self {
            Device::Mouse => "Mouse",
            Device::Headset => "Headset",
            Device::Controller => "Controller",
        }
    }
}

#[derive(Debug)]
pub struct LowAlert {
    /// Per device: a drop below LOW may notify.
    armed: [bool; 3],
}

impl Default for LowAlert {
    fn default() -> Self {
        LowAlert { armed: [true; 3] }
    }
}

impl LowAlert {
    /// Feed the latest reading; true if a notification should be shown now.
    /// No reading (off, asleep, unreadable) changes nothing.
    pub fn check(&mut self, device: Device, b: Option<&Battery>) -> bool {
        let armed = &mut self.armed[device as usize];
        match b {
            None => false,
            Some(b) if b.charging || b.percent >= RESET => {
                *armed = true;
                false
            }
            Some(b) if b.percent < LOW && *armed => {
                *armed = false;
                true
            }
            Some(_) => false,
        }
    }
}

/// Title and one line of text, e.g. ("Mouse battery low", "15% left").
pub fn message(device: Device, b: &Battery) -> (String, String) {
    let pct = if b.approx {
        format!("About {}%", b.percent)
    } else {
        format!("{}%", b.percent)
    };
    (format!("{} battery low", device.name()), format!("{} left", pct))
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
    fn once_per_drop_until_charged() {
        let mut a = LowAlert::default();
        assert!(!a.check(Device::Mouse, Some(&b(50, false))));
        assert!(!a.check(Device::Mouse, Some(&b(20, false))));
        assert!(a.check(Device::Mouse, Some(&b(19, false))));
        // stays low, wobbles, goes off and comes back: no repeat
        assert!(!a.check(Device::Mouse, Some(&b(18, false))));
        assert!(!a.check(Device::Mouse, Some(&b(21, false))));
        assert!(!a.check(Device::Mouse, None));
        assert!(!a.check(Device::Mouse, Some(&b(15, false))));
        // charged: the next drop notifies again
        assert!(!a.check(Device::Mouse, Some(&b(16, true))));
        assert!(a.check(Device::Mouse, Some(&b(16, false))));
        assert!(!a.check(Device::Mouse, Some(&b(30, false))));
        assert!(a.check(Device::Mouse, Some(&b(10, false))));
    }

    #[test]
    fn devices_are_separate_and_charging_never_notifies() {
        let mut a = LowAlert::default();
        assert!(!a.check(Device::Headset, Some(&b(5, true))));
        assert!(a.check(Device::Mouse, Some(&b(5, false))));
        assert!(a.check(Device::Headset, Some(&b(5, false))));
        assert!(!a.check(Device::Headset, None));
    }

    #[test]
    fn clean_text() {
        assert_eq!(
            message(Device::Mouse, &b(15, false)),
            ("Mouse battery low".into(), "15% left".into())
        );
        let approx = Battery {
            percent: 5,
            approx: true,
            charging: false,
        };
        assert_eq!(
            message(Device::Headset, &approx),
            ("Headset battery low".into(), "About 5% left".into())
        );
    }
}
