# Changelog

## 0.5.2
- Fit the flyout on narrow displays and honor all three device visibility settings.
- Hide strips on every monitor covered by a spanning fullscreen window.
- Back off repeated HID++ discovery and publish readings together after a poll.
- Include controllers in probe results and require --verbose for detailed Logitech traces.

## 0.5.1
- Fit three devices in Minimal mode and close the flyout when its strip hides.
- Retry other controller interfaces and remember the last working path.
- Skip controller history and time estimates for coarse battery readings.
- Rescan HID devices on manual refresh and coalesce pending requests.
- Optimize release builds for size.

## 0.3.3
- Fix: the headset sometimes showed a wrong, stuck value (always "H 30%")
  until the next error. G HUB talks to the same dongle and every open
  handle sees its replies; after a timeout the app redid its feature
  lookups and could take G HUB's answer as its own, so it read the
  headset's auto-sleep setting (30 minutes) as the battery. Replies are now
  matched on function and software ID too (G HUB uses 0xC/0xD, this app
  0x1), and a new battery feature lookup is only used when two lookups
  agree.
- Headset off is now recognised properly: after the dongle acknowledges a
  request and then goes silent, the app asks the dongle whether a headset
  is connected (as HeadsetControl does). Off shows grey "H --", keeps the
  cached indices and is not logged. Before, every 60 s poll logged a
  timeout and redid the lookups, which is what kept exposing the bug above.
- A repeating headset error is logged once instead of every minute.

## 0.3.2
- Low battery notification for the mouse and the headset: a Windows
  notification ("Mouse battery low" / "15% left", with the app's battery
  icon) when a battery drops below 20 % and is not charging. Once per drop:
  it comes again only after the device was charged. Off by default; turn it
  on or off with one click in the tray menu ("Low battery notification").
  Uses the tray icon's own notification, no extra code or libraries.

## 0.3.1
- Fix: clicking the taskbar made the strip vanish for up to 2 s and then
  pop back (flicker). Explorer brings the taskbar to the front on a click;
  the strip now watches Explorer's z-order changes and goes back on top at
  once, plus a few quick re-raises right after the active window changes.
- Lighter: the strip text is only rendered again when the text, size or
  outline changed (before: every 2 s and on every window switch, on every
  monitor).
- Lighter: the HID device list (which opens every HID device on the PC) is
  no longer read on every 60 s poll; only when Windows reports a device
  change, when nothing was found, or every 10 minutes. Plugging a device in
  or out now triggers a poll right away.
- Accuracy: battery values estimated from the voltage (BATTERY_VOLTAGE,
  ADC_MEASUREMENT) are shown as `~NN%`. A fully charged battery that is
  still plugged in is no longer shown in blue as "charging".
- Smaller exe: release build with LTO and stripped symbols.
- The new event hook is released on exit.
- Fix: with the G522 present, every 60 s poll ran a full HID++ rescan of all
  Logitech interfaces and device indices, because the (Centurion-read)
  headset never fills the HID++ headset slot. Later polls now only re-read
  the known mouse; the rescan runs only when the mouse is missing.

## 0.3.0
- G522 headset battery now uses the real Logitech Centurion protocol
  (HeadsetControl 4.0.0): 64-byte frames with report ID 0x50 on the FFA0
  collection (PID 0B18, interface 3), bridge lookup, battery feature 0x0104
  lookup (cached per session) and battery read. Charging (state 1/2) is
  shown blue like the mouse; headset off shows grey `H --`.
- probe.txt: "Headset probe" replaced by "Centurion probe" (every TX/RX
  frame, parsed indices, percent/state, exact error).
- Removed the PRO X 2 guess (report 0x51, FF13 collection, variants A/B/C,
  HidD_SetOutputReport fallback) and its tests.
- Mouse path unchanged.

## 0.2.0
- Headset probe for Logitech FF13/FFA0 collections, HID caps logging.

## 0.1.0
- Taskbar battery strip for Logitech mouse/headset over HID++ 2.0.
