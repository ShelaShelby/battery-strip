# Report (0.3.3)

Built without Windows or Logitech hardware; checked by unit tests and the
Windows CI only.

## Verified
- Windows CI: `cargo test --release`, `cargo build --release`, preview PNGs,
  smoke `--probe` on the runner, release `latest` republished at head.
- Protocol taken from HeadsetControl 4.0.0
  (`logitech_centurion_protocol.hpp`, `logitech_g522_lightspeed.hpp`).
- Unit tests: the worked vectors a) to f) (direct Root lookup frame, bridge
  Root lookup of 0x0104, bridge battery read, answer parse 85 % charging,
  ACK / disconnect / rejected, bad prefix / LEN 0, 1 / LEN too long), percent
  0..100 and state 1/2, at most 8 frames per request, timeout and write
  error text, index 0 = not found, cached indices (later polls send only the
  battery read), offline keeps the cache, any other error clears it, only
  the G522 FFA0 interface 3 gets Centurion frames, FF13/FFA0 never get HID++.
- Windows code type-checked and clippy-clean for x86_64-pc-windows-msvc.

## 0.3.3 fix (from the real PC's log)
- log.txt showed the headset at 84-99 % most of the time, but right after
  runs of "timeout, will redo lookups" it sometimes switched to exactly
  30 % and stayed there until the next error. HeadsetControl's captures
  show the G522 auto-sleep feature reads back 0x1E (30 min), and G HUB
  sends its requests with software ID 0xC/0xD. The lookup accepted any
  reply with the right feature index, so G HUB's lookup answer could be
  cached as the battery index.
- Unit tests: G HUB answers (software ID 0xD) interleaved with ours are
  ignored and the reading stays 85 %; two lookups that disagree are not
  cached; ACK then silence with the bridge status "no headset" is Offline
  (cache kept, status probe frame 50 23 03 00 05 01); a repeating error is
  logged once.

## Still unverified (needs the real PC)
- The G522 replies themselves (real bridge_index, battery_index, percent).

## Behaviour
- Mouse first, then one short Centurion session (open, query, close),
  shared mode so G HUB stays open. 1000 ms per read, at most 8 frames.
- Headset off (disconnect event): grey "H --", not logged as an error.

## Next step
Run "Run probe" from the tray (or `--probe`) and send probe.txt; the
"Centurion probe" section shows every frame.
