//! `--preview <dir>`: software-rendered PNGs of the strip (Stacked, Inline,
//! Minimal) and flyout card on light and dark Windows 11 taskbars.

use crate::display::{self, IconKind, Rgb, Theme};
use crate::hidpp::Battery;
use crate::layout::{self, Rect};
use crate::render::{self, FlyoutDevice, Image};
use crate::settings::Style;

fn b(p: u8, charging: bool) -> Option<Battery> {
    Some(Battery {
        percent: p,
        approx: false,
        charging,
    })
}

pub fn run(dir: &str) -> Result<Vec<String>, String> {
    let font = render::load_font()?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let controller = Battery {
        percent: 75,
        approx: true,
        charging: false,
    };
    let cases: [(Style, Option<Battery>, Option<Battery>, bool); 5] = [
        (Style::Stacked, b(85, false), b(60, false), false),
        (Style::Stacked, b(35, false), b(12, false), true),
        (Style::Inline, b(60, true), b(100, false), false),
        (Style::Inline, b(85, false), None, false),
        (Style::Minimal, b(85, false), b(42, true), false),
    ];
    let themes: [(&str, Theme, Rgb, Rgb); 2] = [
        ("light", Theme::Light, [0xEE, 0xEE, 0xF2], [0xD6, 0xD6, 0xDC]),
        ("dark", Theme::Dark, [0x1F, 0x1F, 0x24], [0x33, 0x33, 0x3A]),
    ];
    let mut written = Vec::new();
    for (name, theme, bg, tray_c) in themes {
        let dpis = [96u32, 144];
        let width = 620;
        let gap = 10;
        let rows: u32 = dpis
            .iter()
            .map(|d| layout::scale(48, *d) as u32 * cases.len() as u32 + gap * cases.len() as u32)
            .sum();
        let mut img = Image::new(width, rows + gap, [0x80, 0x80, 0x80]);
        let mut y = gap as i32;
        for dpi in dpis {
            let th = layout::scale(48, dpi);
            for (style, m, h, hovered) in cases.iter() {
                let tb = Rect::new(0, y, width as i32, y + th);
                img.fill(tb.l, tb.t, tb.w(), tb.h(), bg);
                let tray_w = layout::scale(180, dpi);
                let tray = Rect::new(tb.r - tray_w, tb.t, tb.r, tb.b);
                img.fill(tray.l + 4, tray.t + th / 5, tray.w() - 8, th - 2 * (th / 5), tray_c);
                let items = display::items(true, m.as_ref(), true, h.as_ref(), true, Some(&controller), true, theme);
                let c = render::render_strip(&font, &items, *style, theme, th as u32, dpi, *hovered, false);
                let mon = Rect::new(0, 0, width as i32, 100_000);
                let p = layout::place(&tb, &mon, Some(&tray), c.w as i32, c.h as i32, layout::scale(6, dpi), (140, 0))
                    .ok_or("placement failed")?;
                img.blit(&c, p.rect.l, p.rect.t);
                y += th + gap as i32;
            }
        }
        let path = std::path::Path::new(dir).join(format!("preview-{}.png", name));
        std::fs::write(&path, img.png()).map_err(|e| e.to_string())?;
        written.push(path.display().to_string());

        // Also render the flyout card preview
        let devs = [
            FlyoutDevice {
                icon: IconKind::Mouse,
                name: "Mouse",
                battery: b(85, false),
                status: "Discharging · ~14h 20m left",
            },
            FlyoutDevice {
                icon: IconKind::Headset,
                name: "Headset",
                battery: b(42, true),
                status: "Charging · ~35m to full",
            },
            FlyoutDevice {
                icon: IconKind::Controller,
                name: "Controller",
                battery: Some(controller),
                status: "Connected (approx.)",
            },
        ];
        let (fc, _) = render::render_flyout(&font, &devs, "Updated 12s ago", theme, 144, false);
        let mut fimg = Image::new(fc.w + 32, fc.h + 32, bg);
        fimg.blit(&fc, 16, 16);
        let fpath = std::path::Path::new(dir).join(format!("flyout-{}.png", name));
        std::fs::write(&fpath, fimg.png()).map_err(|e| e.to_string())?;
        written.push(fpath.display().to_string());
    }
    Ok(written)
}
