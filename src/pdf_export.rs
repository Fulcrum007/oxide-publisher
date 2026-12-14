use crate::*;
use eframe::egui;
use std::collections::{BTreeSet, HashMap};

// 5. PDF 1.7 STREAM ENGINE (DETERMINISTIC RASTER ON WINDOWS, VECTOR FALLBACK ELSEWHERE)
// ============================================================================

/// Marker reached from a tile edge when drawing N-up crop marks. Kept well
/// below the default margin so marks stay inside the sheet.
const CROP_MARK_MAX_LEN_PT: f32 = 9.0_f32;
const CROP_MARK_MIN_LEN_PT: f32 = 2.0_f32;
/// Gap between the trim edge and the start of a single-page crop mark.
const SHEET_CROP_MARK_GAP_PT: f32 = 4.0_f32;
/// Maximum single-page crop-mark length (matches the 18 pt bleed reserve).
const SHEET_CROP_MARK_MAX_LEN_PT: f32 = 14.0_f32;
/// Minimum bleed reserve added when commercial crop marks are requested.
const MIN_CROP_MARK_BLEED_PT: f32 = 18.0_f32;
/// Cubic Bezier quadruple used by the cloud/heart outline helpers.
type PdfBezier = ((f32, f32), (f32, f32), (f32, f32), (f32, f32));
/// Refuse to allocate raster buffers beyond this many pixels. 200 MP covers
/// A3/Tabloid at 600 DPI (about 70 MP) and 36×36 in at 300 DPI while keeping
/// worst-case bitmap + RGB buffers bounded instead of risking an OOM abort.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_RASTER_PIXELS: u64 = 200_000_000;

// Structure to hold image data for PDF XObject generation.
// The resource name is `/Im{obj_id}`; content streams look up the object id via
// an `ElementId -> obj_id` map so image deduplication never depends on ids being
// unique across pages/master.
#[derive(Clone, Debug)]
pub struct PageImageInfo {
    pub obj_id: usize,
    pub width_px: usize,
    pub height_px: usize,
    pub rgb_bytes: Vec<u8>,
}

/// Page geometry for generated PDF pages. `media_*` is the full page
/// (including any bleed reserve) and the trim rectangle is expressed in the
/// same bottom-left origin coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PdfPageBoxes {
    media_w: f32,
    media_h: f32,
    trim_x0: f32,
    trim_y0: f32,
    trim_x1: f32,
    trim_y1: f32,
}

impl PdfPageBoxes {
    fn full(w: f32, h: f32) -> Self {
        Self {
            media_w: w,
            media_h: h,
            trim_x0: 0.0_f32,
            trim_y0: 0.0_f32,
            trim_x1: w,
            trim_y1: h,
        }
    }

    fn with_bleed(page_w: f32, page_h: f32, bleed: f32) -> Self {
        let b = if bleed.is_finite() { bleed.max(0.0_f32) } else { 0.0_f32 };
        Self {
            media_w: page_w + b * 2.0_f32,
            media_h: page_h + b * 2.0_f32,
            trim_x0: b,
            trim_y0: b,
            trim_x1: b + page_w,
            trim_y1: b + page_h,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let values = [self.media_w, self.media_h, self.trim_x0, self.trim_y0, self.trim_x1, self.trim_y1];
        if values.iter().any(|v| !v.is_finite()) {
            return Err("Page geometry contains a non-finite value".to_string());
        }
        if self.media_w <= 0.0_f32 || self.media_h <= 0.0_f32 {
            return Err("Page dimensions must be positive".to_string());
        }
        if self.trim_x0 < 0.0_f32
            || self.trim_y0 < 0.0_f32
            || self.trim_x1 <= self.trim_x0
            || self.trim_y1 <= self.trim_y0
            || self.trim_x1 > self.media_w + 0.01_f32
            || self.trim_y1 > self.media_h + 0.01_f32
        {
            return Err("Trim box must lie inside the page mediabox".to_string());
        }
        Ok(())
    }
}

/// Computes how far crop marks may extend from each tile edge without crossing
/// into a neighbouring tile's content. Returns `(left, right, top, bottom)`.
/// Interior edges are limited to half the gutter; outer edges use the sheet
/// margin. Mark lengths below 2 pt are suppressed entirely.
#[allow(clippy::too_many_arguments)]
fn tile_crop_mark_reach(
    tile_x: f32,
    tile_y: f32,
    page_w: f32,
    page_h: f32,
    sheet_w: f32,
    sheet_h: f32,
    col: usize,
    row: usize,
    cols: usize,
    rows: usize,
    gap_h: f32,
    gap_v: f32,
) -> (f32, f32, f32, f32) {
    if cols == 0 || rows == 0 || !tile_x.is_finite() || !tile_y.is_finite() {
        return (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    }
    let gap_h = if gap_h.is_finite() { gap_h.max(0.0_f32) } else { 0.0_f32 };
    let gap_v = if gap_v.is_finite() { gap_v.max(0.0_f32) } else { 0.0_f32 };
    let left_raw = if col == 0 { tile_x } else { gap_h * 0.5_f32 };
    let right_raw = if col + 1 >= cols { sheet_w - (tile_x + page_w) } else { gap_h * 0.5_f32 };
    let top_raw = if row == 0 { tile_y } else { gap_v * 0.5_f32 };
    let bottom_raw = if row + 1 >= rows { sheet_h - (tile_y + page_h) } else { gap_v * 0.5_f32 };
    let clean = |v: f32| -> f32 {
        if !v.is_finite() || v < CROP_MARK_MIN_LEN_PT {
            0.0_f32
        } else {
            v.min(CROP_MARK_MAX_LEN_PT)
        }
    };
    (clean(left_raw), clean(right_raw), clean(top_raw), clean(bottom_raw))
}

/// Bleed reserve used for commercial marks. Kept in one place so raster and
/// vector page-box code cannot drift apart again.
fn bleed_for_crop_marks(doc: &PublisherDocument, include_crop_marks: bool) -> f32 {
    if !include_crop_marks {
        return 0.0_f32;
    }
    let bleed = doc.margins.bleed;
    if bleed.is_finite() {
        bleed.max(MIN_CROP_MARK_BLEED_PT)
    } else {
        MIN_CROP_MARK_BLEED_PT
    }
}

/// Length of the corner ticks drawn just outside the trim on a single page.
fn single_page_crop_mark_len(bleed: f32) -> f32 {
    let available = bleed - SHEET_CROP_MARK_GAP_PT;
    if !available.is_finite() || available <= 0.0_f32 {
        0.0_f32
    } else {
        available.min(SHEET_CROP_MARK_MAX_LEN_PT)
    }
}

fn push_pdf_octal(out: &mut String, byte: u8) {
    out.push('\\');
    out.push(char::from(b'0' + (byte >> 6)));
    out.push(char::from(b'0' + ((byte >> 3) & 0x07)));
    out.push(char::from(b'0' + (byte & 0x07)));
}

/// Escapes a Rust string for a PDF literal string using WinAnsiEncoding.
///
/// WinAnsi codes 0x80–0x9F are mapped from their Unicode equivalents (so
/// €, …, ™, Š, œ, etc. survive), Latin-1 0xA0–0xFF is emitted as octal, and
/// characters that WinAnsi cannot represent are rendered as `?` so silent text
/// loss is at least visible in the output.
pub fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '₱' => out.push_str("PHP "),
            // Typographic punctuation and WinAnsi 0x80–0x9F equivalents.
            '\u{2014}' => push_pdf_octal(&mut out, 0x97),
            '\u{2013}' => push_pdf_octal(&mut out, 0x96),
            '\u{201C}' => push_pdf_octal(&mut out, 0x93),
            '\u{201D}' => push_pdf_octal(&mut out, 0x94),
            '\u{2018}' => push_pdf_octal(&mut out, 0x91),
            '\u{2019}' => push_pdf_octal(&mut out, 0x92),
            '\u{2022}' => push_pdf_octal(&mut out, 0x95),
            '€' => push_pdf_octal(&mut out, 0x80),
            '\u{201A}' => push_pdf_octal(&mut out, 0x82),
            '\u{0192}' => push_pdf_octal(&mut out, 0x83),
            '\u{201E}' => push_pdf_octal(&mut out, 0x84),
            '\u{2026}' => push_pdf_octal(&mut out, 0x85),
            '\u{2020}' => push_pdf_octal(&mut out, 0x86),
            '\u{2021}' => push_pdf_octal(&mut out, 0x87),
            '\u{02C6}' => push_pdf_octal(&mut out, 0x88),
            '\u{2030}' => push_pdf_octal(&mut out, 0x89),
            '\u{0160}' => push_pdf_octal(&mut out, 0x8A),
            '\u{2039}' => push_pdf_octal(&mut out, 0x8B),
            '\u{0152}' => push_pdf_octal(&mut out, 0x8C),
            '\u{017D}' => push_pdf_octal(&mut out, 0x8E),
            '\u{02DC}' => push_pdf_octal(&mut out, 0x98),
            '\u{2122}' => push_pdf_octal(&mut out, 0x99),
            '\u{0161}' => push_pdf_octal(&mut out, 0x9A),
            '\u{203A}' => push_pdf_octal(&mut out, 0x9B),
            '\u{0153}' => push_pdf_octal(&mut out, 0x9C),
            '\u{017E}' => push_pdf_octal(&mut out, 0x9E),
            '\u{0178}' => push_pdf_octal(&mut out, 0x9F),
            // Low-risk typographic fallbacks that are not in WinAnsi.
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2015}' | '\u{2212}' => out.push('-'),
            '\u{00A0}' | '\u{2007}' | '\u{2009}' | '\u{200A}' | '\u{202F}' | '\u{200B}' => out.push(' '),
            '\t' => out.push(' '),
            c if (c as u32) >= 32 && (c as u32) <= 126 => out.push(c),
            c if (c as u32) >= 160 && (c as u32) <= 255 => {
                push_pdf_octal(&mut out, c as u8);
            }
            c if c.is_control() || c.is_whitespace() => out.push(' '),
            // WinAnsi cannot represent this character; make the loss visible.
            _ => out.push('?'),
        }
    }
    out
}

pub fn estimate_pdf_text_width(text: &str, font_size: f32, is_bold: bool) -> f32 {
    let mut width_units = 0.0_f32;
    for ch in text.chars() {
        let w = if is_bold {
            match ch {
                ' ' => 0.278_f32,
                'i' | 'j' | 'l' | '\'' | ',' | '.' | '/' | ':' | ';' => 0.278_f32,
                'I' | 't' | 'f' | 'r' => 0.333_f32,
                'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' | 'J' => 0.556_f32,
                'a' | 'b' | 'd' | 'e' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' => 0.611_f32,
                '0'..='9' => 0.556_f32,
                'A' | 'B' | 'C' | 'D' | 'E' | 'G' | 'H' | 'K' | 'N' | 'O' | 'P' | 'R' | 'S' | 'U' | 'V' | 'X' | 'Y' => 0.722_f32,
                'F' | 'L' | 'T' | 'Z' => 0.611_f32,
                'm' | 'M' => 0.833_f32,
                'w' | 'W' => 0.944_f32,
                '@' | '%' => 0.975_f32,
                _ => 0.600_f32,
            }
        } else {
            match ch {
                ' ' => 0.278_f32,
                'i' | 'j' | 'l' => 0.222_f32,
                'f' | 'r' | 't' | 'I' | '.' | ',' | ':' | ';' | '!' => 0.278_f32,
                'c' | 's' | 'k' | 'v' | 'x' | 'y' | 'z' | 'J' => 0.500_f32,
                'a' | 'b' | 'd' | 'e' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' => 0.556_f32,
                '0'..='9' => 0.556_f32,
                'A' | 'B' | 'E' | 'F' | 'K' | 'P' | 'R' | 'S' | 'T' | 'U' | 'V' | 'X' | 'Y' | 'Z' => 0.667_f32,
                'C' | 'D' | 'G' | 'H' | 'N' | 'O' | 'Q' => 0.722_f32,
                'M' => 0.833_f32,
                'm' => 0.833_f32,
                'w' | 'W' => 0.944_f32,
                '@' => 1.015_f32,
                '%' => 0.889_f32,
                _ => 0.556_f32,
            }
        };
        width_units += w;
    }
    width_units * font_size
}




#[cfg(target_os = "windows")]
pub static GDI_TOKEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(target_os = "windows")]
static GDI_INIT: std::sync::Once = std::sync::Once::new();

#[cfg(target_os = "windows")]
pub fn ensure_gdiplus_started() -> bool {
    GDI_INIT.call_once(|| {
        let input = GdiplusStartupInput {
            gdiplus_version: 1,
            debug_event_callback: 0,
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let mut token: usize = 0;
        unsafe {
            if GdiplusStartup(&mut token, &input, std::ptr::null_mut()) == 0 {
                GDI_TOKEN.store(token, std::sync::atomic::Ordering::SeqCst);
            }
        }
    });
    GDI_TOKEN.load(std::sync::atomic::Ordering::SeqCst) != 0
}

pub struct NativePageRasterizer;

#[cfg(target_os = "windows")]
impl NativePageRasterizer {
    unsafe fn gdip_render_poly(
        g: *mut std::ffi::c_void,
        has_fill: Option<*mut std::ffi::c_void>,
        pen: Option<*mut std::ffi::c_void>,
        pts: &[(f32, f32)],
        closed: bool,
    ) {
        if pts.len() < 2 { return; }
        let mut path = std::ptr::null_mut();
        if GdipCreatePath(0, &mut path) == 0 && !path.is_null() {
            for i in 0..pts.len() - 1 {
                GdipAddPathLine(path, pts[i].0, pts[i].1, pts[i + 1].0, pts[i + 1].1);
            }
            if closed {
                let last = pts.len() - 1;
                GdipAddPathLine(path, pts[last].0, pts[last].1, pts[0].0, pts[0].1);
                GdipClosePathFigure(path);
                if let Some(b) = has_fill {
                    if !b.is_null() {
                        GdipFillPath(g, b, path);
                    }
                }
            }
            if let Some(p) = pen {
                if !p.is_null() {
                    GdipDrawPath(g, p, path);
                }
            }
            GdipDeletePath(path);
        }
    }

    pub fn to_argb(c: [u8; 4]) -> u32 {
        ((c[3] as u32) << 24) | ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32)
    }

    /// Creates a solid-fill brush, returning `None` instead of a null handle.
    unsafe fn create_solid_brush(color: u32) -> Option<*mut std::ffi::c_void> {
        let mut brush = std::ptr::null_mut();
        if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
            Some(brush)
        } else {
            None
        }
    }

    /// Creates a unit-pixel pen, returning `None` instead of a null handle.
    unsafe fn create_pen(color: u32, width: f32) -> Option<*mut std::ffi::c_void> {
        let mut pen = std::ptr::null_mut();
        if GdipCreatePen1(color, width, 2, &mut pen) == 0 && !pen.is_null() {
            Some(pen)
        } else {
            None
        }
    }

    /// Creates a GDI+ path, returning `None` instead of a null handle.
    unsafe fn create_path() -> Option<*mut std::ffi::c_void> {
        let mut path = std::ptr::null_mut();
        if GdipCreatePath(0, &mut path) == 0 && !path.is_null() {
            Some(path)
        } else {
            None
        }
    }

    /// Creates a GDI+ string format, returning `None` instead of a null handle.
    unsafe fn create_string_format(flags: i32, language: u16) -> Option<*mut std::ffi::c_void> {
        let mut fmt = std::ptr::null_mut();
        if GdipCreateStringFormat(flags, language, &mut fmt) == 0 && !fmt.is_null() {
            Some(fmt)
        } else {
            None
        }
    }

    /// Resolves a font family with graceful fallbacks (Segoe UI then Arial).
    unsafe fn create_font_family(family_name: &str) -> Option<*mut std::ffi::c_void> {
        let mut candidates: Vec<&str> = Vec::with_capacity(3);
        let trimmed = family_name.trim();
        if !trimmed.is_empty() {
            candidates.push(trimmed);
        }
        candidates.push("Segoe UI");
        candidates.push("Arial");
        for candidate in candidates {
            let wide: Vec<u16> = candidate.encode_utf16().chain(std::iter::once(0)).collect();
            let mut family = std::ptr::null_mut();
            if GdipCreateFontFamilyFromName(wide.as_ptr(), std::ptr::null_mut(), &mut family) == 0 && !family.is_null() {
                return Some(family);
            }
        }
        None
    }

    unsafe fn apply_gdip_dash(pen: *mut std::ffi::c_void, stroke: &StrokeStyle) {
        if pen.is_null() {
            return;
        }
        let dp = stroke.effective_dash_pattern();
        let pat = dp.intervals();
        if !pat.is_empty() {
            GdipSetPenDashStyle(pen, 5); // DashStyleCustom
            GdipSetPenDashArray(pen, pat.as_ptr(), pat.len() as i32);
            if dp == DashPattern::RoundDot {
                GdipSetPenDashCap197819(pen, 2); // DashCapRound
            }
        }
    }

    unsafe fn gdip_draw_arrowhead(
        g: *mut std::ffi::c_void,
        color: u32,
        from: (f32, f32),
        to: (f32, f32),
        arrow_len: f32,
    ) {
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let len = (dx * dx + dy * dy).sqrt().max(0.001_f32);
        let ux = dx / len;
        let uy = dy / len;
        let nx = -uy;
        let ny = ux;
        let p1 = (to.0 - ux * arrow_len + nx * arrow_len * 0.4_f32, to.1 - uy * arrow_len + ny * arrow_len * 0.4_f32);
        let p2 = (to.0 - ux * arrow_len - nx * arrow_len * 0.4_f32, to.1 - uy * arrow_len - ny * arrow_len * 0.4_f32);
        if let Some(brush) = Self::create_solid_brush(color) {
            Self::gdip_render_poly(g, Some(brush), None, &[to, p1, p2], true);
            GdipDeleteBrush(brush);
        }
    }

    /// Renders all supplied elements into a GDI+ graphics context.
    ///
    /// # Safety
    /// `g` must be a live `GpGraphics*` obtained from GDI+ (for example via
    /// `GdipGetImageGraphicsContext`) that remains valid for the duration of
    /// this call. All current callers pass a handle they just validated.
    pub unsafe fn render_elements_to_graphics(
        doc: &PublisherDocument,
        elements: &[&LayoutElement],
        item_idx: usize,
        scale: f32,
        g: *mut std::ffi::c_void,
        img_cache: &mut HashMap<(String, ImageColorMode), (usize, usize, Vec<u8>)>,
    ) {
        unsafe {
            if g.is_null() {
                return;
            }
            for elem in elements {
                if !elem.visible { continue; }
                let layer_ok = doc.layers.iter().find(|l| l.id == elem.layer_id).map(|l| l.visible && l.printable).unwrap_or(true);
                if !layer_ok { continue; }
                let ex = elem.x * scale;
                let ey = elem.y * scale;
                let ew = elem.width * scale;
                let eh = elem.height * scale;

                let is_rotated = elem.rotation_deg.abs() > 0.001_f32;
                let mut elem_state = 0u32;
                let mut rotation_saved = false;
                if is_rotated && GdipSaveGraphics(g, &mut elem_state) == 0 {
                    rotation_saved = true;
                    let cx = ex + ew * 0.5_f32;
                    let cy = ey + eh * 0.5_f32;
                    GdipTranslateWorldTransform(g, cx, cy, 0);
                    GdipRotateWorldTransform(g, elem.rotation_deg, 0);
                    GdipTranslateWorldTransform(g, -cx, -cy, 0);
                }

                match &elem.payload {
                    ElementPayload::Shape { kind, fill, stroke, shadow } => {
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        if shadow.enabled {
                            if let Some(sb) = Self::create_solid_brush(Self::to_argb(with_op(shadow.color))) {
                            let sx = ex + shadow.offset_x * scale;
                            let sy = ey + shadow.offset_y * scale;
                            match kind {
                                ShapeKind::Rectangle { corner_radius } | ShapeKind::RoundedRect { corner_radius } => {
                                    let sr = (corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                    if sr > 1.0_f32 {
                                        if let Some(spath) = Self::create_path() {
                                            let d = sr * 2.0_f32;
                                            GdipAddPathArc(spath, sx, sy, d, d, 180.0_f32, 90.0_f32);
                                            GdipAddPathArc(spath, sx + ew - d, sy, d, d, 270.0_f32, 90.0_f32);
                                            GdipAddPathArc(spath, sx + ew - d, sy + eh - d, d, d, 0.0_f32, 90.0_f32);
                                            GdipAddPathArc(spath, sx, sy + eh - d, d, d, 90.0_f32, 90.0_f32);
                                            GdipClosePathFigure(spath);
                                            GdipFillPath(g, sb, spath);
                                            GdipDeletePath(spath);
                                        }
                                    } else {
                                        GdipFillRectangle(g, sb, sx, sy, ew, eh);
                                    }
                                }
                                ShapeKind::Circle | ShapeKind::Ellipse => {
                                    GdipFillEllipse(g, sb, sx, sy, ew, eh);
                                }
                                ShapeKind::Triangle => {
                                    let pts = [(sx + ew * 0.5_f32, sy), (sx + ew, sy + eh), (sx, sy + eh)];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::RightTriangle => {
                                    let pts = [(sx, sy), (sx + ew, sy + eh), (sx, sy + eh)];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Diamond => {
                                    let pts = [(sx + ew * 0.5_f32, sy), (sx + ew, sy + eh * 0.5_f32), (sx + ew * 0.5_f32, sy + eh), (sx, sy + eh * 0.5_f32)];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Octagon => {
                                    let k = 0.29289_f32;
                                    let pts = [
                                        (sx + ew * k, sy), (sx + ew * (1.0 - k), sy),
                                        (sx + ew, sy + eh * k), (sx + ew, sy + eh * (1.0 - k)),
                                        (sx + ew * (1.0 - k), sy + eh), (sx + ew * k, sy + eh),
                                        (sx, sy + eh * (1.0 - k)), (sx, sy + eh * k),
                                    ];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Hexagon => {
                                    let (cx, cy, rx, ry) = (sx + ew * 0.5_f32, sy + eh * 0.5_f32, ew * 0.5_f32, eh * 0.5_f32);
                                    let pts: Vec<(f32, f32)> = (0..6).map(|i| {
                                        let a = std::f32::consts::PI / 3.0_f32 * i as f32;
                                        (cx + a.cos() * rx, cy + a.sin() * ry)
                                    }).collect();
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Star4 | ShapeKind::Star5 | ShapeKind::Star6 => {
                                    let points = match kind { ShapeKind::Star4 => 4, ShapeKind::Star5 => 5, _ => 6 };
                                    let inner = match points { 4 => 0.38_f32, 5 => 0.381966_f32, _ => 0.55_f32 };
                                    let (cx, cy, rx, ry) = (sx + ew * 0.5_f32, sy + eh * 0.5_f32, ew * 0.5_f32, eh * 0.5_f32);
                                    let total = points * 2;
                                    let pts: Vec<(f32, f32)> = (0..total).map(|i| {
                                        let a = (i as f32) * (std::f32::consts::TAU / total as f32) - std::f32::consts::FRAC_PI_2;
                                        let m = if i % 2 == 0 { 1.0_f32 } else { inner };
                                        (cx + a.cos() * rx * m, cy + a.sin() * ry * m)
                                    }).collect();
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Callout => {
                                    let by = sy + eh * 0.78_f32;
                                    let cr = (8.0_f32 * scale).min(eh * 0.15_f32);
                                    let pts = [
                                        (sx + cr, sy), (sx + ew - cr, sy), (sx + ew, sy + cr), (sx + ew, by - cr),
                                        (sx + ew - cr, by), (sx + ew * 0.45_f32, by), (sx + ew * 0.18_f32, sy + eh),
                                        (sx + ew * 0.28_f32, by), (sx + cr, by), (sx, by - cr), (sx, sy + cr),
                                    ];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Cross => {
                                    let (w3, h3) = (ew / 3.0_f32, eh / 3.0_f32);
                                    let pts = [
                                        (sx + w3, sy), (sx + 2.0 * w3, sy), (sx + 2.0 * w3, sy + h3),
                                        (sx + ew, sy + h3), (sx + ew, sy + 2.0 * h3), (sx + 2.0 * w3, sy + 2.0 * h3),
                                        (sx + 2.0 * w3, sy + eh), (sx + w3, sy + eh), (sx + w3, sy + 2.0 * h3),
                                        (sx, sy + 2.0 * h3), (sx, sy + h3), (sx + w3, sy + h3),
                                    ];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Heart => {
                                    let pts: Vec<(f32, f32)> = (0..36).map(|i| {
                                        let t = (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                        let rx = 16.0_f32 * t.sin().powi(3);
                                        let ry = -(13.0_f32 * t.cos() - 5.0_f32 * (2.0_f32 * t).cos() - 2.0_f32 * (3.0_f32 * t).cos() - (4.0_f32 * t).cos());
                                        (sx + ((rx + 16.0_f32) / 32.0_f32) * ew, sy + ((ry + 17.0_f32) / 29.0_f32) * eh)
                                    }).collect();
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Trapezoid => {
                                    let pts = [(sx + ew * 0.2_f32, sy), (sx + ew * 0.8_f32, sy), (sx + ew, sy + eh), (sx, sy + eh)];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Parallelogram => {
                                    let pts = [(sx + ew * 0.25_f32, sy), (sx + ew, sy), (sx + ew * 0.75_f32, sy + eh), (sx, sy + eh)];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::RibbonBanner => {
                                    let pts = [
                                        (sx, sy), (sx + ew, sy), (sx + ew * 0.92_f32, sy + eh * 0.5_f32),
                                        (sx + ew, sy + eh), (sx, sy + eh), (sx + ew * 0.08_f32, sy + eh * 0.5_f32),
                                    ];
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Cylinder => {
                                    let rx = ew * 0.5_f32;
                                    let ry = (eh * 0.18_f32).min(ew * 0.35_f32).max(2.0_f32);
                                    let (cx, cy_top, cy_bot) = (sx + rx, sy + ry, sy + eh - ry);
                                    let mut pts = Vec::with_capacity(36);
                                    pts.push((sx, cy_top));
                                    pts.push((sx, cy_bot));
                                    for i in 1..=15 {
                                        let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                        pts.push((cx - a.cos() * rx, cy_bot + a.sin() * ry));
                                    }
                                    pts.push((sx + ew, cy_bot));
                                    pts.push((sx + ew, cy_top));
                                    for i in 1..=15 {
                                        let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                        pts.push((cx + a.cos() * rx, cy_top - a.sin() * ry));
                                    }
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Cloud => {
                                    let beziers: &[PdfBezier] = &[
                                        ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                                        ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                                        ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                                        ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                                        ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                                        ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
                                    ];
                                    let mut pts = Vec::with_capacity(36);
                                    for &(p0, p1, p2, p3) in beziers {
                                        for s in 0..6 {
                                            let t = s as f32 / 6.0_f32;
                                            let omt = 1.0_f32 - t;
                                            let bx = omt*omt*omt * p0.0 + 3.0*omt*omt*t * p1.0 + 3.0*omt*t*t * p2.0 + t*t*t * p3.0;
                                            let by = omt*omt*omt * p0.1 + 3.0*omt*omt*t * p1.1 + 3.0*omt*t*t * p2.1 + t*t*t * p3.1;
                                            pts.push((sx + bx * ew, sy + by * eh));
                                        }
                                    }
                                    Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                }
                                ShapeKind::Line | ShapeKind::Arrow | ShapeKind::ArrowLeft | ShapeKind::DoubleArrow | ShapeKind::DimensionLine | ShapeKind::OrthogonalConnector => {
                                    if let Some(spen) = Self::create_pen(Self::to_argb(with_op(shadow.color)), (stroke.width * scale).max(1.0_f32)) {
                                        if matches!(kind, ShapeKind::OrthogonalConnector) {
                                            let mid_x = sx + ew * 0.5_f32;
                                            Self::gdip_render_poly(g, None, Some(spen), &[(sx, sy), (mid_x, sy), (mid_x, sy + eh), (sx + ew, sy + eh)], false);
                                        } else if matches!(kind, ShapeKind::DimensionLine) {
                                            let mid_y = sy + eh * 0.5_f32;
                                            Self::gdip_render_poly(g, None, Some(spen), &[(sx, mid_y), (sx + ew, mid_y)], false);
                                        } else {
                                            Self::gdip_render_poly(g, None, Some(spen), &[(sx, sy), (sx + ew, sy + eh)], false);
                                        }
                                        GdipDeletePen(spen);
                                    }
                                }
                            }
                            GdipDeleteBrush(sb);
                            }
                        }
                        let has_fill = match fill {
                            FillStyle::Solid(fc) => Self::create_solid_brush(Self::to_argb(with_op(*fc))),
                            FillStyle::LinearGradient { start_color, end_color, angle_deg } => {
                                let mut brush = std::ptr::null_mut();
                                let r_f = GDIRectF { x: ex, y: ey, width: ew, height: eh };
                                if GdipCreateLineBrushFromRectWithAngle(&r_f, Self::to_argb(with_op(*start_color)), Self::to_argb(with_op(*end_color)), *angle_deg, 1, 0, &mut brush) == 0 && !brush.is_null() {
                                    Some(brush)
                                } else {
                                    Self::create_solid_brush(Self::to_argb(with_op(*start_color)))
                                }
                            }
                            _ => None,
                        };
                        let stroke_argb = Self::to_argb(with_op(stroke.color));
                        let pen = if stroke.width > 0.0_f32 {
                            if let Some(p) = Self::create_pen(stroke_argb, (stroke.width * scale).max(1.0_f32)) {
                                GdipSetPenLineJoin(p, 2);
                                Self::apply_gdip_dash(p, stroke);
                                Some(p)
                            } else {
                                None
                            }
                        } else {
                            None
                        };

                        match kind {
                            ShapeKind::Rectangle { corner_radius } | ShapeKind::RoundedRect { corner_radius } => {
                                let r = (corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r <= 1.0_f32 {
                                    if let Some(b) = has_fill { GdipFillRectangle(g, b, ex, ey, ew, eh); }
                                    if let Some(p) = pen { GdipDrawRectangle(g, p, ex, ey, ew, eh); }
                                } else {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, ex, ey, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex + ew - d, ey, d, d, 270.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex + ew - d, ey + eh - d, d, d, 0.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex, ey + eh - d, d, d, 90.0_f32, 90.0_f32);
                                        GdipClosePathFigure(path);
                                        if let Some(b) = has_fill { GdipFillPath(g, b, path); }
                                        if let Some(p) = pen { GdipDrawPath(g, p, path); }
                                        GdipDeletePath(path);
                                    }
                                }
                            }
                            ShapeKind::Circle | ShapeKind::Ellipse => {
                                if let Some(b) = has_fill { GdipFillEllipse(g, b, ex, ey, ew, eh); }
                                if let Some(p) = pen { GdipDrawEllipse(g, p, ex, ey, ew, eh); }
                            }
                            ShapeKind::Triangle => {
                                let pts = [(ex + ew * 0.5_f32, ey), (ex + ew, ey + eh), (ex, ey + eh)];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::RightTriangle => {
                                let pts = [(ex, ey), (ex + ew, ey + eh), (ex, ey + eh)];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Diamond => {
                                let cx = ex + ew * 0.5_f32;
                                let cy = ey + eh * 0.5_f32;
                                let pts = [(cx, ey), (ex + ew, cy), (cx, ey + eh), (ex, cy)];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Octagon => {
                                let k = 0.29289_f32;
                                let pts = [
                                    (ex + ew * k, ey),
                                    (ex + ew * (1.0 - k), ey),
                                    (ex + ew, ey + eh * k),
                                    (ex + ew, ey + eh * (1.0 - k)),
                                    (ex + ew * (1.0 - k), ey + eh),
                                    (ex + ew * k, ey + eh),
                                    (ex, ey + eh * (1.0 - k)),
                                    (ex, ey + eh * k),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Hexagon => {
                                let cx = ex + ew * 0.5_f32;
                                let cy = ey + eh * 0.5_f32;
                                let rx = ew * 0.5_f32;
                                let ry = eh * 0.5_f32;
                                let mut pts = Vec::with_capacity(6);
                                for i in 0..6 {
                                    let angle = std::f32::consts::PI / 3.0_f32 * i as f32;
                                    pts.push((cx + angle.cos() * rx, cy + angle.sin() * ry));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Star5 => {
                                let cx = ex + ew * 0.5_f32;
                                let cy = ey + eh * 0.5_f32;
                                let rx_out = ew * 0.5_f32;
                                let ry_out = eh * 0.5_f32;
                                let inner_ratio = 0.381966_f32;
                                let rx_in = rx_out * inner_ratio;
                                let ry_in = ry_out * inner_ratio;
                                let mut pts = Vec::with_capacity(10);
                                for i in 0..10 {
                                    let angle = (i as f32) * (std::f32::consts::TAU / 10.0_f32) - std::f32::consts::FRAC_PI_2;
                                    let rx = if i % 2 == 0 { rx_out } else { rx_in };
                                    let ry = if i % 2 == 0 { ry_out } else { ry_in };
                                    pts.push((cx + angle.cos() * rx, cy + angle.sin() * ry));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Callout => {
                                let by = ey + eh * 0.78_f32;
                                let cr = (8.0_f32 * scale).min(eh * 0.15_f32);
                                let pts = [
                                    (ex + cr, ey),
                                    (ex + ew - cr, ey),
                                    (ex + ew, ey + cr),
                                    (ex + ew, by - cr),
                                    (ex + ew - cr, by),
                                    (ex + ew * 0.45_f32, by),
                                    (ex + ew * 0.18_f32, ey + eh),
                                    (ex + ew * 0.28_f32, by),
                                    (ex + cr, by),
                                    (ex, by - cr),
                                    (ex, ey + cr),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Star4 | ShapeKind::Star6 => {
                                let points = if matches!(kind, ShapeKind::Star4) { 4 } else { 6 };
                                let cx = ex + ew * 0.5_f32;
                                let cy = ey + eh * 0.5_f32;
                                let rx_out = ew * 0.5_f32;
                                let ry_out = eh * 0.5_f32;
                                let inner_ratio = if points == 4 { 0.38_f32 } else { 0.55_f32 };
                                let total = points * 2;
                                let mut pts = Vec::with_capacity(total);
                                for i in 0..total {
                                    let angle = (i as f32) * (std::f32::consts::TAU / total as f32) - std::f32::consts::FRAC_PI_2;
                                    let m = if i % 2 == 0 { 1.0_f32 } else { inner_ratio };
                                    pts.push((cx + angle.cos() * rx_out * m, cy + angle.sin() * ry_out * m));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Cross => {
                                let w3 = ew / 3.0_f32;
                                let h3 = eh / 3.0_f32;
                                let pts = [
                                    (ex + w3, ey), (ex + 2.0 * w3, ey), (ex + 2.0 * w3, ey + h3),
                                    (ex + ew, ey + h3), (ex + ew, ey + 2.0 * h3), (ex + 2.0 * w3, ey + 2.0 * h3),
                                    (ex + 2.0 * w3, ey + eh), (ex + w3, ey + eh), (ex + w3, ey + 2.0 * h3),
                                    (ex, ey + 2.0 * h3), (ex, ey + h3), (ex + w3, ey + h3),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Heart => {
                                let mut pts = Vec::with_capacity(36);
                                for i in 0..36 {
                                    let t = (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                    let raw_x = 16.0_f32 * t.sin().powi(3);
                                    let raw_y = -(13.0_f32 * t.cos() - 5.0_f32 * (2.0_f32 * t).cos() - 2.0_f32 * (3.0_f32 * t).cos() - (4.0_f32 * t).cos());
                                    pts.push((ex + ((raw_x + 16.0_f32) / 32.0_f32) * ew, ey + ((raw_y + 17.0_f32) / 29.0_f32) * eh));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Trapezoid => {
                                let pts = [(ex + ew * 0.2_f32, ey), (ex + ew * 0.8_f32, ey), (ex + ew, ey + eh), (ex, ey + eh)];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Parallelogram => {
                                let pts = [(ex + ew * 0.25_f32, ey), (ex + ew, ey), (ex + ew * 0.75_f32, ey + eh), (ex, ey + eh)];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::RibbonBanner => {
                                let pts = [
                                    (ex, ey), (ex + ew, ey), (ex + ew * 0.92_f32, ey + eh * 0.5_f32),
                                    (ex + ew, ey + eh), (ex, ey + eh), (ex + ew * 0.08_f32, ey + eh * 0.5_f32),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Cylinder => {
                                let rx = ew * 0.5_f32;
                                let ry = (eh * 0.18_f32).min(ew * 0.35_f32).max(2.0_f32);
                                let cy_top = ey + ry;
                                let cy_bot = ey + eh - ry;
                                let cx = ex + rx;
                                let mut body_pts = Vec::with_capacity(36);
                                body_pts.push((ex, cy_top));
                                body_pts.push((ex, cy_bot));
                                for i in 1..=15 {
                                    let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                    body_pts.push((cx - a.cos() * rx, cy_bot + a.sin() * ry));
                                }
                                body_pts.push((ex + ew, cy_bot));
                                body_pts.push((ex + ew, cy_top));
                                for i in 1..=15 {
                                    let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                    body_pts.push((cx + a.cos() * rx, cy_top - a.sin() * ry));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &body_pts, true);
                                if let Some(b) = has_fill {
                                    GdipFillEllipse(g, b, ex, ey, ew, ry * 2.0_f32);
                                }
                                if let Some(p) = pen {
                                    GdipDrawEllipse(g, p, ex, ey, ew, ry * 2.0_f32);
                                }
                            }
                            ShapeKind::Cloud => {
                                let beziers: &[PdfBezier] = &[
                                    ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                                    ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                                    ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                                    ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                                    ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                                    ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
                                ];
                                let mut pts = Vec::with_capacity(36);
                                for &(p0, p1, p2, p3) in beziers {
                                    for s in 0..6 {
                                        let t = s as f32 / 6.0_f32;
                                        let omt = 1.0_f32 - t;
                                        let bx = omt*omt*omt * p0.0 + 3.0*omt*omt*t * p1.0 + 3.0*omt*t*t * p2.0 + t*t*t * p3.0;
                                        let by = omt*omt*omt * p0.1 + 3.0*omt*omt*t * p1.1 + 3.0*omt*t*t * p2.1 + t*t*t * p3.1;
                                        pts.push((ex + bx * ew, ey + by * eh));
                                    }
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Line => {
                                let pts = [(ex, ey), (ex + ew, ey + eh)];
                                Self::gdip_render_poly(g, None, pen, &pts, false);
                            }
                            ShapeKind::DimensionLine => {
                                let mid_y = ey + eh * 0.5_f32;
                                let tick = (5.0_f32 * scale).min(eh * 0.45_f32);
                                Self::gdip_render_poly(g, None, pen, &[(ex, mid_y), (ex + ew, mid_y)], false);
                                Self::gdip_render_poly(g, None, pen, &[(ex, mid_y - tick), (ex, mid_y + tick)], false);
                                Self::gdip_render_poly(g, None, pen, &[(ex + ew, mid_y - tick), (ex + ew, mid_y + tick)], false);
                                let readout = doc.unit_system.format(elem.width);
                                let wide: Vec<u16> = readout.encode_utf16().collect();
                                if let Some(fam) = Self::create_font_family("Consolas") {
                                    if let Some(fmt) = Self::create_string_format(0x00004000, 0) {
                                        GdipSetStringFormatAlign(fmt, 1);
                                        let rect = GDIRectF { x: ex, y: mid_y - 14.0_f32 * scale, width: ew, height: 14.0_f32 * scale };
                                        if let (Some(path), Some(brush)) = (Self::create_path(), Self::create_solid_brush(stroke_argb)) {
                                            GdipAddPathString(path, wide.as_ptr(), wide.len() as i32, fam, 0, 10.0_f32 * scale, &rect, fmt);
                                            GdipFillPath(g, brush, path);
                                            GdipDeletePath(path);
                                            GdipDeleteBrush(brush);
                                        }
                                        GdipDeleteStringFormat(fmt);
                                    }
                                    GdipDeleteFontFamily(fam);
                                }
                            }
                            ShapeKind::Arrow => {
                                let p0 = (ex, ey);
                                let p1 = (ex + ew, ey + eh);
                                Self::gdip_render_poly(g, None, pen, &[p0, p1], false);
                                Self::gdip_draw_arrowhead(g, stroke_argb, p0, p1, 10.0_f32 * scale);
                            }
                            ShapeKind::ArrowLeft => {
                                let p0 = (ex + ew, ey + eh);
                                let p1 = (ex, ey);
                                Self::gdip_render_poly(g, None, pen, &[p0, p1], false);
                                Self::gdip_draw_arrowhead(g, stroke_argb, p0, p1, 10.0_f32 * scale);
                            }
                            ShapeKind::DoubleArrow => {
                                let p0 = (ex, ey);
                                let p1 = (ex + ew, ey + eh);
                                Self::gdip_render_poly(g, None, pen, &[p0, p1], false);
                                Self::gdip_draw_arrowhead(g, stroke_argb, p0, p1, 10.0_f32 * scale);
                                Self::gdip_draw_arrowhead(g, stroke_argb, p1, p0, 10.0_f32 * scale);
                            }
                            ShapeKind::OrthogonalConnector => {
                                let mid_x = ex + ew * 0.5_f32;
                                let pts = [(ex, ey), (mid_x, ey), (mid_x, ey + eh), (ex + ew, ey + eh)];
                                Self::gdip_render_poly(g, None, pen, &pts, false);
                            }
                            
                        }

                        if let Some(b) = has_fill { GdipDeleteBrush(b); }
                        if let Some(p) = pen { GdipDeletePen(p); }
                    }
                    ElementPayload::TextFrame { text, style, columns, column_gutter_pt, vertical_align, padding_pt, .. } => {
                        let display_text = doc.format_text_for_page(text, item_idx);
                        if !display_text.trim().is_empty() {
                            let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                            let with_op = |c: [u8; 4]| -> [u8; 4] {
                                [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                            };
                            let fam_name = if style.font_family.is_empty() { "Segoe UI" } else { &style.font_family };
                            let family = Self::create_font_family(fam_name).unwrap_or(std::ptr::null_mut());
                            let mut gdi_style = 0;
                            if style.bold { gdi_style |= 1; }
                            if style.italic { gdi_style |= 2; }
                            if style.underline { gdi_style |= 4; }
                            if style.strikethrough { gdi_style |= 8; }

                            let pad_l = padding_pt[3] * scale;
                            let pad_t = padding_pt[0] * scale;
                            let pad_r = padding_pt[1] * scale;
                            let pad_b = padding_pt[2] * scale;
                            let usable_w = (ew - pad_l - pad_r).max(10.0_f32);
                            let usable_h = (eh - pad_t - pad_b).max(10.0_f32);

                            let col_count = (*columns).clamp(1, 6);
                            let col_gutter = if col_count > 1 { (*column_gutter_pt * scale).max(0.0_f32) } else { 0.0_f32 };
                            let total_gutter = if col_count > 1 { col_gutter * (col_count as f32 - 1.0_f32) } else { 0.0_f32 };
                            let col_w = if col_count > 1 && usable_w > total_gutter + 10.0_f32 {
                                ((usable_w - total_gutter) / col_count as f32).max(10.0_f32)
                            } else {
                                usable_w
                            };

                            let fitted_font_size = if style.auto_shrink_to_fit && !display_text.trim().is_empty() {
                                let mut low = 5.0_f32;
                                let mut high = style.font_size;
                                let mut best = style.font_size;
                                let char_count = display_text.chars().count() as f32;
                                for _ in 0..6 {
                                    let mid = (low + high) * 0.5_f32;
                                    let est_lines = (char_count * mid * 0.55_f32 / (usable_w / scale)).ceil().max(1.0);
                                    let est_h = est_lines * (mid * style.line_height_factor.clamp(0.8, 3.0));
                                    if est_h <= (usable_h / scale) * (col_count as f32) {
                                        best = mid;
                                        low = mid;
                                    } else {
                                        high = mid;
                                    }
                                }
                                best
                            } else {
                                style.font_size
                            };
                            let font_size_px = fitted_font_size * scale;

                            let col_chunks: Vec<String> = if col_count == 1 {
                                vec![display_text]
                            } else {
                                let tokens = split_text_into_tokens(&display_text);
                                let per_col = tokens.len().div_ceil(col_count);
                                (0..col_count)
                                    .map(|c| {
                                        let s = c * per_col;
                                        if s >= tokens.len() {
                                            String::new()
                                        } else {
                                            let e = ((c + 1) * per_col).min(tokens.len());
                                            tokens[s..e].concat()
                                        }
                                    })
                                    .collect()
                            };

                            let fmt = Self::create_string_format(0x00004000 /* StringFormatFlagsNoClip */, 0).unwrap_or(std::ptr::null_mut());
                            if !fmt.is_null() {
                                GdipSetStringFormatAlign(fmt, match style.align {
                                    HorizontalAlign::Center => 1,
                                    HorizontalAlign::Right => 2,
                                    _ => 0,
                                });
                                GdipSetStringFormatLineAlign(fmt, match *vertical_align {
                                    VerticalAlign::Center => 1,
                                    VerticalAlign::Bottom => 2,
                                    _ => 0,
                                });
                            }

                            for (c_idx, chunk) in col_chunks.iter().enumerate() {
                                if chunk.trim().is_empty() { continue; }
                                if family.is_null() || fmt.is_null() { continue; }
                                let text_wide: Vec<u16> = chunk.encode_utf16().collect();
                                let layout_rect = GDIRectF {
                                    x: ex + pad_l + (c_idx as f32) * (col_w + col_gutter),
                                    y: ey + pad_t,
                                    width: col_w,
                                    height: usable_h,
                                };

                                // Clip to the column's frame so overset text cannot spill
                                // outside the text frame (StringFormatFlagsNoClip is used
                                // so auto-fit/wrapping matches the editor).
                                let mut clip_state = 0u32;
                                let mut clip_saved = false;
                                if GdipSaveGraphics(g, &mut clip_state) == 0 {
                                    clip_saved = true;
                                    GdipSetClipRect(g, layout_rect.x, layout_rect.y, layout_rect.width, layout_rect.height, 1);
                                }

                                if let Some(path) = Self::create_path() {
                                    GdipAddPathString(path, text_wide.as_ptr(), text_wide.len() as i32, family, gdi_style, font_size_px, &layout_rect, fmt);

                                    // 1. Text Drop Shadow
                                    if style.shadow.enabled {
                                        if let Some(s_brush) = Self::create_solid_brush(Self::to_argb(with_op(style.shadow.color))) {
                                            if let Some(s_path) = Self::create_path() {
                                                let s_rect = GDIRectF {
                                                    x: layout_rect.x + style.shadow.offset_x * scale,
                                                    y: layout_rect.y + style.shadow.offset_y * scale,
                                                    width: layout_rect.width,
                                                    height: layout_rect.height,
                                                };
                                                GdipAddPathString(s_path, text_wide.as_ptr(), text_wide.len() as i32, family, gdi_style, font_size_px, &s_rect, fmt);
                                                GdipFillPath(g, s_brush, s_path);
                                                GdipDeletePath(s_path);
                                            }
                                            GdipDeleteBrush(s_brush);
                                        }
                                    }

                                    // 2. Text Outline (Drawn BEHIND fill with rounded joints)
                                    if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
                                        let pen_w = style.outline_width * scale * 2.0_f32;
                                        if let Some(pen) = Self::create_pen(Self::to_argb(with_op(style.outline_color)), pen_w) {
                                            GdipSetPenLineJoin(pen, 2);
                                            GdipDrawPath(g, pen, path);
                                            GdipDeletePen(pen);
                                        }
                                    }

                                    // 3. Text Fill (Drawn ON TOP of outline)
                                    if let Some(brush) = Self::create_solid_brush(Self::to_argb(with_op(style.color))) {
                                        GdipFillPath(g, brush, path);
                                        GdipDeleteBrush(brush);
                                    }

                                    GdipDeletePath(path);
                                }
                                if clip_saved {
                                    GdipRestoreGraphics(g, clip_state);
                                }
                            }

                            if !fmt.is_null() {
                                GdipDeleteStringFormat(fmt);
                            }
                            if !family.is_null() {
                                GdipDeleteFontFamily(family);
                            }
                        }
                    }
                    ElementPayload::PictureFrame { image_path, fill, stroke, corner_radius, shadow, crop, color_mode, flip_h, flip_v, .. } => {
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        if shadow.enabled {
                            if let Some(s_brush) = Self::create_solid_brush(Self::to_argb(with_op(shadow.color))) {
                                let sx = ex + shadow.offset_x * scale;
                                let sy = ey + shadow.offset_y * scale;
                                let r = (*corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r > 1.0_f32 {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, sx, sy, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, sx + ew - d, sy, d, d, 270.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, sx + ew - d, sy + eh - d, d, d, 0.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, sx, sy + eh - d, d, d, 90.0_f32, 90.0_f32);
                                        GdipClosePathFigure(path);
                                        GdipFillPath(g, s_brush, path);
                                        GdipDeletePath(path);
                                    }
                                } else {
                                    GdipFillRectangle(g, s_brush, sx, sy, ew, eh);
                                }
                                GdipDeleteBrush(s_brush);
                            }
                        }
                        let clip_r = (*corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                        let mut clip_path = std::ptr::null_mut();
                        let mut clip_state = 0u32;
                        let mut clip_saved = false;
                        if clip_r > 1.0_f32 && GdipSaveGraphics(g, &mut clip_state) == 0 {
                            clip_saved = true;
                            if let Some(path) = Self::create_path() {
                                clip_path = path;
                                let d = clip_r * 2.0_f32;
                                GdipAddPathArc(clip_path, ex, ey, d, d, 180.0_f32, 90.0_f32);
                                GdipAddPathArc(clip_path, ex + ew - d, ey, d, d, 270.0_f32, 90.0_f32);
                                GdipAddPathArc(clip_path, ex + ew - d, ey + eh - d, d, d, 0.0_f32, 90.0_f32);
                                GdipAddPathArc(clip_path, ex, ey + eh - d, d, d, 90.0_f32, 90.0_f32);
                                GdipClosePathFigure(clip_path);
                                GdipSetClipPath(g, clip_path, 1); // CombineModeIntersect preserves parent tile clip
                            }
                        }
                        if let FillStyle::Solid(fc) = fill {
                            if let Some(brush) = Self::create_solid_brush(Self::to_argb(with_op(*fc))) {
                                GdipFillRectangle(g, brush, ex, ey, ew, eh);
                                GdipDeleteBrush(brush);
                            }
                        }
                        if let Some(ref path) = image_path {
                            // Cache the source pixels once per (path, colour mode). This
                            // avoids cloning/converting a large image for every N-up tile.
                            let cache_key = (path.clone(), *color_mode);
                            if !img_cache.contains_key(&cache_key) {
                                if let Some((w, h, mut pixels)) = load_image_bytes(path) {
                                    if w > 0 && h > 0 && pixels.len() >= w.saturating_mul(h).saturating_mul(4) {
                                        apply_color_mode_to_pixels(&mut pixels, *color_mode);
                                        img_cache.insert(cache_key.clone(), (w, h, pixels));
                                    }
                                }
                            }
                            if let Some((orig_w, orig_h, pixels)) = img_cache.get(&cache_key) {
                                let (orig_w, orig_h) = (*orig_w, *orig_h);
                                let left_px = (crop.left.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
                                let right_px = (crop.right.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
                                let top_px = (crop.top.clamp(0.0, 0.9) * orig_h as f32).round() as usize;
                                let bottom_px = (crop.bottom.clamp(0.0, 0.9) * orig_h as f32).round() as usize;

                                let x0 = left_px.min(orig_w.saturating_sub(1));
                                let x1 = orig_w.saturating_sub(right_px).max(x0 + 1).min(orig_w);
                                let y0 = top_px.min(orig_h.saturating_sub(1));
                                let y1 = orig_h.saturating_sub(bottom_px).max(y0 + 1).min(orig_h);

                                let cw = x1 - x0;
                                let ch = y1 - y0;
                                let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                                let mut bgra = Vec::with_capacity(cw.saturating_mul(ch).saturating_mul(4));
                                for cy in 0..ch {
                                    let sy = if *flip_v { y1 - 1 - cy } else { y0 + cy };
                                    for cx in 0..cw {
                                        let sx = if *flip_h { x1 - 1 - cx } else { x0 + cx };
                                        let idx = (sy * orig_w + sx) * 4;
                                        if let Some(px) = pixels.get(idx..idx + 4) {
                                            bgra.push(px[2]);
                                            bgra.push(px[1]);
                                            bgra.push(px[0]);
                                            bgra.push(((px[3] as f32) * op).round() as u8);
                                        } else {
                                            bgra.extend_from_slice(&[0, 0, 0, 0]);
                                        }
                                    }
                                }
                                let mut img = std::ptr::null_mut();
                                if cw > 0 && ch > 0 && GdipCreateBitmapFromScan0(cw as i32, ch as i32, (cw * 4) as i32, 0x26200A, bgra.as_mut_ptr(), &mut img) == 0 && !img.is_null() {
                                    GdipDrawImageRect(g, img, ex, ey, ew, eh);
                                    GdipDisposeImage(img);
                                }
                            }
                        }
                        if clip_saved {
                            GdipRestoreGraphics(g, clip_state);
                            if !clip_path.is_null() {
                                GdipDeletePath(clip_path);
                            }
                        }
                        if stroke.width > 0.0_f32 {
                            if let Some(p) = Self::create_pen(Self::to_argb(with_op(stroke.color)), (stroke.width * scale).max(1.0_f32)) {
                                Self::apply_gdip_dash(p, stroke);
                                let r = (*corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r > 1.0_f32 {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, ex, ey, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex + ew - d, ey, d, d, 270.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex + ew - d, ey + eh - d, d, d, 0.0_f32, 90.0_f32);
                                        GdipAddPathArc(path, ex, ey + eh - d, d, d, 90.0_f32, 90.0_f32);
                                        GdipClosePathFigure(path);
                                        GdipDrawPath(g, p, path);
                                        GdipDeletePath(path);
                                    }
                                } else {
                                    GdipDrawRectangle(g, p, ex, ey, ew, eh);
                                }
                                GdipDeletePen(p);
                            }
                        }
                    }
                    ElementPayload::Table { rows, cols, cells, col_widths, row_heights, cell_padding_pt, border_color, border_width, header_fill, alt_row_fill } => {
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        let eff_cols = (*cols).clamp(1, 512);
                        let eff_rows = (*rows).clamp(1, 512);
                        let eff_cw: Vec<f32> = if col_widths.len() == eff_cols { col_widths.clone() } else { vec![elem.width / eff_cols as f32; eff_cols] };
                        let eff_rh: Vec<f32> = if row_heights.len() == eff_rows { row_heights.clone() } else { vec![elem.height / eff_rows as f32; eff_rows] };
                        let sw = ew / eff_cw.iter().sum::<f32>().max(1.0_f32);
                        let sh = eh / eff_rh.iter().sum::<f32>().max(1.0_f32);

                        let pen = if *border_width > 0.0_f32 {
                            Self::create_pen(Self::to_argb(with_op(*border_color)), (*border_width * scale).max(1.0_f32))
                        } else {
                            None
                        };
                        let family = Self::create_font_family("Segoe UI");
                        let fmt = Self::create_string_format(0, 0);
                        if let Some(fmt) = fmt {
                            GdipSetStringFormatLineAlign(fmt, 1);
                        }
                        let text_brush = Self::create_solid_brush(Self::to_argb(with_op([30, 35, 45, 255])));

                        let mut cy = ey;
                        for (r, rh_raw) in eff_rh.iter().enumerate() {
                            let rh = *rh_raw * sh;
                            let mut cx = ex;
                            for (c, cw_raw) in eff_cw.iter().enumerate() {
                                let cw = *cw_raw * sw;
                                let fill_opt = if r == 0 { *header_fill } else if r % 2 == 1 { *alt_row_fill } else { None };
                                if let Some(fc) = fill_opt {
                                    if let Some(b) = Self::create_solid_brush(Self::to_argb(with_op(fc))) {
                                        GdipFillRectangle(g, b, cx, cy, cw, rh);
                                        GdipDeleteBrush(b);
                                    }
                                }
                                if let Some(pen) = pen {
                                    GdipDrawRectangle(g, pen, cx, cy, cw, rh);
                                }
                                if let Some(txt) = cells.get(r).and_then(|row| row.get(c)) {
                                    if !txt.trim().is_empty() {
                                        if let (Some(family), Some(fmt), Some(text_brush)) = (family, fmt, text_brush) {
                                            let pad = cell_padding_pt * scale;
                                            let wide: Vec<u16> = txt.encode_utf16().collect();
                                            let rect = GDIRectF {
                                                x: cx + pad,
                                                y: cy + pad * 0.5_f32,
                                                width: (cw - pad * 2.0_f32).max(4.0_f32),
                                                height: (rh - pad).max(4.0_f32),
                                            };
                                            if let Some(path) = Self::create_path() {
                                                GdipAddPathString(path, wide.as_ptr(), wide.len() as i32, family, if r == 0 { 1 } else { 0 }, 10.0_f32 * scale, &rect, fmt);
                                                GdipFillPath(g, text_brush, path);
                                                GdipDeletePath(path);
                                            }
                                        }
                                    }
                                }
                                cx += cw;
                            }
                            cy += rh;
                        }

                        if let Some(brush) = text_brush { GdipDeleteBrush(brush); }
                        if let Some(fmt) = fmt { GdipDeleteStringFormat(fmt); }
                        if let Some(family) = family { GdipDeleteFontFamily(family); }
                        if let Some(pen) = pen { GdipDeletePen(pen); }
                    }
                }

                if rotation_saved {
                    GdipRestoreGraphics(g, elem_state);
                }
            }
        }
    }

    pub fn render_page_layout_to_rgb(
        doc: &PublisherDocument,
        page_idx: usize,
        dpi: f32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        Self::render_page_layout_to_rgb_with_bleed(doc, page_idx, dpi, false)
    }

    pub fn render_page_layout_to_rgb_with_bleed(
        doc: &PublisherDocument,
        page_idx: usize,
        dpi: f32,
        include_crop_marks: bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if !ensure_gdiplus_started() {
            return None;
        }
        // Validate/fetch the page BEFORE acquiring any GDI+ handles so an
        // invalid index cannot leak a bitmap/graphics context.
        let page = doc.pages.get(page_idx)?;
        let page_dim = doc.format.dimensions_pt();
        if !page_dim.x.is_finite() || !page_dim.y.is_finite() || page_dim.x <= 0.0_f32 || page_dim.y <= 0.0_f32 {
            return None;
        }
        // The rasterizer is also used for 16–96 DPI thumbnails/previews; PDF
        // builders clamp their own output DPI to 150–600. Only reject clearly
        // invalid values here so previews keep their requested resolution.
        let dpi = if dpi.is_finite() && dpi > 0.0_f32 { dpi.clamp(16.0_f32, 600.0_f32) } else { 300.0_f32 };
        let bleed = bleed_for_crop_marks(doc, include_crop_marks);
        let scale = dpi / POINTS_PER_INCH;
        let w_f = ((page_dim.x + bleed * 2.0_f32) * scale).round();
        let h_f = ((page_dim.y + bleed * 2.0_f32) * scale).round();
        if !w_f.is_finite() || !h_f.is_finite() || w_f <= 0.0_f32 || h_f <= 0.0_f32 || w_f > i32::MAX as f32 || h_f > i32::MAX as f32 {
            return None;
        }
        let w_px = w_f as u32;
        let h_px = h_f as u32;
        let pixel_count = (w_px as u64).checked_mul(h_px as u64)?;
        if pixel_count > MAX_RASTER_PIXELS {
            return None;
        }

        unsafe {
            let mut gdi_bmp: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipCreateBitmapFromScan0(w_px as i32, h_px as i32, 0, 0x26200A, std::ptr::null_mut(), &mut gdi_bmp) != 0 || gdi_bmp.is_null() {
                return None;
            }
            let mut g: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(gdi_bmp, &mut g) != 0 || g.is_null() {
                GdipDisposeImage(gdi_bmp);
                return None;
            }
            GdipSetSmoothingMode(g, 2);
            GdipSetTextRenderingHint(g, 4);
            GdipSetInterpolationMode(g, 7);
            GdipGraphicsClear(g, 0xFFFFFFFF);

            // The master page is always part of the printed page; the UI's
            // "show master" toggle is view-only.
            let mut elems = Vec::new();
            for el in doc.master_page.elements.values() { elems.push(el); }
            for el in page.elements.values() { elems.push(el); }

            let mut page_state = 0u32;
            let mut page_saved = false;
            if bleed > 0.0_f32 {
                if GdipSaveGraphics(g, &mut page_state) != 0 {
                    GdipDeleteGraphics(g);
                    GdipDisposeImage(gdi_bmp);
                    return None;
                }
                page_saved = true;
                GdipTranslateWorldTransform(g, bleed * scale, bleed * scale, 0);
            }
            let mut img_cache: HashMap<(String, ImageColorMode), (usize, usize, Vec<u8>)> = HashMap::new();
            Self::render_elements_to_graphics(doc, &elems, page_idx, scale, g, &mut img_cache);
            if page_saved {
                GdipRestoreGraphics(g, page_state);
            }

            let mark_len = single_page_crop_mark_len(bleed);
            if include_crop_marks && mark_len > 0.0_f32 {
                if let Some(pen) = Self::create_pen(0xFF000000, (0.5_f32 * scale).max(1.0_f32)) {
                    let tl = mark_len * scale;
                    let gap = SHEET_CROP_MARK_GAP_PT * scale;
                    let x0 = bleed * scale;
                    let x1 = (bleed + page_dim.x) * scale;
                    let y0 = bleed * scale;
                    let y1 = (bleed + page_dim.y) * scale;
                    let marks = [
                        ((x0 - gap - tl, y0), (x0 - gap, y0)), ((x0, y0 - gap - tl), (x0, y0 - gap)),
                        ((x1 + gap, y0), (x1 + gap + tl, y0)), ((x1, y0 - gap - tl), (x1, y0 - gap)),
                        ((x0 - gap - tl, y1), (x0 - gap, y1)), ((x0, y1 + gap), (x0, y1 + gap + tl)),
                        ((x1 + gap, y1), (x1 + gap + tl, y1)), ((x1, y1 + gap), (x1, y1 + gap + tl)),
                    ];
                    for (a, b) in marks {
                        Self::gdip_render_poly(g, None, Some(pen), &[a, b], false);
                    }
                    GdipDeletePen(pen);
                }
            }

            let rect = GDIRect { x: 0, y: 0, width: w_px as i32, height: h_px as i32 };
            let mut bdata: BitmapData = std::mem::zeroed();
            let lock_res = GdipBitmapLockBits(gdi_bmp, &rect, 1, 0x26200A, &mut bdata);
            if lock_res != 0 || bdata.scan0.is_null() || bdata.stride <= 0 {
                if lock_res == 0 {
                    GdipBitmapUnlockBits(gdi_bmp, &mut bdata);
                }
                GdipDeleteGraphics(g);
                GdipDisposeImage(gdi_bmp);
                return None;
            }

            let mut rgb_bytes = Vec::with_capacity((pixel_count as usize).saturating_mul(3));
            for y in 0..h_px {
                let row_ptr = bdata.scan0.offset((y as isize) * (bdata.stride as isize));
                for x in 0..w_px {
                    let px = row_ptr.offset((x * 4) as isize);
                    let b = *px;
                    let g_val = *px.offset(1);
                    let r = *px.offset(2);
                    rgb_bytes.push(r);
                    rgb_bytes.push(g_val);
                    rgb_bytes.push(b);
                }
            }
            GdipBitmapUnlockBits(gdi_bmp, &mut bdata);
            GdipDeleteGraphics(g);
            GdipDisposeImage(gdi_bmp);

            Some((w_px, h_px, rgb_bytes))
        }
    }

    pub fn render_sheet_layout_to_rgb(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        sheet_idx: usize,
        dpi: f32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if !ensure_gdiplus_started() {
            return None;
        }
        let grid = settings.calculate_grid(doc);
        let sheet_dim = grid.sheet_dim;
        if !sheet_dim.x.is_finite() || !sheet_dim.y.is_finite() || sheet_dim.x <= 0.0_f32 || sheet_dim.y <= 0.0_f32 {
            return None;
        }
        // The rasterizer is also used for 16–96 DPI thumbnails/previews; PDF
        // builders clamp their own output DPI to 150–600. Only reject clearly
        // invalid values here so previews keep their requested resolution.
        let dpi = if dpi.is_finite() && dpi > 0.0_f32 { dpi.clamp(16.0_f32, 600.0_f32) } else { 300.0_f32 };
        let scale = dpi / POINTS_PER_INCH;
        let w_f = (sheet_dim.x * scale).round();
        let h_f = (sheet_dim.y * scale).round();
        if !w_f.is_finite() || !h_f.is_finite() || w_f <= 0.0_f32 || h_f <= 0.0_f32 || w_f > i32::MAX as f32 || h_f > i32::MAX as f32 {
            return None;
        }
        let w_px = w_f as u32;
        let h_px = h_f as u32;
        let pixel_count = (w_px as u64).checked_mul(h_px as u64)?;
        if pixel_count > MAX_RASTER_PIXELS {
            return None;
        }

        unsafe {
            let mut gdi_bmp: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipCreateBitmapFromScan0(w_px as i32, h_px as i32, 0, 0x26200A, std::ptr::null_mut(), &mut gdi_bmp) != 0 || gdi_bmp.is_null() {
                return None;
            }
            let mut g: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(gdi_bmp, &mut g) != 0 || g.is_null() {
                GdipDisposeImage(gdi_bmp);
                return None;
            }
            GdipSetSmoothingMode(g, 2);
            GdipSetTextRenderingHint(g, 4);
            GdipSetInterpolationMode(g, 7);
            GdipGraphicsClear(g, 0xFFFFFFFF);

            let total_p = doc.pages.len().max(1);
            let cols = grid.cols.max(1);
            let rows = grid.rows.max(1);
            let tiles_per_sheet = grid.tiles_per_sheet.max(1);
            let start_slot = (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);
            let mut img_cache: HashMap<(String, ImageColorMode), (usize, usize, Vec<u8>)> = HashMap::new();

            for row in 0..rows {
                for col in 0..cols {
                    let slot_idx = row * cols + col;
                    let global_slot = sheet_idx.saturating_mul(tiles_per_sheet).saturating_add(slot_idx);
                    if global_slot < start_slot {
                        continue;
                    }
                    let item_idx = global_slot - start_slot;

                    let p_idx: Option<usize> = match settings.layout_mode {
                        PrintLayoutMode::OnePagePerSheet => {
                            if sheet_idx < total_p { Some(sheet_idx) } else { None }
                        }
                        PrintLayoutMode::MultipleCopiesPerSheet => {
                            if item_idx < settings.copies_count.max(1) {
                                Some(settings.source_page_idx.min(total_p.saturating_sub(1)))
                            } else {
                                None
                            }
                        }
                        PrintLayoutMode::MultiplePagesPerSheet => {
                            if item_idx < total_p { Some(item_idx) } else { None }
                        }
                    };

                    if let Some(target_p_idx) = p_idx {
                        if let Some(page) = doc.pages.get(target_p_idx) {
                            let tile_x = grid.start_x + (col as f32) * grid.step_x;
                            let tile_y = grid.start_y + (row as f32) * grid.step_y;

                            let mut tile_state = 0u32;
                            if GdipSaveGraphics(g, &mut tile_state) == 0 {
                                GdipTranslateWorldTransform(g, tile_x * scale, tile_y * scale, 0);
                                GdipSetClipRect(g, 0.0_f32, 0.0_f32, grid.page_dim.x * scale, grid.page_dim.y * scale, 0);

                                let mut elems = Vec::new();
                                for el in doc.master_page.elements.values() { elems.push(el); }
                                for el in page.elements.values() { elems.push(el); }

                                Self::render_elements_to_graphics(doc, &elems, item_idx, scale, g, &mut img_cache);

                                GdipRestoreGraphics(g, tile_state);
                            }

                            if settings.draw_cut_guides && settings.layout_mode != PrintLayoutMode::OnePagePerSheet {
                                if let Some(pen) = Self::create_pen(0xFFB4B9C8, 1.0_f32) {
                                    GdipDrawRectangle(g, pen, tile_x * scale, tile_y * scale, grid.page_dim.x * scale, grid.page_dim.y * scale);
                                    GdipDeletePen(pen);
                                }
                            }

                            if settings.draw_crop_marks {
                                // Mark reach is limited per edge by the sheet margin
                                // (outer edges) or half the gutter (interior edges), so
                                // marks never overprint neighbouring tile content.
                                let (left, right, top, bottom) = tile_crop_mark_reach(
                                    tile_x, tile_y, grid.page_dim.x, grid.page_dim.y,
                                    grid.sheet_dim.x, grid.sheet_dim.y,
                                    col, row, cols, rows,
                                    settings.tile_gap_h, settings.tile_gap_v,
                                );
                                if left > 0.0_f32 || right > 0.0_f32 || top > 0.0_f32 || bottom > 0.0_f32 {
                                    if let Some(pen) = Self::create_pen(0xFF000000, (0.5_f32 * scale).max(1.0_f32)) {
                                        let x0 = tile_x * scale;
                                        let x1 = (tile_x + grid.page_dim.x) * scale;
                                        let y0 = tile_y * scale;
                                        let y1 = (tile_y + grid.page_dim.y) * scale;
                                        let mut marks: Vec<((f32, f32), (f32, f32))> = Vec::with_capacity(8);
                                        if left > 0.0_f32 {
                                            let l = left * scale;
                                            marks.push(((x0 - l, y0), (x0, y0)));
                                            marks.push(((x0 - l, y1), (x0, y1)));
                                        }
                                        if right > 0.0_f32 {
                                            let r = right * scale;
                                            marks.push(((x1, y0), (x1 + r, y0)));
                                            marks.push(((x1, y1), (x1 + r, y1)));
                                        }
                                        if top > 0.0_f32 {
                                            let t = top * scale;
                                            marks.push(((x0, y0 - t), (x0, y0)));
                                            marks.push(((x1, y0 - t), (x1, y0)));
                                        }
                                        if bottom > 0.0_f32 {
                                            let b = bottom * scale;
                                            marks.push(((x0, y1), (x0, y1 + b)));
                                            marks.push(((x1, y1), (x1, y1 + b)));
                                        }
                                        for (a, b) in marks {
                                            Self::gdip_render_poly(g, None, Some(pen), &[a, b], false);
                                        }
                                        GdipDeletePen(pen);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let rect = GDIRect { x: 0, y: 0, width: w_px as i32, height: h_px as i32 };
            let mut bdata: BitmapData = std::mem::zeroed();
            let lock_res = GdipBitmapLockBits(gdi_bmp, &rect, 1, 0x26200A, &mut bdata);
            if lock_res != 0 || bdata.scan0.is_null() || bdata.stride <= 0 {
                if lock_res == 0 {
                    GdipBitmapUnlockBits(gdi_bmp, &mut bdata);
                }
                GdipDeleteGraphics(g);
                GdipDisposeImage(gdi_bmp);
                return None;
            }

            let mut rgb_bytes = Vec::with_capacity((pixel_count as usize).saturating_mul(3));
            for y in 0..h_px {
                let row_ptr = bdata.scan0.offset((y as isize) * (bdata.stride as isize));
                for x in 0..w_px {
                    let px = row_ptr.offset((x * 4) as isize);
                    let b = *px;
                    let g_val = *px.offset(1);
                    let r = *px.offset(2);
                    rgb_bytes.push(r);
                    rgb_bytes.push(g_val);
                    rgb_bytes.push(b);
                }
            }
            GdipBitmapUnlockBits(gdi_bmp, &mut bdata);
            GdipDeleteGraphics(g);
            GdipDisposeImage(gdi_bmp);

            if settings.mirror_image {
                let row_stride = (w_px * 3) as usize;
                for y in 0..h_px as usize {
                    let row_start = y * row_stride;
                    let row_slice = &mut rgb_bytes[row_start..row_start + row_stride];
                    for x in 0..(w_px as usize / 2) {
                        let left_idx = x * 3;
                        let right_idx = (w_px as usize - 1 - x) * 3;
                        row_slice.swap(left_idx, right_idx);
                        row_slice.swap(left_idx + 1, right_idx + 1);
                        row_slice.swap(left_idx + 2, right_idx + 2);
                    }
                }
            }

            Some((w_px, h_px, rgb_bytes))
        }
    }
}

pub struct RasterPagePdfData {
    pub width_px: u32,
    pub height_px: u32,
    pub jpeg_bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct VectorImageKey {
    path: String,
    color_mode: ImageColorMode,
    crop_bits: [u32; 4],
    flip_h: bool,
    flip_v: bool,
}

fn sanitize_print_dpi(dpi: f32) -> f32 {
    if dpi.is_finite() {
        dpi.clamp(150.0_f32, 600.0_f32)
    } else {
        300.0_f32
    }
}

fn jpeg_quality_for_dpi(dpi: f32) -> u8 {
    if sanitize_print_dpi(dpi) > 300.0_f32 { 100 } else { 96 }
}

/// Encodes a top-down RGB buffer as JPEG, validating dimensions and length
/// instead of silently ignoring encoder failures.
fn encode_rgb_jpeg(rgb: &[u8], width_px: u32, height_px: u32, dpi: f32) -> Result<Vec<u8>, String> {
    if width_px == 0 || height_px == 0 {
        return Err("Raster image has zero width or height".to_string());
    }
    let expected = (width_px as usize)
        .checked_mul(height_px as usize)
        .and_then(|p| p.checked_mul(3))
        .ok_or_else(|| "Raster image dimensions overflow".to_string())?;
    if rgb.len() != expected {
        return Err(format!(
            "RGB buffer size mismatch: got {} bytes, expected {} ({}x{}x3)",
            rgb.len(), expected, width_px, height_px
        ));
    }
    let mut jpeg_bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, jpeg_quality_for_dpi(dpi));
    encoder
        .encode(rgb, width_px, height_px, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encoding failed: {}", e))?;
    if jpeg_bytes.is_empty() {
        return Err("JPEG encoder produced no data".to_string());
    }
    Ok(jpeg_bytes)
}

/// Decodes, applies the colour mode, crops and flips an image into the
/// top-down RGB buffer needed by a vector PDF Image XObject.
fn load_cropped_rgb_image(
    path: &str,
    color_mode: ImageColorMode,
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> Option<(usize, usize, Vec<u8>)> {
    let (orig_w, orig_h, mut rgba) = load_image_bytes(path)?;
    if orig_w == 0 || orig_h == 0 || rgba.len() < orig_w.saturating_mul(orig_h).saturating_mul(4) {
        return None;
    }
    apply_color_mode_to_pixels(&mut rgba, color_mode);

    let left_px = (crop.left.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
    let right_px = (crop.right.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
    let top_px = (crop.top.clamp(0.0, 0.9) * orig_h as f32).round() as usize;
    let bottom_px = (crop.bottom.clamp(0.0, 0.9) * orig_h as f32).round() as usize;

    let x_start = left_px.min(orig_w.saturating_sub(1));
    let x_end = (orig_w.saturating_sub(right_px)).max(x_start + 1).min(orig_w);
    let y_start = top_px.min(orig_h.saturating_sub(1));
    let y_end = (orig_h.saturating_sub(bottom_px)).max(y_start + 1).min(orig_h);
    let crop_w = x_end - x_start;
    let crop_h = y_end - y_start;

    let mut rgb_bytes = Vec::with_capacity(crop_w.saturating_mul(crop_h).saturating_mul(3));
    for cy in 0..crop_h {
        let src_y = if flip_v { y_end - 1 - cy } else { y_start + cy };
        for cx in 0..crop_w {
            let src_x = if flip_h { x_end - 1 - cx } else { x_start + cx };
            let idx = (src_y * orig_w + src_x) * 4;
            if let Some(px) = rgba.get(idx..idx + 4) {
                rgb_bytes.push(px[0]);
                rgb_bytes.push(px[1]);
                rgb_bytes.push(px[2]);
            } else {
                rgb_bytes.extend_from_slice(&[255, 255, 255]);
            }
        }
    }
    Some((crop_w, crop_h, rgb_bytes))
}

/// Collects visible, printable picture images into a deduplicated image list.
/// Returns an `ElementId -> image object id` map used by the content stream.
/// `next_obj_id` is advanced only for newly embedded images.
fn collect_vector_images<'a, I>(
    doc: &PublisherDocument,
    elements: I,
    images: &mut Vec<PageImageInfo>,
    by_elem: &mut HashMap<ElementId, usize>,
    key_to_obj: &mut HashMap<VectorImageKey, usize>,
    next_obj_id: &mut usize,
) where
    I: IntoIterator<Item = &'a LayoutElement>,
{
    for elem in elements {
        if !elem.visible {
            continue;
        }
        let layer_ok = doc
            .layers
            .iter()
            .find(|l| l.id == elem.layer_id)
            .map(|l| l.visible && l.printable)
            .unwrap_or(true);
        if !layer_ok {
            continue;
        }
        if let ElementPayload::PictureFrame {
            image_path: Some(ref path),
            color_mode,
            ref crop,
            flip_h,
            flip_v,
            ..
        } = elem.payload
        {
            let key = VectorImageKey {
                path: path.clone(),
                color_mode,
                crop_bits: [crop.left.to_bits(), crop.right.to_bits(), crop.top.to_bits(), crop.bottom.to_bits()],
                flip_h,
                flip_v,
            };
            if let Some(&obj_id) = key_to_obj.get(&key) {
                by_elem.insert(elem.id, obj_id);
                continue;
            }
            if let Some((w, h, rgb_bytes)) = load_cropped_rgb_image(path, color_mode, crop, flip_h, flip_v) {
                let obj_id = *next_obj_id;
                *next_obj_id += 1;
                images.push(PageImageInfo { obj_id, width_px: w, height_px: h, rgb_bytes });
                key_to_obj.insert(key, obj_id);
                by_elem.insert(elem.id, obj_id);
            }
        }
    }
}

/// Page indices that will actually appear on the selected N-up sheets.
/// Used to avoid embedding images from pages the job will never render.
fn selected_nup_page_indices(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    target_sheets: &[usize],
) -> Vec<usize> {
    let total_p = doc.pages.len();
    if total_p == 0 {
        return Vec::new();
    }
    let cols = grid.cols.max(1);
    let rows = grid.rows.max(1);
    let tiles_per_sheet = grid.tiles_per_sheet.max(1);
    let start_slot = (settings.start_row.clamp(1, rows) - 1) * cols
        + (settings.start_col.clamp(1, cols) - 1);
    let mut pages = BTreeSet::new();
    for &sheet in target_sheets {
        for row in 0..rows {
            for col in 0..cols {
                let slot_idx = row * cols + col;
                let global_slot = sheet.saturating_mul(tiles_per_sheet).saturating_add(slot_idx);
                if global_slot < start_slot {
                    continue;
                }
                let item_idx = global_slot - start_slot;
                let p_idx: Option<usize> = match settings.layout_mode {
                    PrintLayoutMode::OnePagePerSheet => {
                        if sheet < total_p { Some(sheet) } else { None }
                    }
                    PrintLayoutMode::MultipleCopiesPerSheet => {
                        if item_idx < settings.copies_count.max(1) {
                            Some(settings.source_page_idx.min(total_p.saturating_sub(1)))
                        } else {
                            None
                        }
                    }
                    PrintLayoutMode::MultiplePagesPerSheet => {
                        if item_idx < total_p { Some(item_idx) } else { None }
                    }
                };
                if let Some(p) = p_idx {
                    if p < total_p {
                        pages.insert(p);
                    }
                }
            }
        }
    }
    pages.into_iter().collect()
}

pub struct NativePdfExport;

impl NativePdfExport {
    /// Builds a raster PDF from JPEG page data. `boxes` supplies the media and
    /// trim rectangles; N-up sheets pass a full-sheet box (trim == media) while
    /// single pages with crop marks pass a bleed-inclusive media box and a
    /// trim inset of `bleed`.
    fn make_multi_image_pdf(pages_data: &[RasterPagePdfData], boxes: PdfPageBoxes) -> Result<Vec<u8>, String> {
        if pages_data.is_empty() {
            return Err("Cannot build a PDF with zero pages".to_string());
        }
        boxes.validate()?;
        for (i, page) in pages_data.iter().enumerate() {
            if page.width_px == 0 || page.height_px == 0 {
                return Err(format!("Page {} has zero raster dimensions", i + 1));
            }
            if page.jpeg_bytes.is_empty() {
                return Err(format!("Page {} has empty JPEG data", i + 1));
            }
        }

        let media_w = boxes.media_w;
        let media_h = boxes.media_h;
        let trim_x0 = boxes.trim_x0;
        let trim_y0 = boxes.trim_y0;
        let trim_x1 = boxes.trim_x1;
        let trim_y1 = boxes.trim_y1;
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        let mut obj_offsets = Vec::new();
        let num_pages = pages_data.len();

        // 1: Catalog
        obj_offsets.push(out.len());
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        // 2: Pages tree
        let mut kids_refs = String::new();
        for i in 0..num_pages {
            kids_refs.push_str(&format!("{} 0 R ", 3 + i));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(format!(
            "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
            kids_refs, num_pages
        ).as_bytes());

        // Page objects: 3 .. (2 + num_pages)
        for i in 0..num_pages {
            let page_obj_id = 3 + i;
            let img_obj_id = 3 + num_pages + 2 * i;
            let content_obj_id = img_obj_id + 1;

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media_w:.2} {media_h:.2}] /CropBox [0 0 {media_w:.2} {media_h:.2}] /TrimBox [{trim_x0:.2} {trim_y0:.2} {trim_x1:.2} {trim_y1:.2}] /BleedBox [0 0 {media_w:.2} {media_h:.2}] /Resources << /XObject << /Im1 {} 0 R >> >> /Contents {} 0 R >>\nendobj\n",
                page_obj_id, img_obj_id, content_obj_id
            ).as_bytes());
        }

        // Image XObjects and Content Streams
        for (i, page) in pages_data.iter().enumerate() {
            let img_obj_id = 3 + num_pages + 2 * i;
            let content_obj_id = img_obj_id + 1;

            obj_offsets.push(out.len());
            let header = format!(
                "{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                img_obj_id, page.width_px, page.height_px, page.jpeg_bytes.len()
            );
            out.extend_from_slice(header.as_bytes());
            out.extend_from_slice(&page.jpeg_bytes);
            out.extend_from_slice(b"\nendstream\nendobj\n");

            let stream_ops = format!("q\n{media_w:.2} 0 0 {media_h:.2} 0 0 cm\n/Im1 Do\nQ\n");
            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                content_obj_id, stream_ops.len(), stream_ops
            ).as_bytes());
        }

        let xref_start = out.len();
        let total_objs = obj_offsets.len() + 1;
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total_objs).as_bytes());
        for off in obj_offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }
        out.extend_from_slice(format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            total_objs, xref_start
        ).as_bytes());

        Ok(out)
    }

    #[allow(dead_code)]
    fn make_single_image_pdf(w_px: u32, h_px: u32, rgb_bytes: &[u8], page_w: f32, page_h: f32) -> Result<Vec<u8>, String> {
        let jpeg_bytes = encode_rgb_jpeg(rgb_bytes, w_px, h_px, 300.0_f32)?;
        Self::make_multi_image_pdf(
            &[RasterPagePdfData { width_px: w_px, height_px: h_px, jpeg_bytes }],
            PdfPageBoxes::full(page_w, page_h),
        )
    }

    /// Exports the document as a PDF.
    ///
    /// On Windows this is always a deterministic raster PDF (JPEG pages): every
    /// page must rasterize and encode successfully, otherwise an error is
    /// returned. It never silently drops a page and never switches to the
    /// vector fallback. Non-Windows builds use the vector builder.
    pub fn build_pdf_stream(doc: &PublisherDocument, include_crop_marks: bool, dpi: f32) -> Result<Vec<u8>, String> {
        if doc.pages.is_empty() {
            return Err("No pages to export".to_string());
        }
        let page_dim = doc.format.dimensions_pt();
        if !page_dim.x.is_finite() || !page_dim.y.is_finite() || page_dim.x <= 0.0_f32 || page_dim.y <= 0.0_f32 {
            return Err("Page dimensions are invalid (must be finite and positive)".to_string());
        }
        let bleed = bleed_for_crop_marks(doc, include_crop_marks);
        let boxes = PdfPageBoxes::with_bleed(page_dim.x, page_dim.y, bleed);
        boxes.validate()?;

        #[cfg(target_os = "windows")]
        {
            let dpi = sanitize_print_dpi(dpi);
            let mut raster_pages = Vec::with_capacity(doc.pages.len());
            for p_idx in 0..doc.pages.len() {
                let (w, h, rgb) = NativePageRasterizer::render_page_layout_to_rgb_with_bleed(doc, p_idx, dpi, include_crop_marks)
                    .ok_or_else(|| format!(
                        "Failed to rasterize page {} of {} at {:.0} DPI. Reduce page size or DPI and retry.",
                        p_idx + 1, doc.pages.len(), dpi
                    ))?;
                let jpeg_bytes = encode_rgb_jpeg(&rgb, w, h, dpi)
                    .map_err(|e| format!("Page {}: {}", p_idx + 1, e))?;
                raster_pages.push(RasterPagePdfData { width_px: w, height_px: h, jpeg_bytes });
            }
            Self::make_multi_image_pdf(&raster_pages, boxes)
        }

        #[cfg(not(target_os = "windows"))]
        {
            Self::build_vector_pdf_stream(doc, include_crop_marks, boxes)
        }
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn build_vector_pdf_stream(doc: &PublisherDocument, include_crop_marks: bool, boxes: PdfPageBoxes) -> Result<Vec<u8>, String> {
        boxes.validate()?;
        if doc.pages.is_empty() {
            return Err("No pages to export".to_string());
        }
        let page_dim = doc.format.dimensions_pt();
        if !page_dim.x.is_finite() || !page_dim.y.is_finite() || page_dim.x <= 0.0_f32 || page_dim.y <= 0.0_f32 {
            return Err("Page dimensions are invalid (must be finite and positive)".to_string());
        }
        let bleed = boxes.trim_x0;
        let media_w = boxes.media_w;
        let media_h = boxes.media_h;
        let trim_x0 = boxes.trim_x0;
        let trim_y0 = boxes.trim_y0;
        let trim_x1 = boxes.trim_x1;
        let trim_y1 = boxes.trim_y1;
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n");
        out.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
        let mut obj_offsets = Vec::new();

        // 1: Catalog
        obj_offsets.push(out.len());
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        let page_count = doc.pages.len();
        let mut next_obj_id = 3 + page_count;

        // The master page is always part of the printed output. Images are
        // deduplicated by (path, colour mode, crop, flip) so repeated frames
        // share one XObject and the content stream maps ElementId -> obj_id.
        let mut images: Vec<PageImageInfo> = Vec::new();
        let mut image_by_elem: HashMap<ElementId, usize> = HashMap::new();
        let mut key_to_obj: HashMap<VectorImageKey, usize> = HashMap::new();
        collect_vector_images(
            doc,
            doc.master_page.elements.values().chain(doc.pages.iter().flat_map(|p| p.elements.values())),
            &mut images,
            &mut image_by_elem,
            &mut key_to_obj,
            &mut next_obj_id,
        );

        let mut xobject_dict = String::new();
        if !images.is_empty() {
            xobject_dict.push_str("/XObject << ");
            for img in &images {
                xobject_dict.push_str(&format!("/Im{} {} 0 R ", img.obj_id, img.obj_id));
            }
            xobject_dict.push_str(">> ");
        }

        // Each page also has a Content stream object
        let mut page_content_obj_ids = Vec::new();
        for _ in 0..page_count {
            page_content_obj_ids.push(next_obj_id);
            next_obj_id += 1;
        }

        // 2: Pages tree
        let mut kids_refs = String::new();
        for p in 0..page_count {
            kids_refs.push_str(&format!("{} 0 R ", 3 + p));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(format!(
            "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
            kids_refs, page_count
        ).as_bytes());

        // Emit Page objects (3 .. 3 + page_count)
        for (idx, content_obj_id) in page_content_obj_ids.iter().enumerate() {
            let page_obj_id = 3 + idx;
            let content_obj_id = *content_obj_id;

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media_w:.2} {media_h:.2}] /CropBox [0 0 {media_w:.2} {media_h:.2}] /TrimBox [{trim_x0:.2} {trim_y0:.2} {trim_x1:.2} {trim_y1:.2}] /BleedBox [0 0 {media_w:.2} {media_h:.2}] /Resources << /Font <<
  /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>
  /F2 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>
  /F3 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>
  /F4 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-BoldOblique /Encoding /WinAnsiEncoding >>
  /F5 << /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>
  /F6 << /Type /Font /Subtype /Type1 /BaseFont /Times-Bold /Encoding /WinAnsiEncoding >>
  /F7 << /Type /Font /Subtype /Type1 /BaseFont /Times-Italic /Encoding /WinAnsiEncoding >>
  /F8 << /Type /Font /Subtype /Type1 /BaseFont /Times-BoldItalic /Encoding /WinAnsiEncoding >>
  /F9 << /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>
  /F10 << /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>
  /F11 << /Type /Font /Subtype /Type1 /BaseFont /Courier-Oblique /Encoding /WinAnsiEncoding >>
  /F12 << /Type /Font /Subtype /Type1 /BaseFont /Courier-BoldOblique /Encoding /WinAnsiEncoding >>
>> {xobject_dict}>> /Contents {} 0 R >>\nendobj\n",
                page_obj_id, content_obj_id
            ).as_bytes());
        }

        // Emit Image XObjects
        for img in &images {
            obj_offsets.push(out.len());
            let header = format!(
                "{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
                img.obj_id, img.width_px, img.height_px, img.rgb_bytes.len()
            );
            out.extend_from_slice(header.as_bytes());
            out.extend_from_slice(&img.rgb_bytes);
            out.extend_from_slice(b"\nendstream\nendobj\n");
        }

        // Emit Page Content Streams
        for (idx, page) in doc.pages.iter().enumerate() {
            let content_obj_id = page_content_obj_ids[idx];

            let mut stream_ops = String::new();
            stream_ops.push_str("q\n");
            if include_crop_marks && bleed > 0.0_f32 {
                stream_ops.push_str(&format!("1 0 0 1 {:.2} {:.2} cm\n", bleed, bleed));
                let tl = single_page_crop_mark_len(bleed);
                if tl > 0.0_f32 {
                    stream_ops.push_str("0.5 w 0 0 0 RG\n");
                    let gap = SHEET_CROP_MARK_GAP_PT;
                    let outer = gap + tl;
                    let px = page_dim.x;
                    let py = page_dim.y;
                    // Negative offsets are relative to the trim origin; the
                    // media box reserves at least 18 pt so these stay on-page.
                    let lx0 = -outer;
                    let lx1 = -gap;
                    let rx0 = px + gap;
                    let rx1 = px + outer;
                    let ty0 = py + gap;
                    let ty1 = py + outer;
                    let by0 = -outer;
                    let by1 = -gap;
                    stream_ops.push_str(&format!(
                        "{lx0:.2} 0 m {lx1:.2} 0 l s 0 {by0:.2} m 0 {by1:.2} l s\n\
                         {rx0:.2} 0 m {rx1:.2} 0 l s {px:.2} {by0:.2} m {px:.2} {by1:.2} l s\n\
                         {lx0:.2} {py:.2} m {lx1:.2} {py:.2} l s 0 {ty0:.2} m 0 {ty1:.2} l s\n\
                         {rx0:.2} {py:.2} m {rx1:.2} {py:.2} l s {px:.2} {ty0:.2} m {px:.2} {ty1:.2} l s\n"
                    ));
                }
            }

            Self::render_page_elements_to_pdf(doc, page, idx, page_dim, &image_by_elem, &mut stream_ops);
            stream_ops.push_str("Q\n");

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                content_obj_id, stream_ops.len(), stream_ops
            ).as_bytes());
        }

        let xref_start = out.len();
        let total_objs = obj_offsets.len() + 1;
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total_objs).as_bytes());
        for off in obj_offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }

        out.extend_from_slice(format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            total_objs, xref_start
        ).as_bytes());

        Ok(out)
    }
    fn render_page_elements_to_pdf(
        doc: &PublisherDocument,
        page: &DocumentPage,
        idx: usize,
        page_dim: egui::Vec2,
        images_by_elem: &HashMap<ElementId, usize>,
        stream_ops: &mut String,
    ) {
        // The master page is always part of the printed output; the UI's
        // "show master" toggle is view-only.
        for elem in doc.master_page.elements.values().chain(page.elements.values()) {
            if !elem.visible {
                continue;
            }
            let layer_ok = doc.layers.iter().find(|l| l.id == elem.layer_id).map(|l| l.visible && l.printable).unwrap_or(true);
            if !layer_ok {
                continue;
            }

            let pdf_y = page_dim.y - elem.y - elem.height;

            // Universal rotation wrapper for all element types
            let is_rotated = elem.rotation_deg.abs() > 0.001_f32;
            if is_rotated {
                let cx = elem.x + elem.width * 0.5_f32;
                let cy = pdf_y + elem.height * 0.5_f32;
                let rad = -elem.rotation_deg.to_radians();
                let cos = rad.cos();
                let sin = rad.sin();
                stream_ops.push_str("q\n");
                stream_ops.push_str(&format!(
                    "{:.6} {:.6} {:.6} {:.6} {:.2} {:.2} cm\n",
                    cos, sin, -sin, cos,
                    cx - (cos * cx - sin * cy),
                    cy - (sin * cx + cos * cy)
                ));
            }

            match &elem.payload {
                ElementPayload::Shape { kind, fill, stroke, shadow } => {
                    // Shape Drop Shadow in PDF
                    if shadow.enabled {
                        let sx = elem.x + shadow.offset_x;
                        let sy = pdf_y - shadow.offset_y;
                        let sr = shadow.color[0] as f32 / 255.0_f32;
                        let sg = shadow.color[1] as f32 / 255.0_f32;
                        let sb = shadow.color[2] as f32 / 255.0_f32;
                        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", sr, sg, sb));
                        match kind {
                            ShapeKind::Rectangle { corner_radius } | ShapeKind::RoundedRect { corner_radius } => {
                                let max_r = (elem.width * 0.5_f32).min(elem.height * 0.5_f32);
                                let r = (*corner_radius).min(max_r).max(0.0_f32);
                                if r <= 0.5_f32 {
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re f\n", sx, sy, elem.width, elem.height));
                                } else {
                                    let k = 0.552_284_8_f32 * r;
                                    stream_ops.push_str(&format!("{:.2} {:.2} m ", sx + r, sy));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", sx + elem.width - r, sy));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", sx + elem.width - r + k, sy, sx + elem.width, sy + r - k, sx + elem.width, sy + r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", sx + elem.width, sy + elem.height - r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", sx + elem.width, sy + elem.height - r + k, sx + elem.width - r + k, sy + elem.height, sx + elem.width - r, sy + elem.height));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", sx + r, sy + elem.height));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", sx + r - k, sy + elem.height, sx, sy + elem.height - r + k, sx, sy + elem.height - r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", sx, sy + r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h f\n", sx, sy + r - k, sx + r - k, sy, sx + r, sy));
                                }
                            }
                            _ => {}
                        }
                    }

                    let sw = stroke.width.max(0.5_f32);
                    let sr = stroke.color[0] as f32 / 255.0_f32;
                    let sg = stroke.color[1] as f32 / 255.0_f32;
                    let sb = stroke.color[2] as f32 / 255.0_f32;
                    stream_ops.push_str(&format!("{:.2} w {:.3} {:.3} {:.3} RG\n", sw, sr, sg, sb));
                    let pdf_dash = stroke.effective_dash_pattern().pdf_dash_op(sw);
                    if !pdf_dash.is_empty() {
                        stream_ops.push_str(&pdf_dash);
                    }

                    let has_fill = match fill {
                        FillStyle::Solid(fc) => {
                            let fr = fc[0] as f32 / 255.0_f32;
                            let fg = fc[1] as f32 / 255.0_f32;
                            let fb = fc[2] as f32 / 255.0_f32;
                            stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
                            true
                        }
                        FillStyle::LinearGradient { start_color, .. } => {
                            let fr = start_color[0] as f32 / 255.0_f32;
                            let fg = start_color[1] as f32 / 255.0_f32;
                            let fb = start_color[2] as f32 / 255.0_f32;
                            stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
                            true
                        }
                        FillStyle::None => false,
                    };

                    match kind {
                            ShapeKind::Rectangle { corner_radius } | ShapeKind::RoundedRect { corner_radius } => {
                                let max_r = (elem.width * 0.5_f32).min(elem.height * 0.5_f32);
                                let r = (*corner_radius).min(max_r).max(0.0_f32);
                                if r <= 0.5_f32 {
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re ", elem.x, pdf_y, elem.width, elem.height));
                                } else {
                                    let x = elem.x;
                                    let y = pdf_y;
                                    let w = elem.width;
                                    let h = elem.height;
                                    let k = 0.552_284_8_f32 * r;
                                    stream_ops.push_str(&format!("{:.2} {:.2} m ", x + r, y));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", x + w - r, y));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", x + w - r + k, y, x + w, y + r - k, x + w, y + r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", x + w, y + h - r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", x + r, y + h));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", x + r - k, y + h, x, y + h - r + k, x, y + h - r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", x, y + r));
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ", x, y + r - k, x + r - k, y, x + r, y));
                                }
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Ellipse | ShapeKind::Circle => {
                                let rx = elem.width * 0.5_f32;
                                let ry = elem.height * 0.5_f32;
                                let cx = elem.x + rx;
                                let cy = pdf_y + ry;
                                let k = 0.552_284_8_f32;
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ",
                                    cx + rx, cy, cx + rx, cy + ry * k, cx + rx * k, cy + ry, cx, cy + ry,
                                    cx - rx * k, cy + ry, cx - rx, cy + ry * k, cx - rx, cy,
                                    cx - rx, cy - ry * k, cx - rx * k, cy - ry, cx, cy - ry,
                                    cx + rx * k, cy - ry, cx + rx, cy - ry * k, cx + rx, cy
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Triangle => {
                                stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h ", elem.x + elem.width * 0.5_f32, pdf_y + elem.height, elem.x, pdf_y, elem.x + elem.width, pdf_y));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::RightTriangle => {
                                stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h ", elem.x, pdf_y + elem.height, elem.x + elem.width, pdf_y, elem.x, pdf_y));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Diamond => {
                                let cx = elem.x + elem.width * 0.5_f32;
                                let cy = pdf_y + elem.height * 0.5_f32;
                                stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ", cx, pdf_y + elem.height, elem.x + elem.width, cy, cx, pdf_y, elem.x, cy));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Callout => {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                let by = y + h * 0.22_f32;
                                let cr = 8.0_f32.min(h * 0.15_f32).min(w * 0.15_f32);
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    x + cr, y + h,
                                    x + w - cr, y + h,
                                    x + w, y + h - cr,
                                    x + w, by + cr,
                                    x + w - cr, by,
                                    x + w * 0.45, by,
                                    x + w * 0.18, y,
                                    x + w * 0.28, by,
                                    x + cr, by,
                                    x, by + cr,
                                    x, y + h - cr
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Heart => {
                                let cx = elem.x + elem.width * 0.5_f32;
                                let top = pdf_y + elem.height;
                                let bot = pdf_y;
                                let left = elem.x;
                                let right = elem.x + elem.width;
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ",
                                    cx, bot,
                                    left, bot + elem.height * 0.4_f32, left, top, cx, top - elem.height * 0.22_f32,
                                    right, top, right, bot + elem.height * 0.4_f32, cx, bot
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Octagon => {
                                let k = 0.29289_f32;
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    x + w*k, y + h, x + w*(1.0-k), y + h,
                                    x + w, y + h*(1.0-k), x + w, y + h*k,
                                    x + w*(1.0-k), y, x + w*k, y,
                                    x, y + h*k, x, y + h*(1.0-k)
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Trapezoid => {
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    elem.x + elem.width * 0.2, pdf_y + elem.height,
                                    elem.x + elem.width * 0.8, pdf_y + elem.height,
                                    elem.x + elem.width, pdf_y,
                                    elem.x, pdf_y
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Parallelogram => {
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    elem.x + elem.width * 0.25, pdf_y + elem.height,
                                    elem.x + elem.width, pdf_y + elem.height,
                                    elem.x + elem.width * 0.75, pdf_y,
                                    elem.x, pdf_y
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Star4 | ShapeKind::Star5 | ShapeKind::Star6 => {
                                let points = match kind { ShapeKind::Star4 => 4, ShapeKind::Star5 => 5, _ => 6 };
                                let rx = elem.width * 0.5;
                                let ry = elem.height * 0.5;
                                let cx = elem.x + rx;
                                let cy = pdf_y + ry;
                                let inner_ratio = if points == 4 { 0.38 } else if points == 5 { 0.382 } else { 0.55 };
                                let total = points * 2;
                                for i in 0..total {
                                    let ang = (i as f32) * (std::f32::consts::TAU / total as f32) - std::f32::consts::FRAC_PI_2;
                                    let r_mult = if i % 2 == 0 { 1.0 } else { inner_ratio };
                                    let px = cx + ang.cos() * rx * r_mult;
                                    let py = cy + ang.sin() * ry * r_mult;
                                    let op = if i == 0 { "m" } else { "l" };
                                    stream_ops.push_str(&format!("{:.2} {:.2} {} ", px, py, op));
                                }
                                stream_ops.push_str("h ");
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::RibbonBanner => {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    x, y + h, x + w, y + h, x + w * 0.9, y + h * 0.5,
                                    x + w, y, x, y, x + w * 0.1, y + h * 0.5
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Cylinder => {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                let rx = w * 0.5_f32;
                                let ry = (h * 0.18_f32).min(w * 0.35_f32).max(2.0_f32);
                                let cx = x + rx;
                                let cy_bot = y + ry;
                                let cy_top = y + h - ry;
                                let kx = 0.552_284_8_f32 * rx;
                                let ky = 0.552_284_8_f32 * ry;

                                // Cylinder body and bottom curved cap
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} l h ",
                                    x, cy_top,
                                    x, cy_bot,
                                    x, cy_bot - ky, cx - kx, cy_bot - ry, cx, cy_bot - ry,
                                    cx + kx, cy_bot - ry, x + w, cy_bot - ky, x + w, cy_bot,
                                    x + w, cy_top
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }

                                // Top cap ellipse
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ",
                                    cx + rx, cy_top,
                                    cx + rx, cy_top + ky, cx + kx, cy_top + ry, cx, cy_top + ry,
                                    cx - kx, cy_top + ry, cx - rx, cy_top + ky, cx - rx, cy_top,
                                    cx - rx, cy_top - ky, cx - kx, cy_top - ry, cx, cy_top - ry,
                                    cx + kx, cy_top - ry, cx + rx, cy_top - ky, cx + rx, cy_top
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Cloud => {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                let beziers: &[PdfBezier] = &[
                                    ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                                    ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                                    ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                                    ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                                    ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                                    ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
                                ];
                                let start_p = (x + beziers[0].0.0 * w, y + (1.0 - beziers[0].0.1) * h);
                                stream_ops.push_str(&format!("{:.2} {:.2} m ", start_p.0, start_p.1));
                                for &(_, p1, p2, p3) in beziers {
                                    let cp1 = (x + p1.0 * w, y + (1.0 - p1.1) * h);
                                    let cp2 = (x + p2.0 * w, y + (1.0 - p2.1) * h);
                                    let ep = (x + p3.0 * w, y + (1.0 - p3.1) * h);
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", cp1.0, cp1.1, cp2.0, cp2.1, ep.0, ep.1));
                                }
                                stream_ops.push_str("h ");
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Hexagon => {
                                let rx = elem.width * 0.5_f32;
                                let ry = elem.height * 0.5_f32;
                                let cx = elem.x + rx;
                                let cy = pdf_y + ry;
                                for i in 0..6 {
                                    let ang = (i as f32) * (std::f32::consts::PI / 3.0_f32);
                                    let px = cx + ang.cos() * rx;
                                    let py = cy + ang.sin() * ry;
                                    let op = if i == 0 { "m" } else { "l" };
                                    stream_ops.push_str(&format!("{:.2} {:.2} {} ", px, py, op));
                                }
                                stream_ops.push_str("h ");
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Cross => {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                let w3 = w / 3.0_f32;
                                let h3 = h / 3.0_f32;
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                    x + w3, y + h, x + 2.0 * w3, y + h, x + 2.0 * w3, y + 2.0 * h3,
                                    x + w, y + 2.0 * h3, x + w, y + h3, x + 2.0 * w3, y + h3,
                                    x + 2.0 * w3, y, x + w3, y, x + w3, y + h3,
                                    x, y + h3, x, y + 2.0 * h3, x + w3, y + 2.0 * h3
                                ));
                                if has_fill { stream_ops.push_str("B\n"); } else { stream_ops.push_str("S\n"); }
                            }
                            ShapeKind::Line | ShapeKind::Arrow | ShapeKind::ArrowLeft | ShapeKind::DoubleArrow | ShapeKind::DimensionLine | ShapeKind::OrthogonalConnector => {
                                stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", elem.x, pdf_y, elem.x + elem.width, pdf_y + elem.height));
                            }
                        }
                    if !pdf_dash.is_empty() {
                        stream_ops.push_str("[] 0 d\n");
                    }
                    }
                ElementPayload::TextFrame { text, style, columns, column_gutter_pt, vertical_align, padding_pt, .. } => {
                    let display_text = doc.format_text_for_page(text, idx);
                    if !display_text.trim().is_empty() {
                        // Clip text to the frame so overset text cannot spill
                        // outside the frame in the vector fallback either.
                        stream_ops.push_str(&format!("q\n{:.2} {:.2} {:.2} {:.2} re W n\n", elem.x, pdf_y, elem.width, elem.height));
                        let tr = style.color[0] as f32 / 255.0_f32;
                        let tg = style.color[1] as f32 / 255.0_f32;
                        let tb = style.color[2] as f32 / 255.0_f32;

                        let is_serif = style.font_family.contains("Times") || style.font_family.contains("Georgia") || style.font_family.contains("Serif");
                        let is_mono = style.font_family.contains("Consolas") || style.font_family.contains("Courier") || style.font_family.contains("Mono");
                        let font_tag = match (is_serif, is_mono, style.bold, style.italic) {
                            (true, _, false, false) => "/F5", // Times-Roman
                            (true, _, true, false) => "/F6",  // Times-Bold
                            (true, _, false, true) => "/F7",  // Times-Italic
                            (true, _, true, true) => "/F8",   // Times-BoldItalic
                            (_, true, false, false) => "/F9", // Courier
                            (_, true, true, false) => "/F10", // Courier-Bold
                            (_, true, false, true) => "/F11", // Courier-Oblique
                            (_, true, true, true) => "/F12",  // Courier-BoldOblique
                            (_, _, false, false) => "/F1",    // Helvetica
                            (_, _, true, false) => "/F2",     // Helvetica-Bold
                            (_, _, false, true) => "/F3",     // Helvetica-Oblique
                            (_, _, true, true) => "/F4",      // Helvetica-BoldOblique
                        };

                        let pad_t = padding_pt[0];
                        let pad_r = padding_pt[1];
                        let pad_b = padding_pt[2];
                        let pad_l = padding_pt[3];

                        let usable_w = (elem.width - pad_l - pad_r).max(10.0_f32);
                        let usable_h = (elem.height - pad_t - pad_b).max(10.0_f32);

                        let col_count = (*columns).clamp(1, 6);
                        let font_size = if style.auto_shrink_to_fit && !display_text.trim().is_empty() {
                            let mut low = 5.0_f32;
                            let mut high = style.font_size;
                            let mut best = style.font_size;
                            for _ in 0..6 {
                                let mid = (low + high) * 0.5_f32;
                                let est_w = estimate_pdf_text_width(&display_text, mid, style.bold);
                                let est_lines = (est_w / usable_w).ceil().max(1.0);
                                let est_h = est_lines * (mid * style.line_height_factor.clamp(0.8, 3.0));
                                if est_h <= usable_h * (col_count as f32) {
                                    best = mid;
                                    low = mid;
                                } else {
                                    high = mid;
                                }
                            }
                            best
                        } else {
                            style.font_size
                        };
                        let line_height = font_size * style.line_height_factor.clamp(0.8_f32, 3.0_f32);

                        let col_gutter = if col_count > 1 { (*column_gutter_pt).max(0.0_f32) } else { 0.0_f32 };
                        let total_gutter = if col_count > 1 { col_gutter * (col_count as f32 - 1.0_f32) } else { 0.0_f32 };
                        let col_w = if col_count > 1 && usable_w > total_gutter + 20.0_f32 {
                            ((usable_w - total_gutter) / col_count as f32).max(10.0_f32)
                        } else {
                            usable_w
                        };

                        // Split tokens across columns the same way the raster path
                        // does, then wrap each column's text to the column width.
                        let col_chunks: Vec<String> = if col_count == 1 {
                            vec![display_text.clone()]
                        } else {
                            let tokens = split_text_into_tokens(&display_text);
                            let per_col = tokens.len().div_ceil(col_count);
                            (0..col_count)
                                .map(|c| {
                                    let s = c * per_col;
                                    if s >= tokens.len() {
                                        String::new()
                                    } else {
                                        let e = ((c + 1) * per_col).min(tokens.len());
                                        tokens[s..e].concat()
                                    }
                                })
                                .collect()
                        };

                        for (c, chunk) in col_chunks.iter().enumerate() {
                            if chunk.trim().is_empty() { continue; }
                            let mut col_lines: Vec<String> = Vec::new();
                            for raw_para in chunk.split('\n') {
                                let para = raw_para.trim_end_matches('\r');
                                if para.is_empty() {
                                    col_lines.push(String::new());
                                    continue;
                                }
                                let words: Vec<&str> = para.split_whitespace().collect();
                                if words.is_empty() {
                                    col_lines.push(String::new());
                                    continue;
                                }
                                let mut cur_line = String::new();
                                for word in words {
                                    let candidate = if cur_line.is_empty() {
                                        word.to_string()
                                    } else {
                                        format!("{} {}", cur_line, word)
                                    };
                                    let cand_w = estimate_pdf_text_width(&candidate, font_size, style.bold);
                                    if cand_w > col_w && !cur_line.is_empty() {
                                        col_lines.push(cur_line);
                                        cur_line = word.to_string();
                                    } else {
                                        cur_line = candidate;
                                    }
                                }
                                if !cur_line.is_empty() {
                                    col_lines.push(cur_line);
                                }
                            }
                            let col_text_h = (col_lines.len() as f32) * line_height;

                            let v_start = match *vertical_align {
                                VerticalAlign::Top => pad_t,
                                VerticalAlign::Center => pad_t + (usable_h - col_text_h).max(0.0_f32) * 0.5_f32,
                                VerticalAlign::Bottom => elem.height - pad_b - col_text_h,
                            };

                            let col_left = elem.x + pad_l + (c as f32) * (col_w + col_gutter);

                            for (l_idx, line) in col_lines.iter().enumerate() {
                                if line.is_empty() { continue; }
                                let line_w = estimate_pdf_text_width(line, font_size, style.bold);
                                let pos_x = match style.align {
                                    HorizontalAlign::Left | HorizontalAlign::Justified => col_left,
                                    HorizontalAlign::Center => col_left + (col_w - line_w).max(0.0_f32) * 0.5_f32,
                                    HorizontalAlign::Right => col_left + col_w - line_w,
                                };

                                let line_top = v_start + (l_idx as f32) * line_height;
                                let baseline_y = pdf_y + elem.height - line_top - font_size * 0.78_f32;

                                let clean_line = escape_pdf_string(line);

                                // 1. Text Drop Shadow in PDF
                                if style.shadow.enabled {
                                    let sr = style.shadow.color[0] as f32 / 255.0_f32;
                                    let sg = style.shadow.color[1] as f32 / 255.0_f32;
                                    let sb = style.shadow.color[2] as f32 / 255.0_f32;
                                    stream_ops.push_str("q\n0 Tr ");
                                    stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", sr, sg, sb));
                                    stream_ops.push_str("BT\n");
                                    stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
                                    stream_ops.push_str(&format!("{:.2} {:.2} Td\n", pos_x + style.shadow.offset_x, baseline_y - style.shadow.offset_y));
                                    stream_ops.push_str(&format!("({}) Tj\n", clean_line));
                                    stream_ops.push_str("ET\nQ\n");
                                }

                                // 2. Text Outline & Fill (LibreOffice Draw / PostScript Standard: 2 Tr)
                                if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
                                    let or = style.outline_color[0] as f32 / 255.0_f32;
                                    let og = style.outline_color[1] as f32 / 255.0_f32;
                                    let ob = style.outline_color[2] as f32 / 255.0_f32;
                                    let sw = (style.outline_width * 1.5_f32).max(0.75_f32);
                                    stream_ops.push_str("q\n");
                                    stream_ops.push_str(&format!("{:.2} w 1 J 1 j {:.3} {:.3} {:.3} RG {:.3} {:.3} {:.3} rg\n", sw, or, og, ob, tr, tg, tb));
                                    stream_ops.push_str("BT\n");
                                    stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
                                    stream_ops.push_str("2 Tr\n");
                                    stream_ops.push_str(&format!("{:.2} {:.2} Td\n", pos_x, baseline_y));
                                    stream_ops.push_str(&format!("({}) Tj\n", clean_line));
                                    stream_ops.push_str("ET\nQ\n");
                                } else {
                                    stream_ops.push_str("q\n0 Tr ");
                                    stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", tr, tg, tb));
                                    stream_ops.push_str("BT\n");
                                    stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
                                    stream_ops.push_str(&format!("{:.2} {:.2} Td\n", pos_x, baseline_y));
                                    stream_ops.push_str(&format!("({}) Tj\n", clean_line));
                                    stream_ops.push_str("ET\nQ\n");
                                }

                                // Underline
                                if style.underline {
                                    let u_y = baseline_y - font_size * 0.14_f32;
                                    stream_ops.push_str(&format!("{:.3} {:.3} {:.3} RG 1.2 w {:.2} {:.2} m {:.2} {:.2} l S\n", tr, tg, tb, pos_x, u_y, pos_x + line_w, u_y));
                                }
                                // Strikethrough
                                if style.strikethrough {
                                    let s_y = baseline_y + font_size * 0.30_f32;
                                    stream_ops.push_str(&format!("{:.3} {:.3} {:.3} RG 1.2 w {:.2} {:.2} m {:.2} {:.2} l S\n", tr, tg, tb, pos_x, s_y, pos_x + line_w, s_y));
                                }
                            }
                        }
                        stream_ops.push_str("Q\n");
                    }
                }
                ElementPayload::Table { rows, cols, cells, col_widths, row_heights, cell_padding_pt, border_color, border_width, header_fill, alt_row_fill, .. } => {
                        let sw = border_width.max(0.5_f32);
                        let sr = border_color[0] as f32 / 255.0_f32;
                        let sg = border_color[1] as f32 / 255.0_f32;
                        let sb = border_color[2] as f32 / 255.0_f32;
                        stream_ops.push_str(&format!("{:.2} w {:.3} {:.3} {:.3} RG\n", sw, sr, sg, sb));
                        stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", elem.x, pdf_y, elem.width, elem.height));

                        let eff_cols = (*cols).clamp(1, 512);
                        let eff_rows = (*rows).clamp(1, 512);
                        let eff_col_w: Vec<f32> = if col_widths.len() == eff_cols { col_widths.clone() } else { vec![elem.width / (eff_cols as f32).max(1.0); eff_cols] };
                        let eff_row_h: Vec<f32> = if row_heights.len() == eff_rows { row_heights.clone() } else { vec![elem.height / (eff_rows as f32).max(1.0); eff_rows] };

                        let mut cur_y = pdf_y + elem.height;
                        for r in 0..eff_rows {
                            let cur_h = eff_row_h.get(r).copied().unwrap_or(24.0);
                            cur_y -= cur_h;
                            let mut cur_x = elem.x;
                            for c in 0..eff_cols {
                                let cur_w = eff_col_w.get(c).copied().unwrap_or(80.0);
                                if r == 0 {
                                    if let Some(hf) = header_fill {
                                        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", hf[0] as f32 / 255.0, hf[1] as f32 / 255.0, hf[2] as f32 / 255.0));
                                        stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re B\n", cur_x, cur_y, cur_w, cur_h));
                                    } else {
                                        stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", cur_x, cur_y, cur_w, cur_h));
                                    }
                                } else if r % 2 == 1 {
                                    if let Some(af) = alt_row_fill {
                                        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", af[0] as f32 / 255.0, af[1] as f32 / 255.0, af[2] as f32 / 255.0));
                                        stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re B\n", cur_x, cur_y, cur_w, cur_h));
                                    } else {
                                        stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", cur_x, cur_y, cur_w, cur_h));
                                    }
                                } else {
                                    stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", cur_x, cur_y, cur_w, cur_h));
                                }

                                if let Some(txt) = cells.get(r).and_then(|row| row.get(c)) {
                                    if !txt.trim().is_empty() {
                                        let s_txt = escape_pdf_string(txt);
                                        let pad = (*cell_padding_pt).max(0.0_f32);
                                        let font_size = 10.0_f32;
                                        let font_tag = if r == 0 { "/F2" } else { "/F1" };
                                        // Match the raster table: cell padding, 10 pt text,
                                        // bold header row, and clipping to the cell.
                                        let text_x = cur_x + pad;
                                        let baseline_y = cur_y + (cur_h * 0.5_f32 - font_size * 0.35_f32).max(2.0_f32);
                                        stream_ops.push_str(&format!("q\n{:.2} {:.2} {:.2} {:.2} re W n\n", cur_x, cur_y, cur_w, cur_h));
                                        stream_ops.push_str(&format!(
                                            "BT {} {:.2} Tf 0.118 0.137 0.176 rg {:.2} {:.2} Td ({}) Tj ET\nQ\n",
                                            font_tag, font_size, text_x, baseline_y, s_txt
                                        ));
                                    }
                                }
                                cur_x += cur_w;
                            }
                        }
                    }
                    ElementPayload::PictureFrame { stroke, fill, .. } => {
                        // Background fill if any (fill only; the border is drawn
                        // later so `re B` cannot inherit a stale pen from a
                        // previous element).
                        if let FillStyle::Solid(fc) = fill {
                            let fr = fc[0] as f32 / 255.0_f32;
                            let fg = fc[1] as f32 / 255.0_f32;
                            let fb = fc[2] as f32 / 255.0_f32;
                            stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
                            stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re f\n", elem.x, pdf_y, elem.width, elem.height));
                        }

                        // Draw the embedded image if one was collected for this
                        // element; otherwise draw nothing (matching the raster
                        // path) instead of an X placeholder that leaked ink.
                        if let Some(&obj_id) = images_by_elem.get(&elem.id) {
                            stream_ops.push_str(&format!("q\n{:.2} 0 0 {:.2} {:.2} {:.2} cm\n/Im{} Do\nQ\n", elem.width, elem.height, elem.x, pdf_y, obj_id));
                        }

                        if stroke.width > 0.0_f32 {
                            let sw = stroke.width;
                            let sr = stroke.color[0] as f32 / 255.0_f32;
                            let sg = stroke.color[1] as f32 / 255.0_f32;
                            let sb = stroke.color[2] as f32 / 255.0_f32;
                            let pdf_dash = stroke.effective_dash_pattern().pdf_dash_op(sw);
                            stream_ops.push_str(&format!("{:.2} w {:.3} {:.3} {:.3} RG\n", sw, sr, sg, sb));
                            if !pdf_dash.is_empty() { stream_ops.push_str(&pdf_dash); }
                            stream_ops.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", elem.x, pdf_y, elem.width, elem.height));
                            if !pdf_dash.is_empty() { stream_ops.push_str("[] 0 d\n"); }
                        }
                    }
                }
            if is_rotated {
                stream_ops.push_str("Q\n");
            }
        }
    }

    /// Builds the imposition-sheet PDF for the selected page range.
    ///
    /// On Windows every selected sheet is rasterized at the configured print
    /// DPI and encoded as JPEG. Any rasterization/encode failure returns an
    /// error; sheets are never silently dropped and the vector fallback is not
    /// used on Windows.
    pub fn build_nup_pdf_stream(doc: &PublisherDocument, settings: &PrintSetupSettings) -> Result<Vec<u8>, String> {
        if doc.pages.is_empty() {
            return Err("No pages to print".to_string());
        }
        let grid = settings.calculate_grid(doc);
        let target_sheets = settings.parse_range_indices(grid.total_sheets);
        if target_sheets.is_empty() {
            return Err("No sheets selected to print".to_string());
        }
        if !grid.sheet_dim.x.is_finite() || !grid.sheet_dim.y.is_finite() || grid.sheet_dim.x <= 0.0_f32 || grid.sheet_dim.y <= 0.0_f32 {
            return Err("Sheet dimensions are invalid (must be finite and positive)".to_string());
        }
        let boxes = PdfPageBoxes::full(grid.sheet_dim.x, grid.sheet_dim.y);
        boxes.validate()?;

        #[cfg(target_os = "windows")]
        {
            let dpi = sanitize_print_dpi(settings.print_dpi);
            let mut raster_sheets = Vec::with_capacity(target_sheets.len());
            for &s_idx in &target_sheets {
                let (w, h, rgb) = NativePageRasterizer::render_sheet_layout_to_rgb(doc, settings, s_idx, dpi)
                    .ok_or_else(|| format!(
                        "Failed to rasterize sheet {} of {} at {:.0} DPI. Reduce DPI, page size, or layout complexity and retry.",
                        s_idx + 1, grid.total_sheets, dpi
                    ))?;
                let jpeg_bytes = encode_rgb_jpeg(&rgb, w, h, dpi)
                    .map_err(|e| format!("Sheet {}: {}", s_idx + 1, e))?;
                raster_sheets.push(RasterPagePdfData { width_px: w, height_px: h, jpeg_bytes });
            }
            Self::make_multi_image_pdf(&raster_sheets, boxes)
        }

        #[cfg(not(target_os = "windows"))]
        {
            Self::build_vector_nup_pdf_stream(doc, settings, grid, target_sheets, boxes)
        }
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn build_vector_nup_pdf_stream(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        grid: CalculatedTiledGrid,
        target_sheets: Vec<usize>,
        boxes: PdfPageBoxes,
    ) -> Result<Vec<u8>, String> {
        boxes.validate()?;
        if target_sheets.is_empty() {
            return Err("No sheets selected to print".to_string());
        }
        let mut out = Vec::new();
        let sheet_w = boxes.media_w;
        let sheet_h = boxes.media_h;
        let sheet_count = target_sheets.len();

        out.extend_from_slice(b"%PDF-1.7\n");
        out.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
        let mut obj_offsets = Vec::new();

        // 1: Catalog
        obj_offsets.push(out.len());
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        let mut next_obj_id = 3 + sheet_count;

        // Master is always included. Only images from selected pages (plus
        // master) are collected, and identical images are embedded once.
        let selected_pages = selected_nup_page_indices(doc, settings, &grid, &target_sheets);
        let mut all_images: Vec<PageImageInfo> = Vec::new();
        let mut image_by_elem: HashMap<ElementId, usize> = HashMap::new();
        let mut key_to_obj: HashMap<VectorImageKey, usize> = HashMap::new();
        collect_vector_images(
            doc,
            doc.master_page.elements.values().chain(
                selected_pages
                    .iter()
                    .filter_map(|&p| doc.pages.get(p))
                    .flat_map(|p| p.elements.values()),
            ),
            &mut all_images,
            &mut image_by_elem,
            &mut key_to_obj,
            &mut next_obj_id,
        );

        let mut sheet_content_obj_ids = Vec::new();
        for _ in 0..sheet_count {
            sheet_content_obj_ids.push(next_obj_id);
            next_obj_id += 1;
        }

        // 2: Pages tree
        let mut kids_refs = String::new();
        for s in 0..sheet_count {
            kids_refs.push_str(&format!("{} 0 R ", 3 + s));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(format!(
            "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
            kids_refs, sheet_count
        ).as_bytes());

        let mut xobject_dict = String::new();
        if !all_images.is_empty() {
            xobject_dict.push_str("/XObject << ");
            for img in &all_images {
                xobject_dict.push_str(&format!("/Im{} {} 0 R ", img.obj_id, img.obj_id));
            }
            xobject_dict.push_str(">> ");
        }

        // Emit Sheet Page objects: trim == media == sheet for imposition sheets.
        for (out_idx, &_s_num) in target_sheets.iter().enumerate() {
            let page_obj_id = 3 + out_idx;
            let content_obj_id = sheet_content_obj_ids[out_idx];

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {sheet_w:.2} {sheet_h:.2}] /CropBox [0 0 {sheet_w:.2} {sheet_h:.2}] /TrimBox [0 0 {sheet_w:.2} {sheet_h:.2}] /BleedBox [0 0 {sheet_w:.2} {sheet_h:.2}] /Resources << /Font <<
  /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>
  /F2 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>
  /F3 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>
  /F4 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-BoldOblique /Encoding /WinAnsiEncoding >>
  /F5 << /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>
  /F6 << /Type /Font /Subtype /Type1 /BaseFont /Times-Bold /Encoding /WinAnsiEncoding >>
  /F7 << /Type /Font /Subtype /Type1 /BaseFont /Times-Italic /Encoding /WinAnsiEncoding >>
  /F8 << /Type /Font /Subtype /Type1 /BaseFont /Times-BoldItalic /Encoding /WinAnsiEncoding >>
  /F9 << /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>
  /F10 << /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>
  /F11 << /Type /Font /Subtype /Type1 /BaseFont /Courier-Oblique /Encoding /WinAnsiEncoding >>
  /F12 << /Type /Font /Subtype /Type1 /BaseFont /Courier-BoldOblique /Encoding /WinAnsiEncoding >>
>> {xobject_dict}>> /Contents {} 0 R >>\nendobj\n",
                page_obj_id, content_obj_id
            ).as_bytes());
        }

        // Emit Image XObjects
        for img in &all_images {
            obj_offsets.push(out.len());
            let header = format!(
                "{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
                img.obj_id, img.width_px, img.height_px, img.rgb_bytes.len()
            );
            out.extend_from_slice(header.as_bytes());
            out.extend_from_slice(&img.rgb_bytes);
            out.extend_from_slice(b"\nendstream\nendobj\n");
        }

        let total_p = doc.pages.len().max(1);
        let cols = grid.cols.max(1);
        let rows = grid.rows.max(1);
        let tiles_per_sheet = grid.tiles_per_sheet.max(1);
        let start_slot = (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);

        // Emit Sheet Content Streams
        for (out_idx, &s) in target_sheets.iter().enumerate() {
            let content_obj_id = sheet_content_obj_ids[out_idx];
            let mut stream_ops = String::new();

            // Mirror the entire sheet (tiles, cut guides and crop marks) when
            // requested, matching the raster path which flips the final image.
            if settings.mirror_image {
                stream_ops.push_str(&format!("q\n-1 0 0 1 {:.2} 0 cm\n", sheet_w));
            }

            for row in 0..rows {
                for col in 0..cols {
                    let slot_idx = row * cols + col;
                    let global_slot = s.saturating_mul(tiles_per_sheet).saturating_add(slot_idx);
                    if global_slot < start_slot {
                        continue;
                    }

                    let item_idx = global_slot - start_slot;

                    // Microsoft Publisher & LibreOffice Draw Imposition:
                    // If publication has 1 page, duplicate across all tiles on the sheet.
                    // If publication has multiple pages, assign sequential pages across tiles.
                    let page_to_render: Option<usize> = match settings.layout_mode {
                        PrintLayoutMode::OnePagePerSheet => {
                            if s < total_p { Some(s) } else { None }
                        }
                        PrintLayoutMode::MultipleCopiesPerSheet => {
                            if item_idx < settings.copies_count.max(1) {
                                Some(settings.source_page_idx.min(total_p.saturating_sub(1)))
                            } else {
                                None
                            }
                        }
                        PrintLayoutMode::MultiplePagesPerSheet => {
                            if item_idx < total_p { Some(item_idx) } else { None }
                        }
                    };

                    if let Some(p_idx) = page_to_render {
                        if let Some(target_page) = doc.pages.get(p_idx) {
                            let tile_x = grid.start_x + (col as f32) * grid.step_x;
                            let tile_y = grid.start_y + (row as f32) * grid.step_y;
                            let pdf_tile_bottom = sheet_h - tile_y - grid.page_dim.y;

                            stream_ops.push_str("q\n");
                            stream_ops.push_str(&format!("1 0 0 1 {:.2} {:.2} cm\n", tile_x, pdf_tile_bottom));
                            stream_ops.push_str(&format!("0 0 {:.2} {:.2} re W n\n", grid.page_dim.x, grid.page_dim.y));
                            // Pass item_idx as idx so dynamic page numbers/serials increment per tile (#00841, #00842, #00843...)
                            Self::render_page_elements_to_pdf(doc, target_page, item_idx, grid.page_dim, &image_by_elem, &mut stream_ops);
                            stream_ops.push_str("Q\n");

                            if settings.draw_cut_guides && settings.layout_mode != PrintLayoutMode::OnePagePerSheet {
                                stream_ops.push_str(&format!(
                                    "0.5 w [2 2] 0 d 0.75 0.75 0.75 RG {:.2} {:.2} {:.2} {:.2} re S [] 0 d\n",
                                    tile_x, pdf_tile_bottom, grid.page_dim.x, grid.page_dim.y
                                ));
                            }

                            if settings.draw_crop_marks {
                                // Per-edge mark reach: interior edges use half the
                                // gutter; outer edges use the sheet margin. This
                                // prevents marks from overprinting neighbour tiles.
                                let (left, right, top, bottom) = tile_crop_mark_reach(
                                    tile_x, tile_y, grid.page_dim.x, grid.page_dim.y,
                                    sheet_w, sheet_h, col, row, cols, rows,
                                    settings.tile_gap_h, settings.tile_gap_v,
                                );
                                if left > 0.0_f32 || right > 0.0_f32 || top > 0.0_f32 || bottom > 0.0_f32 {
                                    let x0 = tile_x;
                                    let x1 = tile_x + grid.page_dim.x;
                                    let y0 = pdf_tile_bottom;
                                    let y1 = pdf_tile_bottom + grid.page_dim.y;
                                    stream_ops.push_str("0.5 w 0 0 0 RG\n");
                                    if left > 0.0_f32 {
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x0 - left, y0, x0, y0));
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x0 - left, y1, x0, y1));
                                    }
                                    if right > 0.0_f32 {
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x1, y0, x1 + right, y0));
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x1, y1, x1 + right, y1));
                                    }
                                    if top > 0.0_f32 {
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x0, y1, x0, y1 + top));
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x1, y1, x1, y1 + top));
                                    }
                                    if bottom > 0.0_f32 {
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x0, y0 - bottom, x0, y0));
                                        stream_ops.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", x1, y0 - bottom, x1, y0));
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if settings.mirror_image {
                stream_ops.push_str("Q\n");
            }

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                content_obj_id, stream_ops.len(), stream_ops
            ).as_bytes());
        }

        let xref_start = out.len();
        let total_objs = obj_offsets.len() + 1;
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total_objs).as_bytes());
        for off in obj_offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }

        out.extend_from_slice(format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            total_objs, xref_start
        ).as_bytes());

        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return None;
        }
        (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
    }

    fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return None;
        }
        (0..=haystack.len() - needle.len())
            .rev()
            .find(|&i| &haystack[i..i + needle.len()] == needle)
    }

    /// Verifies the PDF header, startxref target, xref entry offsets/object ids,
    /// free entry, and trailer /Size + /Root for the builders in this module.
    fn assert_valid_pdf(pdf: &[u8]) {
        assert!(pdf.starts_with(b"%PDF-1.7\n"), "missing PDF header");
        let startxref_pos = rfind_subslice(pdf, b"startxref\n").expect("missing startxref");
        let after = &pdf[startxref_pos + b"startxref\n".len()..];
        let line_end = after.iter().position(|&b| b == b'\n').expect("startxref line end");
        let xref_offset: usize = std::str::from_utf8(&after[..line_end])
            .expect("startxref ascii")
            .trim()
            .parse()
            .expect("startxref number");
        assert!(pdf[xref_offset..].starts_with(b"xref\n"), "startxref does not point at xref");
        let xref_rest = &pdf[xref_offset + b"xref\n".len()..];
        let header_end = xref_rest.iter().position(|&b| b == b'\n').expect("xref header newline");
        let header = std::str::from_utf8(&xref_rest[..header_end]).expect("xref header ascii");
        let fields: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(fields.first().copied(), Some("0"), "xref must start at object 0");
        let count: usize = fields.get(1).expect("xref count").parse().expect("xref count number");
        let mut pos = xref_offset + b"xref\n".len() + header_end + 1;
        assert_eq!(&pdf[pos..pos + 20], b"0000000000 65535 f \n", "bad free xref entry");
        pos += 20;
        for obj_id in 1..count {
            let entry = &pdf[pos..pos + 20];
            let offset: usize = std::str::from_utf8(&entry[..10])
                .expect("xref offset ascii")
                .parse()
                .expect("xref offset number");
            let expected = format!("{} 0 obj", obj_id);
            assert!(
                pdf.get(offset..).map(|s| s.starts_with(expected.as_bytes())).unwrap_or(false),
                "xref entry {} points to wrong bytes at offset {}",
                obj_id,
                offset
            );
            pos += 20;
        }
        let trailer_pos = find_subslice(&pdf[pos..], b"trailer").map(|i| pos + i).expect("missing trailer");
        let trailer = String::from_utf8_lossy(&pdf[trailer_pos..]);
        assert!(trailer.contains(&format!("/Size {}", count)), "trailer /Size mismatch: {}", trailer);
        assert!(trailer.contains("/Root 1 0 R"), "trailer missing /Root 1 0 R");
    }

    fn master_text_doc(format: PageFormat, text: &str) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(format);
        doc.show_master_items = false; // the renderers must still include master
        let elem = LayoutElement {
            id: 1,
            name: "Master Note".to_string(),
            x: 24.0,
            y: 24.0,
            width: 240.0,
            height: 48.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: [2.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
            },
        };
        doc.master_page.elements.insert(elem.id, elem);
        doc
    }

    #[test]
    fn escape_pdf_string_winansi_and_unsupported() {
        assert_eq!(escape_pdf_string("A(B)\\C"), "A\\(B\\)\\\\C");
        // WinAnsi 0x80–0x9F equivalents.
        assert_eq!(escape_pdf_string("€…™"), "\\200\\205\\231");
        assert_eq!(escape_pdf_string("—–“”‘’•"), "\\227\\226\\223\\224\\221\\222\\225");
        assert_eq!(escape_pdf_string("ŠœŽŸ"), "\\212\\234\\216\\237");
        // Latin-1 high bytes are octal in WinAnsi.
        assert_eq!(escape_pdf_string("é"), "\\351");
        // Existing special case.
        assert_eq!(escape_pdf_string("₱"), "PHP ");
        // Characters WinAnsi cannot represent become visible '?' rather than a
        // silent space; control characters stay whitespace.
        assert_eq!(escape_pdf_string("中"), "?");
        assert_eq!(escape_pdf_string("a\tb\nc"), "a b c");
        assert_eq!(escape_pdf_string("\u{00A0}x\u{2010}y"), " x-y");
        assert_eq!(escape_pdf_string("plain ASCII 123"), "plain ASCII 123");
    }

    #[test]
    fn page_boxes_media_trim_bleed() {
        let doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        assert_eq!(bleed_for_crop_marks(&doc, true), 18.0, "crop marks reserve at least 18 pt bleed");
        assert_eq!(bleed_for_crop_marks(&doc, false), 0.0, "no marks -> no bleed");
        let tl = single_page_crop_mark_len(18.0);
        assert_eq!(tl, 14.0);
        assert!(tl + SHEET_CROP_MARK_GAP_PT <= 18.0, "single-page marks must fit inside bleed");

        let with_bleed = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        assert_eq!(with_bleed.media_w, 648.0);
        assert_eq!(with_bleed.media_h, 828.0);
        assert_eq!((with_bleed.trim_x0, with_bleed.trim_y0), (18.0, 18.0));
        assert_eq!((with_bleed.trim_x1, with_bleed.trim_y1), (630.0, 810.0));
        assert!(with_bleed.validate().is_ok());

        let full = PdfPageBoxes::full(612.0, 792.0);
        assert_eq!((full.trim_x0, full.trim_y0, full.trim_x1, full.trim_y1), (0.0, 0.0, 612.0, 792.0));
        assert!(full.validate().is_ok());

        let bad = PdfPageBoxes::with_bleed(f32::NAN, 792.0, 18.0);
        assert!(bad.validate().is_err());
        let bad_trim = PdfPageBoxes {
            media_w: 100.0,
            media_h: 100.0,
            trim_x0: 10.0,
            trim_y0: 10.0,
            trim_x1: 120.0,
            trim_y1: 90.0,
        };
        assert!(bad_trim.validate().is_err());
    }

    #[test]
    fn tile_crop_mark_reach_respects_margins_and_gutters() {
        // Top-left tile, zero gutters: only the sheet-margin edges get marks.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            20.0, 20.0, 100.0, 100.0, 595.0, 842.0, 0, 0, 2, 2, 0.0, 0.0,
        );
        assert_eq!((left, right, top, bottom), (9.0, 0.0, 9.0, 0.0));

        // Interior tile, 10 pt horizontal / 20 pt vertical gutters -> half gutter,
        // capped at the 9 pt maximum mark length.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            110.0, 110.0, 100.0, 100.0, 600.0, 600.0, 1, 1, 3, 3, 10.0, 20.0,
        );
        assert_eq!((left, right, top, bottom), (5.0, 5.0, 9.0, 9.0));

        // Gutters smaller than 2 pt suppress marks entirely.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            110.0, 110.0, 100.0, 100.0, 600.0, 600.0, 1, 1, 3, 3, 3.0, 3.0,
        );
        assert_eq!((left, right, top, bottom), (0.0, 0.0, 0.0, 0.0));

        // Tile overhanging the sheet gets no marks on the overhanging edges.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            600.0, 600.0, 100.0, 100.0, 600.0, 600.0, 0, 0, 1, 1, 0.0, 0.0,
        );
        assert_eq!((left, right, top, bottom), (9.0, 0.0, 9.0, 0.0));

        // Gutter marks never exceed the 9 pt cap.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            200.0, 200.0, 100.0, 100.0, 2000.0, 2000.0, 1, 1, 3, 3, 100.0, 100.0,
        );
        assert_eq!((left, right, top, bottom), (9.0, 9.0, 9.0, 9.0));
    }

    #[test]
    fn raster_pdf_builder_sets_boxes_xref_and_rejects_empty() {
        let pages = vec![
            RasterPagePdfData { width_px: 2, height_px: 2, jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9] },
            RasterPagePdfData { width_px: 2, height_px: 2, jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9] },
        ];
        let boxes = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        let pdf = NativePdfExport::make_multi_image_pdf(&pages, boxes).expect("raster pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 648.00 828.00]"), "media box: {}", text);
        assert!(text.contains("/TrimBox [18.00 18.00 630.00 810.00]"), "trim box: {}", text);
        assert!(text.contains("/BleedBox [0 0 648.00 828.00]"), "bleed box: {}", text);
        assert!(text.contains("/CropBox [0 0 648.00 828.00]"), "crop box: {}", text);
        assert_eq!(text.matches("/Type /Page ").count(), 2, "page object count");
        assert!(text.contains("/Filter /DCTDecode"));
        assert!(text.contains("/Length 4"));

        let full = NativePdfExport::make_multi_image_pdf(&pages, PdfPageBoxes::full(612.0, 792.0)).expect("full boxes");
        assert_valid_pdf(&full);
        let full_text = String::from_utf8_lossy(&full);
        assert!(full_text.contains("/TrimBox [0.00 0.00 612.00 792.00]"));

        assert!(NativePdfExport::make_multi_image_pdf(&[], boxes).is_err(), "empty pages must be rejected");
        let empty_jpeg = vec![RasterPagePdfData { width_px: 2, height_px: 2, jpeg_bytes: Vec::new() }];
        assert!(NativePdfExport::make_multi_image_pdf(&empty_jpeg, boxes).is_err(), "empty JPEG must be rejected");
        let zero_dims = vec![RasterPagePdfData { width_px: 0, height_px: 2, jpeg_bytes: vec![1] }];
        assert!(NativePdfExport::make_multi_image_pdf(&zero_dims, boxes).is_err(), "zero raster size must be rejected");
    }

    #[test]
    fn vector_pdf_includes_master_and_trim_boxes_even_when_view_toggle_off() {
        let doc = master_text_doc(PageFormat::LetterPortrait, "MASTER");
        let boxes = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        let pdf = NativePdfExport::build_vector_pdf_stream(&doc, true, boxes).expect("vector pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("(MASTER) Tj"), "master text not rendered:\n{}", text);
        assert!(text.contains("re W n"), "vector text frame clip missing");
        // bleed 18 -> 14 pt marks at a 4 pt gap (outer = 18 pt, inside the bleed).
        assert!(text.contains("-18.00 0 m -4.00 0 l s"), "single-page crop mark geometry missing:\n{}", text);
        assert!(text.contains("/MediaBox [0 0 648.00 828.00]"));
        assert!(text.contains("/TrimBox [18.00 18.00 630.00 810.00]"));
        assert!(text.contains("/BleedBox [0 0 648.00 828.00]"));
    }

    #[test]
    fn vector_pdf_without_marks_uses_page_sized_boxes() {
        let doc = master_text_doc(PageFormat::LetterPortrait, "NO MARKS");
        let boxes = PdfPageBoxes::full(612.0, 792.0);
        let pdf = NativePdfExport::build_vector_pdf_stream(&doc, false, boxes).expect("vector pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 612.00 792.00]"));
        assert!(text.contains("/TrimBox [0.00 0.00 612.00 792.00]"));
        assert!(text.contains("(NO MARKS) Tj"));
    }

    #[test]
    fn vector_nup_uses_sheet_boxes_and_mirror_transform() {
        let mut doc = master_text_doc(PageFormat::A4Portrait, "NUP MASTER");
        // The page itself is empty; only the master element exists.
        doc.pages[0].elements.clear();
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::OnePagePerSheet,
            draw_crop_marks: false,
            mirror_image: true,
            ..PrintSetupSettings::default()
        };
        let grid = settings.calculate_grid(&doc);
        let boxes = PdfPageBoxes::full(grid.sheet_dim.x, grid.sheet_dim.y);
        let pdf = NativePdfExport::build_vector_nup_pdf_stream(&doc, &settings, grid, vec![0], boxes).expect("nup vector pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 595.28 841.89]"), "A4 media box expected:\n{}", text);
        assert!(text.contains("/TrimBox [0 0 595.28 841.89]"), "N-up trim must equal media");
        assert!(text.contains("-1 0 0 1 595.28 0 cm"), "mirror transform missing:\n{}", text);
        assert!(text.contains("(NUP MASTER) Tj"), "master text missing in N-up vector");
    }

    #[test]
    fn vector_builder_rejects_empty_pages() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.clear();
        let boxes = PdfPageBoxes::full(612.0, 792.0);
        assert!(NativePdfExport::build_vector_pdf_stream(&doc, false, boxes).is_err());
    }

    #[test]
    fn public_builders_reject_empty_documents_and_invalid_sheet_selection() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.clear();
        assert!(NativePdfExport::build_pdf_stream(&doc, false, 300.0).is_err(), "empty document must not build a PDF");
        assert!(NativePdfExport::build_nup_pdf_stream(&doc, &PrintSetupSettings::default()).is_err(), "empty document must not build an N-up PDF");

        let doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let settings = PrintSetupSettings {
            print_all_pages: false,
            page_range_text: String::new(),
            ..PrintSetupSettings::default()
        };
        assert!(NativePdfExport::build_nup_pdf_stream(&doc, &settings).is_err(), "empty custom range must be rejected, not treated as all pages");
    }

    #[test]
    fn nup_image_page_selection_matches_rendered_pages() {
        // Small pages on A4 give a multi-tile grid; only pages that will be
        // rendered on the selected sheet(s) should be considered for images.
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom { width_pt: 100.0, height_pt: 100.0 });
        for id in 2..=4_u64 {
            doc.pages.push(DocumentPage::new(id, format!("Page {}", id)));
        }
        let mut settings = PrintSetupSettings {
            target_paper: PageFormat::A4Portrait,
            auto_calculate_grid: true,
            layout_mode: PrintLayoutMode::MultiplePagesPerSheet,
            start_row: 1,
            start_col: 1,
            tile_gap_h: 0.0,
            tile_gap_v: 0.0,
            ..PrintSetupSettings::default()
        };
        let grid = settings.calculate_grid(&doc);
        assert!(grid.tiles_per_sheet > 4, "expected a multi-tile grid, got {}", grid.tiles_per_sheet);
        let selected = selected_nup_page_indices(&doc, &settings, &grid, &[0]);
        assert_eq!(selected, vec![0, 1, 2, 3], "all four pages should be reachable on the first sheet");

        settings.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        settings.source_page_idx = 2;
        settings.copies_count = 3;
        let grid = settings.calculate_grid(&doc);
        let selected = selected_nup_page_indices(&doc, &settings, &grid, &[0]);
        assert_eq!(selected, vec![2], "copies mode only needs the source page");
    }
}

