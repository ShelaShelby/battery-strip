//! The taskbar strip application: one layered window per monitor,
//! Windows 11 theme-aware rendering, interactive click flyout, drag-to-position,
//! dynamic tray icon + menu, and background battery poller.

use super::hid::WinBackend;
use super::{data_dir, wide};
use crate::alert::{self, Device, LowAlert};
use crate::display::{self, IconKind, Theme};
use crate::hidpp::Battery;
use crate::layout::{self, Rect};
use crate::logfile;
use crate::render::{self, Canvas, FlyoutDevice};
use crate::scan::{Poller, Readings};
use crate::settings::{Settings, Style};
use crate::telemetry::{self, Tracker};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_BATTERY: u32 = WM_APP + 2;
const WM_APP_RELAYOUT: u32 = WM_APP + 3;
/// Put the strips back on top of the taskbar (z-order only, after checking fullscreen).
const WM_APP_RAISE: u32 = WM_APP + 4;
const TIMER_TICK: usize = 1;
const TICK_MS: u32 = 2000;
/// Short burst of re-raises when Explorer brings the taskbar to the front.
const TIMER_RAISE: usize = 2;
const RAISE_MS: u32 = 35;
const RAISE_TIMES: u32 = 4;
const POLL: Duration = Duration::from_secs(60);
/// Refresh the HID list on manual refresh, when Windows reports a device change,
/// when nothing was found, or at the latest after this long.
const REENUMERATE: Duration = Duration::from_secs(600);

const WM_DEVICECHANGE_MSG: u32 = 0x0219;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const DBT_DEVNODES_CHANGED_W: usize = 0x0007;
const EVENT_OBJECT_REORDER_ID: u32 = 0x8004;

static RAISE_PENDING: AtomicBool = AtomicBool::new(false);
static RAISE_LEFT: AtomicU32 = AtomicU32::new(0);

const CMD_MOUSE: u32 = 10;
const CMD_HEADSET: u32 = 11;
const CMD_CONTROLLER: u32 = 17;
const CMD_AUTOSTART: u32 = 12;
const CMD_REFRESH: u32 = 13;
const CMD_LOGDIR: u32 = 14;
const CMD_PROBE: u32 = 15;
const CMD_ALERTS: u32 = 16;
const CMD_STYLE_STACKED: u32 = 20;
const CMD_STYLE_INLINE: u32 = 21;
const CMD_STYLE_MINIMAL: u32 = 22;
const CMD_AUTO_HIDE: u32 = 23;
const CMD_CLICK_THROUGH: u32 = 24;
const CMD_DRAG_UNLOCK: u32 = 25;
const CMD_RESET_POS: u32 = 26;
const CMD_EXIT: u32 = 99;
const CMD_MONITOR0: u32 = 100;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "BatteryStrip";
const THEME_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main_hwnd() -> HWND {
    MAIN_HWND.load(Ordering::SeqCst) as HWND
}

struct Monitor {
    handle: HMONITOR,
    rect: Rect,
    work: Rect,
    name: String,
    dpi: u32,
}

struct Taskbar {
    rect: Rect,
    tray: Option<Rect>,
    monitor: HMONITOR,
}

struct Strip {
    name: String,
    hwnd: HWND,
    monitor: HMONITOR,
    dpi: u32,
    rect: Rect,
    shown: bool,
    hovered: bool,
    tracking_mouse: bool,
    key: String,
    canvas: Option<(String, Canvas)>,
}

struct DragState {
    strip_hwnd: HWND,
    monitor_name: String,
    start_cursor: (i32, i32),
    start_rect: Rect,
    tb_rect: Rect,
    mon_rect: Rect,
    dpi: u32,
}

struct Flyout {
    hwnd: HWND,
    shown: bool,
    anchor_strip: HWND,
    dpi: u32,
    refresh_rect: Rect,
    refresh_hovered: bool,
}

struct App {
    hwnd: HWND,
    hinst: HINSTANCE,
    font: Option<fontdue::Font>,
    settings: Settings,
    settings_path: PathBuf,
    log_path: PathBuf,
    shared: Arc<Mutex<Readings>>,
    wake: mpsc::SyncSender<()>,
    readings: Readings,
    tracker: Tracker,
    theme: Theme,
    strips: Vec<Strip>,
    monitors: Vec<(String, bool)>,
    icon: HICON,
    flyout: Flyout,
    drag_unlocked: bool,
    drag: Option<DragState>,
    reorder_hook: HWINEVENTHOOK,
    hooked_pid: u32,
    alerts: LowAlert,
}

fn hook_is_null(h: HWINEVENTHOOK) -> bool {
    h == unsafe { std::mem::zeroed() }
}

fn taskbar_theme() -> Theme {
    let k = wide(THEME_KEY);
    let v = wide("SystemUsesLightTheme");
    let mut val: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut val as *mut u32 as *mut _,
            &mut size,
        )
    };
    if ok == ERROR_SUCCESS && val == 1 {
        Theme::Light
    } else {
        Theme::Dark
    }
}

fn explorer_pid() -> u32 {
    let tb = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    if tb.is_null() {
        return 0;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(tb, &mut pid) };
    pid
}

fn rect_of(r: &RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn window_rect(h: HWND) -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(h, &mut r) } == 0 {
        None
    } else {
        Some(rect_of(&r))
    }
}

fn extended_frame_rect(h: HWND) -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr == 0 {
        Some(rect_of(&r))
    } else {
        window_rect(h)
    }
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

unsafe extern "system" fn enum_monitor(h: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
    let v = &mut *(data as *mut Vec<Monitor>);
    let mut mi: MONITORINFOEXW = std::mem::zeroed();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
        let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
            dx = 96;
        }
        v.push(Monitor {
            handle: h,
            rect: rect_of(&mi.monitorInfo.rcMonitor),
            work: rect_of(&mi.monitorInfo.rcWork),
            name: String::from_utf16_lossy(&mi.szDevice[..n]),
            dpi: dx,
        });
    }
    1
}

fn monitors() -> Vec<Monitor> {
    let mut v: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor),
            &mut v as *mut Vec<Monitor> as LPARAM,
        )
    };
    v
}

unsafe extern "system" fn enum_secondary(h: HWND, data: LPARAM) -> BOOL {
    if class_name(h) == "Shell_SecondaryTrayWnd" {
        let v = &mut *(data as *mut Vec<HWND>);
        v.push(h);
    }
    1
}

fn taskbars() -> Vec<Taskbar> {
    let mut hwnds = Vec::new();
    let primary = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    if !primary.is_null() {
        hwnds.push(primary);
    }
    let mut sec: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(enum_secondary), &mut sec as *mut Vec<HWND> as LPARAM) };
    hwnds.extend(sec);
    let mut out = Vec::new();
    for h in hwnds {
        let Some(rect) = window_rect(h) else { continue };
        let notify = unsafe { FindWindowExW(h, std::ptr::null_mut(), wide("TrayNotifyWnd").as_ptr(), std::ptr::null()) };
        let tray = if notify.is_null() { None } else { window_rect(notify) };
        let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        out.push(Taskbar { rect, tray, monitor });
    }
    out
}

fn covers_monitor(r: &Rect, mon: &Rect) -> bool {
    const TOL: i32 = 2;
    r.l <= mon.l + TOL && r.t <= mon.t + TOL && r.r >= mon.r - TOL && r.b >= mon.b - TOL
}

struct FsScan<'a> {
    monitors: &'a [Monitor],
    own: &'a [HWND],
    fs_mons: Vec<HMONITOR>,
}

fn is_shell_or_ignored_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ForegroundStaging"
            | "MultitaskingViewFrame"
            | "EdgeUiInputTopWndClass"
    )
}

unsafe extern "system" fn enum_fullscreen_win(h: HWND, data: LPARAM) -> BOOL {
    let scan = &mut *(data as *mut FsScan);
    if scan.own.contains(&h) || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || is_cloaked(h) {
        return 1;
    }
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if (ex & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0 {
        return 1;
    }
    let cls = class_name(h);
    if is_shell_or_ignored_class(&cls) {
        return 1;
    }
    let Some(r) = extended_frame_rect(h) else {
        return 1;
    };
    if r.w() < 320 || r.h() < 240 {
        return 1;
    }
    scan.mark_covered(&r);
    1
}

impl FsScan<'_> {
    fn mark_covered(&mut self, frame: &Rect) {
        for m in self.monitors {
            if covers_monitor(frame, &m.rect) && !self.fs_mons.contains(&m.handle) {
                self.fs_mons.push(m.handle);
            }
        }
    }
}

/// Monitors currently covered by any fullscreen or borderless-fullscreen app
/// (including games on a non-focused monitor), plus `all` for exclusive D3D
/// fullscreen / presentation mode.
fn fullscreen_monitors(own: &[HWND], monitors: &[Monitor]) -> (Vec<HMONITOR>, bool) {
    let mut st: QUERY_USER_NOTIFICATION_STATE = 0;
    let all = unsafe { SHQueryUserNotificationState(&mut st) } == 0 && (st == QUNS_RUNNING_D3D_FULL_SCREEN || st == QUNS_PRESENTATION_MODE);
    let mut scan = FsScan {
        monitors,
        own,
        fs_mons: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_fullscreen_win), &mut scan as *mut FsScan as LPARAM);
    }
    (scan.fs_mons, all)
}

fn present(hwnd: HWND, c: &Canvas, x: i32, y: i32) -> bool {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = c.w as i32;
        bmi.bmiHeader.biHeight = -(c.h as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut ok = false;
        if !bmp.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(c.px.as_ptr(), bits as *mut u8, c.px.len());
            let old = SelectObject(mem, bmp);
            let pt = POINT { x, y };
            let size = SIZE {
                cx: c.w as i32,
                cy: c.h as i32,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            ok = UpdateLayeredWindow(hwnd, screen, &pt, &size, mem, &src, 0, &blend, ULW_ALPHA) != 0;
            SelectObject(mem, old);
            DeleteObject(bmp);
        }
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok
    }
}

fn make_icon(mouse: Option<Battery>, headset: Option<Battery>, controller: Option<Battery>) -> HICON {
    let s = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let px = render::render_tray_icon(s as u32, mouse, headset, controller);
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = s;
        bmi.bmiHeader.biHeight = -s;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), dc);
        if color.is_null() || bits.is_null() {
            return LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let mask_bits = vec![0u8; (((s + 15) / 16) * 2 * s) as usize];
        let mask = CreateBitmap(s, s, 1, 1, mask_bits.as_ptr() as *const _);
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(color);
        DeleteObject(mask);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

fn set_wstr(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

fn autostart_enabled() -> bool {
    let k = wide(RUN_KEY);
    let n = wide(RUN_NAME);
    let mut size = 0u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) == ERROR_SUCCESS
    }
}

fn set_autostart(on: bool) -> Result<(), String> {
    let k = wide(RUN_KEY);
    let n = wide(RUN_NAME);
    let r = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let v = wide(&format!("\"{}\"", exe.display()));
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ptr(),
                REG_SZ,
                v.as_ptr() as *const _,
                (v.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) }
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("registry error {}", r))
    }
}

pub(super) fn fmt_reading(b: Option<&Battery>) -> String {
    match b {
        Some(b) => format!(
            "{}%{}{}",
            b.percent,
            if b.approx { " (approx.)" } else { "" },
            if b.charging { " charging" } else { "" }
        ),
        None => "--".into(),
    }
}

fn fmt_tip_reading(b: Option<&Battery>, est: Option<telemetry::Estimate>) -> String {
    let base = fmt_reading(b);
    match est {
        Some(telemetry::Estimate::Discharging(d)) => format!("{} ({} left)", base, telemetry::format_duration(d)),
        Some(telemetry::Estimate::Charging(d)) => format!("{} ({} to full)", base, telemetry::format_duration(d)),
        None => base,
    }
}

impl App {
    fn log(&self, s: String) {
        logfile::append(&self.log_path, &[s]);
    }

    fn save_settings(&self) {
        if let Err(e) = std::fs::write(&self.settings_path, self.settings.serialize()) {
            self.log(format!("saving settings failed: {}", e));
        }
    }

    fn own_windows(&self) -> Vec<HWND> {
        let mut v: Vec<HWND> = self.strips.iter().map(|s| s.hwnd).collect();
        if !self.flyout.hwnd.is_null() {
            v.push(self.flyout.hwnd);
        }
        v.push(self.hwnd);
        v
    }

    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.icon;
        let tip = format!(
            "Battery Strip\nMouse {}\nHeadset {}\nController {}",
            fmt_tip_reading(self.readings.mouse.as_ref(), self.tracker.mouse.estimate()),
            fmt_tip_reading(self.readings.headset.as_ref(), self.tracker.headset.estimate()),
            fmt_reading(self.readings.controller.as_ref())
        );
        set_wstr(&mut nid.szTip, &tip);
        nid
    }

    fn add_tray(&self) {
        let nid = self.tray_data();
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    fn rebuild_tray_icon(&mut self) {
        let new_icon = make_icon(self.readings.mouse, self.readings.headset, self.readings.controller);
        let old = std::mem::replace(&mut self.icon, new_icon);
        self.update_tray();
        if !old.is_null() {
            unsafe { DestroyIcon(old) };
        }
    }

    fn notify(&self, title: &str, text: &str) {
        let mut nid = self.tray_data();
        nid.uFlags |= NIF_INFO;
        set_wstr(&mut nid.szInfoTitle, title);
        set_wstr(&mut nid.szInfo, text);
        nid.dwInfoFlags = NIIF_USER;
        nid.hBalloonIcon = self.icon;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    fn check_low(&mut self) {
        if !self.settings.low_battery_alerts {
            return;
        }
        for (device, b) in [
            (Device::Mouse, self.readings.mouse),
            (Device::Headset, self.readings.headset),
            (Device::Controller, self.readings.controller),
        ] {
            if self.alerts.check(device, b.as_ref()) {
                if let Some(b) = b {
                    let (title, text) = alert::message(device, &b);
                    self.notify(&title, &text);
                }
            }
        }
    }

    fn update_tray(&self) {
        let nid = self.tray_data();
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
                Shell_NotifyIconW(NIM_ADD, &nid);
            }
        }
    }

    fn sync_strip_exstyle(&self, hwnd: HWND) {
        let click_through = self.settings.click_through && !self.drag_unlocked;
        unsafe {
            let cur = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let want = if click_through {
                cur | WS_EX_TRANSPARENT
            } else {
                cur & !WS_EX_TRANSPARENT
            };
            if cur != want {
                SetWindowLongW(hwnd, GWL_EXSTYLE, want as i32);
            }
        }
    }

    fn strip_for(&mut self, name: &str, monitor: HMONITOR, dpi: u32) -> Option<usize> {
        if let Some(i) = self.strips.iter().position(|s| s.name == name) {
            self.strips[i].monitor = monitor;
            self.strips[i].dpi = dpi;
            self.sync_strip_exstyle(self.strips[i].hwnd);
            return Some(i);
        }
        let mut ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if self.settings.click_through && !self.drag_unlocked {
            ex |= WS_EX_TRANSPARENT;
        }
        let cls = wide("BatteryStripBar");
        let title = wide("Battery Strip");
        let h = unsafe {
            CreateWindowExW(
                ex,
                cls.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                self.hinst,
                std::ptr::null(),
            )
        };
        if h.is_null() {
            self.log(format!("CreateWindowEx failed: {}", unsafe { GetLastError() }));
            return None;
        }
        self.strips.push(Strip {
            name: name.to_string(),
            hwnd: h,
            monitor,
            dpi,
            rect: Rect::default(),
            shown: false,
            hovered: false,
            tracking_mouse: false,
            key: String::new(),
            canvas: None,
        });
        Some(self.strips.len() - 1)
    }

    fn hide(&mut self, i: usize) {
        if self.flyout.anchor_strip == self.strips[i].hwnd {
            self.hide_flyout();
        }
        let s = &mut self.strips[i];
        if s.shown {
            unsafe { ShowWindow(s.hwnd, SW_HIDE) };
            s.shown = false;
            s.hovered = false;
            s.tracking_mouse = false;
        }
    }

    fn hide_flyout(&mut self) {
        if self.flyout.shown && !self.flyout.hwnd.is_null() {
            unsafe { ShowWindow(self.flyout.hwnd, SW_HIDE) };
            self.flyout.shown = false;
            self.flyout.refresh_hovered = false;
        }
    }

    fn show_or_toggle_flyout(&mut self, strip_hwnd: HWND) {
        if self.flyout.shown && self.flyout.anchor_strip == strip_hwnd {
            self.hide_flyout();
            return;
        }
        let Some(strip) = self.strips.iter().find(|s| s.hwnd == strip_hwnd) else {
            return;
        };
        let strip_rect = strip.rect;
        let strip_mon = strip.monitor;
        let dpi = strip.dpi;
        self.flyout.anchor_strip = strip_hwnd;
        self.flyout.dpi = dpi;
        self.flyout.refresh_hovered = false;
        self.render_and_place_flyout(strip_rect, strip_mon, dpi, true);
    }

    fn render_and_place_flyout(&mut self, strip_rect: Rect, strip_mon: HMONITOR, dpi: u32, activate: bool) {
        let Some(font) = self.font.as_ref() else {
            return;
        };
        if self.flyout.hwnd.is_null() {
            return;
        }
        let m_status = telemetry::status_line(self.readings.mouse.as_ref(), self.tracker.mouse.estimate());
        let h_status = telemetry::status_line(self.readings.headset.as_ref(), self.tracker.headset.estimate());
        let c_status = telemetry::status_line(self.readings.controller.as_ref(), None);
        let ago = telemetry::format_ago(Instant::now(), self.tracker.last_poll);
        let devs = flyout_devices(&self.settings, self.readings, [&m_status, &h_status, &c_status]);
        if devs.is_empty() {
            self.hide_flyout();
            return;
        }

        // Place flyout neatly above (or below) the strip, clamped inside monitor work area.
        let mons = monitors();
        let work = mons
            .iter()
            .find(|m| m.handle == strip_mon)
            .map(|m| m.work)
            .unwrap_or(Rect::new(0, 0, 1920, 1080));
        let dpi = render::fit_flyout_dpi(dpi, work.w());
        let (canvas, refresh_rect) = render::render_flyout(font, &devs, &ago, self.theme, dpi, self.flyout.refresh_hovered);
        self.flyout.refresh_rect = refresh_rect;
        let gap = layout::scale(8, dpi);
        let fw = canvas.w as i32;
        let fh = canvas.h as i32;
        let cx = (strip_rect.l + strip_rect.r) / 2;
        let x = flyout_left(cx, fw, work, gap);
        let y = if strip_rect.t - fh - gap >= work.t {
            strip_rect.t - fh - gap
        } else {
            (strip_rect.b + gap).min(work.b - fh - gap).max(work.t)
        };
        present(self.flyout.hwnd, &canvas, x, y);
        unsafe {
            SetWindowPos(
                self.flyout.hwnd,
                HWND_TOPMOST,
                x,
                y,
                fw,
                fh,
                SWP_SHOWWINDOW | if activate { 0 } else { SWP_NOACTIVATE },
            );
            if activate {
                SetForegroundWindow(self.flyout.hwnd);
            }
        }
        self.flyout.shown = true;
    }

    fn update_flyout_if_open(&mut self) {
        if !self.flyout.shown {
            return;
        }
        let anchor = self.flyout.anchor_strip;
        if let Some(s) = self.strips.iter().find(|s| s.hwnd == anchor && s.shown) {
            let (r, m, d) = (s.rect, s.monitor, s.dpi);
            self.render_and_place_flyout(r, m, d, false);
        } else {
            self.hide_flyout();
        }
    }

    /// Put visible strips back above the taskbar ONLY on monitors that are
    /// NOT covered by a fullscreen app/game. If a monitor went fullscreen,
    /// hide its strip immediately instead of raising it.
    fn raise_strips(&mut self) {
        let own = self.own_windows();
        let (fs_mons, fs_all) = fullscreen_monitors(&own, &monitors());
        for i in 0..self.strips.len() {
            if !self.strips[i].shown {
                continue;
            }
            if fs_all || fs_mons.contains(&self.strips[i].monitor) {
                self.hide(i);
                continue;
            }
            let hwnd = self.strips[i].hwnd;
            unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            };
        }
        if fs_all {
            self.hide_flyout();
        }
    }

    fn ensure_reorder_hook(&mut self) {
        let pid = explorer_pid();
        if pid == 0 || (pid == self.hooked_pid && !hook_is_null(self.reorder_hook)) {
            return;
        }
        unsafe {
            if !hook_is_null(self.reorder_hook) {
                UnhookWinEvent(self.reorder_hook);
            }
            self.reorder_hook = SetWinEventHook(
                EVENT_OBJECT_REORDER_ID,
                EVENT_OBJECT_REORDER_ID,
                std::ptr::null_mut(),
                Some(on_reorder),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }
        if hook_is_null(self.reorder_hook) {
            self.hooked_pid = 0;
        } else {
            self.hooked_pid = pid;
            self.log(format!("watching taskbar z-order (Explorer pid {})", pid));
        }
    }

    fn refresh(&mut self) {
        if self.drag.is_some() {
            return;
        }
        self.ensure_reorder_hook();
        self.theme = taskbar_theme();
        let mons = monitors();
        let tbs = taskbars();
        let own = self.own_windows();
        let (fs_mons, fs_all) = fullscreen_monitors(&own, &mons);
        self.monitors = mons
            .iter()
            .map(|m| (m.name.clone(), self.settings.monitor_enabled(&m.name)))
            .collect();
        // Drop strips of monitors that disappeared.
        let mut k = 0;
        while k < self.strips.len() {
            if mons.iter().any(|m| m.name == self.strips[k].name) {
                k += 1;
            } else {
                let s = self.strips.remove(k);
                unsafe { DestroyWindow(s.hwnd) };
            }
        }
        // During the very first poll (before any reading arrives), show placeholders
        // so the user immediately sees the strip is running.
        let auto_hide = self.settings.auto_hide_offline && self.tracker.last_poll.is_some();
        let items = display::items(
            self.settings.show_mouse,
            self.readings.mouse.as_ref(),
            self.settings.show_headset,
            self.readings.headset.as_ref(),
            self.settings.show_controller,
            self.readings.controller.as_ref(),
            auto_hide,
            self.theme,
        );
        for m in &mons {
            let tb = tbs.iter().find(|t| t.monitor == m.handle);
            let want = self.settings.monitor_enabled(&m.name)
                && tb.is_some()
                && !fs_all
                && !fs_mons.contains(&m.handle)
                && !items.is_empty()
                && self.font.is_some();
            let Some(i) = self.strip_for(&m.name, m.handle, m.dpi) else {
                continue;
            };
            if !want {
                self.hide(i);
                continue;
            }
            let tb = tb.unwrap();
            let Some(vis) = layout::visible_taskbar(&tb.rect, &m.rect) else {
                self.hide(i);
                continue;
            };
            let horizontal = layout::edge(&vis, &m.rect).horizontal();
            let thickness = if horizontal { vis.h() } else { vis.w() };
            let box_h = if horizontal {
                thickness as u32
            } else {
                layout::scale(48, m.dpi).max(24) as u32
            };
            let hovered = self.strips[i].hovered;
            let render_key = format!(
                "{:?}|{:?}|{:?}|{}|{}|{}|{}",
                items, self.settings.style, self.theme, box_h, m.dpi, hovered, self.drag_unlocked
            );
            let canvas = match self.strips[i].canvas.take() {
                Some((k, c)) if k == render_key => c,
                _ => match self.font.as_ref() {
                    Some(font) => render::render_strip(
                        font,
                        &items,
                        self.settings.style,
                        self.theme,
                        box_h,
                        m.dpi,
                        hovered,
                        self.drag_unlocked,
                    ),
                    None => {
                        self.hide(i);
                        continue;
                    }
                },
            };
            let custom_off = self.settings.monitor_offset(&m.name);
            let (tray_arg, off_logical) = match custom_off {
                Some(off) => (None, off),
                None => (tb.tray.as_ref(), (self.settings.fallback_offset_x, self.settings.fallback_offset_y)),
            };
            let off = (layout::scale(off_logical.0, m.dpi), layout::scale(off_logical.1, m.dpi));
            let Some(p) = layout::place(
                &tb.rect,
                &m.rect,
                tray_arg,
                canvas.w as i32,
                canvas.h as i32,
                layout::scale(6, m.dpi),
                off,
            ) else {
                self.hide(i);
                continue;
            };
            let key = format!("{}|{:?}", render_key, p.rect);
            let s = &mut self.strips[i];
            s.rect = p.rect;
            if s.key != key || !s.shown {
                if present(s.hwnd, &canvas, p.rect.l, p.rect.t) {
                    s.key = key;
                } else {
                    s.key.clear();
                }
                if !s.shown {
                    unsafe { ShowWindow(s.hwnd, SW_SHOWNOACTIVATE) };
                    s.shown = true;
                }
            }
            unsafe {
                SetWindowPos(
                    s.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            };
            s.canvas = Some((render_key, canvas));
        }
        if fs_all {
            self.hide_flyout();
        } else {
            self.update_flyout_if_open();
        }
    }

    fn take_readings(&mut self) {
        let r = match self.shared.lock() {
            Ok(g) => *g,
            Err(p) => *p.into_inner(),
        };
        let changed = r != self.readings;
        self.readings = r;
        self.tracker.record(Instant::now(), r.mouse.as_ref(), r.headset.as_ref());
        if changed {
            self.rebuild_tray_icon();
        } else {
            self.update_tray();
        }
        self.check_low();
        self.refresh();
    }

    fn start_drag(&mut self, strip_hwnd: HWND) {
        let Some(strip) = self.strips.iter().find(|s| s.hwnd == strip_hwnd) else {
            return;
        };
        let mons = monitors();
        let tbs = taskbars();
        let Some(mon) = mons.iter().find(|m| m.handle == strip.monitor) else {
            return;
        };
        let Some(tb) = tbs.iter().find(|t| t.monitor == strip.monitor) else {
            return;
        };
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut pt);
            SetCapture(strip_hwnd);
        }
        self.drag = Some(DragState {
            strip_hwnd,
            monitor_name: strip.name.clone(),
            start_cursor: (pt.x, pt.y),
            start_rect: strip.rect,
            tb_rect: tb.rect,
            mon_rect: mon.rect,
            dpi: mon.dpi,
        });
    }

    fn move_drag(&mut self) {
        let Some(d) = self.drag.as_ref() else {
            return;
        };
        let mut pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut pt) };
        let dx = pt.x - d.start_cursor.0;
        let dy = pt.y - d.start_cursor.1;
        let w = d.start_rect.w();
        let h = d.start_rect.h();
        let vis = layout::visible_taskbar(&d.tb_rect, &d.mon_rect).unwrap_or(d.tb_rect);
        let nx = (d.start_rect.l + dx).clamp(vis.l, (vis.r - w).max(vis.l));
        let ny = (d.start_rect.t + dy).clamp(vis.t, (vis.b - h).max(vis.t));
        unsafe {
            SetWindowPos(
                d.strip_hwnd,
                HWND_TOPMOST,
                nx,
                ny,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
        if let Some(s) = self.strips.iter_mut().find(|s| s.hwnd == d.strip_hwnd) {
            s.rect = Rect::new(nx, ny, nx + w, ny + h);
        }
    }

    fn end_drag(&mut self) {
        let Some(d) = self.drag.take() else {
            return;
        };
        unsafe { ReleaseCapture() };
        let Some(s) = self.strips.iter().find(|s| s.hwnd == d.strip_hwnd) else {
            return;
        };
        let vis = layout::visible_taskbar(&d.tb_rect, &d.mon_rect).unwrap_or(d.tb_rect);
        let dpi = d.dpi.max(96) as i64;
        let unscale = |px: i32| ((px as i64 * 96 + dpi / 2) / dpi) as i32;
        let e = layout::edge(&vis, &d.mon_rect);
        let (ox, oy) = if e.horizontal() {
            let from_right = (vis.r - s.rect.r).max(0);
            let center_y = vis.t + (vis.h() - s.rect.h()) / 2;
            let shift_up = center_y - s.rect.t;
            (unscale(from_right), unscale(shift_up))
        } else {
            let from_bottom = (vis.b - s.rect.b).max(0);
            let center_x = vis.l + (vis.w() - s.rect.w()) / 2;
            let shift_left = center_x - s.rect.l;
            (unscale(from_bottom), unscale(shift_left))
        };
        self.settings.set_monitor_offset(&d.monitor_name, ox, oy);
        self.save_settings();
        self.refresh();
    }

    fn menu_items(&self) -> Vec<(u32, String, bool)> {
        let mut v = Vec::new();
        for (i, (name, on)) in self.monitors.iter().enumerate() {
            v.push((
                CMD_MONITOR0 + i as u32,
                format!("Strip on monitor {} ({})", i + 1, name.trim_start_matches(r"\\.\")),
                *on,
            ));
        }
        v.push((0, String::new(), false));
        v.push((
            CMD_MOUSE,
            format!("Show mouse  ({})", fmt_reading(self.readings.mouse.as_ref())),
            self.settings.show_mouse,
        ));
        v.push((
            CMD_HEADSET,
            format!("Show headset  ({})", fmt_reading(self.readings.headset.as_ref())),
            self.settings.show_headset,
        ));
        v.push((
            CMD_CONTROLLER,
            format!("Show controller  ({})", fmt_reading(self.readings.controller.as_ref())),
            self.settings.show_controller,
        ));
        v.push((CMD_AUTO_HIDE, "Auto-hide offline devices".into(), self.settings.auto_hide_offline));
        v.push((
            CMD_ALERTS,
            format!("Low battery notification (below {}%)", alert::LOW),
            self.settings.low_battery_alerts,
        ));
        v.push((0, String::new(), false));
        v.push((CMD_STYLE_STACKED, "Layout: Stacked".into(), self.settings.style == Style::Stacked));
        v.push((CMD_STYLE_INLINE, "Layout: Inline".into(), self.settings.style == Style::Inline));
        v.push((
            CMD_STYLE_MINIMAL,
            "Layout: Minimal bars".into(),
            self.settings.style == Style::Minimal,
        ));
        v.push((0, String::new(), false));
        v.push((
            CMD_CLICK_THROUGH,
            "Click-through mode (disable flyout)".into(),
            self.settings.click_through,
        ));
        v.push((CMD_DRAG_UNLOCK, "Unlock && drag strip position".into(), self.drag_unlocked));
        if !self.settings.monitor_offsets.is_empty() {
            v.push((CMD_RESET_POS, "Reset custom strip positions".into(), false));
        }
        v.push((0, String::new(), false));
        v.push((CMD_AUTOSTART, "Start with Windows".into(), autostart_enabled()));
        v.push((CMD_REFRESH, "Refresh now".into(), false));
        v.push((CMD_PROBE, "Run probe (writes probe.txt)".into(), false));
        v.push((CMD_LOGDIR, "Open log folder".into(), false));
        v.push((0, String::new(), false));
        v.push((CMD_EXIT, "Exit".into(), false));
        v
    }

    fn command(&mut self, cmd: u32) -> bool {
        match cmd {
            CMD_MOUSE => {
                self.settings.show_mouse = !self.settings.show_mouse;
                self.save_settings();
            }
            CMD_HEADSET => {
                self.settings.show_headset = !self.settings.show_headset;
                self.save_settings();
            }
            CMD_CONTROLLER => {
                self.settings.show_controller = !self.settings.show_controller;
                self.save_settings();
            }
            CMD_AUTO_HIDE => {
                self.settings.auto_hide_offline = !self.settings.auto_hide_offline;
                self.save_settings();
            }
            CMD_ALERTS => {
                self.settings.low_battery_alerts = !self.settings.low_battery_alerts;
                self.alerts = LowAlert::default();
                self.save_settings();
            }
            CMD_STYLE_STACKED => {
                self.settings.style = Style::Stacked;
                self.save_settings();
            }
            CMD_STYLE_INLINE => {
                self.settings.style = Style::Inline;
                self.save_settings();
            }
            CMD_STYLE_MINIMAL => {
                self.settings.style = Style::Minimal;
                self.save_settings();
            }
            CMD_CLICK_THROUGH => {
                self.settings.click_through = !self.settings.click_through;
                if self.settings.click_through {
                    self.hide_flyout();
                }
                self.save_settings();
            }
            CMD_DRAG_UNLOCK => {
                self.drag_unlocked = !self.drag_unlocked;
                if self.drag_unlocked {
                    self.hide_flyout();
                }
            }
            CMD_RESET_POS => {
                self.settings.clear_monitor_offsets();
                self.save_settings();
            }
            CMD_AUTOSTART => {
                if let Err(e) = set_autostart(!autostart_enabled()) {
                    self.log(format!("autostart change failed: {}", e));
                }
            }
            CMD_REFRESH => {
                let _ = self.wake.try_send(());
            }
            CMD_PROBE => {
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(e) = std::process::Command::new(exe).arg("--probe").spawn() {
                        self.log(format!("starting probe failed: {}", e));
                    }
                }
            }
            CMD_LOGDIR => {
                let dir = data_dir();
                let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
            }
            CMD_EXIT => return true,
            c if c >= CMD_MONITOR0 => {
                if let Some((name, _)) = self.monitors.get((c - CMD_MONITOR0) as usize).cloned() {
                    self.settings.toggle_monitor(&name);
                    self.save_settings();
                }
            }
            _ => {}
        }
        self.refresh();
        false
    }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| match c.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

fn show_menu(h: HWND) {
    with_app(|a| a.hide_flyout());
    let Some(items) = with_app(|a| a.menu_items()) else {
        return;
    };
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (id, text, checked) in &items {
            if *id == 0 {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            } else {
                let t = wide(text);
                AppendMenuW(
                    menu,
                    MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED },
                    *id as usize,
                    t.as_ptr(),
                );
            }
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(h);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            h,
            std::ptr::null(),
        );
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if cmd > 0 && with_app(|a| a.command(cmd as u32)) == Some(true) {
            DestroyWindow(h);
        }
    }
}

unsafe extern "system" fn main_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let tbc = TASKBAR_CREATED.load(Ordering::SeqCst);
    match msg {
        WM_APP_TRAY => {
            let ev = (l as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP || ev == WM_CONTEXTMENU {
                show_menu(h);
            }
            0
        }
        WM_APP_BATTERY => {
            if with_app(|a| a.take_readings()).is_none() {
                PostMessageW(h, WM_APP_BATTERY, 0, 0);
            }
            0
        }
        WM_APP_RAISE => {
            RAISE_PENDING.store(false, Ordering::SeqCst);
            with_app(|a| a.raise_strips());
            0
        }
        WM_TIMER if w == TIMER_RAISE => {
            with_app(|a| a.raise_strips());
            let left = RAISE_LEFT.load(Ordering::SeqCst);
            if left <= 1 {
                RAISE_LEFT.store(0, Ordering::SeqCst);
                KillTimer(h, TIMER_RAISE);
            } else {
                RAISE_LEFT.store(left - 1, Ordering::SeqCst);
            }
            0
        }
        WM_DEVICECHANGE_MSG => {
            if w == DBT_DEVNODES_CHANGED_W {
                with_app(|a| {
                    let _ = a.wake.try_send(());
                });
            }
            DefWindowProcW(h, msg, w, l)
        }
        WM_TIMER | WM_APP_RELAYOUT | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            with_app(|a| a.refresh());
            if msg == WM_TIMER || msg == WM_APP_RELAYOUT {
                0
            } else {
                DefWindowProcW(h, msg, w, l)
            }
        }
        WM_DESTROY => {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = h;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            PostQuitMessage(0);
            0
        }
        m if tbc != 0 && m == tbc => {
            with_app(|a| {
                a.log("Explorer restarted (TaskbarCreated)".into());
                a.add_tray();
                for s in &mut a.strips {
                    s.key.clear();
                }
                a.refresh();
            });
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

unsafe extern "system" fn strip_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let passthrough = with_app(|a| a.settings.click_through && !a.drag_unlocked).unwrap_or(true);
            if passthrough {
                HTTRANSPARENT as LRESULT
            } else {
                HTCLIENT as LRESULT
            }
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => {
            let dragging_mode = with_app(|a| a.drag_unlocked).unwrap_or(false);
            let cur = LoadCursorW(std::ptr::null_mut(), if dragging_mode { IDC_SIZEALL } else { IDC_HAND });
            SetCursor(cur);
            1
        }
        WM_MOUSEMOVE => {
            let is_dragging = with_app(|a| a.drag.is_some()).unwrap_or(false);
            if is_dragging {
                with_app(|a| a.move_drag());
            } else {
                let need_refresh = with_app(|a| {
                    if let Some(s) = a.strips.iter_mut().find(|s| s.hwnd == h) {
                        if !s.tracking_mouse {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: h,
                                dwHoverTime: 0,
                            };
                            TrackMouseEvent(&mut tme);
                            s.tracking_mouse = true;
                        }
                        if !s.hovered {
                            s.hovered = true;
                            return true;
                        }
                    }
                    false
                })
                .unwrap_or(false);
                if need_refresh {
                    with_app(|a| a.refresh());
                }
            }
            0
        }
        WM_MOUSELEAVE_MSG => {
            let need_refresh = with_app(|a| {
                if let Some(s) = a.strips.iter_mut().find(|s| s.hwnd == h) {
                    s.tracking_mouse = false;
                    if s.hovered {
                        s.hovered = false;
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false);
            if need_refresh {
                with_app(|a| a.refresh());
            }
            0
        }
        WM_LBUTTONDOWN => {
            let unlocked = with_app(|a| a.drag_unlocked).unwrap_or(false);
            if unlocked {
                with_app(|a| a.start_drag(h));
            }
            0
        }
        WM_LBUTTONUP => {
            let was_dragging = with_app(|a| a.drag.is_some()).unwrap_or(false);
            if was_dragging {
                with_app(|a| a.end_drag());
            } else {
                with_app(|a| a.show_or_toggle_flyout(h));
            }
            0
        }
        WM_RBUTTONUP => {
            show_menu(main_hwnd());
            0
        }
        WM_CAPTURECHANGED => {
            with_app(|a| {
                if a.drag.is_some() {
                    a.end_drag();
                }
            });
            0
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            PostMessageW(main_hwnd(), WM_APP_RELAYOUT, 0, 0);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

unsafe extern "system" fn flyout_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (w & 0xFFFF) == WA_INACTIVE as usize {
                with_app(|a| a.hide_flyout());
            }
            0
        }
        WM_KEYDOWN => {
            if w == VK_ESCAPE as usize {
                with_app(|a| a.hide_flyout());
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (l as i16) as i32;
            let y = ((l >> 16) as i16) as i32;
            let changed = with_app(|a| {
                let r = a.flyout.refresh_rect;
                let inside = x >= r.l && x < r.r && y >= r.t && y < r.b;
                if inside != a.flyout.refresh_hovered {
                    a.flyout.refresh_hovered = inside;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if changed {
                with_app(|a| a.update_flyout_if_open());
            }
            0
        }
        WM_SETCURSOR => {
            let over_btn = with_app(|a| a.flyout.refresh_hovered).unwrap_or(false);
            let cur = LoadCursorW(std::ptr::null_mut(), if over_btn { IDC_HAND } else { IDC_ARROW });
            SetCursor(cur);
            1
        }
        WM_LBUTTONUP => {
            let x = (l as i16) as i32;
            let y = ((l >> 16) as i16) as i32;
            with_app(|a| {
                let r = a.flyout.refresh_rect;
                if x >= r.l && x < r.r && y >= r.t && y < r.b {
                    let _ = a.wake.try_send(());
                }
            });
            0
        }
        WM_RBUTTONUP => {
            show_menu(main_hwnd());
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

unsafe extern "system" fn on_foreground(_h: HWINEVENTHOOK, _ev: u32, fg: HWND, _o: i32, _c: i32, _t: u32, _ms: u32) {
    let main = main_hwnd();
    // Always re-evaluate fullscreen / layout immediately on foreground change.
    PostMessageW(main, WM_APP_RELAYOUT, 0, 0);
    // Only burst-raise when Explorer's taskbar itself becomes foreground;
    // never burst-raise when a fullscreen game or normal app is focused.
    let cls = class_name(fg);
    if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
        RAISE_LEFT.store(RAISE_TIMES, Ordering::SeqCst);
        SetTimer(main, TIMER_RAISE, RAISE_MS, None);
    }
}

unsafe extern "system" fn on_reorder(_h: HWINEVENTHOOK, _ev: u32, _w: HWND, _o: i32, _c: i32, _t: u32, _ms: u32) {
    if !RAISE_PENDING.swap(true, Ordering::SeqCst) {
        PostMessageW(main_hwnd(), WM_APP_RAISE, 0, 0);
    }
}

fn spawn_poller(hwnd: HWND, shared: Arc<Mutex<Readings>>, log_path: PathBuf, rx: mpsc::Receiver<()>) {
    let hwnd_val = hwnd as isize;
    std::thread::spawn(move || {
        let mut poller = Poller::default();
        let mut last: Option<Readings> = None;
        let mut infos: Option<Vec<crate::scan::HidInfo>> = None;
        let mut enumerated: Option<Instant> = None;
        let mut found_nothing = true;
        loop {
            let mut log = Vec::new();
            let publish = |r: Readings| {
                match shared.lock() {
                    Ok(mut g) => *g = r,
                    Err(p) => *p.into_inner() = r,
                }
                unsafe { PostMessageW(hwnd_val as HWND, WM_APP_BATTERY, 0, 0) };
            };
            let old = match enumerated {
                Some(t) => t.elapsed() >= REENUMERATE,
                None => true,
            };
            if old || found_nothing || infos.is_none() {
                infos = Poller::enumerate(&mut WinBackend, &mut log);
                enumerated = Some(Instant::now());
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &infos {
                Some(i) => poller.poll_hidpp(&mut WinBackend, i, &mut log),
                None => Readings::default(),
            }));
            let mut readings = match r {
                Ok(r) => r,
                Err(_) => {
                    log.push("poll failed unexpectedly (panic); will retry".into());
                    poller = Poller::default();
                    Readings::default()
                }
            };
            if let (None, Some(infos)) = (readings.headset, &infos) {
                let h = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    poller.poll_headset(&mut WinBackend, infos, &mut log)
                }));
                readings.headset = h.unwrap_or_else(|_| {
                    log.push("headset poll failed unexpectedly (panic); will retry".into());
                    poller.centurion = None;
                    None
                });
            }
            if let Some(infos) = &infos {
                let c = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    poller.poll_controller(&mut WinBackend, infos, &mut log)
                }));
                readings.controller = c.unwrap_or_else(|_| {
                    log.push("controller poll failed unexpectedly (panic); will retry".into());
                    None
                });
            }
            if last != Some(readings) {
                log.push(format!(
                    "mouse {} | headset {} | controller {}",
                    fmt_reading(readings.mouse.as_ref()),
                    fmt_reading(readings.headset.as_ref()),
                    fmt_reading(readings.controller.as_ref())
                ));
                last = Some(readings);
            }
            found_nothing = readings.mouse.is_none() && readings.headset.is_none() && readings.controller.is_none();
            logfile::append(&log_path, &log);
            // Only completed polls may advance history and the last-updated time.
            publish(readings);
            match rx.recv_timeout(POLL) {
                // Both manual refresh and device changes require fresh HID paths.
                Ok(()) => {
                    infos = None;
                    poller.reset_discovery();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

pub fn run() -> i32 {
    unsafe {
        let mname = wide("Local\\BatteryStrip.SingleInstance");
        let mutex = CreateMutexW(std::ptr::null(), 0, mname.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            return 0;
        }
        let dir = data_dir();
        let log_path = dir.join("log.txt");
        let settings_path = dir.join("settings.ini");
        let settings = std::fs::read_to_string(&settings_path)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default();
        logfile::append(&log_path, &[format!("Battery Strip {} started", env!("CARGO_PKG_VERSION"))]);
        let font = match render::load_font() {
            Ok(f) => Some(f),
            Err(e) => {
                logfile::append(&log_path, &[format!("font: {}", e)]);
                None
            }
        };

        let hinst = GetModuleHandleW(std::ptr::null());
        let main_cls = wide("BatteryStripMain");
        let strip_cls = wide("BatteryStripBar");
        let flyout_cls = wide("BatteryStripFlyout");

        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(main_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = main_cls.as_ptr();
        RegisterClassExW(&wc);

        let mut wc2: WNDCLASSEXW = std::mem::zeroed();
        wc2.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc2.lpfnWndProc = Some(strip_proc);
        wc2.hInstance = hinst;
        wc2.lpszClassName = strip_cls.as_ptr();
        RegisterClassExW(&wc2);

        let mut wc3: WNDCLASSEXW = std::mem::zeroed();
        wc3.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc3.lpfnWndProc = Some(flyout_proc);
        wc3.hInstance = hinst;
        wc3.lpszClassName = flyout_cls.as_ptr();
        RegisterClassExW(&wc3);

        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::SeqCst);
        let title = wide("Battery Strip");
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            main_cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            logfile::append(&log_path, &[format!("main window creation failed: {}", GetLastError())]);
            return 1;
        }
        MAIN_HWND.store(hwnd as isize, Ordering::SeqCst);

        let flyout_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            flyout_cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let shared = Arc::new(Mutex::new(Readings::default()));
        let (tx, rx) = mpsc::sync_channel(1);
        let app = App {
            hwnd,
            hinst,
            font,
            settings,
            settings_path,
            log_path: log_path.clone(),
            shared: shared.clone(),
            wake: tx,
            readings: Readings::default(),
            tracker: Tracker::default(),
            theme: taskbar_theme(),
            strips: Vec::new(),
            monitors: Vec::new(),
            icon: make_icon(None, None, None),
            flyout: Flyout {
                hwnd: flyout_hwnd,
                shown: false,
                anchor_strip: std::ptr::null_mut(),
                dpi: 96,
                refresh_rect: Rect::default(),
                refresh_hovered: false,
            },
            drag_unlocked: false,
            drag: None,
            reorder_hook: std::mem::zeroed(),
            hooked_pid: 0,
            alerts: LowAlert::default(),
        };
        app.add_tray();
        APP.with(|c| *c.borrow_mut() = Some(app));
        with_app(|a| a.refresh());

        SetTimer(hwnd, TIMER_TICK, TICK_MS, None);
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        spawn_poller(hwnd, shared, log_path, rx);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|c| {
            if let Ok(mut g) = c.try_borrow_mut() {
                if let Some(a) = g.take() {
                    a.log("exit".into());
                    if !hook_is_null(a.reorder_hook) {
                        UnhookWinEvent(a.reorder_hook);
                    }
                    if !a.flyout.hwnd.is_null() {
                        DestroyWindow(a.flyout.hwnd);
                    }
                    for s in &a.strips {
                        DestroyWindow(s.hwnd);
                    }
                    if !a.icon.is_null() {
                        DestroyIcon(a.icon);
                    }
                }
            }
        });
        0
    }
}

fn flyout_devices<'a>(settings: &Settings, r: Readings, status: [&'a str; 3]) -> Vec<FlyoutDevice<'a>> {
    [
        (settings.show_mouse, IconKind::Mouse, "Mouse", r.mouse),
        (settings.show_headset, IconKind::Headset, "Headset", r.headset),
        (settings.show_controller, IconKind::Controller, "Controller", r.controller),
    ]
    .into_iter()
    .zip(status)
    .filter_map(|((show, icon, name, battery), status)| {
        show.then_some(FlyoutDevice {
            icon,
            name,
            battery,
            status,
        })
    })
    .collect()
}

fn flyout_left(cx: i32, fw: i32, work: Rect, gap: i32) -> i32 {
    let extra = (work.w() - fw).max(0);
    let margin = gap.min(extra / 2);
    (cx - fw / 2).clamp(work.l + margin, work.l + extra - margin)
}

#[test]
fn narrow_work_area() {
    let font = render::load_font().unwrap();
    for width in [535, 536, 540, 567, 568] {
        let work = Rect::new(-width, 0, 0, 960);
        let dpi = render::fit_flyout_dpi(192, width);
        let (canvas, _) = render::render_flyout(&font, &[], "", Theme::Light, dpi, false);
        let fw = canvas.w as i32;
        for cx in [work.l, -width / 2, work.r] {
            let x = flyout_left(cx, fw, work, layout::scale(8, dpi));
            assert!(x >= work.l && x + fw <= work.r);
        }
    }
}

#[test]
fn controller_only_flyout() {
    let settings = Settings {
        show_mouse: false,
        show_headset: false,
        show_controller: true,
        ..Default::default()
    };
    let cards = flyout_devices(&settings, Readings::default(), ["m", "h", "c"]);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].name, "Controller");
    assert_eq!(cards[0].status, "c");
}

#[test]
fn fullscreen_spanning_two_monitors() {
    let mons = [-1920, 0].map(|x| Monitor {
        handle: (x + 1921) as HMONITOR,
        rect: Rect::new(x, 0, x + 1920, 1080),
        work: Rect::default(),
        dpi: 96,
        name: String::new(),
    });
    let mut scan = FsScan {
        monitors: &mons,
        own: &[],
        fs_mons: vec![],
    };
    scan.mark_covered(&mons[1].rect);
    assert_eq!(scan.fs_mons, [mons[1].handle]);
    scan.fs_mons.clear();
    scan.mark_covered(&Rect::new(-1920, 0, 1920, 1080));
    assert_eq!(scan.fs_mons, [mons[0].handle, mons[1].handle]);
}
