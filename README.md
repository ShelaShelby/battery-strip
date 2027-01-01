# Battery Strip

A thin, always-visible strip on the Windows 11 taskbar of every monitor that
shows battery levels for a mouse, headset and one supported controller:

```
M 85%      <- mouse   (Logitech G PRO 2 LIGHTSPEED)
H 60%      <- headset (Logitech G522 LIGHTSPEED)
C ~75%     <- controller (approximate)
```

* Native Windows 11 look: crisp vector mouse & headset icons, charging
  lightning bolt, automatic light/dark taskbar theme detection, slim
  colour-coded battery progress bars (green > 50 %, yellow 20–50 %, red
  < 20 % with subtle alert pill, blue while charging), and three layouts
  (**Stacked**, **Inline**, **Minimal bars**). Stacked switches to Inline
  when all three devices are visible.
* Smart auto-hide for offline/asleep devices (on by default) and a dynamic
  system tray icon reflecting the lowest active battery level.
* Interactive by default (toggleable to click-through): click the strip for
  a Fluent-style flyout card with drain-rate / charge-time estimates, last
  updated time, and one-click refresh; right-click for settings; unlock to
  drag and save custom positions per monitor.
* Fullscreen-aware across all monitors (including borderless fullscreen
  games on non-focused monitors) with flicker-free taskbar z-order handling.
* Reads the battery over HID++ 2.0 (UNIFIED_BATTERY 0x1004, then
  BATTERY_STATUS 0x1000, BATTERY_VOLTAGE 0x1001, ADC_MEASUREMENT 0x1F20).
  Devices are opened in shared mode and only read-only queries are sent, so
  Logitech G HUB keeps working alongside.
* Logitech G522 LIGHTSPEED headset: read over the Logitech Centurion
  protocol (as in HeadsetControl 4.0.0) on the dongle's HID collection
  VID 046D PID 0B18, usage page FFA0, usage 0001, interface 3 (64-byte
  reports, ID 0x50). Each poll opens it shared, looks up the bridge and the
  battery feature 0x0104 once (cached), reads the battery and closes it.
  An offline headset is hidden by default or shown in grey when auto-hide is off.
* Supports Nintendo Switch Pro, compatible 8BitDo controllers in Switch
  mode, and Joy-Con interfaces (Nintendo VID 057E, PIDs 2009, 2006, 2007).
  The app tries the last working interface first, then checks others
  until one responds. It listens for input reports before requesting device
  info. The controller reports broad battery levels, so the app displays an
  approximate percentage and skips time estimates for it.
* Refresh from the tray or flyout rescans connected devices.
* Polls every 60 s (and at start, and right after a USB device is plugged
  in or out). Clicking the taskbar no longer hides the strip for a moment:
  it is put back above the taskbar as soon as Explorer brings the taskbar to
  the front. Tray icon menu: strip per monitor,
  mouse / headset / controller visibility, low battery notification (off by default; a
  Windows notification once when a battery drops below 20 %), start with
  Windows, refresh, run probe, open log
  folder, exit. No admin rights needed.

## Download and run

1. Download `battery-strip.exe` from the
   [latest release](../../releases/tag/latest).
2. The exe is unsigned. If Windows SmartScreen says "Windows protected your
   PC", click **More info** and then **Run anyway**.
3. Double-click it. The strip appears on the taskbar and a battery icon in the
   tray (right-click it for the menu).

## First test: probe mode (please do this first)

Open a command prompt in the folder with the exe and run:

```
battery-strip.exe --probe
```

After a few seconds a dialog says where `probe.txt` was written (next to the
exe; if that folder is not writable, `%APPDATA%\battery-strip\probe.txt`).
Please send that file. It lists every Logitech HID interface (VID/PID, usage
page, usage, interface, path), every query sent and every reply in hex, the
feature table of each device that answered, and the battery result or the
reason it failed. For every Logitech interface it also lists the HID caps
(input/output/feature report lengths and report IDs).

For the G522 the **Centurion probe** section logs every frame sent and
received (hex) for the three steps (bridge lookup, battery feature lookup,
battery read), the parsed bridge_index, battery_index, percent and charging
state, or the exact error (timeout, write error, rejected, offline). Only
these read-only requests are sent. You can also start the probe from the
tray menu ("Run probe").

## Files

* `%APPDATA%\battery-strip\settings.ini` – settings (`show_mouse`,
  `show_headset`, `show_controller`, `hidden_monitors`, `style`, `auto_hide_offline`,
  `click_through`, `low_battery_alerts`, `monitor_offsets` and fallback offsets
  `fallback_offset_x` and `fallback_offset_y` in logical pixels).
* `%APPDATA%\battery-strip\log.txt` – short log (max 200 KB, then rotated to
  `log.txt.old`).
* Start with Windows uses `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Building

```
cargo test
cargo build --release
battery-strip.exe --preview out   # software-rendered preview PNGs
```

CI (GitHub Actions, windows-latest) runs the tests, builds the release exe,
renders light/dark preview PNGs (artifact `battery-strip`), runs a smoke
probe, and republishes the `latest` release with `battery-strip.exe`.

See [REPORT.md](REPORT.md) for what is verified and what is not.
