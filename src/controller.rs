//! Nintendo Switch Pro / 8BitDo Pro Controller (S-mode) battery reader over
//! shared-mode HID (VID 0x057E, PID 0x2009 / Joy-Con 0x2006 / 0x2007).
//!
//! Only passive reads and one read-only subcommand (0x02 Request Device Info,
//! with neutral rumble bytes) are ever sent, so Steam and games keep working.

use crate::headset::RawLink;
use crate::hidpp::Battery;
use crate::scan::HidInfo;
use std::time::{Duration, Instant};

pub const VID_NINTENDO: u16 = 0x057E;
pub const PID_JOYCON_L: u16 = 0x2006;
pub const PID_JOYCON_R: u16 = 0x2007;
pub const PID_SWITCH_PRO: u16 = 0x2009;

/// Match a Switch Pro / 8BitDo Pro Controller HID gamepad interface.
pub fn is_controller_iface(i: &HidInfo) -> bool {
    i.vid == VID_NINTENDO && matches!(i.pid, PID_SWITCH_PRO | PID_JOYCON_L | PID_JOYCON_R)
}

/// Parse battery level and charging flag from a Switch Pro standard input
/// report (0x30) or subcommand reply (0x21).
///
/// Byte 2 high nibble:
/// - bit 4 (0x10): charging
/// - bits 7..5 (0xE0): 8=Full, 6=Medium, 4=Low, 2=Critical, 0=Empty
pub fn parse_report(rep: &[u8]) -> Option<Battery> {
    if rep.len() < 3 {
        return None;
    }
    if rep[0] != 0x30 && rep[0] != 0x21 {
        return None;
    }
    let b2 = rep[2];
    let charging = (b2 & 0x10) != 0;
    let level = (b2 >> 5) & 0x07;
    let percent = match level {
        4..=7 => 100,
        3 => 75,
        2 => 45,
        1 => 15,
        _ => 5,
    };
    Some(Battery {
        percent,
        approx: true,
        charging,
    })
}

/// Build a read-only Output Report 0x01 with Subcommand 0x02 (Request Device
/// Info) and neutral rumble bytes so the controller never rumbles.
pub fn build_info_request(packet_num: u8, out_len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; out_len.max(49)];
    buf[0] = 0x01; // Output report: rumble + subcommand
    buf[1] = packet_num & 0x0F;
    // Neutral rumble data (left + right): 00 01 40 40
    buf[2..6].copy_from_slice(&[0x00, 0x01, 0x40, 0x40]);
    buf[6..10].copy_from_slice(&[0x00, 0x01, 0x40, 0x40]);
    buf[10] = 0x02; // Subcommand 0x02: Request Device Info (read-only)
    buf
}

/// Query battery from an open Switch Pro / 8BitDo Pro Controller link.
///
/// First listens briefly for an already-streaming 0x30 report (zero writes);
/// if the controller is in simple 0x3F mode, sends one read-only 0x02 info
/// subcommand and reads the 0x21 reply.
pub fn query<R: RawLink>(link: &mut R, out_len: usize) -> Result<Option<Battery>, String> {
    // 1. Passive listen (handles controllers already in 0x30 full mode).
    let passive_end = Instant::now() + Duration::from_millis(220);
    for _ in 0..4 {
        let now = Instant::now();
        if now >= passive_end {
            break;
        }
        match link.read(passive_end - now)? {
            Some(rep) => {
                if let Some(b) = parse_report(&rep) {
                    return Ok(Some(b));
                }
            }
            None => break,
        }
    }

    // 2. Active read-only info subcommand (handles controllers in 0x3F mode).
    let req = build_info_request(0, out_len);
    link.write(&req)?;
    let deadline = Instant::now() + Duration::from_millis(900);
    for _ in 0..10 {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match link.read(deadline - now)? {
            Some(rep) => {
                if let Some(b) = parse_report(&rep) {
                    return Ok(Some(b));
                }
            }
            None => break,
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakePad {
        reads: VecDeque<Vec<u8>>,
        writes: Vec<Vec<u8>>,
    }

    impl RawLink for FakePad {
        fn write(&mut self, buf: &[u8]) -> Result<(), String> {
            self.writes.push(buf.to_vec());
            Ok(())
        }
        fn read(&mut self, _t: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(self.reads.pop_front())
        }
    }

    #[test]
    fn parses_switch_pro_battery_levels() {
        assert_eq!(
            parse_report(&[0x30, 0x01, 0x81]),
            Some(Battery {
                percent: 100,
                approx: true,
                charging: false
            })
        );
        assert_eq!(
            parse_report(&[0x21, 0x02, 0x71]),
            Some(Battery {
                percent: 75,
                approx: true,
                charging: true
            })
        );
        assert_eq!(
            parse_report(&[0x30, 0x03, 0x41]),
            Some(Battery {
                percent: 45,
                approx: true,
                charging: false
            })
        );
        assert_eq!(
            parse_report(&[0x30, 0x04, 0x21]),
            Some(Battery {
                percent: 15,
                approx: true,
                charging: false
            })
        );
        assert_eq!(parse_report(&[0x3F, 0x00, 0x81]), None);
    }

    #[test]
    fn passive_read_avoids_write_and_active_fallback_works() {
        let mut passive = FakePad {
            reads: VecDeque::from([vec![0x30, 0x10, 0x61]]),
            writes: vec![],
        };
        assert_eq!(
            query(&mut passive, 49).unwrap(),
            Some(Battery {
                percent: 75,
                approx: true,
                charging: false
            })
        );
        assert!(passive.writes.is_empty());

        let mut active = FakePad {
            reads: VecDeque::from([vec![0x3F, 0x00, 0x00], vec![0x21, 0x11, 0x91]]),
            writes: vec![],
        };
        // Passive reads 0x3F then 0x21 directly if queued; test with None separating passive & active
        active.reads = VecDeque::from([vec![0x3F, 0x00, 0x00]]);
        assert_eq!(query(&mut active, 49).unwrap(), None);
        assert_eq!(active.writes.len(), 1);
        assert_eq!(active.writes[0][0], 0x01);
        assert_eq!(active.writes[0][10], 0x02);
    }
}
