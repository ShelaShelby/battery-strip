//! Software renderer for the taskbar strip, interactive flyout card,
//! dynamic tray icon, and minimal dependency-free PNG writer.

use crate::display::{DeviceItem, IconKind, Rgb, Theme};
use crate::hidpp::Battery;
use crate::layout::Rect;
use crate::settings::Style;
use fontdue::{Font, FontSettings};

/// Premultiplied BGRA, top-down, 4 bytes per pixel (what
/// UpdateLayeredWindow expects).
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        let w = w.max(1);
        let h = h.max(1);
        Canvas {
            w,
            h,
            px: vec![0u8; (w * h * 4) as usize],
        }
    }

    /// Porter-Duff SRC_OVER blend of straight `(rgb, a)` onto premultiplied BGRA.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, rgb: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.001 {
            return;
        }
        let a = a.min(1.0);
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        let inv = 1.0 - a;
        let db = self.px[i] as f32 / 255.0;
        let dg = self.px[i + 1] as f32 / 255.0;
        let dr = self.px[i + 2] as f32 / 255.0;
        let da = self.px[i + 3] as f32 / 255.0;

        let ob = (rgb[2] as f32 / 255.0) * a + db * inv;
        let og = (rgb[1] as f32 / 255.0) * a + dg * inv;
        let or = (rgb[0] as f32 / 255.0) * a + dr * inv;
        let oa = a + da * inv;

        let out_a = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
        self.px[i] = (ob * 255.0).round().clamp(0.0, out_a as f32) as u8;
        self.px[i + 1] = (og * 255.0).round().clamp(0.0, out_a as f32) as u8;
        self.px[i + 2] = (or * 255.0).round().clamp(0.0, out_a as f32) as u8;
        self.px[i + 3] = out_a;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, rgb: Rgb, alpha: f32) {
        if w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let x0 = (x.floor() as i32 - 1).max(0);
        let y0 = (y.floor() as i32 - 1).max(0);
        let x1 = ((x + w).ceil() as i32 + 1).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32 + 1).min(self.h as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = (px as f32 + 0.5 - cx).abs() - hx;
                let dy = (py as f32 + 0.5 - cy).abs() - hy;
                let d = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, rgb, cov * alpha);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, stroke: f32, rgb: Rgb, alpha: f32) {
        if w <= 0.0 || h <= 0.0 || stroke <= 0.0 || alpha <= 0.0 {
            return;
        }
        let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let half = stroke * 0.5;
        let pad = stroke.ceil() as i32 + 2;
        let x0 = (x.floor() as i32 - pad).max(0);
        let y0 = (y.floor() as i32 - pad).max(0);
        let x1 = ((x + w).ceil() as i32 + pad).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32 + pad).min(self.h as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = (px as f32 + 0.5 - cx).abs() - hx;
                let dy = (py as f32 + 0.5 - cy).abs() - hy;
                let d = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;
                let cov = (half + 0.5 - d.abs()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, rgb, cov * alpha);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, rgb: Rgb, alpha: f32) {
        let x0 = ((cx - r).floor() as i32 - 1).max(0);
        let y0 = ((cy - r).floor() as i32 - 1).max(0);
        let x1 = ((cx + r).ceil() as i32 + 1).min(self.w as i32);
        let y1 = ((cy + r).ceil() as i32 + 1).min(self.h as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, rgb, cov * alpha);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(&mut self, font: &Font, text: &str, x: f32, baseline_y: f32, px: f32, rgb: Rgb, alpha: f32) {
        let mut pen = x;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            if let Some(p) = prev {
                pen += font.horizontal_kern(p, c, px).unwrap_or(0.0);
            }
            let (m, bmp) = font.rasterize(c, px);
            let gx = pen.round() as i32 + m.xmin;
            let gy = baseline_y.round() as i32 - (m.height as i32 + m.ymin);
            for yy in 0..m.height as i32 {
                for xx in 0..m.width as i32 {
                    let a = bmp[(yy * m.width as i32 + xx) as usize] as f32 / 255.0;
                    if a > 0.0 {
                        self.blend(gx + xx, gy + yy, rgb, a * alpha);
                    }
                }
            }
            pen += m.advance_width;
            prev = Some(c);
        }
    }
}

pub const FONT_CANDIDATES: [&str; 6] = [
    r"C:\Windows\Fonts\seguisb.ttf",
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\arial.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

pub fn load_font() -> Result<Font, String> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let mut paths: Vec<String> = ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf", "arial.ttf"]
        .iter()
        .map(|f| format!(r"{}\Fonts\{}", windir, f))
        .collect();
    paths.extend(FONT_CANDIDATES.iter().map(|s| s.to_string()));
    for p in paths {
        if let Ok(bytes) = std::fs::read(&p) {
            if let Ok(f) = Font::from_bytes(bytes, FontSettings::default()) {
                return Ok(f);
            }
        }
    }
    Err("no usable font found".into())
}

pub fn line_width(font: &Font, text: &str, px: f32) -> f32 {
    let mut w = 0.0;
    let mut prev: Option<char> = None;
    for c in text.chars() {
        if let Some(p) = prev {
            w += font.horizontal_kern(p, c, px).unwrap_or(0.0);
        }
        w += font.metrics(c, px).advance_width;
        prev = Some(c);
    }
    w
}

// ---------------------------------------------------------------- Vector Icons

/// Anti-aliased mouse silhouette: rounded capsule body + center scroll wheel.
fn draw_mouse_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
    let bw = size * 0.64;
    let bh = size * 0.92;
    let stroke = (size * 0.115).max(1.1);
    c.stroke_rrect(cx - bw * 0.5, cy - bh * 0.5, bw, bh, bw * 0.48, stroke, rgb, alpha);
    // Scroll wheel tick
    let ww = (stroke * 1.05).max(1.2);
    let wh = bh * 0.25;
    c.fill_rrect(cx - ww * 0.5, cy - bh * 0.30, ww, wh, ww * 0.5, rgb, alpha);
}

/// Anti-aliased headset silhouette: semicircular headband + two rounded earcups.
fn draw_headset_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
    let r = size * 0.39;
    let stroke = (size * 0.115).max(1.1);
    let half = stroke * 0.5;
    let arc_cy = cy + size * 0.03;
    let x0 = ((cx - r - stroke).floor() as i32 - 1).max(0);
    let y0 = ((arc_cy - r - stroke).floor() as i32 - 1).max(0);
    let x1 = ((cx + r + stroke).ceil() as i32 + 1).min(c.w as i32);
    let y1 = ((arc_cy + size * 0.12).ceil() as i32 + 1).min(c.h as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - arc_cy;
            if dy > size * 0.08 {
                continue;
            }
            let d = (dx.hypot(dy) - r).abs();
            let cov = (half + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                c.blend(px, py, rgb, cov * alpha);
            }
        }
    }
    // Left & right earcups
    let cw = (size * 0.23).max(2.2);
    let ch = (size * 0.38).max(3.6);
    let cup_y = arc_cy + size * 0.02;
    c.fill_rrect(cx - r - cw * 0.42, cup_y, cw, ch, cw * 0.42, rgb, alpha);
    c.fill_rrect(cx + r - cw * 0.58, cup_y, cw, ch, cw * 0.42, rgb, alpha);
}

/// Anti-aliased gamepad silhouette: wide rounded shell + D-pad + action dots.
fn draw_controller_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
    let bw = size * 1.12;
    let bh = size * 0.68;
    let stroke = (size * 0.11).max(1.1);
    let y0 = cy - bh * 0.5;
    c.stroke_rrect(cx - bw * 0.5, y0, bw, bh, bh * 0.44, stroke, rgb, alpha);
    // D-pad (left side)
    let dx = cx - bw * 0.22;
    let bar = (stroke * 0.95).max(1.1);
    let dlen = bh * 0.42;
    c.fill_rrect(dx - dlen * 0.5, cy - bar * 0.5, dlen, bar, bar * 0.4, rgb, alpha);
    c.fill_rrect(dx - bar * 0.5, cy - dlen * 0.5, bar, dlen, bar * 0.4, rgb, alpha);
    // Two action buttons (right side)
    let dot_r = (size * 0.085).max(0.9);
    c.fill_circle(cx + bw * 0.19, cy + bh * 0.08, dot_r, rgb, alpha);
    c.fill_circle(cx + bw * 0.29, cy - bh * 0.08, dot_r, rgb, alpha);
}

fn draw_icon(c: &mut Canvas, kind: IconKind, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
    match kind {
        IconKind::Mouse => draw_mouse_icon(c, cx, cy, size, rgb, alpha),
        IconKind::Headset => draw_headset_icon(c, cx, cy, size, rgb, alpha),
        IconKind::Controller => draw_controller_icon(c, cx, cy, size, rgb, alpha),
    }
}

/// Crisp anti-aliased lightning bolt using 2x2 supersampled polygon test.
fn draw_bolt_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
    let w = size * 0.62;
    let h = size * 0.92;
    // Two overlapping triangles forming a sharp lightning bolt.
    let top: [(f32, f32); 3] = [
        (cx + w * 0.14, cy - h * 0.50),
        (cx - w * 0.48, cy + h * 0.06),
        (cx + w * 0.12, cy + h * 0.06),
    ];
    let bot: [(f32, f32); 3] = [
        (cx - w * 0.14, cy + h * 0.50),
        (cx + w * 0.48, cy - h * 0.06),
        (cx - w * 0.12, cy - h * 0.06),
    ];
    let in_tri = |px: f32, py: f32, t: [(f32, f32); 3]| -> bool {
        let sign = |a: (f32, f32), b: (f32, f32)| (px - b.0) * (a.1 - b.1) - (a.0 - b.0) * (py - b.1);
        let d1 = sign(t[0], t[1]);
        let d2 = sign(t[1], t[2]);
        let d3 = sign(t[2], t[0]);
        let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(has_neg && has_pos)
    };
    let x0 = ((cx - w * 0.6).floor() as i32).max(0);
    let y0 = ((cy - h * 0.6).floor() as i32).max(0);
    let x1 = ((cx + w * 0.6).ceil() as i32 + 1).min(c.w as i32);
    let y1 = ((cy + h * 0.6).ceil() as i32 + 1).min(c.h as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            let mut hits = 0;
            for sy in [0.25f32, 0.75] {
                for sx in [0.25f32, 0.75] {
                    let x = px as f32 + sx;
                    let y = py as f32 + sy;
                    if in_tri(x, y, top) || in_tri(x, y, bot) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                c.blend(px, py, rgb, (hits as f32 / 4.0) * alpha);
            }
        }
    }
}

/// Draw a sleek slim rounded battery progress bar.
#[allow(clippy::too_many_arguments)]
fn draw_bar(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, pct: Option<u8>, accent: Rgb, theme: Theme) {
    let r = h * 0.5;
    let track_a = match theme {
        Theme::Dark => 0.18,
        Theme::Light => 0.14,
    };
    c.fill_rrect(x, y, w, h, r, theme.track(), track_a);
    if let Some(p) = pct {
        let fill_w = (w * (p.min(100) as f32 / 100.0)).max(h.min(w));
        if p > 0 {
            c.fill_rrect(x, y, fill_w, h, r, accent, 0.96);
        }
    }
}

// ---------------------------------------------------------------- Taskbar Strip

fn draw_hover_or_drag_frame(c: &mut Canvas, theme: Theme, hovered: bool, drag_unlocked: bool, s: f32) {
    let inset = (2.0 * s).round();
    let rw = (c.w as f32 - 2.0 * inset).max(4.0);
    let rh = (c.h as f32 - 2.0 * inset).max(4.0);
    let rad = (5.0 * s).round();
    if drag_unlocked {
        c.fill_rrect(inset, inset, rw, rh, rad, [0x3F, 0x9B, 0xFF], 0.16);
        c.stroke_rrect(
            inset + 0.5,
            inset + 0.5,
            rw - 1.0,
            rh - 1.0,
            rad,
            (1.4 * s).max(1.0),
            [0x3F, 0x9B, 0xFF],
            0.9,
        );
    } else if hovered {
        let (fill_rgb, fill_a, border_a) = match theme {
            Theme::Dark => ([0xFF, 0xFF, 0xFF], 0.08, 0.10),
            Theme::Light => ([0x00, 0x00, 0x00], 0.06, 0.08),
        };
        c.fill_rrect(inset, inset, rw, rh, rad, fill_rgb, fill_a);
        c.stroke_rrect(inset + 0.5, inset + 0.5, rw - 1.0, rh - 1.0, rad, 1.0, fill_rgb, border_a);
    }
}

/// Render the Windows 11 native taskbar strip in Stacked, Inline, or Minimal style.
#[allow(clippy::too_many_arguments)]
pub fn render_strip(
    font: &Font,
    items: &[DeviceItem],
    style: Style,
    theme: Theme,
    box_h: u32,
    dpi: u32,
    hovered: bool,
    drag_unlocked: bool,
) -> Canvas {
    let s = (dpi.max(96) as f32) / 96.0;
    let h = box_h.max(16);
    if items.is_empty() {
        return Canvas::new(1, h);
    }

    // With 3+ active devices, automatically use side-by-side Inline so rows stay crisp.
    match style {
        Style::Stacked if items.len() <= 2 => render_stacked(font, items, theme, h, s, hovered, drag_unlocked),
        Style::Stacked | Style::Inline => render_inline(font, items, theme, h, s, hovered, drag_unlocked),
        Style::Minimal => render_minimal(items, theme, h, s, hovered, drag_unlocked),
    }
}

fn render_stacked(font: &Font, items: &[DeviceItem], theme: Theme, h: u32, s: f32, hovered: bool, drag_unlocked: bool) -> Canvas {
    let n = items.len();
    let px = if n == 1 {
        (h as f32 * 0.36).clamp(12.0, 32.0)
    } else {
        (h as f32 * 0.315).clamp(11.5, 28.0)
    };
    let icon_sz = (px * 0.95).max(11.0);
    let bolt_sz = (px * 0.80).max(8.5);
    let gap = (4.0 * s).round();
    let pad_x = (7.0 * s).round();
    let bar_h = (2.2 * s).max(2.0);
    let (ascent, _descent) = match font.horizontal_line_metrics(px) {
        Some(m) => (m.ascent, m.descent),
        None => (px * 0.8, -px * 0.2),
    };
    // Digits and '%' have no descenders, so use ascent for tight vertical centering.
    let glyph_h = ascent;

    let row_widths: Vec<f32> = items
        .iter()
        .map(|it| {
            let tw = line_width(font, &it.text, px);
            let bw = if it.charging { gap * 0.55 + bolt_sz * 0.62 } else { 0.0 };
            icon_sz + gap + tw + bw
        })
        .collect();
    let content_w = row_widths.iter().copied().fold(0.0f32, f32::max).ceil();
    let w = (content_w + 2.0 * pad_x).ceil().max(28.0) as u32;

    let mut c = Canvas::new(w, h);
    draw_hover_or_drag_frame(&mut c, theme, hovered, drag_unlocked, s);

    let bar_gap = (2.0 * s).max(1.5);
    let row_h = glyph_h + bar_gap + bar_h;
    let row_spacing = (4.0 * s).max(3.0);
    let total_h = row_h * n as f32 + row_spacing * (n.saturating_sub(1)) as f32;
    let top_y = ((h as f32 - total_h) * 0.5).max(2.0 * s);

    for (idx, it) in items.iter().enumerate() {
        let ry = top_y + idx as f32 * (row_h + row_spacing);
        // Subtle red pill tint for low battery (<20% & discharging)
        if it.low {
            c.fill_rrect(
                pad_x - 3.0 * s,
                ry - 1.5 * s,
                content_w + 6.0 * s,
                row_h + 3.0 * s,
                (3.5 * s).max(3.0),
                it.accent,
                0.20,
            );
        }
        let text_rgb = if it.percent.is_none() {
            theme.muted()
        } else if it.low {
            it.accent
        } else {
            theme.fg()
        };
        let icon_rgb = if it.percent.is_none() { theme.muted() } else { theme.fg() };

        let x = pad_x;
        let icon_cy = ry + glyph_h * 0.52;
        draw_icon(&mut c, it.icon, x + icon_sz * 0.5, icon_cy, icon_sz, icon_rgb, 0.92);

        let text_x = x + icon_sz + gap;
        let baseline = ry + ascent;
        c.draw_text(font, &it.text, text_x, baseline, px, text_rgb, 1.0);

        if it.charging {
            let tw = line_width(font, &it.text, px);
            let bx = text_x + tw + gap * 0.55 + bolt_sz * 0.31;
            draw_bolt_icon(&mut c, bx, icon_cy, bolt_sz, it.accent, 1.0);
        }

        let bar_y = ry + glyph_h + bar_gap;
        draw_bar(&mut c, x, bar_y, content_w, bar_h, it.percent, it.accent, theme);
    }
    c
}

fn render_inline(font: &Font, items: &[DeviceItem], theme: Theme, h: u32, s: f32, hovered: bool, drag_unlocked: bool) -> Canvas {
    let px = (h as f32 * 0.35).clamp(12.0, 30.0);
    let icon_sz = (px * 0.96).max(11.5);
    let bolt_sz = (px * 0.82).max(9.0);
    let gap = (4.5 * s).round();
    let item_gap = (12.0 * s).round();
    let pad_x = (8.0 * s).round();
    let bar_h = (3.0 * s).max(2.5);
    let (ascent, descent) = match font.horizontal_line_metrics(px) {
        Some(m) => (m.ascent, m.descent),
        None => (px * 0.8, -px * 0.2),
    };
    let text_h = ascent - descent;

    let widths: Vec<f32> = items
        .iter()
        .map(|it| {
            let tw = line_width(font, &it.text, px);
            let bw = if it.charging { gap * 0.5 + bolt_sz * 0.62 } else { 0.0 };
            icon_sz + gap + tw + bw
        })
        .collect();
    let total_items_w: f32 = widths.iter().sum::<f32>() + item_gap * items.len().saturating_sub(1) as f32;
    let w = (total_items_w + 2.0 * pad_x).ceil().max(28.0) as u32;

    let mut c = Canvas::new(w, h);
    draw_hover_or_drag_frame(&mut c, theme, hovered, drag_unlocked, s);

    let bar_gap = (2.5 * s).max(2.0);
    let block_h = text_h + bar_gap + bar_h;
    let top_y = ((h as f32 - block_h) * 0.5).max(3.0 * s);

    let mut cur_x = pad_x;
    for (idx, it) in items.iter().enumerate() {
        let iw = widths[idx];
        if it.low {
            c.fill_rrect(
                cur_x - 3.5 * s,
                top_y - 2.0 * s,
                iw + 7.0 * s,
                block_h + 4.0 * s,
                (4.0 * s).max(3.0),
                it.accent,
                0.20,
            );
        }
        let text_rgb = if it.percent.is_none() {
            theme.muted()
        } else if it.low {
            it.accent
        } else {
            theme.fg()
        };
        let icon_rgb = if it.percent.is_none() { theme.muted() } else { theme.fg() };

        let icon_cy = top_y + text_h * 0.52;
        draw_icon(&mut c, it.icon, cur_x + icon_sz * 0.5, icon_cy, icon_sz, icon_rgb, 0.92);
        let text_x = cur_x + icon_sz + gap;
        c.draw_text(font, &it.text, text_x, top_y + ascent, px, text_rgb, 1.0);
        if it.charging {
            let tw = line_width(font, &it.text, px);
            let bx = text_x + tw + gap * 0.5 + bolt_sz * 0.31;
            draw_bolt_icon(&mut c, bx, icon_cy, bolt_sz, it.accent, 1.0);
        }
        draw_bar(&mut c, cur_x, top_y + text_h + bar_gap, iw, bar_h, it.percent, it.accent, theme);
        cur_x += iw + item_gap;
    }
    c
}

fn render_minimal(items: &[DeviceItem], theme: Theme, h: u32, s: f32, hovered: bool, drag_unlocked: bool) -> Canvas {
    let n = items.len();
    let row_spacing = (3.5 * s).min(h as f32 / (4 * n) as f32);
    let available = h as f32 - 4.0 * s - row_spacing * (n - 1) as f32;
    let icon_sz = (h as f32 * 0.38).clamp(13.0, 26.0).min((available / n as f32).max(1.0));
    let bar_w = (26.0 * s).round();
    let bar_h = (4.5 * s).max(3.5);
    let pad_x = (7.0 * s).round();
    let gap = (4.0 * s).round();
    let bolt_sz = (icon_sz * 0.68).max(7.0);

    let row_w = icon_sz + gap + bar_w;
    let w = (row_w + 2.0 * pad_x).ceil().max(24.0) as u32;
    let mut c = Canvas::new(w, h);
    draw_hover_or_drag_frame(&mut c, theme, hovered, drag_unlocked, s);

    let row_h = icon_sz;
    let total_h = row_h * n as f32 + row_spacing * n.saturating_sub(1) as f32;
    let top_y = ((h as f32 - total_h) * 0.5).max(2.0 * s);

    for (idx, it) in items.iter().enumerate() {
        let cy = top_y + idx as f32 * (row_h + row_spacing) + row_h * 0.5;
        let icon_rgb = if it.percent.is_none() {
            theme.muted()
        } else if it.low {
            it.accent
        } else {
            theme.fg()
        };
        draw_icon(&mut c, it.icon, pad_x + icon_sz * 0.5, cy, icon_sz, icon_rgb, 0.92);
        let bx = pad_x + icon_sz + gap;
        draw_bar(&mut c, bx, cy - bar_h * 0.5, bar_w, bar_h, it.percent, it.accent, theme);
        if it.charging {
            draw_bolt_icon(&mut c, bx + bar_w * 0.5, cy, bolt_sz, theme.fg(), 0.95);
        }
    }
    c
}

// ---------------------------------------------------------------- Flyout Card

pub struct FlyoutDevice<'a> {
    pub icon: IconKind,
    pub name: &'a str,
    pub battery: Option<Battery>,
    pub status: &'a str,
}

const FLYOUT_WIDTH: u32 = 268;

#[cfg(windows)]
pub fn fit_flyout_dpi(dpi: u32, available: i32) -> u32 {
    dpi.max(96).min((available.max(1) as u32).saturating_mul(96) / FLYOUT_WIDTH).max(1)
}

/// Render a Windows 11 Fluent-style flyout card.
/// Returns `(Canvas, refresh_button_rect)` in canvas coordinates.
pub fn render_flyout(
    font: &Font,
    devices: &[FlyoutDevice],
    updated_ago: &str,
    theme: Theme,
    dpi: u32,
    refresh_hovered: bool,
) -> (Canvas, Rect) {
    let s = (dpi.max(1) as f32) / 96.0;
    let w = (FLYOUT_WIDTH as f32 * s).round() as u32;
    let pad = (14.0 * s).round();
    let header_h = (40.0 * s).round();
    let card_h = (64.0 * s).round();
    let card_gap = (8.0 * s).round();
    let footer_h = (22.0 * s).round();
    let h = (pad
        + header_h
        + devices.len() as f32 * card_h
        + devices.len().saturating_sub(1) as f32 * card_gap
        + 10.0 * s
        + footer_h
        + pad * 0.5)
        .round() as u32;

    let mut c = Canvas::new(w, h);
    let (bg, border, card_bg, btn_bg) = match theme {
        Theme::Dark => ([0x20, 0x20, 0x24], [0xFF, 0xFF, 0xFF], [0x2C, 0x2C, 0x32], [0x38, 0x38, 0x40]),
        Theme::Light => ([0xF6, 0xF6, 0xF9], [0x00, 0x00, 0x00], [0xFF, 0xFF, 0xFF], [0xE8, 0xE8, 0xEE]),
    };

    let rad = (10.0 * s).round();
    c.fill_rrect(1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, rad, bg, 0.96);
    c.stroke_rrect(1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, rad, 1.0, border, 0.14);

    // Header title + Updated ago
    let title_px = (13.5 * s).round();
    let sub_px = (10.5 * s).round();
    let title_ascent = font.horizontal_line_metrics(title_px).map(|m| m.ascent).unwrap_or(title_px * 0.8);
    let sub_ascent = font.horizontal_line_metrics(sub_px).map(|m| m.ascent).unwrap_or(sub_px * 0.8);

    c.draw_text(font, "Battery Strip", pad, pad + title_ascent, title_px, theme.fg(), 1.0);
    c.draw_text(
        font,
        updated_ago,
        pad,
        pad + title_px + 3.0 * s + sub_ascent,
        sub_px,
        theme.muted(),
        0.95,
    );

    // Refresh button
    let btn_label = "Refresh";
    let btn_px = (11.0 * s).round();
    let btn_tw = line_width(font, btn_label, btn_px);
    let btn_w = (btn_tw + 16.0 * s).round();
    let btn_h = (24.0 * s).round();
    let btn_x = w as f32 - pad - btn_w;
    let btn_y = pad + 2.0 * s;
    let btn_a = if refresh_hovered { 0.95 } else { 0.72 };
    c.fill_rrect(btn_x, btn_y, btn_w, btn_h, (6.0 * s).round(), btn_bg, btn_a);
    c.stroke_rrect(btn_x, btn_y, btn_w, btn_h, (6.0 * s).round(), 1.0, border, 0.10);
    let btn_ascent = font.horizontal_line_metrics(btn_px).map(|m| m.ascent).unwrap_or(btn_px * 0.8);
    c.draw_text(
        font,
        btn_label,
        btn_x + (btn_w - btn_tw) * 0.5,
        btn_y + (btn_h - btn_px) * 0.5 + btn_ascent * 0.92,
        btn_px,
        theme.fg(),
        1.0,
    );
    let refresh_rect = Rect::new(
        btn_x.floor() as i32,
        btn_y.floor() as i32,
        (btn_x + btn_w).ceil() as i32,
        (btn_y + btn_h).ceil() as i32,
    );

    // Device cards
    let mut y = pad + header_h;
    let inner_w = w as f32 - 2.0 * pad;
    let dev_px = (12.5 * s).round();
    let pct_px = (14.0 * s).round();
    let dev_ascent = font.horizontal_line_metrics(dev_px).map(|m| m.ascent).unwrap_or(dev_px * 0.8);
    let pct_ascent = font.horizontal_line_metrics(pct_px).map(|m| m.ascent).unwrap_or(pct_px * 0.8);
    let icon_sz = (15.0 * s).round();
    let bolt_sz = (11.5 * s).round();

    for d in devices {
        let accent = theme.accent(d.battery.as_ref());
        let pct = d.battery.map(|b| b.percent);
        let charging = d.battery.map(|b| b.charging).unwrap_or(false);
        let low = d.battery.map(|b| !b.charging && b.percent < 20).unwrap_or(false);

        c.fill_rrect(pad, y, inner_w, card_h, (7.0 * s).round(), card_bg, 0.92);
        c.stroke_rrect(pad, y, inner_w, card_h, (7.0 * s).round(), 1.0, border, 0.08);

        let cp = (10.0 * s).round();
        let ix = pad + cp;
        let top_row_y = y + (9.0 * s).round();
        let icon_rgb = if pct.is_none() { theme.muted() } else { theme.fg() };
        draw_icon(
            &mut c,
            d.icon,
            ix + icon_sz * 0.5,
            top_row_y + dev_px * 0.55,
            icon_sz,
            icon_rgb,
            0.95,
        );
        c.draw_text(
            font,
            d.name,
            ix + icon_sz + 7.0 * s,
            top_row_y + dev_ascent,
            dev_px,
            theme.fg(),
            1.0,
        );

        let pct_str = crate::display::pct_text(d.battery.as_ref());
        let ptw = line_width(font, &pct_str, pct_px);
        let pct_x = pad + inner_w - cp - ptw;
        let pct_rgb = if pct.is_none() {
            theme.muted()
        } else if low {
            accent
        } else {
            theme.fg()
        };
        c.draw_text(font, &pct_str, pct_x, top_row_y + pct_ascent * 0.95, pct_px, pct_rgb, 1.0);
        if charging {
            draw_bolt_icon(&mut c, pct_x - bolt_sz * 0.65, top_row_y + dev_px * 0.55, bolt_sz, accent, 1.0);
        }

        // Progress bar
        let bar_y = y + (32.0 * s).round();
        let bar_h = (5.0 * s).max(4.0);
        draw_bar(&mut c, ix, bar_y, inner_w - 2.0 * cp, bar_h, pct, accent, theme);

        // Status / ETA line
        let st_y = bar_y + bar_h + (5.0 * s).round();
        c.draw_text(font, d.status, ix, st_y + sub_ascent, sub_px, theme.muted(), 0.95);

        y += card_h + card_gap;
    }

    // Footer hint
    let hint = "Right-click strip for settings & layout";
    let hint_px = (10.0 * s).round();
    let hw = line_width(font, hint, hint_px);
    let hint_ascent = font.horizontal_line_metrics(hint_px).map(|m| m.ascent).unwrap_or(hint_px * 0.8);
    c.draw_text(
        font,
        hint,
        (w as f32 - hw) * 0.5,
        y + 3.0 * s + hint_ascent,
        hint_px,
        theme.muted(),
        0.78,
    );

    (c, refresh_rect)
}

// ---------------------------------------------------------------- Dynamic Tray Icon

/// Render a crisp BGRA battery icon for the system tray reflecting the
/// lowest active battery reading (or grey outline when offline).
pub fn render_tray_icon(size: u32, mouse: Option<Battery>, headset: Option<Battery>, controller: Option<Battery>) -> Vec<u8> {
    let s = size.clamp(16, 64);
    let mut c = Canvas::new(s, s);
    let f = s as f32;

    let all = [mouse, headset, controller];
    let chosen: Option<Battery> = all.iter().flatten().copied().min_by_key(|b| b.percent);
    let any_low = all.iter().flatten().any(|b| !b.charging && b.percent < 20);
    let accent = Theme::Dark.accent(chosen.as_ref());

    // Battery shell
    let bx = f * 0.08;
    let by = f * 0.24;
    let bw = f * 0.76;
    let bh = f * 0.52;
    let stroke = (f * 0.08).max(1.2);
    let rad = (f * 0.10).max(1.5);
    c.fill_rrect(bx, by, bw, bh, rad, [0x1C, 0x1C, 0x20], 0.85);
    c.stroke_rrect(bx, by, bw, bh, rad, stroke, [0xEC, 0xEC, 0xF0], 0.96);
    // Battery terminal nub
    c.fill_rrect(
        bx + bw + f * 0.02,
        by + bh * 0.28,
        f * 0.10,
        bh * 0.44,
        f * 0.04,
        [0xEC, 0xEC, 0xF0],
        0.96,
    );

    // Fill level
    if let Some(b) = chosen {
        let pad = stroke + f * 0.05;
        let max_fw = (bw - 2.0 * pad).max(2.0);
        let fw = (max_fw * (b.percent.min(100) as f32 / 100.0)).max(2.0);
        let fh = (bh - 2.0 * pad).max(2.0);
        if b.percent > 0 {
            c.fill_rrect(bx + pad, by + pad, fw, fh, (rad * 0.4).max(1.0), accent, 1.0);
        }
    }

    // Low battery red badge in bottom-right corner
    if any_low {
        c.fill_circle(f * 0.82, f * 0.78, f * 0.17, [0xFF, 0x45, 0x3A], 1.0);
    }

    c.px
}

// ---------------------------------------------------------------- PNG

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut c = Vec::with_capacity(4 + data.len());
    c.extend_from_slice(kind);
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

/// Encode straight (non-premultiplied) RGBA as PNG, stored deflate blocks.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * 4 + 1) as usize * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * w as usize * 4..(y + 1) * w as usize * 4]);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    if raw.is_empty() {
        z.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        let len = c.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Opaque RGB image used for previews.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn new(w: u32, h: u32, bg: Rgb) -> Self {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for _ in 0..w * h {
            rgb.extend_from_slice(&bg);
        }
        Image { w, h, rgb }
    }
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for yy in y.max(0)..(y + h).min(self.h as i32) {
            for xx in x.max(0)..(x + w).min(self.w as i32) {
                let i = ((yy as u32 * self.w + xx as u32) * 3) as usize;
                self.rgb[i..i + 3].copy_from_slice(&c);
            }
        }
    }
    /// Composite a premultiplied BGRA canvas at (x, y).
    pub fn blit(&mut self, c: &Canvas, x: i32, y: i32) {
        for cy in 0..c.h as i32 {
            for cx in 0..c.w as i32 {
                let (ix, iy) = (x + cx, y + cy);
                if ix < 0 || iy < 0 || ix >= self.w as i32 || iy >= self.h as i32 {
                    continue;
                }
                let s = ((cy as u32 * c.w + cx as u32) * 4) as usize;
                let d = ((iy as u32 * self.w + ix as u32) * 3) as usize;
                let a = c.px[s + 3] as u32;
                for (k, sk) in [(0usize, 2usize), (1, 1), (2, 0)] {
                    let v = c.px[s + sk] as u32 + self.rgb[d + k] as u32 * (255 - a) / 255;
                    self.rgb[d + k] = v.min(255) as u8;
                }
            }
        }
    }
    pub fn png(&self) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((self.w * self.h * 4) as usize);
        for p in self.rgb.chunks(3) {
            rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
        encode_png(self.w, self.h, &rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_and_adler_known_values() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn png_structure() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 128]);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 1]);
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
    }

    #[test]
    fn blit_composites_premultiplied() {
        let mut img = Image::new(1, 1, [100, 100, 100]);
        let c = Canvas {
            w: 1,
            h: 1,
            px: vec![0, 0, 0, 128],
        };
        img.blit(&c, 0, 0);
        assert_eq!(img.rgb, vec![49, 49, 49]);
        let c = Canvas {
            w: 1,
            h: 1,
            px: vec![10, 20, 30, 255],
        };
        img.blit(&c, 0, 0);
        assert_eq!(img.rgb, vec![30, 20, 10]);
    }

    #[test]
    fn renders_all_styles_and_flyout_when_font_available() {
        let Ok(font) = load_font() else { return };
        let b1 = Battery {
            percent: 85,
            approx: false,
            charging: false,
        };
        let b2 = Battery {
            percent: 14,
            approx: false,
            charging: false,
        };
        let items = crate::display::items(true, Some(&b1), true, Some(&b2), true, None, false, Theme::Dark);
        for style in [Style::Stacked, Style::Inline, Style::Minimal] {
            let c = render_strip(&font, &items, style, Theme::Dark, 48, 96, false, false);
            assert_eq!(c.h, 48);
            assert!(c.w >= 24 && c.w < 300);
            assert!(c.px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
        }
        let devs = [
            FlyoutDevice {
                icon: IconKind::Mouse,
                name: "Mouse",
                battery: Some(b1),
                status: "Discharging · ~12h left",
            },
            FlyoutDevice {
                icon: IconKind::Headset,
                name: "Headset",
                battery: Some(b2),
                status: "Discharging · ~45m left",
            },
        ];
        let (fc, btn) = render_flyout(&font, &devs, "Updated 12s ago", Theme::Dark, 96, false);
        assert!(fc.w > 200 && fc.h > 150);
        assert!(!btn.is_empty());
        assert!(fc.px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }

    #[test]
    fn minimal_shows_all_three_bars() {
        let b = Battery {
            percent: 100,
            approx: false,
            charging: false,
        };
        let items = crate::display::items(true, Some(&b), true, Some(&b), true, Some(&b), false, Theme::Dark);
        for (h, scale) in [(40, 1.0), (48, 1.0), (60, 1.25), (72, 1.5), (96, 2.0)] {
            let c = render_minimal(&items, Theme::Dark, h, scale, false, false);
            let x = (c.w as f32 - 15.0 * scale) as usize;
            let mut bars = 0;
            let mut inside = false;
            for row in c.px.chunks_exact(c.w as usize * 4) {
                let filled = row[x * 4 + 3] > 128;
                if filled && !inside {
                    bars += 1;
                }
                inside = filled;
            }
            assert_eq!(bars, 3, "height {h}");
            assert!(!inside);
        }
    }

    #[test]
    fn tray_icon_premultiplied() {
        let px = render_tray_icon(
            32,
            Some(Battery {
                percent: 15,
                approx: false,
                charging: false,
            }),
            None,
            None,
        );
        assert_eq!(px.len(), 32 * 32 * 4);
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
}
