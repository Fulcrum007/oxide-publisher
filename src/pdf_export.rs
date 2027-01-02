use crate::imposition::BookletSide;
use crate::rich_text::RichTextMeasurer;
use crate::table_ops::{format_at, visible_cells, TableCellAlign};
use crate::text_layout::{
    layout_text_with_meta, ApproxTextMeasurer, LineMeta, TextLayoutInput, TextLayoutLine,
    TextMeasurer,
};
use crate::text_story::{renders_with_rich_path, StoryFrameLayout};
use crate::*;
use eframe::egui;
use moxcms::{
    ColorProfile as MoxColorProfile, DataColorSpace as MoxDataColorSpace, Layout as MoxLayout,
    RenderingIntent as MoxRenderingIntent, TransformOptions as MoxTransformOptions,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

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
/// Default document language written to the catalog `/Lang` entry of tagged PDFs.
const DEFAULT_PDF_LANGUAGE: &str = "en-US";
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
        let b = if bleed.is_finite() {
            bleed.max(0.0_f32)
        } else {
            0.0_f32
        };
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
        let values = [
            self.media_w,
            self.media_h,
            self.trim_x0,
            self.trim_y0,
            self.trim_x1,
            self.trim_y1,
        ];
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
    let gap_h = if gap_h.is_finite() {
        gap_h.max(0.0_f32)
    } else {
        0.0_f32
    };
    let gap_v = if gap_v.is_finite() {
        gap_v.max(0.0_f32)
    } else {
        0.0_f32
    };
    let left_raw = if col == 0 { tile_x } else { gap_h * 0.5_f32 };
    let right_raw = if col + 1 >= cols {
        sheet_w - (tile_x + page_w)
    } else {
        gap_h * 0.5_f32
    };
    let top_raw = if row == 0 { tile_y } else { gap_v * 0.5_f32 };
    let bottom_raw = if row + 1 >= rows {
        sheet_h - (tile_y + page_h)
    } else {
        gap_v * 0.5_f32
    };
    let clean = |v: f32| -> f32 {
        if !v.is_finite() || v < CROP_MARK_MIN_LEN_PT {
            0.0_f32
        } else {
            v.min(CROP_MARK_MAX_LEN_PT)
        }
    };
    (
        clean(left_raw),
        clean(right_raw),
        clean(top_raw),
        clean(bottom_raw),
    )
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
            '\u{00A0}' | '\u{2007}' | '\u{2009}' | '\u{200A}' | '\u{202F}' | '\u{200B}' => {
                out.push(' ')
            }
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
                'A' | 'B' | 'C' | 'D' | 'E' | 'G' | 'H' | 'K' | 'N' | 'O' | 'P' | 'R' | 'S'
                | 'U' | 'V' | 'X' | 'Y' => 0.722_f32,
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
                'A' | 'B' | 'E' | 'F' | 'K' | 'P' | 'R' | 'S' | 'T' | 'U' | 'V' | 'X' | 'Y'
                | 'Z' => 0.667_f32,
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

/// Wraps table-cell text for the vector PDF table renderer.
///
/// The width of each candidate line is measured with
/// [`estimate_pdf_text_width`] (the base-14 Helvetica estimate the vector
/// table renderer already used for single-line cells). Breaking rules:
///
/// * Explicit `\n`, `\r\n`, and `\r` always start a new line; empty paragraphs
///   are preserved as empty lines so vertical centring stays stable.
/// * Words are separated by Unicode whitespace runs, which collapse to a
///   single space in the output (leading/trailing whitespace is dropped).
/// * A word that is wider than `max_width` is split greedily at character
///   boundaries so every chunk fits where possible; a single character that
///   is still wider than `max_width` gets its own line and is left for the
///   cell clip to crop (safe overflow, never a panic).
/// * `max_width` that is non-finite or non-positive means "do not wrap":
///   each explicit paragraph is returned as one line, which is the safe
///   overflow policy for tiny/zero-width cells. Non-finite/non-positive font
///   sizes measure as zero width, so they also leave paragraphs unbroken.
///
/// The function always returns at least one line (an empty cell yields
/// `vec![String::new()]`) and never slices at byte offsets, so all Unicode
/// input is handled on `char` boundaries.
fn wrap_pdf_table_cell_text(
    text: &str,
    max_width: f32,
    font_size: f32,
    is_bold: bool,
) -> Vec<String> {
    let effective_font_size = if font_size.is_finite() && font_size > 0.0_f32 {
        font_size
    } else {
        0.0_f32
    };
    let wrap_width = if max_width.is_finite() && max_width > 0.0_f32 {
        max_width
    } else {
        f32::INFINITY
    };
    let measure = |s: &str| -> f32 {
        let w = estimate_pdf_text_width(s, effective_font_size, is_bold);
        if w.is_finite() {
            w.max(0.0_f32)
        } else {
            f32::INFINITY
        }
    };

    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for paragraph in normalized.split('\n') {
        let paragraph_start = lines.len();
        let mut current = String::new();
        let mut current_w = 0.0_f32;
        for word in paragraph.split_whitespace() {
            let word_w = measure(word);
            if !current.is_empty() {
                let space_w = measure(" ");
                if current_w + space_w + word_w <= wrap_width {
                    current.push(' ');
                    current.push_str(word);
                    current_w += space_w + word_w;
                    continue;
                }
                lines.push(std::mem::take(&mut current));
                current_w = 0.0_f32;
            }
            if word_w <= wrap_width {
                current.push_str(word);
                current_w = word_w;
                continue;
            }
            // Overlong word: break on character boundaries. The accumulators
            // are always at char boundaries because we append whole chars.
            for ch in word.chars() {
                let mut buf = [0u8; 4];
                let piece = ch.encode_utf8(&mut buf);
                let piece_w = measure(piece);
                if !current.is_empty() && current_w + piece_w <= wrap_width {
                    current.push(ch);
                    current_w += piece_w;
                    continue;
                }
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                current.push(ch);
                current_w = piece_w;
                if current_w > wrap_width {
                    // Even one character does not fit: emit it alone so the
                    // loop always makes progress; the cell clip crops it.
                    lines.push(std::mem::take(&mut current));
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        } else if lines.len() == paragraph_start {
            lines.push(String::new());
        }
    }
    lines
}

// ============================================================================
// SHARED TEXT LAYOUT CONSUMER GLUE (v1.3)
// ============================================================================
//
// Raster and vector TextFrames now consume `text_layout::layout_text_with_meta`:
// wrapping, explicit newlines, sequential column fill, auto-shrink and line
// height come from the shared core; this module only supplies a `TextMeasurer`
// for each renderer and applies alignment/justification (the core intentionally
// leaves that to consumers). Canvas and preflight use the same core with their
// own measurers (egui / ApproxTextMeasurer), so layout *logic* is shared but
// line breaks can still differ when glyph metrics differ. This is not a claim
// of pixel-identical WYSIWYG.

const PDF_TIMES_R: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

const PDF_TIMES_B: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VectorFontFamily {
    Sans,
    Serif,
    Mono,
}

/// The vector builder maps arbitrary families onto the base-14 fonts. Use the
/// same classification (serif wins over mono, matching the old font-tag code).
fn vector_font_family(family: &str) -> VectorFontFamily {
    let is_serif =
        family.contains("Times") || family.contains("Georgia") || family.contains("Serif");
    let is_mono =
        family.contains("Consolas") || family.contains("Courier") || family.contains("Mono");
    if is_serif {
        VectorFontFamily::Serif
    } else if is_mono {
        VectorFontFamily::Mono
    } else {
        VectorFontFamily::Sans
    }
}

fn vector_font_tag(family: VectorFontFamily, bold: bool, italic: bool) -> &'static str {
    match (family, bold, italic) {
        (VectorFontFamily::Serif, false, false) => "/F5",
        (VectorFontFamily::Serif, true, false) => "/F6",
        (VectorFontFamily::Serif, false, true) => "/F7",
        (VectorFontFamily::Serif, true, true) => "/F8",
        (VectorFontFamily::Mono, false, false) => "/F9",
        (VectorFontFamily::Mono, true, false) => "/F10",
        (VectorFontFamily::Mono, false, true) => "/F11",
        (VectorFontFamily::Mono, true, true) => "/F12",
        (VectorFontFamily::Sans, false, false) => "/F1",
        (VectorFontFamily::Sans, true, false) => "/F2",
        (VectorFontFamily::Sans, false, true) => "/F3",
        (VectorFontFamily::Sans, true, true) => "/F4",
    }
}

fn estimate_pdf_times_width(text: &str, is_bold: bool) -> f32 {
    let table: &[u16; 95] = if is_bold { &PDF_TIMES_B } else { &PDF_TIMES_R };
    let mut units = 0.0_f32;
    for ch in text.chars() {
        let code = ch as u32;
        let em = if (32..=126).contains(&code) {
            table[(code - 32) as usize] as f32 / 1000.0_f32
        } else if ch.is_whitespace() {
            0.25_f32
        } else {
            // Approximate unencoded/WinAnsi accented glyphs.
            0.5_f32
        };
        units += em;
    }
    units
}

/// Base-14 width estimate used for vector text layout. Sans uses the existing
/// Helvetica AFM-style table, Serif uses compact Times tables, Mono uses the
/// fixed 600/1000 Courier advance. Italic variants share the upright advance
/// widths in the standard base-14 sets (except small Times-Italic differences),
/// so `italic` is intentionally not part of the width estimate.
#[derive(Clone, Copy, Debug)]
struct Base14TextMeasurer {
    family: VectorFontFamily,
    bold: bool,
}

impl Base14TextMeasurer {
    fn from_style(style: &TextStyle) -> Self {
        Self {
            family: vector_font_family(&style.font_family),
            bold: style.bold,
        }
    }
}

impl TextMeasurer for Base14TextMeasurer {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if text.is_empty() || !font_size.is_finite() || font_size <= 0.0_f32 {
            return 0.0_f32;
        }
        let em = match self.family {
            VectorFontFamily::Mono => text.chars().count() as f32 * 0.6_f32,
            VectorFontFamily::Sans => estimate_pdf_text_width(text, 1.0_f32, self.bold),
            VectorFontFamily::Serif => estimate_pdf_times_width(text, self.bold),
        };
        if em.is_finite() {
            (em * font_size).max(0.0_f32)
        } else {
            0.0_f32
        }
    }
}

/// Horizontal offset (points) of a shared-layout line inside its column.
/// Mirrors the canvas consumer contract: core lines are left-aligned by
/// default; Center/Right move by the measured slack without clamping, and
/// Justified lines are positioned at the column left (stretched word-by-word
/// when eligible).
fn text_align_offset(align: HorizontalAlign, column_width_pt: f32, line_width_pt: f32) -> f32 {
    match align {
        HorizontalAlign::Left | HorizontalAlign::Justified => 0.0_f32,
        HorizontalAlign::Center => (column_width_pt - line_width_pt) * 0.5_f32,
        HorizontalAlign::Right => column_width_pt - line_width_pt,
    }
}

/// Vertical offset (points) for a column with `used_height_pt` inside the
/// content height. Overflowing columns stay pinned to the top.
fn text_vertical_shift(align: VerticalAlign, content_height_pt: f32, used_height_pt: f32) -> f32 {
    match align {
        VerticalAlign::Top => 0.0_f32,
        VerticalAlign::Center => ((content_height_pt - used_height_pt) * 0.5_f32).max(0.0_f32),
        VerticalAlign::Bottom => (content_height_pt - used_height_pt).max(0.0_f32),
    }
}

/// Used height (points) of every column: `last_line.y + line_height - pad_top`.
fn text_column_heights(
    lines: &[TextLayoutLine],
    column_count: usize,
    padding_top_pt: f32,
) -> Vec<f32> {
    let cols = column_count.max(1);
    let mut heights = vec![0.0_f32; cols];
    for line in lines {
        let c = line.column.min(cols - 1);
        let used = (line.y + line.line_height - padding_top_pt).max(0.0_f32);
        if used > heights[c] {
            heights[c] = used;
        }
    }
    heights
}

/// Which shared-layout lines should be stretched for `Justified`: not the last
/// line of their paragraph, not the last line of their column, at least two
/// words, and actual slack left in the column. Mirrors `ui_canvas.rs`.
fn justified_line_flags(
    lines: &[TextLayoutLine],
    meta: &[LineMeta],
    column_count: usize,
    column_width_pt: f32,
) -> Vec<bool> {
    let cols = column_count.max(1);
    let mut last_in_column = vec![usize::MAX; cols];
    for (i, line) in lines.iter().enumerate() {
        let c = line.column.min(cols - 1);
        last_in_column[c] = i;
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let c = line.column.min(cols - 1);
            let not_last_in_paragraph = meta
                .get(i)
                .map(|m| !m.is_last_in_paragraph)
                .unwrap_or(false);
            let not_last_in_column = last_in_column[c] != i;
            let has_gap = column_width_pt - line.width > 0.05_f32;
            not_last_in_paragraph
                && not_last_in_column
                && has_gap
                && line.text.split_whitespace().count() >= 2
        })
        .collect()
}

/// Word placements for a justified line: `(word, x_offset_pt)` relative to the
/// line start. Leading indentation and inter-word whitespace are preserved in
/// the natural width; slack up to `target_width_pt` is distributed evenly over
/// the gaps. Mirrors `ui_canvas::justify_line_words`.
fn justify_line_words<F: Fn(&str) -> f32>(
    line_text: &str,
    target_width_pt: f32,
    measure: F,
) -> Option<Vec<(String, f32)>> {
    if !target_width_pt.is_finite() || target_width_pt <= 0.0_f32 {
        return None;
    }
    let mut words: Vec<&str> = Vec::new();
    let mut separators: Vec<&str> = Vec::new();
    let mut rest = line_text;

    let leading_len = rest.len() - rest.trim_start().len();
    let leading = &rest[..leading_len];
    rest = &rest[leading_len..];

    while !rest.is_empty() {
        let word_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, after) = rest.split_at(word_end);
        if word.is_empty() {
            break;
        }
        words.push(word);
        let ws_len = after.len() - after.trim_start().len();
        let (ws, after_ws) = after.split_at(ws_len);
        separators.push(ws);
        rest = after_ws;
    }
    if words.len() < 2 {
        return None;
    }

    let lead_w = if leading.is_empty() {
        0.0_f32
    } else {
        measure(leading).max(0.0_f32)
    };
    let word_widths: Vec<f32> = words.iter().map(|w| measure(w).max(0.0_f32)).collect();
    let sep_widths: Vec<f32> = separators
        .iter()
        .take(words.len() - 1)
        .map(|s| {
            if s.is_empty() {
                0.0_f32
            } else {
                measure(s).max(0.0_f32)
            }
        })
        .collect();
    let natural: f32 = lead_w + word_widths.iter().sum::<f32>() + sep_widths.iter().sum::<f32>();
    let extra = target_width_pt - natural;
    if extra <= 0.05_f32 {
        return None;
    }
    let gap_extra = extra / (words.len() - 1) as f32;

    let mut placements: Vec<(String, f32)> = Vec::with_capacity(words.len());
    let mut x = lead_w;
    for (i, word) in words.iter().enumerate() {
        placements.push(((*word).to_string(), x));
        x += word_widths[i];
        if i + 1 < words.len() {
            x += sep_widths[i] + gap_extra;
        }
    }
    Some(placements)
}

/// Build the shared layout input for a TextFrame. Values are passed raw; the
/// core sanitizes padding/font size/line height/columns itself.
fn text_frame_layout_input<'a>(
    display_text: &'a str,
    elem: &LayoutElement,
    style: &TextStyle,
    columns: usize,
    column_gutter_pt: f32,
    padding_pt: [f32; 4],
) -> TextLayoutInput<'a> {
    TextLayoutInput {
        text: display_text,
        frame_width: elem.width,
        frame_height: elem.height,
        padding_pt,
        columns,
        column_gutter_pt,
        font_size: style.font_size,
        line_height_factor: style.line_height_factor,
        auto_shrink: style.auto_shrink_to_fit,
    }
}

/// Normalized family name used for cache keys and fallback lookup: empty or
/// whitespace-only names use the model's default family.
fn normalized_text_family(family: &str) -> &str {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        "Segoe UI"
    } else {
        trimmed
    }
}

/// GDI+ font style bits used by the raster text path: bold=1, italic=2,
/// underline=4, strikeout=8. Measurement uses `& 3` (underline/strike are
/// effects and do not change advances).
fn gdi_text_style_bits(style: &TextStyle) -> i32 {
    let mut bits = 0;
    if style.bold {
        bits |= 1;
    }
    if style.italic {
        bits |= 2;
    }
    if style.underline {
        bits |= 4;
    }
    if style.strikethrough {
        bits |= 8;
    }
    bits
}

/// PDF origin (left x, baseline y) for a rich span. `frame_top_pdf` is the PDF
/// y of the frame's top edge, `line_y`/`span_x` are the rich engine's
/// absolute-in-frame coordinates and `font_size` is the span's baked size.
fn rich_span_pdf_position(
    frame_x: f32,
    frame_top_pdf: f32,
    line_y: f32,
    span_x: f32,
    font_size: f32,
) -> (f32, f32) {
    (
        frame_x + span_x,
        frame_top_pdf - line_y - font_size * 0.78_f32,
    )
}

/// Test-only legacy helper: the element map that owns `elem` (master map or the
/// page map containing it). Production PDF paths use `text_story::StoryScope`,
/// which resolves cross-page chains while still collecting wrap obstacles from
/// each frame's own page/master map.
#[cfg(test)]
fn story_elements_for_frame<'a>(
    doc: &'a PublisherDocument,
    elem: &LayoutElement,
) -> &'a std::collections::BTreeMap<ElementId, LayoutElement> {
    if doc.master_page.elements.contains_key(&elem.id) {
        return &doc.master_page.elements;
    }
    for page in &doc.pages {
        if page.elements.contains_key(&elem.id) {
            return &page.elements;
        }
    }
    &doc.master_page.elements
}

/// Base-14 rich-text measurer for the vector renderer. Each span is measured
/// with the same family/bold/italic mapping and base-14 width tables that the
/// vector renderer draws with, so flow/justify/auto-shrink distances match.
#[derive(Clone, Copy, Debug, Default)]
struct Base14RichTextMeasurer;

impl RichTextMeasurer for Base14RichTextMeasurer {
    fn measure(&self, text: &str, style: &TextStyle) -> f32 {
        Base14TextMeasurer::from_style(style).measure_width(text, style.font_size)
    }
}

// ----------------------------------------------------------------------------
// GDI+ measurer for raster TextFrames
// ----------------------------------------------------------------------------

#[cfg(target_os = "windows")]
#[link(name = "gdiplus")]
#[allow(non_snake_case)]
extern "system" {
    /// Flat-API measurement entry point; not exposed by win32_media yet, so it
    /// is declared locally to keep this task within src/pdf_export.rs.
    fn GdipMeasureString(
        graphics: *mut std::ffi::c_void,
        string: *const u16,
        length: i32,
        font: *mut std::ffi::c_void,
        layout_rect: *const GDIRectF,
        string_format: *mut std::ffi::c_void,
        bounding_box: *mut GDIRectF,
        codepoints_fitted: *mut i32,
        lines_filled: *mut i32,
    ) -> i32;
}

/// Measures one line with the same GDI+ family/style that raster text drawing
/// uses. A dedicated 1:1 scratch Graphics (unit-pixel font at the requested
/// point size) keeps measurements independent of the page DPI/world transform;
/// the renderer scales the fitted point size by the export scale.
///
/// Construction failure or a failed `GdipMeasureString` call falls back to
/// `ApproxTextMeasurer` (0.55 em per character), so layout always completes.
/// Fonts/sizes and measured strings are cached for the lifetime of one frame.
#[cfg(target_os = "windows")]
struct GdipTextMeasurer {
    graphics: *mut std::ffi::c_void,
    bitmap: *mut std::ffi::c_void,
    family: *mut std::ffi::c_void,
    style: i32,
    format: *mut std::ffi::c_void,
    fonts: std::cell::RefCell<HashMap<u32, *mut std::ffi::c_void>>,
    widths: std::cell::RefCell<HashMap<(String, u32), f32>>,
}

#[cfg(target_os = "windows")]
impl GdipTextMeasurer {
    /// `family` is borrowed (owned by the text-frame renderer) and must outlive
    /// this measurer. `style` is the GDI+ bold/italic mask (underline/strike
    /// do not change advances and are intentionally excluded).
    unsafe fn new(family: *mut std::ffi::c_void, style: i32) -> Option<Self> {
        if family.is_null() {
            return None;
        }
        let mut bitmap = std::ptr::null_mut();
        // 8x8 32bpp ARGB scratch bitmap; only its Graphics is used.
        if GdipCreateBitmapFromScan0(8, 8, 32, 0x26200A, std::ptr::null_mut(), &mut bitmap) != 0
            || bitmap.is_null()
        {
            if !bitmap.is_null() {
                GdipDisposeImage(bitmap);
            }
            return None;
        }
        let mut graphics = std::ptr::null_mut();
        if GdipGetImageGraphicsContext(bitmap, &mut graphics) != 0 || graphics.is_null() {
            if !bitmap.is_null() {
                GdipDisposeImage(bitmap);
            }
            return None;
        }
        // Match the page renderer's anti-aliased text hint.
        GdipSetTextRenderingHint(graphics, 4);
        let mut format = std::ptr::null_mut();
        // NoWrap (0x1000) | MeasureTrailingSpaces (0x0800) | NoClip (0x4000):
        // measure the whole line's advance, including spaces, without wrapping.
        if GdipCreateStringFormat(0x5800, 0, &mut format) != 0 || format.is_null() {
            if !format.is_null() {
                GdipDeleteStringFormat(format);
            }
            GdipDeleteGraphics(graphics);
            GdipDisposeImage(bitmap);
            return None;
        }
        Some(Self {
            graphics,
            bitmap,
            family,
            style,
            format,
            fonts: std::cell::RefCell::new(HashMap::new()),
            widths: std::cell::RefCell::new(HashMap::new()),
        })
    }

    fn measure_uncached(&self, text: &str, font_size: f32) -> f32 {
        let size_bits = font_size.to_bits();
        let font = {
            let mut fonts = self.fonts.borrow_mut();
            if let Some(&font) = fonts.get(&size_bits) {
                font
            } else {
                let mut font = std::ptr::null_mut();
                // UnitPixel (2): em size and returned width use the same numeric
                // units as the frame coordinates (points at 1x scale).
                let status =
                    unsafe { GdipCreateFont(self.family, font_size, self.style, 2, &mut font) };
                if status != 0 || font.is_null() {
                    if !font.is_null() {
                        unsafe {
                            GdipDeleteFont(font);
                        }
                    }
                    return ApproxTextMeasurer::default().measure_width(text, font_size);
                }
                fonts.insert(size_bits, font);
                font
            }
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout_rect = GDIRectF {
            x: 0.0_f32,
            y: 0.0_f32,
            width: 1.0e6_f32,
            height: 1.0e6_f32,
        };
        let mut bbox = GDIRectF {
            x: 0.0_f32,
            y: 0.0_f32,
            width: 0.0_f32,
            height: 0.0_f32,
        };
        let mut codepoints_fitted = 0_i32;
        let mut lines_filled = 0_i32;
        let status = unsafe {
            GdipMeasureString(
                self.graphics,
                wide.as_ptr(),
                wide.len() as i32,
                font,
                &layout_rect,
                self.format,
                &mut bbox,
                &mut codepoints_fitted,
                &mut lines_filled,
            )
        };
        if status == 0 && bbox.width.is_finite() {
            bbox.width.max(0.0_f32)
        } else {
            ApproxTextMeasurer::default().measure_width(text, font_size)
        }
    }
}

#[cfg(target_os = "windows")]
impl TextMeasurer for GdipTextMeasurer {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if text.is_empty() || !font_size.is_finite() || font_size <= 0.0_f32 {
            return 0.0_f32;
        }
        let key = (text.to_string(), font_size.to_bits());
        if let Some(width) = self.widths.borrow().get(&key) {
            return *width;
        }
        let width = self.measure_uncached(text, font_size);
        self.widths.borrow_mut().insert(key, width);
        width
    }
}

#[cfg(target_os = "windows")]
impl Drop for GdipTextMeasurer {
    fn drop(&mut self) {
        unsafe {
            for (_, font) in self.fonts.get_mut().drain() {
                if !font.is_null() {
                    GdipDeleteFont(font);
                }
            }
            if !self.format.is_null() {
                GdipDeleteStringFormat(self.format);
            }
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            if !self.bitmap.is_null() {
                GdipDisposeImage(self.bitmap);
            }
        }
    }
}

/// GDI+ rich-text measurer: one cached [`GdipTextMeasurer`] per resolved
/// family + bold/italic style, plus the owning font-family handles. Measuring
/// a span uses the same family handle the renderer later uses for drawing, so
/// flow/auto-shrink/justify geometry matches the raster output's font metrics.
/// Font families are resolved with the existing Segoe UI/Arial fallback; if a
/// family/measurer cannot be created, that style falls back to
/// `ApproxTextMeasurer` (0.55 em) just like the plain raster measurer.
#[cfg(target_os = "windows")]
#[derive(Default)]
struct GdipRichTextMeasurer {
    families: std::cell::RefCell<HashMap<String, *mut std::ffi::c_void>>,
    styles: std::cell::RefCell<HashMap<(String, i32), Option<GdipTextMeasurer>>>,
}

#[cfg(target_os = "windows")]
impl GdipRichTextMeasurer {
    /// Resolve (and cache) the GDI+ family handle for a style's family name.
    /// Returns null when no candidate family can be created; callers then skip
    /// drawing / fall back to approximation.
    unsafe fn family_for(&self, family_name: &str) -> *mut std::ffi::c_void {
        let key = normalized_text_family(family_name).to_string();
        if let Some(&family) = self.families.borrow().get(&key) {
            return family;
        }
        let created =
            NativePageRasterizer::create_font_family(&key).unwrap_or(std::ptr::null_mut());
        *self.families.borrow_mut().entry(key).or_insert(created)
    }

    fn measure_rich(&self, text: &str, style: &TextStyle) -> f32 {
        if text.is_empty() {
            return 0.0_f32;
        }
        let family_name = normalized_text_family(&style.font_family).to_string();
        // Underline/strikeout are effects and do not alter advances.
        let style_bits = gdi_text_style_bits(style) & 3;
        let key = (family_name.clone(), style_bits);
        let mut styles = self.styles.borrow_mut();
        if !styles.contains_key(&key) {
            let family = unsafe { self.family_for(&family_name) };
            let measurer = unsafe { GdipTextMeasurer::new(family, style_bits) };
            styles.insert(key.clone(), measurer);
        }
        match styles.get(&key) {
            Some(Some(measurer)) => measurer.measure_width(text, style.font_size),
            _ => ApproxTextMeasurer::default().measure_width(text, style.font_size),
        }
    }
}

#[cfg(target_os = "windows")]
impl RichTextMeasurer for GdipRichTextMeasurer {
    fn measure(&self, text: &str, style: &TextStyle) -> f32 {
        self.measure_rich(text, style)
    }
}

#[cfg(target_os = "windows")]
impl Drop for GdipRichTextMeasurer {
    fn drop(&mut self) {
        // Drop per-style measurers (fonts + scratch graphics) before deleting
        // the borrowed family handles.
        self.styles.get_mut().clear();
        for (_, family) in self.families.get_mut().drain() {
            if !family.is_null() {
                unsafe { GdipDeleteFontFamily(family) };
            }
        }
    }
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

/// Emits one pre-wrapped vector text run (shadow, outline/fill) at a baseline.
/// The caller owns layout positions, justification spacing and decorations.
#[allow(clippy::too_many_arguments)]
fn append_vector_text_run(
    stream_ops: &mut String,
    text: &str,
    pos_x: f32,
    baseline_y: f32,
    font_tag: &str,
    font_size: f32,
    style: &TextStyle,
    tr: f32,
    tg: f32,
    tb: f32,
) {
    if text.is_empty() {
        return;
    }
    let clean_line = escape_pdf_string(text);

    // 1. Text Drop Shadow in PDF
    if style.shadow.enabled {
        let sr = style.shadow.color[0] as f32 / 255.0_f32;
        let sg = style.shadow.color[1] as f32 / 255.0_f32;
        let sb = style.shadow.color[2] as f32 / 255.0_f32;
        stream_ops.push_str("q\n0 Tr ");
        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", sr, sg, sb));
        stream_ops.push_str("BT\n");
        stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
        stream_ops.push_str(&format!(
            "{:.2} {:.2} Td\n",
            pos_x + style.shadow.offset_x,
            baseline_y - style.shadow.offset_y
        ));
        stream_ops.push_str(&format!("({}) Tj\n", clean_line));
        stream_ops.push_str("ET\nQ\n");
    }

    // 2. Text Outline & Fill (PostScript standard 2 Tr = fill + stroke)
    if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
        let or = style.outline_color[0] as f32 / 255.0_f32;
        let og = style.outline_color[1] as f32 / 255.0_f32;
        let ob = style.outline_color[2] as f32 / 255.0_f32;
        let sw = (style.outline_width * 1.5_f32).max(0.75_f32);
        stream_ops.push_str("q\n");
        stream_ops.push_str(&format!(
            "{:.2} w 1 J 1 j {:.3} {:.3} {:.3} RG {:.3} {:.3} {:.3} rg\n",
            sw, or, og, ob, tr, tg, tb
        ));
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
}

/// Emit one rotated glyph for text-on-path in the vector PDF builder. Positions are PDF user
/// coordinates, `angle_rad` is the clockwise screen-space glyph angle, and the base-14 font tag
/// follows the same family mapping as normal vector text.
#[allow(clippy::too_many_arguments)]
fn append_vector_curved_glyph(
    stream_ops: &mut String,
    ch: char,
    px: f32,
    py: f32,
    angle_rad: f32,
    font_tag: &str,
    font_size: f32,
    style: &TextStyle,
    tr: f32,
    tg: f32,
    tb: f32,
) {
    if ch.is_whitespace() {
        return;
    }
    let clean = escape_pdf_string(&ch.to_string());
    let cos = angle_rad.cos();
    let sin = angle_rad.sin();
    let emit_matrix = |ops: &mut String, x: f32, y: f32| {
        ops.push_str(&format!(
            "{:.5} {:.5} {:.5} {:.5} {:.2} {:.2} Tm\n",
            cos, -sin, sin, cos, x, y
        ));
    };
    if style.shadow.enabled {
        let sr = style.shadow.color[0] as f32 / 255.0_f32;
        let sg = style.shadow.color[1] as f32 / 255.0_f32;
        let sb = style.shadow.color[2] as f32 / 255.0_f32;
        stream_ops.push_str("q\n0 Tr ");
        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", sr, sg, sb));
        stream_ops.push_str("BT\n");
        stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
        emit_matrix(
            stream_ops,
            px + style.shadow.offset_x,
            py - style.shadow.offset_y,
        );
        stream_ops.push_str(&format!("({}) Tj\nET\nQ\n", clean));
    }
    if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
        let or = style.outline_color[0] as f32 / 255.0_f32;
        let og = style.outline_color[1] as f32 / 255.0_f32;
        let ob = style.outline_color[2] as f32 / 255.0_f32;
        let sw = (style.outline_width * 1.5_f32).max(0.75_f32);
        stream_ops.push_str("q\n");
        stream_ops.push_str(&format!(
            "{:.2} w 1 J 1 j {:.3} {:.3} {:.3} RG {:.3} {:.3} {:.3} rg\n",
            sw, or, og, ob, tr, tg, tb
        ));
        stream_ops.push_str("BT\n");
        stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
        stream_ops.push_str("2 Tr\n");
        emit_matrix(stream_ops, px, py);
        stream_ops.push_str(&format!("({}) Tj\nET\nQ\n", clean));
    } else {
        stream_ops.push_str("q\n0 Tr ");
        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", tr, tg, tb));
        stream_ops.push_str("BT\n");
        stream_ops.push_str(&format!("{} {:.2} Tf\n", font_tag, font_size));
        emit_matrix(stream_ops, px, py);
        stream_ops.push_str(&format!("({}) Tj\nET\nQ\n", clean));
    }
}

/// Underline/strikethrough for a laid-out line. `width` is the natural line
/// width normally, or the full column width for stretched justified lines.
#[allow(clippy::too_many_arguments)]
fn append_vector_text_decorations(
    stream_ops: &mut String,
    pos_x: f32,
    width: f32,
    baseline_y: f32,
    font_size: f32,
    style: &TextStyle,
    tr: f32,
    tg: f32,
    tb: f32,
) {
    if style.underline {
        let u_y = baseline_y - font_size * 0.14_f32;
        stream_ops.push_str(&format!(
            "{:.3} {:.3} {:.3} RG 1.2 w {:.2} {:.2} m {:.2} {:.2} l S\n",
            tr,
            tg,
            tb,
            pos_x,
            u_y,
            pos_x + width,
            u_y
        ));
    }
    if style.strikethrough {
        let s_y = baseline_y + font_size * 0.30_f32;
        stream_ops.push_str(&format!(
            "{:.3} {:.3} {:.3} RG 1.2 w {:.2} {:.2} m {:.2} {:.2} l S\n",
            tr,
            tg,
            tb,
            pos_x,
            s_y,
            pos_x + width,
            s_y
        ));
    }
}

/// Appends a rich/threaded frame to a PDF content stream. `rich_text` already
/// applied padding, column placement, alignment, justification, auto-shrink and
/// vertical alignment, so each span is emitted at `(elem.x + span.x,
/// frame_top_pdf - line.y - 0.78 * span_font_size)` with its own effective style
/// and span width for underline/strike. The frame is clipped like the plain
/// vector path (frame rect); overset lines are clipped, and no overset badge is
/// added because the plain vector path never drew one.
fn append_rich_text_frame_pdf(
    stream_ops: &mut String,
    elem: &LayoutElement,
    story: &StoryFrameLayout,
    pdf_y: f32,
) {
    if story.lines.is_empty() {
        return;
    }
    stream_ops.push_str(&format!(
        "q\n{:.2} {:.2} {:.2} {:.2} re W n\n",
        elem.x, pdf_y, elem.width, elem.height
    ));
    let frame_top_pdf = pdf_y + elem.height;
    for line in &story.lines {
        for span in &line.spans {
            if span.text.is_empty() {
                continue;
            }
            let style = &span.style;
            let family = vector_font_family(&style.font_family);
            let font_tag = vector_font_tag(family, style.bold, style.italic);
            let (pos_x, baseline_y) =
                rich_span_pdf_position(elem.x, frame_top_pdf, line.y, span.x, style.font_size);
            let baseline_y = baseline_y + style.baseline_shift_pt;
            let tr = style.color[0] as f32 / 255.0_f32;
            let tg = style.color[1] as f32 / 255.0_f32;
            let tb = style.color[2] as f32 / 255.0_f32;
            append_vector_text_run(
                stream_ops,
                &span.text,
                pos_x,
                baseline_y,
                font_tag,
                style.font_size,
                style,
                tr,
                tg,
                tb,
            );
            // span.width is the engine's base-14 advance for this span (widened
            // for justified whitespace spans), so decorations match the layout.
            append_vector_text_decorations(
                stream_ops,
                pos_x,
                span.width,
                baseline_y,
                style.font_size,
                style,
                tr,
                tg,
                tb,
            );
        }
    }
    stream_ops.push_str("Q\n");
}

#[cfg(target_os = "windows")]
fn gdi_text_rendering_hint_for_dpi(dpi: f32) -> i32 {
    // GDI+ TextRenderingHint: ClearTypeGridFit = 5, AntiAlias = 4.
    // Subpixel rendering is a screen/preview improvement; high-resolution print/PDF rasters
    // keep grayscale AA so exported pages do not carry coloured subpixel fringes.
    if dpi <= 150.0_f32 {
        5
    } else {
        4
    }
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
        if pts.len() < 2 {
            return;
        }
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
            if GdipCreateFontFamilyFromName(wide.as_ptr(), std::ptr::null_mut(), &mut family) == 0
                && !family.is_null()
            {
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
        let p1 = (
            to.0 - ux * arrow_len + nx * arrow_len * 0.4_f32,
            to.1 - uy * arrow_len + ny * arrow_len * 0.4_f32,
        );
        let p2 = (
            to.0 - ux * arrow_len - nx * arrow_len * 0.4_f32,
            to.1 - uy * arrow_len - ny * arrow_len * 0.4_f32,
        );
        if let Some(brush) = Self::create_solid_brush(color) {
            Self::gdip_render_poly(g, Some(brush), None, &[to, p1, p2], true);
            GdipDeleteBrush(brush);
        }
    }

    /// Draws one already-wrapped, no-wrap text run with the same shadow,
    /// outline and fill stack the old column-level renderer used. `x`/`y` are
    /// the top-left of the run's line box in device coordinates; the shared
    /// layout core positions lines, so GDI+ must not wrap or align them.
    ///
    /// # Safety
    /// `g`, `family` and `fmt` must be live GDI+ handles from this rasterizer's
    /// validated graphics context. `family`/`fmt` are not freed here.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_text_run(
        g: *mut std::ffi::c_void,
        family: *mut std::ffi::c_void,
        fmt: *mut std::ffi::c_void,
        gdi_style: i32,
        font_size_px: f32,
        text: &str,
        x: f32,
        y: f32,
        style: &TextStyle,
        scale: f32,
        opacity: f32,
    ) {
        if g.is_null()
            || family.is_null()
            || fmt.is_null()
            || text.is_empty()
            || font_size_px <= 0.0_f32
        {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() {
            return;
        }
        let with_op =
            |c: [u8; 4]| -> [u8; 4] { [c[0], c[1], c[2], ((c[3] as f32) * opacity).round() as u8] };
        // NoWrap + NoClip is configured on `fmt`; a large layout rect keeps
        // GDI+ from introducing its own wrapping or height clipping. The line's
        // top-left comes from the shared layout core, so Near/Near alignment
        // places glyphs at that line-box origin.
        let layout_rect = GDIRectF {
            x,
            y,
            width: 1.0e6_f32,
            height: 1.0e6_f32,
        };
        let Some(path) = Self::create_path() else {
            return;
        };
        if GdipAddPathString(
            path,
            wide.as_ptr(),
            wide.len() as i32,
            family,
            gdi_style,
            font_size_px,
            &layout_rect,
            fmt,
        ) != 0
        {
            GdipDeletePath(path);
            return;
        }

        // 1. Drop shadow (behind outline/fill; shadow offset in screen pixels).
        if style.shadow.enabled {
            if let Some(s_brush) =
                Self::create_solid_brush(Self::to_argb(with_op(style.shadow.color)))
            {
                if let Some(s_path) = Self::create_path() {
                    let s_rect = GDIRectF {
                        x: x + style.shadow.offset_x * scale,
                        y: y + style.shadow.offset_y * scale,
                        width: layout_rect.width,
                        height: layout_rect.height,
                    };
                    if GdipAddPathString(
                        s_path,
                        wide.as_ptr(),
                        wide.len() as i32,
                        family,
                        gdi_style,
                        font_size_px,
                        &s_rect,
                        fmt,
                    ) == 0
                    {
                        GdipFillPath(g, s_brush, s_path);
                    }
                    GdipDeletePath(s_path);
                }
                GdipDeleteBrush(s_brush);
            }
        }

        // 2. Outline behind fill with rounded joins.
        if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
            let pen_w = style.outline_width * scale * 2.0_f32;
            if let Some(pen) = Self::create_pen(Self::to_argb(with_op(style.outline_color)), pen_w)
            {
                GdipSetPenLineJoin(pen, 2);
                GdipDrawPath(g, pen, path);
                GdipDeletePen(pen);
            }
        }

        // 3. Fill on top of the outline.
        if let Some(brush) = Self::create_solid_brush(Self::to_argb(with_op(style.color))) {
            GdipFillPath(g, brush, path);
            GdipDeleteBrush(brush);
        }
        GdipDeletePath(path);
    }

    /// Draws a rich/threaded frame from `text_story`'s resolved lines. Rich
    /// positions already include padding, column offsets, alignment,
    /// justification, auto-shrink and vertical alignment, so each span is drawn
    /// at `frame_origin + (span.x, line.y)` with its own effective style.
    ///
    /// The frame is clipped per column exactly like the plain raster path;
    /// overset lines below the content rect are clipped. The PDF renderer has
    /// no overset badge (the plain path never drew one), so `story.overflow`
    /// only affects clipping/engine output here.
    ///
    /// # Safety
    /// `g` must be a live GDI+ graphics handle; `measurer` must outlive the call.
    unsafe fn render_rich_text_frame(
        elem: &LayoutElement,
        story: &StoryFrameLayout,
        measurer: &GdipRichTextMeasurer,
        g: *mut std::ffi::c_void,
        scale: f32,
        opacity: f32,
    ) {
        if story.lines.is_empty() || g.is_null() {
            return;
        }
        let ElementPayload::TextFrame {
            style,
            columns,
            column_gutter_pt,
            padding_pt,
            ..
        } = &elem.payload
        else {
            return;
        };
        // Same no-wrap/no-clip format as the plain rich-span drawing helper;
        // spans are pre-wrapped and pre-positioned by rich_text.
        let fmt = if let Some(fmt) = Self::create_string_format(0x00005000, 0) {
            GdipSetStringFormatAlign(fmt, 0);
            GdipSetStringFormatLineAlign(fmt, 0);
            fmt
        } else {
            return;
        };
        // Reuse TextLayoutInput's sanitized column geometry (padding, columns,
        // gutter, content rect) so rich clipping matches the plain renderer.
        let geometry = TextLayoutInput {
            text: "",
            frame_width: elem.width,
            frame_height: elem.height,
            padding_pt: *padding_pt,
            columns: *columns,
            column_gutter_pt: *column_gutter_pt,
            font_size: style.font_size,
            line_height_factor: style.line_height_factor,
            auto_shrink: false,
        };
        let pad = geometry.padding();
        let col_count = geometry.resolved_columns();
        let col_w = geometry.column_width();
        let content_h = geometry.content_height();
        if col_w <= 0.0_f32 || content_h <= 0.0_f32 {
            GdipDeleteStringFormat(fmt);
            return;
        }
        let ex = elem.x * scale;
        let ey = elem.y * scale;
        for c in 0..col_count {
            let has_spans = story.lines.iter().any(|line| {
                line.column == c && line.spans.iter().any(|span| !span.text.is_empty())
            });
            if !has_spans {
                continue;
            }
            let clip_x = ex + geometry.column_x(c) * scale;
            let clip_y = ey + pad[0] * scale;
            let mut clip_state = 0u32;
            if GdipSaveGraphics(g, &mut clip_state) != 0 {
                continue;
            }
            if GdipSetClipRect(g, clip_x, clip_y, col_w * scale, content_h * scale, 1) != 0 {
                GdipRestoreGraphics(g, clip_state);
                continue;
            }
            for line in &story.lines {
                if line.column != c {
                    continue;
                }
                let line_top = ey + line.y * scale;
                for span in &line.spans {
                    if span.text.is_empty() {
                        continue;
                    }
                    let family = measurer.family_for(&span.style.font_family);
                    if family.is_null() {
                        continue;
                    }
                    let bits = gdi_text_style_bits(&span.style);
                    let font_size_px = span.style.font_size * scale;
                    let x = ex + span.x * scale;
                    Self::draw_text_run(
                        g,
                        family,
                        fmt,
                        bits,
                        font_size_px,
                        &span.text,
                        x,
                        line_top - span.style.baseline_shift_pt * scale,
                        &span.style,
                        scale,
                        opacity,
                    );
                }
            }
            GdipRestoreGraphics(g, clip_state);
        }
        GdipDeleteStringFormat(fmt);
    }

    /// Draw one TextFrame whose payload has a curved text path. The element's rotation has
    /// already been applied by the caller; positions here are relative to the frame center.
    #[allow(clippy::too_many_arguments)]
    unsafe fn render_curved_text_frame(
        elem: &LayoutElement,
        text: &str,
        style: &TextStyle,
        path_settings: &TextPathSettings,
        g: *mut std::ffi::c_void,
        scale: f32,
        opacity: f32,
    ) {
        if g.is_null() || text.trim().is_empty() {
            return;
        }
        let Some(layout) = crate::curved_text::layout_text_path(
            text,
            style,
            path_settings,
            elem.width,
            elem.height,
        ) else {
            return;
        };
        let fam_name = if style.font_family.is_empty() {
            "Segoe UI"
        } else {
            &style.font_family
        };
        let family = Self::create_font_family(fam_name).unwrap_or(std::ptr::null_mut());
        if family.is_null() {
            return;
        }
        let fmt = if let Some(fmt) = Self::create_string_format(0x00005000, 0) {
            GdipSetStringFormatAlign(fmt, 0);
            GdipSetStringFormatLineAlign(fmt, 0);
            fmt
        } else {
            GdipDeleteFontFamily(family);
            return;
        };
        let mut gdi_style = 0;
        if style.bold {
            gdi_style |= 1;
        }
        if style.italic {
            gdi_style |= 2;
        }
        let font_size_px = (layout.font_size * scale).max(0.5_f32);
        let ex = elem.x * scale;
        let ey = elem.y * scale;
        let ew = elem.width * scale;
        let eh = elem.height * scale;
        let cx = ex + ew * 0.5_f32;
        let cy = ey + eh * 0.5_f32;
        for glyph in &layout.glyphs {
            if glyph.ch.is_whitespace() {
                continue;
            }
            let mut glyph_state = 0u32;
            if GdipSaveGraphics(g, &mut glyph_state) != 0 {
                continue;
            }
            let bx = cx + glyph.baseline.0 * scale;
            let by = cy + glyph.baseline.1 * scale;
            GdipTranslateWorldTransform(g, bx, by, 0);
            GdipRotateWorldTransform(g, glyph.angle_rad.to_degrees(), 0);
            Self::draw_text_run(
                g,
                family,
                fmt,
                gdi_style,
                font_size_px,
                &glyph.ch.to_string(),
                0.0_f32,
                -layout.ascent * scale,
                style,
                scale,
                opacity,
            );
            GdipRestoreGraphics(g, glyph_state);
        }
        GdipDeleteStringFormat(fmt);
        GdipDeleteFontFamily(family);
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
        img_cache: &mut HashMap<ImageCacheKey, (usize, usize, Vec<u8>)>,
    ) {
        unsafe {
            if g.is_null() {
                return;
            }
            // Story chains may span normal pages; resolve them document-wide while keeping wrap
            // obstacles per frame from that frame's own page/master.
            let story_scope = crate::text_story::StoryScope::new(doc);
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

                // Rich/threaded text: resolve the story for this frame and bypass
                // the legacy TextFrame layout. If resolution fails (e.g. a
                // malformed payload), fall through to the legacy path below.
                if let ElementPayload::TextFrame {
                    text,
                    style,
                    text_path: Some(path_settings),
                    ..
                } = &elem.payload
                {
                    let display_text = doc.format_text_for_page(text, item_idx);
                    Self::render_curved_text_frame(
                        elem,
                        &display_text,
                        style,
                        path_settings,
                        g,
                        scale,
                        elem.opacity.clamp(0.0_f32, 1.0_f32),
                    );
                    if rotation_saved {
                        GdipRestoreGraphics(g, elem_state);
                    }
                    continue;
                }
                let own_elements = story_scope.frame_elements(elem.id);
                if renders_with_rich_path(elem)
                    || own_elements
                        .map(|map| crate::text_story::page_has_text_wrap_obstacles(doc, map))
                        .unwrap_or(false)
                {
                    let rich_measurer = GdipRichTextMeasurer::default();
                    if let Some(story) = story_scope.layout_frame(item_idx, elem.id, &rich_measurer)
                    {
                        Self::render_rich_text_frame(
                            elem,
                            &story,
                            &rich_measurer,
                            g,
                            scale,
                            elem.opacity.clamp(0.0_f32, 1.0_f32),
                        );
                        if rotation_saved {
                            GdipRestoreGraphics(g, elem_state);
                        }
                        continue;
                    }
                }

                match &elem.payload {
                    ElementPayload::Shape {
                        kind,
                        fill,
                        stroke,
                        shadow,
                    } => {
                        let overlay = doc.shape_overlays.get(&elem.id).copied();
                        let fill_value = overlay
                            .map(|effect| effect.apply_fill(*fill))
                            .unwrap_or(*fill);
                        let fill = &fill_value;
                        let stroke_value = overlay
                            .map(|effect| effect.apply_stroke(*stroke))
                            .unwrap_or(*stroke);
                        let stroke = &stroke_value;
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        if let Some(path) = &elem.vector_path {
                            if path.nodes.len() >= 2 {
                                let points: Vec<(f32, f32)> = path
                                    .nodes
                                    .iter()
                                    .map(|node| {
                                        (
                                            ex + node.x.clamp(0.0_f32, 1.0_f32) * ew,
                                            ey + node.y.clamp(0.0_f32, 1.0_f32) * eh,
                                        )
                                    })
                                    .collect();
                                if shadow.enabled {
                                    if let Some(brush) = Self::create_solid_brush(Self::to_argb(
                                        with_op(shadow.color),
                                    )) {
                                        let shadow_points: Vec<(f32, f32)> = points
                                            .iter()
                                            .map(|(x, y)| {
                                                (
                                                    x + shadow.offset_x * scale,
                                                    y + shadow.offset_y * scale,
                                                )
                                            })
                                            .collect();
                                        Self::gdip_render_poly(
                                            g,
                                            Some(brush),
                                            None,
                                            &shadow_points,
                                            path.closed,
                                        );
                                        GdipDeleteBrush(brush);
                                    }
                                }
                                let brush = if path.closed {
                                    match fill {
                                        FillStyle::Solid(color) => {
                                            Self::create_solid_brush(Self::to_argb(with_op(*color)))
                                        }
                                        FillStyle::LinearGradient { start_color, .. } => {
                                            Self::create_solid_brush(Self::to_argb(with_op(
                                                *start_color,
                                            )))
                                        }
                                        FillStyle::None => None,
                                    }
                                } else {
                                    None
                                };
                                let pen = if stroke.width > 0.0_f32 {
                                    Self::create_pen(
                                        Self::to_argb(with_op(stroke.color)),
                                        (stroke.width * scale).max(1.0_f32),
                                    )
                                } else {
                                    None
                                };
                                Self::gdip_render_poly(g, brush, pen, &points, path.closed);
                                if let Some(brush) = brush {
                                    GdipDeleteBrush(brush);
                                }
                                if let Some(pen) = pen {
                                    GdipDeletePen(pen);
                                }
                                if rotation_saved {
                                    GdipRestoreGraphics(g, elem_state);
                                }
                                continue;
                            }
                        }
                        if shadow.enabled {
                            if let Some(sb) =
                                Self::create_solid_brush(Self::to_argb(with_op(shadow.color)))
                            {
                                let sx = ex + shadow.offset_x * scale;
                                let sy = ey + shadow.offset_y * scale;
                                match kind {
                                    ShapeKind::Rectangle { corner_radius }
                                    | ShapeKind::RoundedRect { corner_radius } => {
                                        let sr = (corner_radius * scale)
                                            .min(ew * 0.5_f32)
                                            .min(eh * 0.5_f32);
                                        if sr > 1.0_f32 {
                                            if let Some(spath) = Self::create_path() {
                                                let d = sr * 2.0_f32;
                                                GdipAddPathArc(
                                                    spath, sx, sy, d, d, 180.0_f32, 90.0_f32,
                                                );
                                                GdipAddPathArc(
                                                    spath,
                                                    sx + ew - d,
                                                    sy,
                                                    d,
                                                    d,
                                                    270.0_f32,
                                                    90.0_f32,
                                                );
                                                GdipAddPathArc(
                                                    spath,
                                                    sx + ew - d,
                                                    sy + eh - d,
                                                    d,
                                                    d,
                                                    0.0_f32,
                                                    90.0_f32,
                                                );
                                                GdipAddPathArc(
                                                    spath,
                                                    sx,
                                                    sy + eh - d,
                                                    d,
                                                    d,
                                                    90.0_f32,
                                                    90.0_f32,
                                                );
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
                                        let pts = [
                                            (sx + ew * 0.5_f32, sy),
                                            (sx + ew, sy + eh),
                                            (sx, sy + eh),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::RightTriangle => {
                                        let pts = [(sx, sy), (sx + ew, sy + eh), (sx, sy + eh)];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Diamond => {
                                        let pts = [
                                            (sx + ew * 0.5_f32, sy),
                                            (sx + ew, sy + eh * 0.5_f32),
                                            (sx + ew * 0.5_f32, sy + eh),
                                            (sx, sy + eh * 0.5_f32),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Octagon => {
                                        let k = 0.29289_f32;
                                        let pts = [
                                            (sx + ew * k, sy),
                                            (sx + ew * (1.0 - k), sy),
                                            (sx + ew, sy + eh * k),
                                            (sx + ew, sy + eh * (1.0 - k)),
                                            (sx + ew * (1.0 - k), sy + eh),
                                            (sx + ew * k, sy + eh),
                                            (sx, sy + eh * (1.0 - k)),
                                            (sx, sy + eh * k),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Hexagon => {
                                        let (cx, cy, rx, ry) = (
                                            sx + ew * 0.5_f32,
                                            sy + eh * 0.5_f32,
                                            ew * 0.5_f32,
                                            eh * 0.5_f32,
                                        );
                                        let pts: Vec<(f32, f32)> = (0..6)
                                            .map(|i| {
                                                let a = std::f32::consts::PI / 3.0_f32 * i as f32;
                                                (cx + a.cos() * rx, cy + a.sin() * ry)
                                            })
                                            .collect();
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Star4 | ShapeKind::Star5 | ShapeKind::Star6 => {
                                        let points = match kind {
                                            ShapeKind::Star4 => 4,
                                            ShapeKind::Star5 => 5,
                                            _ => 6,
                                        };
                                        let inner = match points {
                                            4 => 0.38_f32,
                                            5 => 0.381966_f32,
                                            _ => 0.55_f32,
                                        };
                                        let (cx, cy, rx, ry) = (
                                            sx + ew * 0.5_f32,
                                            sy + eh * 0.5_f32,
                                            ew * 0.5_f32,
                                            eh * 0.5_f32,
                                        );
                                        let total = points * 2;
                                        let pts: Vec<(f32, f32)> = (0..total)
                                            .map(|i| {
                                                let a = (i as f32)
                                                    * (std::f32::consts::TAU / total as f32)
                                                    - std::f32::consts::FRAC_PI_2;
                                                let m = if i % 2 == 0 { 1.0_f32 } else { inner };
                                                (cx + a.cos() * rx * m, cy + a.sin() * ry * m)
                                            })
                                            .collect();
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Callout => {
                                        let by = sy + eh * 0.78_f32;
                                        let cr = (8.0_f32 * scale).min(eh * 0.15_f32);
                                        let pts = [
                                            (sx + cr, sy),
                                            (sx + ew - cr, sy),
                                            (sx + ew, sy + cr),
                                            (sx + ew, by - cr),
                                            (sx + ew - cr, by),
                                            (sx + ew * 0.45_f32, by),
                                            (sx + ew * 0.18_f32, sy + eh),
                                            (sx + ew * 0.28_f32, by),
                                            (sx + cr, by),
                                            (sx, by - cr),
                                            (sx, sy + cr),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Cross => {
                                        let (w3, h3) = (ew / 3.0_f32, eh / 3.0_f32);
                                        let pts = [
                                            (sx + w3, sy),
                                            (sx + 2.0 * w3, sy),
                                            (sx + 2.0 * w3, sy + h3),
                                            (sx + ew, sy + h3),
                                            (sx + ew, sy + 2.0 * h3),
                                            (sx + 2.0 * w3, sy + 2.0 * h3),
                                            (sx + 2.0 * w3, sy + eh),
                                            (sx + w3, sy + eh),
                                            (sx + w3, sy + 2.0 * h3),
                                            (sx, sy + 2.0 * h3),
                                            (sx, sy + h3),
                                            (sx + w3, sy + h3),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Heart => {
                                        let pts: Vec<(f32, f32)> = (0..36)
                                            .map(|i| {
                                                let t =
                                                    (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                                let rx = 16.0_f32 * t.sin().powi(3);
                                                let ry = -(13.0_f32 * t.cos()
                                                    - 5.0_f32 * (2.0_f32 * t).cos()
                                                    - 2.0_f32 * (3.0_f32 * t).cos()
                                                    - (4.0_f32 * t).cos());
                                                (
                                                    sx + ((rx + 16.0_f32) / 32.0_f32) * ew,
                                                    sy + ((ry + 17.0_f32) / 29.0_f32) * eh,
                                                )
                                            })
                                            .collect();
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Trapezoid => {
                                        let pts = [
                                            (sx + ew * 0.2_f32, sy),
                                            (sx + ew * 0.8_f32, sy),
                                            (sx + ew, sy + eh),
                                            (sx, sy + eh),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Parallelogram => {
                                        let pts = [
                                            (sx + ew * 0.25_f32, sy),
                                            (sx + ew, sy),
                                            (sx + ew * 0.75_f32, sy + eh),
                                            (sx, sy + eh),
                                        ];
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::RibbonBanner => {
                                        let pts = [
                                            (sx, sy),
                                            (sx + ew, sy),
                                            (sx + ew * 0.92_f32, sy + eh * 0.5_f32),
                                            (sx + ew, sy + eh),
                                            (sx, sy + eh),
                                            (sx + ew * 0.08_f32, sy + eh * 0.5_f32),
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
                                            (
                                                (0.18, 0.82),
                                                (0.35, 0.88),
                                                (0.65, 0.88),
                                                (0.82, 0.82),
                                            ),
                                            (
                                                (0.82, 0.82),
                                                (1.00, 0.82),
                                                (1.00, 0.52),
                                                (0.86, 0.44),
                                            ),
                                            (
                                                (0.86, 0.44),
                                                (0.92, 0.22),
                                                (0.70, 0.16),
                                                (0.60, 0.24),
                                            ),
                                            (
                                                (0.60, 0.24),
                                                (0.58, 0.04),
                                                (0.32, 0.04),
                                                (0.30, 0.25),
                                            ),
                                            (
                                                (0.30, 0.25),
                                                (0.18, 0.16),
                                                (0.06, 0.32),
                                                (0.12, 0.48),
                                            ),
                                            (
                                                (0.12, 0.48),
                                                (-0.02, 0.54),
                                                (-0.02, 0.78),
                                                (0.18, 0.82),
                                            ),
                                        ];
                                        let mut pts = Vec::with_capacity(36);
                                        for &(p0, p1, p2, p3) in beziers {
                                            for s in 0..6 {
                                                let t = s as f32 / 6.0_f32;
                                                let omt = 1.0_f32 - t;
                                                let bx = omt * omt * omt * p0.0
                                                    + 3.0 * omt * omt * t * p1.0
                                                    + 3.0 * omt * t * t * p2.0
                                                    + t * t * t * p3.0;
                                                let by = omt * omt * omt * p0.1
                                                    + 3.0 * omt * omt * t * p1.1
                                                    + 3.0 * omt * t * t * p2.1
                                                    + t * t * t * p3.1;
                                                pts.push((sx + bx * ew, sy + by * eh));
                                            }
                                        }
                                        Self::gdip_render_poly(g, Some(sb), None, &pts, true);
                                    }
                                    ShapeKind::Line
                                    | ShapeKind::Arrow
                                    | ShapeKind::ArrowLeft
                                    | ShapeKind::DoubleArrow
                                    | ShapeKind::DimensionLine
                                    | ShapeKind::OrthogonalConnector => {
                                        if let Some(spen) = Self::create_pen(
                                            Self::to_argb(with_op(shadow.color)),
                                            (stroke.width * scale).max(1.0_f32),
                                        ) {
                                            if matches!(kind, ShapeKind::OrthogonalConnector) {
                                                if let Some(route) =
                                                    crate::connectors::smart_connector_route(
                                                        doc, elem,
                                                    )
                                                {
                                                    let pts: Vec<(f32, f32)> = route
                                                        .into_iter()
                                                        .map(|point| {
                                                            (
                                                                point.x * scale
                                                                    + shadow.offset_x * scale,
                                                                point.y * scale
                                                                    + shadow.offset_y * scale,
                                                            )
                                                        })
                                                        .collect();
                                                    Self::gdip_render_poly(
                                                        g,
                                                        None,
                                                        Some(spen),
                                                        &pts,
                                                        false,
                                                    );
                                                } else {
                                                    let mid_x = sx + ew * 0.5_f32;
                                                    Self::gdip_render_poly(
                                                        g,
                                                        None,
                                                        Some(spen),
                                                        &[
                                                            (sx, sy),
                                                            (mid_x, sy),
                                                            (mid_x, sy + eh),
                                                            (sx + ew, sy + eh),
                                                        ],
                                                        false,
                                                    );
                                                }
                                            } else if matches!(kind, ShapeKind::DimensionLine) {
                                                let mid_y = sy + eh * 0.5_f32;
                                                Self::gdip_render_poly(
                                                    g,
                                                    None,
                                                    Some(spen),
                                                    &[(sx, mid_y), (sx + ew, mid_y)],
                                                    false,
                                                );
                                            } else {
                                                Self::gdip_render_poly(
                                                    g,
                                                    None,
                                                    Some(spen),
                                                    &[(sx, sy), (sx + ew, sy + eh)],
                                                    false,
                                                );
                                            }
                                            GdipDeletePen(spen);
                                        }
                                    }
                                }
                                GdipDeleteBrush(sb);
                            }
                        }
                        let has_fill = match fill {
                            FillStyle::Solid(fc) => {
                                Self::create_solid_brush(Self::to_argb(with_op(*fc)))
                            }
                            FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } => {
                                let mut brush = std::ptr::null_mut();
                                let r_f = GDIRectF {
                                    x: ex,
                                    y: ey,
                                    width: ew,
                                    height: eh,
                                };
                                if GdipCreateLineBrushFromRectWithAngle(
                                    &r_f,
                                    Self::to_argb(with_op(*start_color)),
                                    Self::to_argb(with_op(*end_color)),
                                    *angle_deg,
                                    1,
                                    0,
                                    &mut brush,
                                ) == 0
                                    && !brush.is_null()
                                {
                                    Some(brush)
                                } else {
                                    Self::create_solid_brush(Self::to_argb(with_op(*start_color)))
                                }
                            }
                            _ => None,
                        };
                        let stroke_argb = Self::to_argb(with_op(stroke.color));
                        let pen = if stroke.width > 0.0_f32 {
                            if let Some(p) =
                                Self::create_pen(stroke_argb, (stroke.width * scale).max(1.0_f32))
                            {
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
                            ShapeKind::Rectangle { corner_radius }
                            | ShapeKind::RoundedRect { corner_radius } => {
                                let r = (corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r <= 1.0_f32 {
                                    if let Some(b) = has_fill {
                                        GdipFillRectangle(g, b, ex, ey, ew, eh);
                                    }
                                    if let Some(p) = pen {
                                        GdipDrawRectangle(g, p, ex, ey, ew, eh);
                                    }
                                } else {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, ex, ey, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(
                                            path,
                                            ex + ew - d,
                                            ey,
                                            d,
                                            d,
                                            270.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            ex + ew - d,
                                            ey + eh - d,
                                            d,
                                            d,
                                            0.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            ex,
                                            ey + eh - d,
                                            d,
                                            d,
                                            90.0_f32,
                                            90.0_f32,
                                        );
                                        GdipClosePathFigure(path);
                                        if let Some(b) = has_fill {
                                            GdipFillPath(g, b, path);
                                        }
                                        if let Some(p) = pen {
                                            GdipDrawPath(g, p, path);
                                        }
                                        GdipDeletePath(path);
                                    }
                                }
                            }
                            ShapeKind::Circle | ShapeKind::Ellipse => {
                                if let Some(b) = has_fill {
                                    GdipFillEllipse(g, b, ex, ey, ew, eh);
                                }
                                if let Some(p) = pen {
                                    GdipDrawEllipse(g, p, ex, ey, ew, eh);
                                }
                            }
                            ShapeKind::Triangle => {
                                let pts =
                                    [(ex + ew * 0.5_f32, ey), (ex + ew, ey + eh), (ex, ey + eh)];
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
                                    let angle = (i as f32) * (std::f32::consts::TAU / 10.0_f32)
                                        - std::f32::consts::FRAC_PI_2;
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
                                let points = if matches!(kind, ShapeKind::Star4) {
                                    4
                                } else {
                                    6
                                };
                                let cx = ex + ew * 0.5_f32;
                                let cy = ey + eh * 0.5_f32;
                                let rx_out = ew * 0.5_f32;
                                let ry_out = eh * 0.5_f32;
                                let inner_ratio = if points == 4 { 0.38_f32 } else { 0.55_f32 };
                                let total = points * 2;
                                let mut pts = Vec::with_capacity(total);
                                for i in 0..total {
                                    let angle = (i as f32) * (std::f32::consts::TAU / total as f32)
                                        - std::f32::consts::FRAC_PI_2;
                                    let m = if i % 2 == 0 { 1.0_f32 } else { inner_ratio };
                                    pts.push((
                                        cx + angle.cos() * rx_out * m,
                                        cy + angle.sin() * ry_out * m,
                                    ));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Cross => {
                                let w3 = ew / 3.0_f32;
                                let h3 = eh / 3.0_f32;
                                let pts = [
                                    (ex + w3, ey),
                                    (ex + 2.0 * w3, ey),
                                    (ex + 2.0 * w3, ey + h3),
                                    (ex + ew, ey + h3),
                                    (ex + ew, ey + 2.0 * h3),
                                    (ex + 2.0 * w3, ey + 2.0 * h3),
                                    (ex + 2.0 * w3, ey + eh),
                                    (ex + w3, ey + eh),
                                    (ex + w3, ey + 2.0 * h3),
                                    (ex, ey + 2.0 * h3),
                                    (ex, ey + h3),
                                    (ex + w3, ey + h3),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Heart => {
                                let mut pts = Vec::with_capacity(36);
                                for i in 0..36 {
                                    let t = (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                    let raw_x = 16.0_f32 * t.sin().powi(3);
                                    let raw_y = -(13.0_f32 * t.cos()
                                        - 5.0_f32 * (2.0_f32 * t).cos()
                                        - 2.0_f32 * (3.0_f32 * t).cos()
                                        - (4.0_f32 * t).cos());
                                    pts.push((
                                        ex + ((raw_x + 16.0_f32) / 32.0_f32) * ew,
                                        ey + ((raw_y + 17.0_f32) / 29.0_f32) * eh,
                                    ));
                                }
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Trapezoid => {
                                let pts = [
                                    (ex + ew * 0.2_f32, ey),
                                    (ex + ew * 0.8_f32, ey),
                                    (ex + ew, ey + eh),
                                    (ex, ey + eh),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::Parallelogram => {
                                let pts = [
                                    (ex + ew * 0.25_f32, ey),
                                    (ex + ew, ey),
                                    (ex + ew * 0.75_f32, ey + eh),
                                    (ex, ey + eh),
                                ];
                                Self::gdip_render_poly(g, has_fill, pen, &pts, true);
                            }
                            ShapeKind::RibbonBanner => {
                                let pts = [
                                    (ex, ey),
                                    (ex + ew, ey),
                                    (ex + ew * 0.92_f32, ey + eh * 0.5_f32),
                                    (ex + ew, ey + eh),
                                    (ex, ey + eh),
                                    (ex + ew * 0.08_f32, ey + eh * 0.5_f32),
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
                                        let bx = omt * omt * omt * p0.0
                                            + 3.0 * omt * omt * t * p1.0
                                            + 3.0 * omt * t * t * p2.0
                                            + t * t * t * p3.0;
                                        let by = omt * omt * omt * p0.1
                                            + 3.0 * omt * omt * t * p1.1
                                            + 3.0 * omt * t * t * p2.1
                                            + t * t * t * p3.1;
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
                                Self::gdip_render_poly(
                                    g,
                                    None,
                                    pen,
                                    &[(ex, mid_y), (ex + ew, mid_y)],
                                    false,
                                );
                                Self::gdip_render_poly(
                                    g,
                                    None,
                                    pen,
                                    &[(ex, mid_y - tick), (ex, mid_y + tick)],
                                    false,
                                );
                                Self::gdip_render_poly(
                                    g,
                                    None,
                                    pen,
                                    &[(ex + ew, mid_y - tick), (ex + ew, mid_y + tick)],
                                    false,
                                );
                                let readout = doc.unit_system.format(elem.width);
                                let wide: Vec<u16> = readout.encode_utf16().collect();
                                if let Some(fam) = Self::create_font_family("Consolas") {
                                    if let Some(fmt) = Self::create_string_format(0x00004000, 0) {
                                        GdipSetStringFormatAlign(fmt, 1);
                                        let rect = GDIRectF {
                                            x: ex,
                                            y: mid_y - 14.0_f32 * scale,
                                            width: ew,
                                            height: 14.0_f32 * scale,
                                        };
                                        if let (Some(path), Some(brush)) = (
                                            Self::create_path(),
                                            Self::create_solid_brush(stroke_argb),
                                        ) {
                                            GdipAddPathString(
                                                path,
                                                wide.as_ptr(),
                                                wide.len() as i32,
                                                fam,
                                                0,
                                                10.0_f32 * scale,
                                                &rect,
                                                fmt,
                                            );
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
                                if let Some(route) =
                                    crate::connectors::smart_connector_route(doc, elem)
                                {
                                    let pts: Vec<(f32, f32)> = route
                                        .into_iter()
                                        .map(|point| (point.x * scale, point.y * scale))
                                        .collect();
                                    Self::gdip_render_poly(g, None, pen, &pts, false);
                                } else {
                                    let mid_x = ex + ew * 0.5_f32;
                                    let pts = [
                                        (ex, ey),
                                        (mid_x, ey),
                                        (mid_x, ey + eh),
                                        (ex + ew, ey + eh),
                                    ];
                                    Self::gdip_render_poly(g, None, pen, &pts, false);
                                }
                            }
                        }

                        if let Some(b) = has_fill {
                            GdipDeleteBrush(b);
                        }
                        if let Some(p) = pen {
                            GdipDeletePen(p);
                        }
                    }
                    ElementPayload::TextFrame {
                        text,
                        style,
                        columns,
                        column_gutter_pt,
                        vertical_align,
                        padding_pt,
                        ..
                    } => {
                        let display_text = doc.format_text_for_page(text, item_idx);
                        if !display_text.trim().is_empty() {
                            let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                            let fam_name = if style.font_family.is_empty() {
                                "Segoe UI"
                            } else {
                                &style.font_family
                            };
                            let family =
                                Self::create_font_family(fam_name).unwrap_or(std::ptr::null_mut());
                            let mut gdi_style = 0;
                            if style.bold {
                                gdi_style |= 1;
                            }
                            if style.italic {
                                gdi_style |= 2;
                            }
                            if style.underline {
                                gdi_style |= 4;
                            }
                            if style.strikethrough {
                                gdi_style |= 8;
                            }

                            // NoWrap | NoClip: the shared layout core does all wrapping
                            // and line positioning; GDI+ draws one pre-wrapped run.
                            let fmt = if let Some(fmt) = Self::create_string_format(0x00005000, 0) {
                                GdipSetStringFormatAlign(fmt, 0);
                                GdipSetStringFormatLineAlign(fmt, 0);
                                fmt
                            } else {
                                std::ptr::null_mut()
                            };

                            // Same resolved family/style as drawing; bold/italic only
                            // affect advances (underline/strike are effects).
                            let gdip_measurer = if family.is_null() {
                                None
                            } else {
                                GdipTextMeasurer::new(family, gdi_style & 3)
                            };
                            let approx_measurer = ApproxTextMeasurer::default();
                            let measurer: &dyn TextMeasurer = match gdip_measurer.as_ref() {
                                Some(m) => m,
                                None => &approx_measurer,
                            };

                            let layout_input = text_frame_layout_input(
                                &display_text,
                                elem,
                                style,
                                *columns,
                                *column_gutter_pt,
                                *padding_pt,
                            );
                            let (layout, meta) = layout_text_with_meta(&layout_input, measurer);
                            let pad = layout_input.padding();
                            let col_count = layout_input.resolved_columns();
                            let col_w = layout_input.column_width();
                            let content_h = layout_input.content_height();

                            if !family.is_null()
                                && !fmt.is_null()
                                && col_w > 0.0_f32
                                && content_h > 0.0_f32
                            {
                                let col_heights =
                                    text_column_heights(&layout.lines, col_count, pad[0]);
                                let justify_flags = if style.align == HorizontalAlign::Justified {
                                    justified_line_flags(&layout.lines, &meta, col_count, col_w)
                                } else {
                                    Vec::new()
                                };
                                let font_size_px = layout.font_size * scale;

                                for (c, &used_height) in col_heights.iter().enumerate() {
                                    let has_lines = layout
                                        .lines
                                        .iter()
                                        .any(|line| line.column == c && !line.text.is_empty());
                                    if !has_lines {
                                        continue;
                                    }
                                    let v_shift = text_vertical_shift(
                                        *vertical_align,
                                        content_h,
                                        used_height,
                                    );
                                    // Clip to this column's content rect so overset lines
                                    // cannot spill outside the text frame (or into a neighbor).
                                    let clip_x = ex + layout_input.column_x(c) * scale;
                                    let clip_y = ey + pad[0] * scale;
                                    let clip_w = col_w * scale;
                                    let clip_h = content_h * scale;
                                    let mut clip_state = 0u32;
                                    if GdipSaveGraphics(g, &mut clip_state) != 0 {
                                        continue;
                                    }
                                    if GdipSetClipRect(g, clip_x, clip_y, clip_w, clip_h, 1) != 0 {
                                        GdipRestoreGraphics(g, clip_state);
                                        continue;
                                    }

                                    for (line_idx, line) in layout.lines.iter().enumerate() {
                                        if line.column != c || line.text.is_empty() {
                                            continue;
                                        }
                                        let align_off =
                                            text_align_offset(style.align, col_w, line.width);
                                        let line_x = ex + (line.x + align_off) * scale;
                                        let line_top = ey + (line.y + v_shift) * scale;
                                        let justified =
                                            justify_flags.get(line_idx).copied().unwrap_or(false);
                                        if justified {
                                            if let Some(placements) =
                                                justify_line_words(&line.text, col_w, |t| {
                                                    measurer.measure_width(t, layout.font_size)
                                                })
                                            {
                                                for (word, offset) in &placements {
                                                    Self::draw_text_run(
                                                        g,
                                                        family,
                                                        fmt,
                                                        gdi_style,
                                                        font_size_px,
                                                        word,
                                                        line_x + offset * scale,
                                                        line_top,
                                                        style,
                                                        scale,
                                                        op,
                                                    );
                                                }
                                                continue;
                                            }
                                        }
                                        Self::draw_text_run(
                                            g,
                                            family,
                                            fmt,
                                            gdi_style,
                                            font_size_px,
                                            &line.text,
                                            line_x,
                                            line_top,
                                            style,
                                            scale,
                                            op,
                                        );
                                    }
                                    GdipRestoreGraphics(g, clip_state);
                                }
                            }

                            // The measurer holds GDI+ font objects created from `family`;
                            // release it before deleting the borrowed family handle.
                            drop(gdip_measurer);
                            if !fmt.is_null() {
                                GdipDeleteStringFormat(fmt);
                            }
                            if !family.is_null() {
                                GdipDeleteFontFamily(family);
                            }
                        }
                    }
                    ElementPayload::PictureFrame {
                        image_path,
                        fill,
                        stroke,
                        corner_radius,
                        shadow,
                        crop,
                        color_mode,
                        adjustments,
                        flip_h,
                        flip_v,
                        ..
                    } => {
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        if shadow.enabled {
                            if let Some(s_brush) =
                                Self::create_solid_brush(Self::to_argb(with_op(shadow.color)))
                            {
                                let sx = ex + shadow.offset_x * scale;
                                let sy = ey + shadow.offset_y * scale;
                                let r =
                                    (*corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r > 1.0_f32 {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, sx, sy, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(
                                            path,
                                            sx + ew - d,
                                            sy,
                                            d,
                                            d,
                                            270.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            sx + ew - d,
                                            sy + eh - d,
                                            d,
                                            d,
                                            0.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            sx,
                                            sy + eh - d,
                                            d,
                                            d,
                                            90.0_f32,
                                            90.0_f32,
                                        );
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
                                GdipAddPathArc(
                                    clip_path,
                                    ex + ew - d,
                                    ey,
                                    d,
                                    d,
                                    270.0_f32,
                                    90.0_f32,
                                );
                                GdipAddPathArc(
                                    clip_path,
                                    ex + ew - d,
                                    ey + eh - d,
                                    d,
                                    d,
                                    0.0_f32,
                                    90.0_f32,
                                );
                                GdipAddPathArc(
                                    clip_path,
                                    ex,
                                    ey + eh - d,
                                    d,
                                    d,
                                    90.0_f32,
                                    90.0_f32,
                                );
                                GdipClosePathFigure(clip_path);
                                GdipSetClipPath(g, clip_path, 1); // CombineModeIntersect preserves parent tile clip
                            }
                        }
                        if let FillStyle::Solid(fc) = fill {
                            if let Some(brush) =
                                Self::create_solid_brush(Self::to_argb(with_op(*fc)))
                            {
                                GdipFillRectangle(g, brush, ex, ey, ew, eh);
                                GdipDeleteBrush(brush);
                            }
                        }
                        if let Some(ref path) = image_path {
                            // Cache the source pixels once per (path, colour mode). This
                            // avoids cloning/converting a large image for every N-up tile.
                            let cache_key = image_cache_key(path, *color_mode, adjustments);
                            if !img_cache.contains_key(&cache_key) {
                                if let Some((w, h, mut pixels)) = load_image_bytes(path) {
                                    if w > 0
                                        && h > 0
                                        && pixels.len() >= w.saturating_mul(h).saturating_mul(4)
                                    {
                                        crate::image_edit::apply_image_adjustments_to_pixels(
                                            &mut pixels,
                                            w,
                                            h,
                                            adjustments,
                                        );
                                        apply_color_mode_to_pixels(&mut pixels, *color_mode);
                                        img_cache.insert(cache_key.clone(), (w, h, pixels));
                                    }
                                }
                            }
                            if let Some((orig_w, orig_h, pixels)) = img_cache.get(&cache_key) {
                                let (orig_w, orig_h) = (*orig_w, *orig_h);
                                let left_px =
                                    (crop.left.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
                                let right_px =
                                    (crop.right.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
                                let top_px =
                                    (crop.top.clamp(0.0, 0.9) * orig_h as f32).round() as usize;
                                let bottom_px =
                                    (crop.bottom.clamp(0.0, 0.9) * orig_h as f32).round() as usize;

                                let x0 = left_px.min(orig_w.saturating_sub(1));
                                let x1 = orig_w.saturating_sub(right_px).max(x0 + 1).min(orig_w);
                                let y0 = top_px.min(orig_h.saturating_sub(1));
                                let y1 = orig_h.saturating_sub(bottom_px).max(y0 + 1).min(orig_h);

                                let cw = x1 - x0;
                                let ch = y1 - y0;
                                let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                                let mut bgra =
                                    Vec::with_capacity(cw.saturating_mul(ch).saturating_mul(4));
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
                                if cw > 0
                                    && ch > 0
                                    && GdipCreateBitmapFromScan0(
                                        cw as i32,
                                        ch as i32,
                                        (cw * 4) as i32,
                                        0x26200A,
                                        bgra.as_mut_ptr(),
                                        &mut img,
                                    ) == 0
                                    && !img.is_null()
                                {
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
                            if let Some(p) = Self::create_pen(
                                Self::to_argb(with_op(stroke.color)),
                                (stroke.width * scale).max(1.0_f32),
                            ) {
                                Self::apply_gdip_dash(p, stroke);
                                let r =
                                    (*corner_radius * scale).min(ew * 0.5_f32).min(eh * 0.5_f32);
                                if r > 1.0_f32 {
                                    if let Some(path) = Self::create_path() {
                                        let d = r * 2.0_f32;
                                        GdipAddPathArc(path, ex, ey, d, d, 180.0_f32, 90.0_f32);
                                        GdipAddPathArc(
                                            path,
                                            ex + ew - d,
                                            ey,
                                            d,
                                            d,
                                            270.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            ex + ew - d,
                                            ey + eh - d,
                                            d,
                                            d,
                                            0.0_f32,
                                            90.0_f32,
                                        );
                                        GdipAddPathArc(
                                            path,
                                            ex,
                                            ey + eh - d,
                                            d,
                                            d,
                                            90.0_f32,
                                            90.0_f32,
                                        );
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
                    ElementPayload::Table {
                        rows,
                        cols,
                        cells,
                        col_widths,
                        row_heights,
                        cell_padding_pt,
                        border_color,
                        border_width,
                        header_fill,
                        alt_row_fill,
                        merged_cells,
                        cell_formats,
                        ..
                    } => {
                        let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
                        let with_op = |c: [u8; 4]| -> [u8; 4] {
                            [c[0], c[1], c[2], ((c[3] as f32) * op).round() as u8]
                        };
                        let eff_cols = (*cols).clamp(1, 512);
                        let eff_rows = (*rows).clamp(1, 512);
                        let eff_cw: Vec<f32> = if col_widths.len() == eff_cols {
                            col_widths.clone()
                        } else {
                            vec![elem.width / eff_cols as f32; eff_cols]
                        };
                        let eff_rh: Vec<f32> = if row_heights.len() == eff_rows {
                            row_heights.clone()
                        } else {
                            vec![elem.height / eff_rows as f32; eff_rows]
                        };
                        let sw = ew / eff_cw.iter().sum::<f32>().max(1.0_f32);
                        let sh = eh / eff_rh.iter().sum::<f32>().max(1.0_f32);
                        let scaled_cw: Vec<f32> = eff_cw.iter().map(|w| w * sw).collect();
                        let scaled_rh: Vec<f32> = eff_rh.iter().map(|h| h * sh).collect();
                        let mut col_x: Vec<f32> = Vec::with_capacity(eff_cols + 1);
                        let mut cx_acc = ex;
                        col_x.push(cx_acc);
                        for w in &scaled_cw {
                            cx_acc += *w;
                            col_x.push(cx_acc);
                        }
                        let mut row_y: Vec<f32> = Vec::with_capacity(eff_rows + 1);
                        let mut cy_acc = ey;
                        row_y.push(cy_acc);
                        for h in &scaled_rh {
                            cy_acc += *h;
                            row_y.push(cy_acc);
                        }

                        let pen = if *border_width > 0.0_f32 {
                            Self::create_pen(
                                Self::to_argb(with_op(*border_color)),
                                (*border_width * scale).max(1.0_f32),
                            )
                        } else {
                            None
                        };
                        let family = Self::create_font_family("Segoe UI");
                        let fmt = Self::create_string_format(0, 0);
                        if let Some(fmt) = fmt {
                            GdipSetStringFormatLineAlign(fmt, 1);
                        }

                        for cell in visible_cells(eff_rows, eff_cols, merged_cells) {
                            let r = cell.row;
                            let c = cell.col;
                            let r_end = (r + cell.row_span).min(eff_rows);
                            let c_end = (c + cell.col_span).min(eff_cols);
                            if r >= r_end || c >= c_end {
                                continue;
                            }
                            let cx = col_x[c];
                            let cw = (col_x[c_end] - cx).max(1.0_f32);
                            let cy = row_y[r];
                            let rh = (row_y[r_end] - cy).max(1.0_f32);
                            let format = format_at(cell_formats, r, c);
                            let default_fill = if r == 0 {
                                *header_fill
                            } else if r % 2 == 1 {
                                *alt_row_fill
                            } else {
                                None
                            };
                            if let Some(fc) = format.fill.or(default_fill) {
                                if let Some(b) =
                                    Self::create_solid_brush(Self::to_argb(with_op(fc)))
                                {
                                    GdipFillRectangle(g, b, cx, cy, cw, rh);
                                    GdipDeleteBrush(b);
                                }
                            }
                            if let Some(pen) = pen {
                                GdipDrawRectangle(g, pen, cx, cy, cw, rh);
                            }
                            if let Some(raw_txt) = cells.get(r).and_then(|row| row.get(c)) {
                                let txt = doc.format_text_for_page(raw_txt, item_idx);
                                if !txt.trim().is_empty() {
                                    if let (Some(family), Some(fmt)) = (family, fmt) {
                                        let pad = cell_padding_pt * scale;
                                        let wide: Vec<u16> = txt.encode_utf16().collect();
                                        let rect = GDIRectF {
                                            x: cx + pad,
                                            y: cy + pad * 0.5_f32,
                                            width: (cw - pad * 2.0_f32).max(4.0_f32),
                                            height: (rh - pad).max(4.0_f32),
                                        };
                                        let tc = format.color.unwrap_or([30, 35, 45, 255]);
                                        if let Some(text_brush) =
                                            Self::create_solid_brush(Self::to_argb(with_op(tc)))
                                        {
                                            GdipSetStringFormatAlign(
                                                fmt,
                                                match format.align.unwrap_or(TableCellAlign::Left) {
                                                    TableCellAlign::Left => 0,
                                                    TableCellAlign::Center => 1,
                                                    TableCellAlign::Right => 2,
                                                },
                                            );
                                            let style_bits =
                                                (if r == 0 || format.bold { 1 } else { 0 })
                                                    | (if format.italic { 2 } else { 0 })
                                                    | (if format.underline { 4 } else { 0 });
                                            if let Some(path) = Self::create_path() {
                                                GdipAddPathString(
                                                    path,
                                                    wide.as_ptr(),
                                                    wide.len() as i32,
                                                    family,
                                                    style_bits,
                                                    10.0_f32 * scale,
                                                    &rect,
                                                    fmt,
                                                );
                                                GdipFillPath(g, text_brush, path);
                                                GdipDeletePath(path);
                                            }
                                            GdipDeleteBrush(text_brush);
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(fmt) = fmt {
                            GdipDeleteStringFormat(fmt);
                        }
                        if let Some(family) = family {
                            GdipDeleteFontFamily(family);
                        }
                        if let Some(pen) = pen {
                            GdipDeletePen(pen);
                        }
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
        if !page_dim.x.is_finite()
            || !page_dim.y.is_finite()
            || page_dim.x <= 0.0_f32
            || page_dim.y <= 0.0_f32
        {
            return None;
        }
        // The rasterizer is also used for 16–96 DPI thumbnails/previews; PDF
        // builders clamp their own output DPI to 150–600. Only reject clearly
        // invalid values here so previews keep their requested resolution.
        let dpi = if dpi.is_finite() && dpi > 0.0_f32 {
            dpi.clamp(16.0_f32, 600.0_f32)
        } else {
            300.0_f32
        };
        let bleed = bleed_for_crop_marks(doc, include_crop_marks);
        let scale = dpi / POINTS_PER_INCH;
        let w_f = ((page_dim.x + bleed * 2.0_f32) * scale).round();
        let h_f = ((page_dim.y + bleed * 2.0_f32) * scale).round();
        if !w_f.is_finite()
            || !h_f.is_finite()
            || w_f <= 0.0_f32
            || h_f <= 0.0_f32
            || w_f > i32::MAX as f32
            || h_f > i32::MAX as f32
        {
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
            if GdipCreateBitmapFromScan0(
                w_px as i32,
                h_px as i32,
                0,
                0x26200A,
                std::ptr::null_mut(),
                &mut gdi_bmp,
            ) != 0
                || gdi_bmp.is_null()
            {
                return None;
            }
            let mut g: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(gdi_bmp, &mut g) != 0 || g.is_null() {
                GdipDisposeImage(gdi_bmp);
                return None;
            }
            GdipSetSmoothingMode(g, 2);
            GdipSetTextRenderingHint(g, gdi_text_rendering_hint_for_dpi(dpi));
            GdipSetInterpolationMode(g, 7);
            GdipGraphicsClear(g, 0xFFFFFFFF);

            // The master page is always part of the printed page; the UI's
            // "show master" toggle is view-only.
            let mut elems = Vec::new();
            for el in doc.master_page.elements.values() {
                elems.push(el);
            }
            for el in page.elements.values() {
                elems.push(el);
            }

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
            let mut img_cache: HashMap<ImageCacheKey, (usize, usize, Vec<u8>)> = HashMap::new();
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
                        ((x0 - gap - tl, y0), (x0 - gap, y0)),
                        ((x0, y0 - gap - tl), (x0, y0 - gap)),
                        ((x1 + gap, y0), (x1 + gap + tl, y0)),
                        ((x1, y0 - gap - tl), (x1, y0 - gap)),
                        ((x0 - gap - tl, y1), (x0 - gap, y1)),
                        ((x0, y1 + gap), (x0, y1 + gap + tl)),
                        ((x1 + gap, y1), (x1 + gap + tl, y1)),
                        ((x1, y1 + gap), (x1, y1 + gap + tl)),
                    ];
                    for (a, b) in marks {
                        Self::gdip_render_poly(g, None, Some(pen), &[a, b], false);
                    }
                    GdipDeletePen(pen);
                }
            }

            let rect = GDIRect {
                x: 0,
                y: 0,
                width: w_px as i32,
                height: h_px as i32,
            };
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
        apply_duplex_compensation: bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if settings.layout_mode == PrintLayoutMode::MixedTiles {
            return Self::render_mixed_sheet_to_rgb(
                doc,
                settings,
                sheet_idx,
                dpi,
                apply_duplex_compensation,
            );
        }
        if !ensure_gdiplus_started() {
            return None;
        }
        let grid = settings.calculate_grid(doc);
        let sheet_dim = grid.sheet_dim;
        if !sheet_dim.x.is_finite()
            || !sheet_dim.y.is_finite()
            || sheet_dim.x <= 0.0_f32
            || sheet_dim.y <= 0.0_f32
        {
            return None;
        }
        // The rasterizer is also used for 16–96 DPI thumbnails/previews; PDF
        // builders clamp their own output DPI to 150–600. Only reject clearly
        // invalid values here so previews keep their requested resolution.
        let dpi = if dpi.is_finite() && dpi > 0.0_f32 {
            dpi.clamp(16.0_f32, 600.0_f32)
        } else {
            300.0_f32
        };
        let scale = dpi / POINTS_PER_INCH;
        let w_f = (sheet_dim.x * scale).round();
        let h_f = (sheet_dim.y * scale).round();
        if !w_f.is_finite()
            || !h_f.is_finite()
            || w_f <= 0.0_f32
            || h_f <= 0.0_f32
            || w_f > i32::MAX as f32
            || h_f > i32::MAX as f32
        {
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
            if GdipCreateBitmapFromScan0(
                w_px as i32,
                h_px as i32,
                0,
                0x26200A,
                std::ptr::null_mut(),
                &mut gdi_bmp,
            ) != 0
                || gdi_bmp.is_null()
            {
                return None;
            }
            let mut g: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(gdi_bmp, &mut g) != 0 || g.is_null() {
                GdipDisposeImage(gdi_bmp);
                return None;
            }
            GdipSetSmoothingMode(g, 2);
            GdipSetTextRenderingHint(g, gdi_text_rendering_hint_for_dpi(dpi));
            GdipSetInterpolationMode(g, 7);
            GdipGraphicsClear(g, 0xFFFFFFFF);
            if apply_duplex_compensation && settings.back_side_offset_enabled && sheet_idx % 2 == 1
            {
                // The mirror pass runs after GDI+ rendering, so reverse X here to keep
                // the operator-facing sign convention (positive = physical right).
                let dx = settings.back_side_offset_x_pt
                    * scale
                    * if settings.mirror_image {
                        -1.0_f32
                    } else {
                        1.0_f32
                    };
                let dy = settings.back_side_offset_y_pt * scale;
                if dx != 0.0_f32 || dy != 0.0_f32 {
                    GdipTranslateWorldTransform(g, dx, dy, 0);
                }
            }

            let cols = grid.cols.max(1);
            let rows = grid.rows.max(1);
            let tiles_per_sheet = grid.tiles_per_sheet.max(1);
            let bleed = grid.cutting_bleed_pt;
            let content_scale = if bleed > 0.0_f32 {
                (grid.print_page_dim.x / grid.page_dim.x)
                    .max(grid.print_page_dim.y / grid.page_dim.y)
            } else {
                1.0_f32
            };
            let content_off_x = (grid.page_dim.x - grid.page_dim.x * content_scale) * 0.5_f32;
            let content_off_y = (grid.page_dim.y - grid.page_dim.y * content_scale) * 0.5_f32;
            let start_slot = (settings.start_row.clamp(1, rows) - 1) * cols
                + (settings.start_col.clamp(1, cols) - 1);
            let is_booklet = settings.layout_mode == PrintLayoutMode::Booklet;
            let sides = if is_booklet {
                crate::imposition::booklet_sides(doc.pages.len())
            } else {
                Vec::new()
            };
            let mut img_cache: HashMap<ImageCacheKey, (usize, usize, Vec<u8>)> = HashMap::new();

            for row in 0..rows {
                for col in 0..cols {
                    let Some(plan) = nup_slot_plan(
                        doc,
                        settings,
                        &grid,
                        &sides,
                        sheet_idx,
                        row,
                        col,
                        cols,
                        tiles_per_sheet,
                        start_slot,
                    ) else {
                        continue;
                    };
                    let page = plan.page.and_then(|p| doc.pages.get(p));

                    if let Some(page) = page {
                        let mut tile_state = 0u32;
                        if GdipSaveGraphics(g, &mut tile_state) == 0 {
                            GdipTranslateWorldTransform(
                                g,
                                (plan.tile_x + content_off_x) * scale,
                                (plan.tile_y + content_off_y) * scale,
                                0,
                            );
                            GdipSetClipRect(
                                g,
                                (-bleed - content_off_x) * scale,
                                (-bleed - content_off_y) * scale,
                                grid.print_page_dim.x * scale,
                                grid.print_page_dim.y * scale,
                                0,
                            );

                            let mut elems = Vec::new();
                            for el in doc.master_page.elements.values() {
                                elems.push(el);
                            }
                            for el in page.elements.values() {
                                elems.push(el);
                            }

                            Self::render_elements_to_graphics(
                                doc,
                                &elems,
                                plan.text_idx,
                                scale * content_scale,
                                g,
                                &mut img_cache,
                            );

                            GdipRestoreGraphics(g, tile_state);
                        }
                    }

                    // Booklet blank halves still occupy a slot on the side, so
                    // guides/marks are drawn for them too; other modes skip
                    // empty overflow tiles (existing behavior).
                    if plan.page.is_some() || is_booklet {
                        if settings.draw_cut_guides
                            && settings.layout_mode != PrintLayoutMode::OnePagePerSheet
                        {
                            if let Some(pen) = Self::create_pen(0xFFB4B9C8, 1.0_f32) {
                                GdipDrawRectangle(
                                    g,
                                    pen,
                                    plan.tile_x * scale,
                                    plan.tile_y * scale,
                                    grid.page_dim.x * scale,
                                    grid.page_dim.y * scale,
                                );
                                GdipDeletePen(pen);
                            }
                        }

                        if settings.draw_crop_marks {
                            // Mark reach is limited per edge by the sheet margin
                            // (outer edges) or half the gutter (interior edges), so
                            // marks never overprint neighbouring tile content.
                            // Booklet passes its creep-adjusted gutter so marks
                            // stay out of the spine/neighbor page.
                            let (left, right, top, bottom) = tile_crop_mark_reach(
                                plan.tile_x,
                                plan.tile_y,
                                grid.page_dim.x,
                                grid.page_dim.y,
                                grid.sheet_dim.x,
                                grid.sheet_dim.y,
                                col,
                                row,
                                cols,
                                rows,
                                plan.gap_h + bleed * 2.0_f32,
                                settings.tile_gap_v + bleed * 2.0_f32,
                            );
                            if left > 0.0_f32
                                || right > 0.0_f32
                                || top > 0.0_f32
                                || bottom > 0.0_f32
                            {
                                if let Some(pen) =
                                    Self::create_pen(0xFF000000, (0.5_f32 * scale).max(1.0_f32))
                                {
                                    let x0 = plan.tile_x * scale;
                                    let x1 = (plan.tile_x + grid.page_dim.x) * scale;
                                    let y0 = plan.tile_y * scale;
                                    let y1 = (plan.tile_y + grid.page_dim.y) * scale;
                                    let mut marks: Vec<((f32, f32), (f32, f32))> =
                                        Vec::with_capacity(8);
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

            let rect = GDIRect {
                x: 0,
                y: 0,
                width: w_px as i32,
                height: h_px as i32,
            };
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
    pub fn render_mixed_sheet_to_rgb(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        sheet_idx: usize,
        dpi: f32,
        apply_duplex_compensation: bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if !ensure_gdiplus_started() {
            return None;
        }
        let layout = settings.calculate_mixed_layout(doc);
        if layout.error.is_some() {
            return None;
        }
        let sheet = layout.sheets.get(sheet_idx)?;
        let sheet_dim = layout.sheet_dim;
        if !sheet_dim.x.is_finite()
            || !sheet_dim.y.is_finite()
            || sheet_dim.x <= 0.0_f32
            || sheet_dim.y <= 0.0_f32
        {
            return None;
        }
        let dpi = if dpi.is_finite() && dpi > 0.0_f32 {
            dpi.clamp(16.0_f32, 600.0_f32)
        } else {
            300.0_f32
        };
        let scale = dpi / POINTS_PER_INCH;
        let w_f = (sheet_dim.x * scale).round();
        let h_f = (sheet_dim.y * scale).round();
        if !w_f.is_finite()
            || !h_f.is_finite()
            || w_f <= 0.0_f32
            || h_f <= 0.0_f32
            || w_f > i32::MAX as f32
            || h_f > i32::MAX as f32
        {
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
            if GdipCreateBitmapFromScan0(
                w_px as i32,
                h_px as i32,
                0,
                0x26200A,
                std::ptr::null_mut(),
                &mut gdi_bmp,
            ) != 0
                || gdi_bmp.is_null()
            {
                return None;
            }
            let mut g: *mut std::ffi::c_void = std::ptr::null_mut();
            if GdipGetImageGraphicsContext(gdi_bmp, &mut g) != 0 || g.is_null() {
                GdipDisposeImage(gdi_bmp);
                return None;
            }
            GdipSetSmoothingMode(g, 2);
            GdipSetTextRenderingHint(g, gdi_text_rendering_hint_for_dpi(dpi));
            GdipSetInterpolationMode(g, 7);
            GdipGraphicsClear(g, 0xFFFFFFFF);
            if apply_duplex_compensation && settings.back_side_offset_enabled && sheet_idx % 2 == 1
            {
                let dx = settings.back_side_offset_x_pt
                    * scale
                    * if settings.mirror_image {
                        -1.0_f32
                    } else {
                        1.0_f32
                    };
                let dy = settings.back_side_offset_y_pt * scale;
                if dx != 0.0_f32 || dy != 0.0_f32 {
                    GdipTranslateWorldTransform(g, dx, dy, 0);
                }
            }

            let page_dim = layout.page_dim;
            let bleed = layout.bleed_pt;
            let margin_left = settings.sheet_margin_left.max(0.0_f32);
            let margin_right = settings.sheet_margin_right.max(0.0_f32);
            let margin_top = settings.sheet_margin_top.max(0.0_f32);
            let margin_bottom = settings.sheet_margin_bottom.max(0.0_f32);
            let gap_h = settings.tile_gap_h.max(0.0_f32);
            let gap_v = settings.tile_gap_v.max(0.0_f32);
            let mark_limit = 9.0_f32;
            let mut img_cache: HashMap<ImageCacheKey, (usize, usize, Vec<u8>)> = HashMap::new();

            for p in &sheet.placements {
                let Some(page) = doc.pages.get(p.source_page_idx) else {
                    continue;
                };
                let sx = p.width_pt / page_dim.x;
                let sy = p.height_pt / page_dim.y;
                let final_scale = if p.fill { sx.max(sy) } else { sx.min(sy) };
                let content_scale = if bleed > 0.0_f32 {
                    let fills_final = final_scale * page_dim.x >= p.width_pt - 0.001_f32
                        && final_scale * page_dim.y >= p.height_pt - 0.001_f32;
                    if p.fill || fills_final {
                        ((p.width_pt + bleed * 2.0_f32) / page_dim.x)
                            .max((p.height_pt + bleed * 2.0_f32) / page_dim.y)
                    } else {
                        final_scale
                    }
                } else {
                    final_scale
                };
                if !content_scale.is_finite() || content_scale <= 0.0_f32 {
                    continue;
                }
                let drawn_w = page_dim.x * content_scale;
                let drawn_h = page_dim.y * content_scale;
                let off_x = (p.width_pt - drawn_w) * 0.5_f32;
                let off_y = (p.height_pt - drawn_h) * 0.5_f32;

                let mut tile_state = 0u32;
                if GdipSaveGraphics(g, &mut tile_state) == 0 {
                    GdipTranslateWorldTransform(
                        g,
                        (p.x_pt + off_x) * scale,
                        (p.y_pt + off_y) * scale,
                        0,
                    );
                    GdipSetClipRect(
                        g,
                        (-off_x - bleed) * scale,
                        (-off_y - bleed) * scale,
                        (p.width_pt + bleed * 2.0_f32) * scale,
                        (p.height_pt + bleed * 2.0_f32) * scale,
                        0,
                    );
                    let mut elems = Vec::new();
                    for el in doc.master_page.elements.values() {
                        elems.push(el);
                    }
                    for el in page.elements.values() {
                        elems.push(el);
                    }
                    Self::render_elements_to_graphics(
                        doc,
                        &elems,
                        p.source_page_idx,
                        scale * content_scale,
                        g,
                        &mut img_cache,
                    );
                    GdipRestoreGraphics(g, tile_state);
                }

                if settings.draw_cut_guides {
                    if let Some(pen) = Self::create_pen(0xFFB4B9C8, 1.0_f32) {
                        GdipDrawRectangle(
                            g,
                            pen,
                            p.x_pt * scale,
                            p.y_pt * scale,
                            p.width_pt * scale,
                            p.height_pt * scale,
                        );
                        GdipDeletePen(pen);
                    }
                }

                if settings.draw_crop_marks {
                    let x0 = p.x_pt * scale;
                    let x1 = (p.x_pt + p.width_pt) * scale;
                    let y0 = p.y_pt * scale;
                    let y1 = (p.y_pt + p.height_pt) * scale;
                    let left = if p.x_pt <= margin_left + 0.01_f32 {
                        margin_left.min(mark_limit)
                    } else {
                        ((gap_h + bleed * 2.0_f32) * 0.5_f32).min(mark_limit)
                    };
                    let right = if p.x_pt + p.width_pt >= sheet_dim.x - margin_right - 0.01_f32 {
                        margin_right.min(mark_limit)
                    } else {
                        ((gap_h + bleed * 2.0_f32) * 0.5_f32).min(mark_limit)
                    };
                    let top = if p.y_pt <= margin_top + 0.01_f32 {
                        margin_top.min(mark_limit)
                    } else {
                        ((gap_v + bleed * 2.0_f32) * 0.5_f32).min(mark_limit)
                    };
                    let bottom = if p.y_pt + p.height_pt >= sheet_dim.y - margin_bottom - 0.01_f32 {
                        margin_bottom.min(mark_limit)
                    } else {
                        ((gap_v + bleed * 2.0_f32) * 0.5_f32).min(mark_limit)
                    };
                    if left > 0.0_f32 || right > 0.0_f32 || top > 0.0_f32 || bottom > 0.0_f32 {
                        if let Some(pen) =
                            Self::create_pen(0xFF000000, (0.5_f32 * scale).max(1.0_f32))
                        {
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

            let rect = GDIRect {
                x: 0,
                y: 0,
                width: w_px as i32,
                height: h_px as i32,
            };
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

/// Options for PDF export (v1.3). Existing public wrappers use the default
/// options (auto JPEG quality, raster on Windows, all pages, no metadata).
#[derive(Clone, Debug, Default)]
pub struct PdfExportOptions {
    /// `None` = existing DPI-based auto quality (96 up to 300 DPI, 100 above).
    /// `Some(q)` must be 1..=100 and overrides the auto quality.
    pub jpeg_quality: Option<u8>,
    /// Request the vector builder even on Windows (experimental; base-14 fonts,
    /// uncompressed images and reduced shape fidelity — see docs/NEXT_RELEASE.md).
    pub vector: bool,
    /// Tagged/accessible PDF (structure tree + marked content). Requires
    /// `vector`; the raster builder never emits tags. Paragraph styles named
    /// Heading 1..6, Title or Subtitle produce `/H1`..`/H6`, `/Title` and
    /// `/Subtitle`; tables produce `/Table` -> `/TR` -> `/TH`/`/TD` structure
    /// with per-cell marked content. This is not a PDF/UA claim: fonts stay
    /// base-14/not embedded and shapes/crop marks are artifacts.
    pub tagged: bool,
    /// Document language written to the catalog `/Lang` entry for tagged PDFs.
    /// `None` or blank uses the default `en-US`. Non-ASCII values are emitted as
    /// UTF-16BE text strings, exactly like metadata strings.
    pub tagged_language: Option<String>,
    /// Single-page only: selected document page indices (0-based). `None` = all
    /// pages. Empty or out-of-range selections are rejected. The order supplied
    /// is preserved (duplicates are removed); page numbering/CSV token expansion
    /// always uses the original document page index.
    pub page_indices: Option<Vec<usize>>,
    pub metadata_title: Option<String>,
    pub metadata_author: Option<String>,
    pub metadata_creator: Option<String>,
    /// Flatten the export and convert raster pages to grayscale. Vector output is disabled when
    /// this is requested.
    pub grayscale: bool,
    /// Embed the system sRGB ICC profile and an sRGB PDF OutputIntent.
    pub srgb_output_intent: bool,
    /// Optional custom RGB ICC profile bytes for the PDF OutputIntent. Overrides sRGB.
    pub custom_output_intent_icc: Option<Vec<u8>>,
    /// Include named anchors as top-level PDF bookmarks.
    pub anchor_bookmarks: bool,
}

#[derive(Clone, Debug, Default)]
struct PdfMetadata {
    title: Option<String>,
    author: Option<String>,
    creator: Option<String>,
    tagged: bool,
    language: Option<String>,
    bookmarks: Vec<PdfBookmark>,
    output_intent_icc: Option<Vec<u8>>,
    links: Vec<PdfLinkAnnotation>,
    /// Sorted PDF named destinations: anchor name -> zero-based exported page/sheet.
    named_destinations: Vec<(String, usize)>,
}

#[derive(Clone, Debug)]
struct PdfBookmark {
    title: String,
    level: usize,
    /// Zero-based index into the exported PDF pages (not the document page index).
    page_index: usize,
}

#[derive(Clone, Debug)]
struct PdfLinkAnnotation {
    /// Zero-based exported page containing the link rectangle.
    page_index: usize,
    /// PDF user-space rectangle `[x0, y0, x1, y1]`.
    rect: [f32; 4],
    target: PdfLinkTarget,
}

#[derive(Clone, Debug)]
enum PdfLinkTarget {
    /// Zero-based exported target page.
    Page(usize),
    /// Exported page plus an explicit PDF user-space point (for note-line backlinks).
    PageAt { page_index: usize, x: f32, y: f32 },
    /// External URL action.
    Url(String),
}

#[derive(Clone, Copy, Default)]
struct PdfNoteDestination {
    page_index: usize,
    x: f32,
    y: f32,
}

#[derive(Default)]
struct PdfNoteDestinations {
    page_footnotes: HashMap<(usize, u64), PdfNoteDestination>,
    endnotes: HashMap<u64, PdfNoteDestination>,
}

fn anchor_bookmark_entries(doc: &PublisherDocument) -> Vec<(usize, String)> {
    let mut entries: Vec<(usize, String)> = doc
        .anchors
        .iter()
        .filter_map(|(name, id)| doc.element_page_index(*id).map(|page| (page, name.clone())))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    entries
}

fn pdf_bookmarks_for_pages(
    doc: &PublisherDocument,
    selection: &[usize],
    include_anchors: bool,
) -> Vec<PdfBookmark> {
    let mut bookmarks: Vec<PdfBookmark> = crate::publication::heading_entries(doc)
        .into_iter()
        .filter_map(|entry| {
            selection
                .iter()
                .position(|&page_index| page_index == entry.page_index)
                .map(|output_index| PdfBookmark {
                    title: entry.title,
                    level: entry.level,
                    page_index: output_index,
                })
        })
        .collect();
    if include_anchors {
        for (page, title) in anchor_bookmark_entries(doc) {
            if let Some(output_index) = selection.iter().position(|&page_index| page_index == page)
            {
                bookmarks.push(PdfBookmark {
                    title,
                    level: 1,
                    page_index: output_index,
                });
            }
        }
    }
    bookmarks
}

fn pdf_bookmarks_for_nup_sheets(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    target_sheets: &[usize],
) -> Vec<PdfBookmark> {
    let total_pages = doc.pages.len();
    if total_pages == 0 || target_sheets.is_empty() {
        return Vec::new();
    }
    let cols = grid.cols.max(1);
    let rows = grid.rows.max(1);
    let tiles_per_sheet = grid.tiles_per_sheet.max(1);
    let start_slot =
        (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);
    let sides = if settings.layout_mode == PrintLayoutMode::Booklet {
        crate::imposition::booklet_sides(total_pages)
    } else {
        Vec::new()
    };
    let mut page_to_sheet: HashMap<usize, usize> = HashMap::new();
    for (output_index, &sheet) in target_sheets.iter().enumerate() {
        for row in 0..rows {
            for col in 0..cols {
                let Some(plan) = nup_slot_plan(
                    doc,
                    settings,
                    grid,
                    &sides,
                    sheet,
                    row,
                    col,
                    cols,
                    tiles_per_sheet,
                    start_slot,
                ) else {
                    continue;
                };
                if let Some(page) = plan.page {
                    if page < total_pages {
                        page_to_sheet.entry(page).or_insert(output_index);
                    }
                }
            }
        }
    }
    let mut bookmarks: Vec<PdfBookmark> = crate::publication::heading_entries(doc)
        .into_iter()
        .filter_map(|entry| {
            page_to_sheet
                .get(&entry.page_index)
                .map(|&output_index| PdfBookmark {
                    title: entry.title,
                    level: entry.level,
                    page_index: output_index,
                })
        })
        .collect();
    if settings.pdf_anchor_bookmarks {
        for (page, title) in anchor_bookmark_entries(doc) {
            if let Some(&output_index) = page_to_sheet.get(&page) {
                bookmarks.push(PdfBookmark {
                    title,
                    level: 1,
                    page_index: output_index,
                });
            }
        }
    }
    bookmarks
}

fn first_cross_reference_page(doc: &PublisherDocument, text: &str) -> Option<usize> {
    let mut rest = text;
    while let Some(start) = rest.find("{#ref") {
        let after_open = &rest[start + "{#".len()..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        let token = after_open[..close].trim();
        let target_token = token
            .strip_prefix("refpage:")
            .or_else(|| token.strip_prefix("reftitle:"));
        let target = target_token.and_then(|target| {
            if let Some(name) = target.strip_prefix("anchor:") {
                doc.anchor_page_index(name.trim())
            } else {
                target
                    .parse::<ElementId>()
                    .ok()
                    .and_then(|id| doc.element_page_index(id))
            }
        });
        if target.is_some() {
            return target;
        }
        rest = &after_open[close + 1..];
    }
    None
}

#[derive(Clone, Copy)]
struct PdfLinkPageContext<'a> {
    page_dim: egui::Vec2,
    origin_x: f32,
    origin_y: f32,
    mirror_sheet_width: Option<f32>,
    target_pages: &'a HashMap<usize, usize>,
    note_destinations: Option<&'a PdfNoteDestinations>,
}

fn rotated_rect_aabb_for_element(elem: &LayoutElement, rect: egui::Rect) -> egui::Rect {
    if elem.rotation_deg.abs() < 0.001_f32 {
        return rect;
    }
    let center = elem.rect().center();
    let rad = elem.rotation_deg.to_radians();
    let (cos, sin) = (rad.cos(), rad.sin());
    let rotate = |point: egui::Pos2| {
        let dx = point.x - center.x;
        let dy = point.y - center.y;
        egui::pos2(
            center.x + dx * cos - dy * sin,
            center.y + dx * sin + dy * cos,
        )
    };
    let corners = [
        rotate(rect.left_top()),
        rotate(rect.right_top()),
        rotate(rect.right_bottom()),
        rotate(rect.left_bottom()),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in corners {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
}

fn note_line_number(line: &str) -> Option<u64> {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digits == 0 || !trimmed[digits..].starts_with(". ") {
        return None;
    }
    trimmed[..digits].parse::<u64>().ok()
}

struct PdfNoteLine {
    note_id: u64,
    output_page: usize,
    rect: [f32; 4],
}

#[allow(clippy::too_many_arguments)]
fn pdf_note_frame_lines(
    doc: &PublisherDocument,
    elem: &LayoutElement,
    page_index: usize,
    output_page: usize,
    text: &str,
    style: &TextStyle,
    padding_pt: [f32; 4],
    vertical_align: VerticalAlign,
    context: &PdfLinkPageContext<'_>,
) -> Vec<PdfNoteLine> {
    if elem.name != "Endnotes" && elem.name != "Page Footnotes" {
        return Vec::new();
    }
    if elem.rotation_deg.abs() > 0.001_f32 {
        return Vec::new();
    }
    let order = if elem.name == "Endnotes" {
        doc.endnote_display_order()
    } else {
        doc.endnote_display_order_for_page(page_index)
    };
    if order.is_empty() {
        return Vec::new();
    }
    let number_to_id: HashMap<u64, u64> = order
        .into_iter()
        .map(|(note_id, number)| (number, note_id))
        .collect();
    let lines: Vec<&str> = text.lines().collect();
    let line_height = style.font_size.max(1.0_f32) * style.line_height_factor.max(0.5_f32);
    let content_height = (elem.height - padding_pt[0] - padding_pt[2]).max(0.0_f32);
    let total_height = lines.len() as f32 * line_height;
    let vertical_offset = match vertical_align {
        VerticalAlign::Top => 0.0_f32,
        VerticalAlign::Center => ((content_height - total_height) * 0.5_f32).max(0.0_f32),
        VerticalAlign::Bottom => (content_height - total_height).max(0.0_f32),
    };
    let mut note_lines = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        let Some(number) = note_line_number(line) else {
            continue;
        };
        let Some(note_id) = number_to_id.get(&number).copied() else {
            continue;
        };
        let top = elem.y + padding_pt[0] + vertical_offset + line_index as f32 * line_height;
        let bottom = top + line_height;
        let x0 = elem.x + padding_pt[3];
        let x1 = elem.x + elem.width - padding_pt[1];
        let pdf_x0 = context.origin_x + x0;
        let pdf_x1 = context.origin_x + x1;
        let pdf_y0 = context.origin_y + context.page_dim.y - bottom;
        let pdf_y1 = context.origin_y + context.page_dim.y - top;
        if pdf_x1 <= pdf_x0 || pdf_y1 <= pdf_y0 {
            continue;
        }
        let rect = if let Some(width) = context.mirror_sheet_width {
            [width - pdf_x1, pdf_y0, width - pdf_x0, pdf_y1]
        } else {
            [pdf_x0, pdf_y0, pdf_x1, pdf_y1]
        };
        note_lines.push(PdfNoteLine {
            note_id,
            output_page,
            rect,
        });
    }
    note_lines
}

#[allow(clippy::too_many_arguments)]
fn pdf_note_frame_links(
    doc: &PublisherDocument,
    elem: &LayoutElement,
    page_index: usize,
    output_page: usize,
    text: &str,
    style: &TextStyle,
    padding_pt: [f32; 4],
    vertical_align: VerticalAlign,
    context: &PdfLinkPageContext<'_>,
) -> Vec<PdfLinkAnnotation> {
    let mut links = Vec::new();
    for line in pdf_note_frame_lines(
        doc,
        elem,
        page_index,
        output_page,
        text,
        style,
        padding_pt,
        vertical_align,
        context,
    ) {
        let Some(target_doc_page) = doc.endnote_reference_page(line.note_id) else {
            continue;
        };
        let Some(target_page_index) = context.target_pages.get(&target_doc_page).copied() else {
            continue;
        };
        links.push(PdfLinkAnnotation {
            page_index: output_page,
            rect: line.rect,
            target: PdfLinkTarget::Page(target_page_index),
        });
    }
    links
}

fn collect_note_destinations(
    doc: &PublisherDocument,
    contexts: &[(usize, usize, PdfLinkPageContext<'_>)],
) -> PdfNoteDestinations {
    let mut destinations = PdfNoteDestinations::default();
    for &(page_index, output_page, context) in contexts {
        let Some(page) = doc.pages.get(page_index) else {
            continue;
        };
        for elem in page.elements.values() {
            if !elem.visible || (elem.name != "Page Footnotes" && elem.name != "Endnotes") {
                continue;
            }
            let ElementPayload::TextFrame {
                text,
                style,
                padding_pt,
                vertical_align,
                ..
            } = &elem.payload
            else {
                continue;
            };
            let is_page_footnotes = elem.name == "Page Footnotes";
            for line in pdf_note_frame_lines(
                doc,
                elem,
                page_index,
                output_page,
                text,
                style,
                *padding_pt,
                *vertical_align,
                &context,
            ) {
                let destination = PdfNoteDestination {
                    page_index: line.output_page,
                    x: line.rect[0],
                    y: line.rect[3],
                };
                if is_page_footnotes {
                    destinations
                        .page_footnotes
                        .entry((page_index, line.note_id))
                        .or_insert(destination);
                } else {
                    destinations
                        .endnotes
                        .entry(line.note_id)
                        .or_insert(destination);
                }
            }
        }
    }
    destinations
}

#[allow(clippy::too_many_arguments)]
fn pdf_inline_note_links(
    doc: &PublisherDocument,
    elem: &LayoutElement,
    page_index: usize,
    output_page: usize,
    text: &str,
    style: &TextStyle,
    columns: usize,
    column_gutter_pt: f32,
    padding_pt: [f32; 4],
    runs: &[TextStyleRun],
    flow_prev: Option<ElementId>,
    flow_next: Option<ElementId>,
    artistic: bool,
    context: &PdfLinkPageContext<'_>,
) -> Vec<PdfLinkAnnotation> {
    if text.is_empty() || !text.contains("{#endnote:") {
        return Vec::new();
    }
    if !runs.is_empty() || flow_prev.is_some() || flow_next.is_some() || artistic {
        return Vec::new();
    }
    let ids = crate::publication::endnote_ids_in_text(text);
    if ids.is_empty() {
        return Vec::new();
    }
    let order = if doc.endnote_page_local_numbering {
        doc.endnote_display_order_for_page(page_index)
    } else {
        doc.endnote_display_order()
    };
    let numbers: HashMap<u64, u64> = order.into_iter().collect();
    let expected: Vec<(u64, u64)> = ids
        .into_iter()
        .filter_map(|id| numbers.get(&id).map(|number| (id, *number)))
        .collect();
    if expected.is_empty() {
        return Vec::new();
    }
    let display = doc.format_text_for_page(text, page_index);
    let layout_input =
        text_frame_layout_input(&display, elem, style, columns, column_gutter_pt, padding_pt);
    let measurer = Base14TextMeasurer::from_style(style);
    let (layout, _) = layout_text_with_meta(&layout_input, &measurer);
    let column_width = layout_input.column_width();
    let mut expected_index = 0usize;
    let mut links = Vec::new();
    for line in &layout.lines {
        let align_offset = text_align_offset(style.align, column_width, line.width);
        let mut cursor = 0usize;
        while let Some(relative) = line.text[cursor..].find('[') {
            let start = cursor + relative;
            let rest = &line.text[start + 1..];
            let Some(close_relative) = rest.find(']') else {
                break;
            };
            let close = start + 1 + close_relative;
            let inner = &line.text[start + 1..close];
            if inner.is_empty() || !inner.bytes().all(|byte| byte.is_ascii_digit()) {
                cursor = start + 1;
                continue;
            }
            let Ok(number) = inner.parse::<u64>() else {
                cursor = close + 1;
                continue;
            };
            let marker_end = close + 1;
            if expected_index < expected.len() && expected[expected_index].1 == number {
                let note_id = expected[expected_index].0;
                expected_index += 1;
                let destination = context.note_destinations.and_then(|destinations| {
                    destinations
                        .page_footnotes
                        .get(&(page_index, note_id))
                        .copied()
                        .or_else(|| destinations.endnotes.get(&note_id).copied())
                });
                if let Some(destination) = destination {
                    let prefix_width =
                        measurer.measure_width(&line.text[..start], layout.font_size);
                    let marker_width = measurer
                        .measure_width(&line.text[start..marker_end], layout.font_size)
                        .max(0.5_f32);
                    let x0 = elem.x + line.x + align_offset + prefix_width;
                    let x1 = x0 + marker_width;
                    let y0 = elem.y + line.y;
                    let y1 = y0 + line.line_height;
                    let pdf_x0 = context.origin_x + x0;
                    let pdf_x1 = context.origin_x + x1;
                    let pdf_y0 = context.origin_y + context.page_dim.y - y1;
                    let pdf_y1 = context.origin_y + context.page_dim.y - y0;
                    if pdf_x1 > pdf_x0 && pdf_y1 > pdf_y0 {
                        let rect = if let Some(width) = context.mirror_sheet_width {
                            [width - pdf_x1, pdf_y0, width - pdf_x0, pdf_y1]
                        } else {
                            [pdf_x0, pdf_y0, pdf_x1, pdf_y1]
                        };
                        links.push(PdfLinkAnnotation {
                            page_index: output_page,
                            rect,
                            target: PdfLinkTarget::PageAt {
                                page_index: destination.page_index,
                                x: destination.x,
                                y: destination.y,
                            },
                        });
                    }
                }
            }
            cursor = marker_end;
        }
    }
    links
}

fn pdf_links_for_page(
    doc: &PublisherDocument,
    page_index: usize,
    output_page: usize,
    context: &PdfLinkPageContext<'_>,
) -> Vec<PdfLinkAnnotation> {
    let mut links = Vec::new();
    let Some(page) = doc.pages.get(page_index) else {
        return links;
    };
    let make_rect = |x0: f32, y0: f32, x1: f32, y1: f32| -> Option<[f32; 4]> {
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(if let Some(width) = context.mirror_sheet_width {
            [width - x1, y0, width - x0, y1]
        } else {
            [x0, y0, x1, y1]
        })
    };
    for elem in page.elements.values() {
        if !elem.visible {
            continue;
        }
        if let Some(url) = doc.hyperlinks.get(&elem.id).map(|value| value.trim()) {
            if !url.is_empty() {
                let bounds = elem.rotated_aabb();
                let x0 = context.origin_x + bounds.left();
                let x1 = context.origin_x + bounds.right();
                let y0 = context.origin_y + context.page_dim.y - bounds.bottom();
                let y1 = context.origin_y + context.page_dim.y - bounds.top();
                if let Some(rect) = make_rect(x0, y0, x1, y1) {
                    links.push(PdfLinkAnnotation {
                        page_index: output_page,
                        rect,
                        target: PdfLinkTarget::Url(url.to_string()),
                    });
                }
                continue;
            }
        }
        match &elem.payload {
            ElementPayload::TextFrame {
                text,
                style,
                columns,
                column_gutter_pt,
                padding_pt,
                vertical_align,
                runs,
                flow_prev,
                flow_next,
                artistic,
                ..
            } => {
                if elem.name == "Endnotes" || elem.name == "Page Footnotes" {
                    links.extend(pdf_note_frame_links(
                        doc,
                        elem,
                        page_index,
                        output_page,
                        text,
                        style,
                        *padding_pt,
                        *vertical_align,
                        context,
                    ));
                    continue;
                }
                links.extend(pdf_inline_note_links(
                    doc,
                    elem,
                    page_index,
                    output_page,
                    text,
                    style,
                    *columns,
                    *column_gutter_pt,
                    *padding_pt,
                    runs,
                    *flow_prev,
                    *flow_next,
                    *artistic,
                    context,
                ));
                let Some(target_doc_page) = first_cross_reference_page(doc, text) else {
                    continue;
                };
                let Some(target_page_index) = context.target_pages.get(&target_doc_page).copied()
                else {
                    continue;
                };
                let bounds = elem.rotated_aabb();
                let x0 = context.origin_x + bounds.left();
                let x1 = context.origin_x + bounds.right();
                let y0 = context.origin_y + context.page_dim.y - bounds.bottom();
                let y1 = context.origin_y + context.page_dim.y - bounds.top();
                if let Some(rect) = make_rect(x0, y0, x1, y1) {
                    links.push(PdfLinkAnnotation {
                        page_index: output_page,
                        target: PdfLinkTarget::Page(target_page_index),
                        rect,
                    });
                }
            }
            ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                merged_cells,
                ..
            } => {
                if *rows == 0 || *cols == 0 {
                    continue;
                }
                let total_w = if col_widths.len() == *cols {
                    col_widths.iter().sum::<f32>().max(1.0e-3_f32)
                } else {
                    *cols as f32
                };
                let total_h = if row_heights.len() == *rows {
                    row_heights.iter().sum::<f32>().max(1.0e-3_f32)
                } else {
                    *rows as f32
                };
                let scale_w = elem.width / total_w;
                let scale_h = elem.height / total_h;
                let mut col_x = Vec::with_capacity(*cols + 1);
                let mut cursor = 0.0_f32;
                col_x.push(cursor);
                for col in 0..*cols {
                    let width = if col_widths.len() == *cols {
                        col_widths[col]
                    } else {
                        1.0_f32
                    };
                    cursor += width * scale_w;
                    col_x.push(cursor);
                }
                let mut row_y = Vec::with_capacity(*rows + 1);
                cursor = 0.0_f32;
                row_y.push(cursor);
                for row in 0..*rows {
                    let height = if row_heights.len() == *rows {
                        row_heights[row]
                    } else {
                        1.0_f32
                    };
                    cursor += height * scale_h;
                    row_y.push(cursor);
                }
                for cell in crate::table_ops::visible_cells(*rows, *cols, merged_cells) {
                    let Some(text) = cells.get(cell.row).and_then(|row| row.get(cell.col)) else {
                        continue;
                    };
                    let col_end = (cell.col + cell.col_span).min(*cols);
                    let row_end = (cell.row + cell.row_span).min(*rows);
                    let cell_rect = egui::Rect::from_min_max(
                        egui::pos2(elem.x + col_x[cell.col], elem.y + row_y[cell.row]),
                        egui::pos2(elem.x + col_x[col_end], elem.y + row_y[row_end]),
                    );
                    let bounds = rotated_rect_aabb_for_element(elem, cell_rect);
                    let x0 = context.origin_x + bounds.left();
                    let x1 = context.origin_x + bounds.right();
                    let y0 = context.origin_y + context.page_dim.y - bounds.bottom();
                    let y1 = context.origin_y + context.page_dim.y - bounds.top();
                    let Some(rect) = make_rect(x0, y0, x1, y1) else {
                        continue;
                    };
                    let key = PublisherDocument::cell_hyperlink_key(elem.id, cell.row, cell.col);
                    if let Some(url) = doc.cell_hyperlinks.get(&key).map(|value| value.trim()) {
                        if !url.is_empty() {
                            links.push(PdfLinkAnnotation {
                                page_index: output_page,
                                target: PdfLinkTarget::Url(url.to_string()),
                                rect,
                            });
                            continue;
                        }
                    }
                    let Some(target_doc_page) = first_cross_reference_page(doc, text) else {
                        continue;
                    };
                    let Some(target_page_index) =
                        context.target_pages.get(&target_doc_page).copied()
                    else {
                        continue;
                    };
                    links.push(PdfLinkAnnotation {
                        page_index: output_page,
                        target: PdfLinkTarget::Page(target_page_index),
                        rect,
                    });
                }
            }
            _ => {}
        }
    }
    links
}

fn pdf_links_for_pages(
    doc: &PublisherDocument,
    selection: &[usize],
    page_dim: egui::Vec2,
    boxes: PdfPageBoxes,
) -> Vec<PdfLinkAnnotation> {
    let target_pages: HashMap<usize, usize> = selection
        .iter()
        .enumerate()
        .map(|(output_page, &page_index)| (page_index, output_page))
        .collect();
    let mut contexts: Vec<(usize, usize, PdfLinkPageContext<'_>)> = selection
        .iter()
        .enumerate()
        .map(|(output_page, &page_index)| {
            (
                page_index,
                output_page,
                PdfLinkPageContext {
                    page_dim,
                    origin_x: boxes.trim_x0,
                    origin_y: boxes.trim_y0,
                    mirror_sheet_width: None,
                    target_pages: &target_pages,
                    note_destinations: None,
                },
            )
        })
        .collect();
    let note_destinations = collect_note_destinations(doc, &contexts);
    let mut links = Vec::new();
    for (page_index, output_page, mut context) in contexts.drain(..) {
        context.note_destinations = Some(&note_destinations);
        links.extend(pdf_links_for_page(doc, page_index, output_page, &context));
    }
    links
}

fn pdf_page_to_sheet_map(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    target_sheets: &[usize],
) -> HashMap<usize, usize> {
    let mut target_pages = HashMap::new();
    let cols = grid.cols.max(1);
    let rows = grid.rows.max(1);
    let tiles_per_sheet = grid.tiles_per_sheet.max(1);
    let start_slot =
        (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);
    let is_booklet = settings.layout_mode == PrintLayoutMode::Booklet;
    let sides = if is_booklet {
        crate::imposition::booklet_sides(doc.pages.len())
    } else {
        Vec::new()
    };
    for (sheet_idx, &sheet) in target_sheets.iter().enumerate() {
        for row in 0..rows {
            for col in 0..cols {
                let Some(plan) = nup_slot_plan(
                    doc,
                    settings,
                    grid,
                    &sides,
                    sheet,
                    row,
                    col,
                    cols,
                    tiles_per_sheet,
                    start_slot,
                ) else {
                    continue;
                };
                if let Some(page_index) = plan.page {
                    target_pages.entry(page_index).or_insert(sheet_idx);
                }
            }
        }
    }
    target_pages
}

fn pdf_links_for_nup_sheets(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    target_sheets: &[usize],
    sheet_width: f32,
) -> Vec<PdfLinkAnnotation> {
    let target_pages = pdf_page_to_sheet_map(doc, settings, grid, target_sheets);
    let cols = grid.cols.max(1);
    let rows = grid.rows.max(1);
    let tiles_per_sheet = grid.tiles_per_sheet.max(1);
    let start_slot =
        (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);
    let is_booklet = settings.layout_mode == PrintLayoutMode::Booklet;
    let sides = if is_booklet {
        crate::imposition::booklet_sides(doc.pages.len())
    } else {
        Vec::new()
    };
    let mut contexts: Vec<(usize, usize, PdfLinkPageContext<'_>)> = Vec::new();
    for (sheet_idx, &sheet) in target_sheets.iter().enumerate() {
        for row in 0..rows {
            for col in 0..cols {
                let Some(plan) = nup_slot_plan(
                    doc,
                    settings,
                    grid,
                    &sides,
                    sheet,
                    row,
                    col,
                    cols,
                    tiles_per_sheet,
                    start_slot,
                ) else {
                    continue;
                };
                let Some(page_index) = plan.page else {
                    continue;
                };
                contexts.push((
                    page_index,
                    sheet_idx,
                    PdfLinkPageContext {
                        page_dim: grid.page_dim,
                        origin_x: plan.tile_x,
                        origin_y: plan.tile_y,
                        mirror_sheet_width: settings.mirror_image.then_some(sheet_width),
                        target_pages: &target_pages,
                        note_destinations: None,
                    },
                ));
            }
        }
    }
    let note_destinations = collect_note_destinations(doc, &contexts);
    let mut links = Vec::new();
    for (page_index, sheet_idx, mut context) in contexts.drain(..) {
        context.note_destinations = Some(&note_destinations);
        links.extend(pdf_links_for_page(doc, page_index, sheet_idx, &context));
    }
    links
}

fn anchor_page_indices(doc: &PublisherDocument) -> Vec<(String, usize)> {
    let mut page_by_element = HashMap::new();
    for (page_index, page) in doc.pages.iter().enumerate() {
        for element_id in page.elements.keys() {
            page_by_element.insert(*element_id, page_index);
        }
    }
    let mut destinations = std::collections::BTreeMap::new();
    for (name, element_id) in &doc.anchors {
        let Some(page_index) = page_by_element.get(element_id).copied() else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() {
            destinations.entry(name.to_string()).or_insert(page_index);
        }
    }
    destinations.into_iter().collect()
}

fn pdf_named_destinations_for_pages(
    doc: &PublisherDocument,
    selection: &[usize],
) -> Vec<(String, usize)> {
    let selected_pages: HashMap<usize, usize> = selection
        .iter()
        .enumerate()
        .map(|(output_page, &page_index)| (page_index, output_page))
        .collect();
    anchor_page_indices(doc)
        .into_iter()
        .filter_map(|(name, page_index)| {
            selected_pages
                .get(&page_index)
                .map(|&output_page| (name, output_page))
        })
        .collect()
}

fn pdf_named_destinations_for_nup_sheets(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    target_sheets: &[usize],
) -> Vec<(String, usize)> {
    let target_pages = pdf_page_to_sheet_map(doc, settings, grid, target_sheets);
    anchor_page_indices(doc)
        .into_iter()
        .filter_map(|(name, page_index)| {
            target_pages
                .get(&page_index)
                .map(|&sheet_index| (name, sheet_index))
        })
        .collect()
}

fn append_pdf_named_destinations(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    obj_id: usize,
    destinations: &[(String, usize)],
) {
    if destinations.is_empty() {
        return;
    }
    let mut entries = String::new();
    for (name, page_index) in destinations {
        entries.push_str(&format!(
            "{} [{} 0 R /Fit] ",
            PdfMetadata::pdf_string(name),
            3 + page_index
        ));
    }
    obj_offsets.push(out.len());
    out.extend_from_slice(
        format!("{} 0 obj\n<< /Names [ {}] >>\nendobj\n", obj_id, entries).as_bytes(),
    );
}

fn append_pdf_bookmarks(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    root_id: usize,
    bookmarks: &[PdfBookmark],
) {
    if bookmarks.is_empty() {
        return;
    }
    struct BookmarkNode {
        parent: Option<usize>,
        children: Vec<usize>,
        page_index: usize,
        title: String,
    }

    let mut nodes: Vec<BookmarkNode> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for bookmark in bookmarks {
        let level = bookmark.level.max(1);
        while stack
            .last()
            .map(|(ancestor_level, _)| *ancestor_level >= level)
            .unwrap_or(false)
        {
            stack.pop();
        }
        let parent = stack.last().map(|(_, index)| *index);
        let index = nodes.len();
        nodes.push(BookmarkNode {
            parent,
            children: Vec::new(),
            page_index: bookmark.page_index,
            title: bookmark.title.clone(),
        });
        if let Some(parent) = parent {
            nodes[parent].children.push(index);
        } else {
            roots.push(index);
        }
        stack.push((level, index));
    }
    if roots.is_empty() {
        return;
    }
    fn descendant_count(nodes: &[BookmarkNode], index: usize) -> usize {
        nodes[index]
            .children
            .iter()
            .map(|&child| 1 + descendant_count(nodes, child))
            .sum()
    }
    let first_id = root_id + 1;
    let first_root_id = first_id + roots[0];
    let last_root_id = first_id + *roots.last().expect("roots are non-empty");
    append_pdf_object(
        out,
        obj_offsets,
        root_id,
        &format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            first_root_id,
            last_root_id,
            nodes.len()
        ),
    );
    for (index, node) in nodes.iter().enumerate() {
        let object_id = first_id + index;
        let parent_id = node
            .parent
            .map(|parent| first_id + parent)
            .unwrap_or(root_id);
        let siblings: &[usize] = node
            .parent
            .map(|parent| nodes[parent].children.as_slice())
            .unwrap_or(roots.as_slice());
        let sibling_position = siblings
            .iter()
            .position(|&sibling| sibling == index)
            .unwrap_or(0);
        let mut body = format!(
            "<< /Title {} /Parent {} 0 R /Dest [{} 0 R /Fit]",
            PdfMetadata::pdf_string(&node.title),
            parent_id,
            3 + node.page_index
        );
        if sibling_position > 0 {
            body.push_str(&format!(
                " /Prev {} 0 R",
                first_id + siblings[sibling_position - 1]
            ));
        }
        if sibling_position + 1 < siblings.len() {
            body.push_str(&format!(
                " /Next {} 0 R",
                first_id + siblings[sibling_position + 1]
            ));
        }
        if !node.children.is_empty() {
            body.push_str(&format!(
                " /First {} 0 R /Last {} 0 R /Count {}",
                first_id + node.children[0],
                first_id + *node.children.last().expect("children are non-empty"),
                descendant_count(&nodes, index)
            ));
        }
        body.push_str(" >>");
        append_pdf_object(out, obj_offsets, object_id, &body);
    }
}

fn load_srgb_icc_profile() -> Option<Vec<u8>> {
    let candidates: Vec<&str> = if cfg!(target_os = "windows") {
        vec![
            r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icm",
            r"C:\Windows\System32\spool\drivers\color\sRGB2014.icc",
            r"C:\Windows\System32\spool\drivers\color\sRGB.icc",
        ]
    } else {
        vec![
            "/usr/share/color/icc/colord/sRGB.icc",
            "/usr/share/color/icc/sRGB.icc",
            "/usr/local/share/color/icc/sRGB.icc",
        ]
    };
    candidates
        .iter()
        .find_map(|path| std::fs::read(path).ok())
        .filter(|profile| !profile.is_empty())
}

/// Validate that `bytes` is an ICC profile whose data colour space is RGB.
pub fn rgb_icc_profile_valid(bytes: &[u8]) -> bool {
    if bytes.len() < 132 || &bytes[36..40] != b"acsp" || &bytes[16..20] != b"RGB " {
        return false;
    }
    let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    declared == 0 || declared <= bytes.len()
}

/// Identify a supported soft-proof ICC profile colour space (RGB or CMYK).
pub fn soft_proof_icc_profile_kind(bytes: &[u8]) -> Option<&'static str> {
    let profile = MoxColorProfile::new_from_slice(bytes).ok()?;
    match profile.color_space {
        MoxDataColorSpace::Rgb => Some("RGB"),
        MoxDataColorSpace::Cmyk => Some("CMYK"),
        _ => None,
    }
}

fn gamut_warning_pixel(original: &[u8], simulated: &[u8]) -> Option<[u8; 3]> {
    if original.len() < 3 || simulated.len() < 3 {
        return None;
    }
    let max_diff = (0..3)
        .map(|channel| (original[channel] as i16 - simulated[channel] as i16).abs())
        .max()
        .unwrap_or(0);
    if max_diff <= 16 {
        return None;
    }
    let blend = |value: u8, target: u8| -> u8 {
        ((value as f32 * 0.3_f32 + target as f32 * 0.7_f32)
            .round()
            .clamp(0.0, 255.0)) as u8
    };
    Some([
        blend(simulated[0], 255),
        blend(simulated[1], 0),
        blend(simulated[2], 255),
    ])
}

fn soft_proof_rgb_with_profile_and_gamut(
    rgb: &mut [u8],
    proof: &MoxColorProfile,
    gamut_warning: bool,
) -> bool {
    if rgb.is_empty() || !rgb.len().is_multiple_of(3) {
        return false;
    }
    let (proof_layout, proof_channels) = match proof.color_space {
        MoxDataColorSpace::Rgb => (MoxLayout::Rgb, 3usize),
        MoxDataColorSpace::Cmyk => (MoxLayout::Rgba, 4usize),
        _ => return false,
    };
    let srgb = MoxColorProfile::new_srgb();
    let options = MoxTransformOptions {
        rendering_intent: MoxRenderingIntent::RelativeColorimetric,
        ..Default::default()
    };
    let Ok(to_proof) = srgb.create_transform_8bit(MoxLayout::Rgb, proof, proof_layout, options)
    else {
        return false;
    };
    let Ok(to_srgb) = proof.create_transform_8bit(proof_layout, &srgb, MoxLayout::Rgb, options)
    else {
        return false;
    };
    let pixel_count = rgb.len() / 3;
    let Some(proof_len) = pixel_count.checked_mul(proof_channels) else {
        return false;
    };
    let mut proof_buffer = vec![0u8; proof_len];
    if to_proof.transform(rgb, &mut proof_buffer).is_err() {
        return false;
    }
    let mut simulated = vec![0u8; rgb.len()];
    if to_srgb.transform(&proof_buffer, &mut simulated).is_err() {
        return false;
    }
    if gamut_warning {
        for index in 0..pixel_count {
            let start = index * 3;
            let simulated_pixel = &simulated[index * 3..index * 3 + 3];
            let original_pixel = [rgb[start], rgb[start + 1], rgb[start + 2]];
            let output = gamut_warning_pixel(&original_pixel, simulated_pixel).unwrap_or([
                simulated_pixel[0],
                simulated_pixel[1],
                simulated_pixel[2],
            ]);
            rgb[start..start + 3].copy_from_slice(&output);
        }
    } else {
        rgb.copy_from_slice(&simulated);
    }
    true
}

/// Convert preview RGB pixels through a proof ICC profile and back to sRGB for simulation.
/// Returns false when the profile is invalid/unsupported or a transform cannot be built.
pub fn soft_proof_rgb_with_icc(rgb: &mut [u8], bytes: &[u8]) -> bool {
    soft_proof_rgb_with_icc_and_gamut(rgb, bytes, false)
}

/// Soft-proof preview with an optional approximate magenta gamut warning.
pub fn soft_proof_rgb_with_icc_and_gamut(
    rgb: &mut [u8],
    bytes: &[u8],
    gamut_warning: bool,
) -> bool {
    let Ok(profile) = MoxColorProfile::new_from_slice(bytes) else {
        return false;
    };
    soft_proof_rgb_with_profile_and_gamut(rgb, &profile, gamut_warning)
}

fn append_pdf_output_intent(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    intent_id: usize,
    profile_id: usize,
    profile: &[u8],
) {
    append_pdf_object(
        out,
        obj_offsets,
        intent_id,
        &format!(
            "<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB IEC61966-2.1) /Info (sRGB IEC61966-2.1) /DestOutputProfile {} 0 R >>",
            profile_id
        ),
    );
    obj_offsets.push(out.len());
    out.extend_from_slice(
        format!(
            "{} 0 obj\n<< /N 3 /Alternate /DeviceRGB /Length {} >>\nstream\n",
            profile_id,
            profile.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(profile);
    out.extend_from_slice(b"\nendstream\nendobj\n");
}

fn append_pdf_links(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    base_id: usize,
    links: &[PdfLinkAnnotation],
) {
    for (index, link) in links.iter().enumerate() {
        let action = match &link.target {
            PdfLinkTarget::Page(page_index) => {
                format!("/Dest [{} 0 R /Fit]", 3 + page_index)
            }
            PdfLinkTarget::PageAt { page_index, x, y } => {
                format!("/Dest [{} 0 R /XYZ {:.2} {:.2} null]", 3 + page_index, x, y)
            }
            PdfLinkTarget::Url(url) => {
                format!("/A << /S /URI /URI {} >>", PdfMetadata::pdf_string(url))
            }
        };
        append_pdf_object(
            out,
            obj_offsets,
            base_id + index,
            &format!(
                "<< /Type /Annot /Subtype /Link /Rect [{:.2} {:.2} {:.2} {:.2}] /Border [0 0 0] {} >>",
                link.rect[0],
                link.rect[1],
                link.rect[2],
                link.rect[3],
                action
            ),
        );
    }
}

impl PdfMetadata {
    fn from_options(opts: &PdfExportOptions) -> Self {
        Self {
            title: opts.metadata_title.clone(),
            author: opts.metadata_author.clone(),
            creator: opts.metadata_creator.clone(),
            tagged: opts.tagged,
            language: opts.tagged_language.clone(),
            bookmarks: Vec::new(),
            output_intent_icc: opts.custom_output_intent_icc.clone().or_else(|| {
                if opts.srgb_output_intent {
                    load_srgb_icc_profile()
                } else {
                    None
                }
            }),
            links: Vec::new(),
            named_destinations: Vec::new(),
        }
    }

    fn is_present(&self) -> bool {
        self.title.is_some() || self.author.is_some() || self.creator.is_some()
    }

    /// Language tag for the catalog `/Lang` entry. Blank values fall back to
    /// the documented default so a tagged PDF never gets an empty language.
    fn effective_language(&self) -> &str {
        let trimmed = self.language.as_deref().map(str::trim).unwrap_or("");
        if trimmed.is_empty() {
            DEFAULT_PDF_LANGUAGE
        } else {
            trimmed
        }
    }

    /// Info strings stay literal PDFDocEncoding/WinAnsi text for ASCII metadata
    /// (so tests and simple viewer searches see `(Title)`); non-ASCII values are
    /// emitted as UTF-16BE with a BOM (`<FEFF...>`) so Unicode metadata is not
    /// flattened to `?`.
    fn pdf_string(value: &str) -> String {
        if value.is_ascii() {
            format!("({})", escape_pdf_string(value))
        } else {
            let mut out = String::from("<FEFF");
            for unit in value.encode_utf16() {
                out.push_str(&format!("{:04X}", unit));
            }
            out.push('>');
            out
        }
    }

    fn info_dict(&self) -> String {
        let mut fields: Vec<String> = Vec::new();
        if let Some(title) = &self.title {
            fields.push(format!("/Title {}", Self::pdf_string(title)));
        }
        if let Some(author) = &self.author {
            fields.push(format!("/Author {}", Self::pdf_string(author)));
        }
        if let Some(creator) = &self.creator {
            fields.push(format!("/Creator {}", Self::pdf_string(creator)));
        }
        format!("<< {} >>", fields.join(" "))
    }

    /// Appends the `/Info` object (if any metadata is present) and returns its
    /// object id so the caller can add `/Info {id} 0 R` to the trailer.
    fn append_info_object(&self, out: &mut Vec<u8>, obj_offsets: &mut Vec<usize>) -> Option<usize> {
        if !self.is_present() {
            return None;
        }
        let obj_id = obj_offsets.len() + 1;
        obj_offsets.push(out.len());
        out.extend_from_slice(
            format!("{} 0 obj\n{}\nendobj\n", obj_id, self.info_dict()).as_bytes(),
        );
        Some(obj_id)
    }
}

fn trailer_info_field(info_id: Option<usize>) -> String {
    match info_id {
        Some(id) => format!(" /Info {} 0 R", id),
        None => String::new(),
    }
}

/// Appends the optional `/Info` object, xref table and trailer. Used by both
/// raster and vector builders so object numbering/metadata stay consistent.
fn finalize_pdf(mut out: Vec<u8>, mut obj_offsets: Vec<usize>, metadata: &PdfMetadata) -> Vec<u8> {
    let info_id = metadata.append_info_object(&mut out, &mut obj_offsets);
    let info_field = trailer_info_field(info_id);
    let xref_start = out.len();
    let total_objs = obj_offsets.len() + 1;
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total_objs).as_bytes());
    for off in obj_offsets {
        out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R{} >>\nstartxref\n{}\n%%EOF\n",
            total_objs, info_field, xref_start
        )
        .as_bytes(),
    );
    out
}

/// Structure role for a marked-content item or grouping element emitted by the
/// vector builder.
///
/// Text frames become `/P`, or one of the semantic heading roles (`/H1`..`/H6`,
/// `/Title`, `/Subtitle`) when their linked paragraph style names one. Tables
/// use the `/Table` -> `/TR` -> `/TH`/`/TD` hierarchy; pictures are `/Figure`.
/// Shapes, crop marks, table borders and decorative pictures are artifacts
/// instead of structure elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagRole {
    P,
    Figure,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Title,
    Subtitle,
    Table,
    Tr,
    Th,
    Td,
}

impl TagRole {
    fn name(self) -> &'static str {
        match self {
            Self::P => "P",
            Self::Figure => "Figure",
            Self::H1 => "H1",
            Self::H2 => "H2",
            Self::H3 => "H3",
            Self::H4 => "H4",
            Self::H5 => "H5",
            Self::H6 => "H6",
            Self::Title => "Title",
            Self::Subtitle => "Subtitle",
            Self::Table => "Table",
            Self::Tr => "TR",
            Self::Th => "TH",
            Self::Td => "TD",
        }
    }
}

/// Maps a paragraph style name to its semantic PDF structure role.
///
/// Only the style name is inspected: matching is case-insensitive, ignores
/// surrounding and internal whitespace, and accepts `Heading 1`, `heading 1`
/// and `heading1` for `/H1` (likewise 2..6). Bold/large layout properties
/// deliberately never promote a paragraph; an unlinked or differently named
/// style stays `/P`.
fn heading_role_for_style_name(name: &str) -> Option<TagRole> {
    let normalized: String = name
        .trim()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "title" => Some(TagRole::Title),
        "subtitle" => Some(TagRole::Subtitle),
        "heading1" => Some(TagRole::H1),
        "heading2" => Some(TagRole::H2),
        "heading3" => Some(TagRole::H3),
        "heading4" => Some(TagRole::H4),
        "heading5" => Some(TagRole::H5),
        "heading6" => Some(TagRole::H6),
        _ => None,
    }
}

/// Resolves a frame's linked paragraph style to a tag role. A missing style id
/// or a style whose name is not a known heading role falls back to `/P`.
fn paragraph_style_tag_role(doc: &PublisherDocument, paragraph_style_id: Option<u64>) -> TagRole {
    paragraph_style_id
        .and_then(|id| doc.text_styles.iter().find(|style| style.id == id))
        .and_then(|style| heading_role_for_style_name(&style.name))
        .unwrap_or(TagRole::P)
}

/// Tag role for a text frame. Rich/threaded continuation frames are resolved
/// through their story head, so they inherit the head frame's paragraph style
/// (matching the layout engine, which also takes the story's base style from
/// the head).
fn text_frame_tag_role(doc: &PublisherDocument, elem: &LayoutElement) -> TagRole {
    let paragraph_style_id = match &elem.payload {
        ElementPayload::TextFrame {
            paragraph_style_id, ..
        } => *paragraph_style_id,
        _ => None,
    };
    paragraph_style_tag_role(doc, paragraph_style_id)
}

/// One structure-tree node on a page. Leaf nodes own a marked-content item
/// (`mcid`); grouping nodes (`Table`, `TR`) own children. The node's index in
/// the page's node list is not the MCID: the PageTagger's `mcid_owners` maps
/// MCIDs to nodes. `parent` is a node index in the same page list and `None`
/// means the page's `Sect` element.
#[derive(Clone, Debug)]
struct TagRecord {
    role: TagRole,
    alt_text: Option<String>,
    mcid: Option<usize>,
    row_span: usize,
    col_span: usize,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// One page's tagging result: all structure nodes plus the ParentTree mapping
/// from MCID (index in `mcid_owners`) to the owning node.
#[derive(Clone, Debug, Default)]
struct PageTagData {
    nodes: Vec<TagRecord>,
    mcid_owners: Vec<usize>,
}

/// Per-page tagging sink threaded through the vector renderer.
///
/// When `enabled` is false (untagged vector, N-up and raster paths) every
/// method is a no-op, so the existing untagged content streams stay
/// byte-for-byte unchanged.
struct PageTagger {
    enabled: bool,
    nodes: Vec<TagRecord>,
    mcid_owners: Vec<usize>,
}

impl PageTagger {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            nodes: Vec::new(),
            mcid_owners: Vec::new(),
        }
    }

    fn push_node(
        &mut self,
        role: TagRole,
        alt_text: Option<String>,
        mcid: Option<usize>,
        row_span: usize,
        col_span: usize,
        parent: Option<usize>,
    ) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(TagRecord {
            role,
            alt_text,
            mcid,
            row_span,
            col_span,
            parent,
            children: Vec::new(),
        });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(idx);
        }
        idx
    }

    /// Starts a structure element / marked-content sequence and returns its
    /// structure-node index. No-op when tagging is disabled.
    fn begin(
        &mut self,
        out: &mut String,
        role: TagRole,
        alt_text: Option<String>,
    ) -> Option<usize> {
        if !self.enabled {
            return None;
        }
        let mcid = self.mcid_owners.len();
        let node = self.push_node(role, alt_text, Some(mcid), 1, 1, None);
        self.mcid_owners.push(node);
        out.push_str(&format!("/{} << /MCID {} >> BDC\n", role.name(), mcid));
        Some(node)
    }

    /// Starts a `/Table` grouping element. It owns no marked content; the
    /// individual cells do. Returns the table node index.
    fn begin_table(&mut self) -> Option<usize> {
        if !self.enabled {
            return None;
        }
        Some(self.push_node(TagRole::Table, None, None, 1, 1, None))
    }

    /// Starts a `/TR` grouping element as a child of `table`. One row is
    /// created for every logical table row, including rows whose cells are all
    /// covered by merges (those rows stay empty).
    fn begin_row(&mut self, table: Option<usize>) -> Option<usize> {
        if !self.enabled {
            return None;
        }
        let table = table?;
        Some(self.push_node(TagRole::Tr, None, None, 1, 1, Some(table)))
    }

    /// Starts a `/TH` or `/TD` cell element (child of `row`) and its marked
    /// content sequence, returning the cell node index. Every visible cell
    /// gets an MCID, including empty cells, so the ParentTree maps every MCID
    /// to exactly one cell.
    fn begin_cell(
        &mut self,
        out: &mut String,
        row: Option<usize>,
        role: TagRole,
        row_span: usize,
        col_span: usize,
    ) -> Option<usize> {
        if !self.enabled {
            return None;
        }
        let row = row?;
        debug_assert!(matches!(role, TagRole::Th | TagRole::Td));
        let mcid = self.mcid_owners.len();
        let node = self.push_node(role, None, Some(mcid), row_span, col_span, Some(row));
        self.mcid_owners.push(node);
        out.push_str(&format!("/{} << /MCID {} >> BDC\n", role.name(), mcid));
        Some(node)
    }

    fn end(&mut self, out: &mut String) {
        if self.enabled {
            out.push_str("EMC\n");
        }
    }

    /// Decorative/ink-only painting is wrapped in an artifact sequence so it
    /// never becomes a structure element.
    fn begin_artifact(&mut self, out: &mut String) {
        if self.enabled {
            out.push_str("/Artifact BMC\n");
        }
    }

    fn end_artifact(&mut self, out: &mut String) {
        self.end(out);
    }

    fn into_data(self) -> PageTagData {
        PageTagData {
            nodes: self.nodes,
            mcid_owners: self.mcid_owners,
        }
    }
}

/// Object layout of the tagged-PDF structure tree. Objects are appended after
/// the content streams, so every page/image/content object keeps the object id
/// it already had in the untagged output.
struct TaggedStructurePlan {
    page_count: usize,
    struct_tree_root_id: usize,
    document_id: usize,
    section_ids: Vec<usize>,
    element_ids: Vec<Vec<usize>>,
    parent_tree_id: usize,
}

impl TaggedStructurePlan {
    /// Assigns consecutive object ids starting at `first_object_id`:
    /// StructTreeRoot, Document, one Sect per exported page, one StructElem per
    /// structure node (text/figure leaves, and Table/TR/TH/TD nodes), then the
    /// ParentTree number tree.
    fn new(page_tags: &[PageTagData], first_object_id: usize) -> Self {
        let page_count = page_tags.len();
        let struct_tree_root_id = first_object_id;
        let document_id = first_object_id + 1;
        let section_ids: Vec<usize> = (0..page_count)
            .map(|page| first_object_id + 2 + page)
            .collect();
        let mut next_object_id = first_object_id + 2 + page_count;
        let mut element_ids: Vec<Vec<usize>> = Vec::with_capacity(page_count);
        for page in page_tags {
            let mut ids = Vec::with_capacity(page.nodes.len());
            for _ in &page.nodes {
                ids.push(next_object_id);
                next_object_id += 1;
            }
            element_ids.push(ids);
        }
        let parent_tree_id = next_object_id;
        Self {
            page_count,
            struct_tree_root_id,
            document_id,
            section_ids,
            element_ids,
            parent_tree_id,
        }
    }

    /// Object id the next object after the structure tree must use.
    fn next_object_id(&self) -> usize {
        self.parent_tree_id + 1
    }
}

/// Emits one indirect object and records its offset. Callers must emit objects
/// in ascending object-id order (the xref writer relies on offset index == id-1).
fn append_pdf_object(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    object_id: usize,
    body: &str,
) {
    debug_assert_eq!(
        obj_offsets.len() + 1,
        object_id,
        "PDF objects must be emitted in ascending id order"
    );
    obj_offsets.push(out.len());
    out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", object_id, body).as_bytes());
}

/// Emits the complete tagged structure tree (StructTreeRoot, Document, one Sect
/// per page, one StructElem per structure node, ParentTree number tree).
///
/// Every node with an MCID is written as `StructElem /K mcid`; grouping nodes
/// (`Table`, `TR`) instead list their children's object references in `/K`.
/// The ParentTree's page array is indexed by MCID and references the owning
/// leaf (`P`, heading, `Figure`, `TH`/`TD`); the page's `/StructParents` key is
/// the exported page index. Readers therefore resolve every MCID in the
/// content stream to exactly one structure element.
fn append_tagged_structure(
    out: &mut Vec<u8>,
    obj_offsets: &mut Vec<usize>,
    plan: &TaggedStructurePlan,
    page_tags: &[PageTagData],
    page_object_ids: &[usize],
) {
    debug_assert_eq!(page_tags.len(), plan.page_count);
    debug_assert_eq!(page_object_ids.len(), plan.page_count);

    // StructTreeRoot
    append_pdf_object(
        out,
        obj_offsets,
        plan.struct_tree_root_id,
        &format!(
            "<< /Type /StructTreeRoot /K [ {} 0 R ] /ParentTree {} 0 R /ParentTreeNextKey {} >>",
            plan.document_id, plan.parent_tree_id, plan.page_count
        ),
    );

    // Document element with one Sect per exported page, in page reading order.
    let section_refs = plan
        .section_ids
        .iter()
        .map(|id| format!("{} 0 R", id))
        .collect::<Vec<_>>()
        .join(" ");
    append_pdf_object(
        out,
        obj_offsets,
        plan.document_id,
        &format!(
            "<< /Type /StructElem /S /Document /P {} 0 R /K [ {} ] >>",
            plan.struct_tree_root_id, section_refs
        ),
    );

    // One Sect per page. Only top-level nodes (parent == None) are direct
    // children of the Sect; table rows/cells hang off their parent elements.
    for (page, &section_id) in plan.section_ids.iter().enumerate() {
        let element_refs = page_tags[page]
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.parent.is_none())
            .map(|(idx, _)| format!("{} 0 R", plan.element_ids[page][idx]))
            .collect::<Vec<_>>()
            .join(" ");
        let kids = if element_refs.is_empty() {
            String::new()
        } else {
            format!(" /K [ {} ]", element_refs)
        };
        append_pdf_object(
            out,
            obj_offsets,
            section_id,
            &format!(
                "<< /Type /StructElem /S /Sect /P {} 0 R /Pg {} 0 R{} >>",
                plan.document_id, page_object_ids[page], kids
            ),
        );
    }

    // One StructElem per structure node. /P is the owning parent element (or
    // the page Sect for top-level nodes), /Pg is the page object carrying
    // /StructParents, and /K is an integer MCID for leaves or child object
    // references for Table/TR containers. Table cells add the standard
    // /RowSpan and /ColSpan attributes when they merge several grid cells.
    for (page, page_tag) in page_tags.iter().enumerate() {
        for (node_idx, node) in page_tag.nodes.iter().enumerate() {
            let parent_id = node
                .parent
                .map(|parent| plan.element_ids[page][parent])
                .unwrap_or(plan.section_ids[page]);
            let alt = node
                .alt_text
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(|text| format!(" /Alt {}", PdfMetadata::pdf_string(text)))
                .unwrap_or_default();
            let attrs = if node.row_span > 1 || node.col_span > 1 {
                let mut attrs = String::from(" /A << /O /Table");
                if node.col_span > 1 {
                    attrs.push_str(&format!(" /ColSpan {}", node.col_span));
                }
                if node.row_span > 1 {
                    attrs.push_str(&format!(" /RowSpan {}", node.row_span));
                }
                attrs.push_str(" >>");
                attrs
            } else {
                String::new()
            };
            let kids = if let Some(mcid) = node.mcid {
                format!(" /K {}", mcid)
            } else if node.children.is_empty() {
                String::new()
            } else {
                let child_refs = node
                    .children
                    .iter()
                    .map(|&child| format!("{} 0 R", plan.element_ids[page][child]))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(" /K [ {} ]", child_refs)
            };
            append_pdf_object(
                out,
                obj_offsets,
                plan.element_ids[page][node_idx],
                &format!(
                    "<< /Type /StructElem /S /{} /P {} 0 R /Pg {} 0 R{}{}{} >>",
                    node.role.name(),
                    parent_id,
                    page_object_ids[page],
                    attrs,
                    kids,
                    alt
                ),
            );
        }
    }

    // ParentTree number tree: key = page's /StructParents value, value = array
    // indexed by MCID. Keys are the exported page indices, emitted in order.
    let mut nums = String::new();
    for (page, page_tag) in page_tags.iter().enumerate() {
        let refs = page_tag
            .mcid_owners
            .iter()
            .map(|&node_idx| format!("{} 0 R", plan.element_ids[page][node_idx]))
            .collect::<Vec<_>>()
            .join(" ");
        if refs.is_empty() {
            nums.push_str(&format!("{} [] ", page));
        } else {
            nums.push_str(&format!("{} [ {} ] ", page, refs));
        }
    }
    append_pdf_object(
        out,
        obj_offsets,
        plan.parent_tree_id,
        &format!("<< /Nums [ {}] >>", nums.trim_end()),
    );

    debug_assert_eq!(obj_offsets.len() + 1, plan.next_object_id());
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn cancelled_error() -> String {
    "Cancelled".to_string()
}

fn validate_export_options(opts: &PdfExportOptions) -> Result<(), String> {
    if let Some(q) = opts.jpeg_quality {
        if !(1..=100).contains(&q) {
            return Err(format!(
                "JPEG quality must be between 1 and 100 (got {})",
                q
            ));
        }
    }
    if opts.tagged && !opts.vector {
        return Err(
            "Tagged PDF requires the experimental Vector PDF option. Enable Vector PDF (or turn off Tagged PDF)."
                .to_string(),
        );
    }
    Ok(())
}

fn resolve_jpeg_quality(opts: &PdfExportOptions, dpi: f32) -> Result<u8, String> {
    validate_export_options(opts)?;
    Ok(opts
        .jpeg_quality
        .unwrap_or_else(|| jpeg_quality_for_dpi(dpi)))
}

/// Resolves and validates the single-page selection. `None` selects every page.
/// Returns page indices in the supplied order with duplicates removed. Empty or
/// out-of-range selections are rejected.
fn resolve_page_selection(
    doc: &PublisherDocument,
    page_indices: Option<&[usize]>,
) -> Result<Vec<usize>, String> {
    if doc.pages.is_empty() {
        return Err("No pages to export".to_string());
    }
    match page_indices {
        None => Ok((0..doc.pages.len()).collect()),
        Some(indices) => {
            if indices.is_empty() {
                return Err("Page selection is empty; select at least one page".to_string());
            }
            let mut seen = BTreeSet::new();
            let mut selected = Vec::with_capacity(indices.len());
            for &idx in indices {
                if idx >= doc.pages.len() {
                    return Err(format!(
                        "Selected page {} is out of range (document has {} page(s))",
                        idx + 1,
                        doc.pages.len()
                    ));
                }
                if seen.insert(idx) {
                    selected.push(idx);
                }
            }
            Ok(selected)
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct VectorImageKey {
    path: String,
    color_mode: ImageColorMode,
    adjustments_fingerprint: u64,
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
    if sanitize_print_dpi(dpi) > 300.0_f32 {
        100
    } else {
        96
    }
}

/// Encodes a top-down RGB buffer as JPEG, validating dimensions, length and
/// quality instead of silently ignoring encoder failures.
fn encode_rgb_jpeg(
    rgb: &[u8],
    width_px: u32,
    height_px: u32,
    quality: u8,
) -> Result<Vec<u8>, String> {
    if width_px == 0 || height_px == 0 {
        return Err("Raster image has zero width or height".to_string());
    }
    if !(1..=100).contains(&quality) {
        return Err(format!(
            "JPEG quality must be between 1 and 100 (got {})",
            quality
        ));
    }
    let expected = (width_px as usize)
        .checked_mul(height_px as usize)
        .and_then(|p| p.checked_mul(3))
        .ok_or_else(|| "Raster image dimensions overflow".to_string())?;
    if rgb.len() != expected {
        return Err(format!(
            "RGB buffer size mismatch: got {} bytes, expected {} ({}x{}x3)",
            rgb.len(),
            expected,
            width_px,
            height_px
        ));
    }
    let mut jpeg_bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, quality);
    encoder
        .encode(rgb, width_px, height_px, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encoding failed: {}", e))?;
    if jpeg_bytes.is_empty() {
        return Err("JPEG encoder produced no data".to_string());
    }
    Ok(jpeg_bytes)
}

fn rgb_to_grayscale_rgb(rgb: &mut [u8]) {
    for pixel in rgb.as_chunks_mut::<3>().0 {
        let luma = (0.2126_f32 * pixel[0] as f32
            + 0.7152_f32 * pixel[1] as f32
            + 0.0722_f32 * pixel[2] as f32)
            .round() as u8;
        pixel[0] = luma;
        pixel[1] = luma;
        pixel[2] = luma;
    }
}

/// Preview-only grayscale soft proof using the same luma conversion as grayscale PDF export.
pub fn grayscale_soft_proof_rgb(rgb: &mut [u8]) {
    rgb_to_grayscale_rgb(rgb);
}

/// Decodes, applies the colour mode, crops and flips an image into the
/// top-down RGB buffer needed by a vector PDF Image XObject.
fn load_cropped_rgb_image(
    path: &str,
    color_mode: ImageColorMode,
    adjustments: &ImageAdjustments,
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> Option<(usize, usize, Vec<u8>)> {
    let (orig_w, orig_h, mut rgba) = load_image_bytes(path)?;
    if orig_w == 0 || orig_h == 0 || rgba.len() < orig_w.saturating_mul(orig_h).saturating_mul(4) {
        return None;
    }
    crate::image_edit::apply_image_adjustments_to_pixels(&mut rgba, orig_w, orig_h, adjustments);
    apply_color_mode_to_pixels(&mut rgba, color_mode);

    let left_px = (crop.left.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
    let right_px = (crop.right.clamp(0.0, 0.9) * orig_w as f32).round() as usize;
    let top_px = (crop.top.clamp(0.0, 0.9) * orig_h as f32).round() as usize;
    let bottom_px = (crop.bottom.clamp(0.0, 0.9) * orig_h as f32).round() as usize;

    let x_start = left_px.min(orig_w.saturating_sub(1));
    let x_end = (orig_w.saturating_sub(right_px))
        .max(x_start + 1)
        .min(orig_w);
    let y_start = top_px.min(orig_h.saturating_sub(1));
    let y_end = (orig_h.saturating_sub(bottom_px))
        .max(y_start + 1)
        .min(orig_h);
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
            adjustments,
            ref crop,
            flip_h,
            flip_v,
            ..
        } = elem.payload
        {
            let key = VectorImageKey {
                path: path.clone(),
                color_mode,
                adjustments_fingerprint: adjustments.fingerprint(),
                crop_bits: [
                    crop.left.to_bits(),
                    crop.right.to_bits(),
                    crop.top.to_bits(),
                    crop.bottom.to_bits(),
                ],
                flip_h,
                flip_v,
            };
            if let Some(&obj_id) = key_to_obj.get(&key) {
                by_elem.insert(elem.id, obj_id);
                continue;
            }
            if let Some((w, h, rgb_bytes)) =
                load_cropped_rgb_image(path, color_mode, &adjustments, crop, flip_h, flip_v)
            {
                let obj_id = *next_obj_id;
                *next_obj_id += 1;
                images.push(PageImageInfo {
                    obj_id,
                    width_px: w,
                    height_px: h,
                    rgb_bytes,
                });
                key_to_obj.insert(key, obj_id);
                by_elem.insert(elem.id, obj_id);
            }
        }
    }
}

/// One N-up/booklet tile slot. Shared by raster rendering, vector rendering
/// and image page collection so all three agree on page mapping, positions,
/// creep and the effective gutter used for crop marks.
#[derive(Clone, Copy, Debug)]
struct NupSlotPlan {
    /// Document page shown in this slot; `None` = blank half/slot.
    page: Option<usize>,
    /// Index passed to `{#page}`/CSV token expansion. For Booklet this is the
    /// actual document page index; for MultipleCopies it is the running tile
    /// serial (existing behavior); other modes match the page index.
    text_idx: usize,
    tile_x: f32,
    tile_y: f32,
    /// Effective horizontal gutter between the two Booklet halves (can be
    /// negative when creep overlaps them); normal modes use `tile_gap_h`.
    gap_h: f32,
}

#[allow(clippy::too_many_arguments)]
fn nup_slot_plan(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    grid: &CalculatedTiledGrid,
    sides: &[BookletSide],
    sheet_idx: usize,
    row: usize,
    col: usize,
    cols: usize,
    tiles_per_sheet: usize,
    start_slot: usize,
) -> Option<NupSlotPlan> {
    if settings.layout_mode == PrintLayoutMode::Booklet {
        let side = sides.get(sheet_idx)?;
        let page = match col {
            0 => side.left,
            1 => side.right,
            _ => None,
        };
        let (creep_left, creep_right) = crate::imposition::booklet_creep_for_side(
            sheet_idx,
            sides.len(),
            settings.booklet_creep_pt,
        );
        let creep_x = if col == 0 { creep_left } else { creep_right };
        return Some(NupSlotPlan {
            page,
            text_idx: page.unwrap_or(0),
            tile_x: grid.start_x + (col as f32) * grid.step_x + creep_x,
            tile_y: grid.start_y + (row as f32) * grid.step_y,
            gap_h: creep_right - creep_left,
        });
    }

    let total_p = doc.pages.len();
    if total_p == 0 {
        return None;
    }
    let slot_idx = row * cols + col;
    let global_slot = sheet_idx
        .saturating_mul(tiles_per_sheet)
        .saturating_add(slot_idx);
    if global_slot < start_slot {
        return None;
    }
    let item_idx = global_slot - start_slot;
    let page: Option<usize> = match settings.layout_mode {
        PrintLayoutMode::OnePagePerSheet => {
            if sheet_idx < total_p {
                Some(sheet_idx)
            } else {
                None
            }
        }
        PrintLayoutMode::MultipleCopiesPerSheet => {
            if item_idx < settings.copies_count.max(1) {
                Some(settings.source_page_idx.min(total_p.saturating_sub(1)))
            } else {
                None
            }
        }
        PrintLayoutMode::MultiplePagesPerSheet => {
            if item_idx < total_p {
                Some(item_idx)
            } else {
                None
            }
        }
        // Booklet handled by the early return above.
        PrintLayoutMode::Booklet => None,
        // Mixed-size tiles use their own placement list, not the uniform grid.
        PrintLayoutMode::MixedTiles => None,
    };
    Some(NupSlotPlan {
        page,
        text_idx: item_idx,
        tile_x: grid.start_x + (col as f32) * grid.step_x,
        tile_y: grid.start_y + (row as f32) * grid.step_y,
        gap_h: settings.tile_gap_h,
    })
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
    let start_slot =
        (settings.start_row.clamp(1, rows) - 1) * cols + (settings.start_col.clamp(1, cols) - 1);
    let sides = if settings.layout_mode == PrintLayoutMode::Booklet {
        crate::imposition::booklet_sides(total_p)
    } else {
        Vec::new()
    };
    let mut pages = BTreeSet::new();
    for &sheet in target_sheets {
        for row in 0..rows {
            for col in 0..cols {
                let Some(plan) = nup_slot_plan(
                    doc,
                    settings,
                    grid,
                    &sides,
                    sheet,
                    row,
                    col,
                    cols,
                    tiles_per_sheet,
                    start_slot,
                ) else {
                    continue;
                };
                if let Some(p) = plan.page {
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
    /// Builds a raster PDF from JPEG page data with optional `/Info` metadata.
    /// `boxes` supplies the media and trim rectangles; N-up sheets pass a
    /// full-sheet box (trim == media) while single pages with crop marks pass a
    /// bleed-inclusive media box and a trim inset of `bleed`.
    fn make_multi_image_pdf_with_info(
        pages_data: &[RasterPagePdfData],
        boxes: PdfPageBoxes,
        metadata: &PdfMetadata,
    ) -> Result<Vec<u8>, String> {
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
        let next_free = 3 + 3 * num_pages;
        let outline_count = if metadata.bookmarks.is_empty() {
            0
        } else {
            metadata.bookmarks.len() + 1
        };
        let bookmark_root_id = if metadata.bookmarks.is_empty() {
            None
        } else {
            Some(next_free)
        };
        let output_intent_id = metadata
            .output_intent_icc
            .as_ref()
            .map(|_| next_free + outline_count);
        let profile_id = output_intent_id.map(|id| id + 1);
        let intent_count = if output_intent_id.is_some() { 2 } else { 0 };
        let link_base_id = next_free + outline_count + intent_count;
        let names_id = if metadata.named_destinations.is_empty() {
            None
        } else {
            Some(link_base_id + metadata.links.len())
        };
        let mut annots_by_page: Vec<Vec<usize>> = vec![Vec::new(); num_pages];
        for (index, link) in metadata.links.iter().enumerate() {
            if link.page_index < num_pages {
                annots_by_page[link.page_index].push(link_base_id + index);
            }
        }

        // 1: Catalog
        obj_offsets.push(out.len());
        if bookmark_root_id.is_some() || output_intent_id.is_some() || names_id.is_some() {
            let mut extra = String::new();
            if let Some(root_id) = bookmark_root_id {
                extra.push_str(&format!(" /Outlines {} 0 R", root_id));
            }
            if let Some(intent_id) = output_intent_id {
                extra.push_str(&format!(" /OutputIntents [{} 0 R]", intent_id));
            }
            if let Some(id) = names_id {
                extra.push_str(&format!(" /Names << /Dests {} 0 R >>", id));
            }
            out.extend_from_slice(
                format!(
                    "1 0 obj\n<< /Type /Catalog /Pages 2 0 R{} >>\nendobj\n",
                    extra
                )
                .as_bytes(),
            );
        } else {
            out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        }

        // 2: Pages tree
        let mut kids_refs = String::new();
        for i in 0..num_pages {
            kids_refs.push_str(&format!("{} 0 R ", 3 + i));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
                kids_refs, num_pages
            )
            .as_bytes(),
        );

        // Page objects: 3 .. (2 + num_pages)
        for i in 0..num_pages {
            let page_obj_id = 3 + i;
            let img_obj_id = 3 + num_pages + 2 * i;
            let content_obj_id = img_obj_id + 1;
            let annots = annots_by_page
                .get(i)
                .filter(|ids| !ids.is_empty())
                .map(|ids| {
                    let refs: String = ids.iter().map(|id| format!("{} 0 R ", id)).collect();
                    format!(" /Annots [ {}]", refs)
                })
                .unwrap_or_default();

            obj_offsets.push(out.len());
            out.extend_from_slice(format!(
                "{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media_w:.2} {media_h:.2}] /CropBox [0 0 {media_w:.2} {media_h:.2}] /TrimBox [{trim_x0:.2} {trim_y0:.2} {trim_x1:.2} {trim_y1:.2}] /BleedBox [0 0 {media_w:.2} {media_h:.2}] /Resources << /XObject << /Im1 {} 0 R >> >> /Contents {} 0 R{} >>\nendobj\n",
                page_obj_id, img_obj_id, content_obj_id, annots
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
            out.extend_from_slice(
                format!(
                    "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                    content_obj_id,
                    stream_ops.len(),
                    stream_ops
                )
                .as_bytes(),
            );
        }

        if let Some(root_id) = bookmark_root_id {
            append_pdf_bookmarks(&mut out, &mut obj_offsets, root_id, &metadata.bookmarks);
        }
        if let (Some(intent_id), Some(profile_id), Some(profile)) = (
            output_intent_id,
            profile_id,
            metadata.output_intent_icc.as_deref(),
        ) {
            append_pdf_output_intent(&mut out, &mut obj_offsets, intent_id, profile_id, profile);
        }
        if !metadata.links.is_empty() {
            append_pdf_links(&mut out, &mut obj_offsets, link_base_id, &metadata.links);
        }
        if let Some(id) = names_id {
            append_pdf_named_destinations(
                &mut out,
                &mut obj_offsets,
                id,
                &metadata.named_destinations,
            );
        }
        Ok(finalize_pdf(out, obj_offsets, metadata))
    }

    /// Backwards-compatible helper without `/Info` metadata.
    fn make_multi_image_pdf(
        pages_data: &[RasterPagePdfData],
        boxes: PdfPageBoxes,
    ) -> Result<Vec<u8>, String> {
        Self::make_multi_image_pdf_with_info(pages_data, boxes, &PdfMetadata::default())
    }

    #[allow(dead_code)]
    fn make_single_image_pdf(
        w_px: u32,
        h_px: u32,
        rgb_bytes: &[u8],
        page_w: f32,
        page_h: f32,
    ) -> Result<Vec<u8>, String> {
        let jpeg_bytes = encode_rgb_jpeg(rgb_bytes, w_px, h_px, 100)?;
        Self::make_multi_image_pdf(
            &[RasterPagePdfData {
                width_px: w_px,
                height_px: h_px,
                jpeg_bytes,
            }],
            PdfPageBoxes::full(page_w, page_h),
        )
    }

    /// Exports the document as a PDF.
    ///
    /// On Windows this is always a deterministic raster PDF (JPEG pages): every
    /// page must rasterize and encode successfully, otherwise an error is
    /// returned. It never silently drops a page and never switches to the
    /// vector fallback. Non-Windows builds use the vector builder.
    pub fn build_pdf_stream(
        doc: &PublisherDocument,
        include_crop_marks: bool,
        dpi: f32,
    ) -> Result<Vec<u8>, String> {
        let cancel = AtomicBool::new(false);
        let opts = PdfExportOptions::default();
        let mut noop = |_: usize, _: usize, _: &str| {};
        build_pdf_stream_with_options(doc, include_crop_marks, dpi, &opts, &cancel, &mut noop)
    }

    /// Backwards-compatible vector helper used by tests; all pages, no
    /// metadata, no progress/cancel.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn build_vector_pdf_stream(
        doc: &PublisherDocument,
        include_crop_marks: bool,
        boxes: PdfPageBoxes,
    ) -> Result<Vec<u8>, String> {
        let selection = (0..doc.pages.len()).collect::<Vec<_>>();
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        Self::build_vector_pdf_stream_selected(
            doc,
            include_crop_marks,
            boxes,
            &selection,
            &PdfMetadata::default(),
            &cancel,
            &mut noop,
        )
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn build_vector_pdf_stream_selected(
        doc: &PublisherDocument,
        include_crop_marks: bool,
        boxes: PdfPageBoxes,
        page_indices: &[usize],
        metadata: &PdfMetadata,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> Result<Vec<u8>, String> {
        boxes.validate()?;
        if doc.pages.is_empty() {
            return Err("No pages to export".to_string());
        }
        let page_dim = doc.format.dimensions_pt();
        if !page_dim.x.is_finite()
            || !page_dim.y.is_finite()
            || page_dim.x <= 0.0_f32
            || page_dim.y <= 0.0_f32
        {
            return Err("Page dimensions are invalid (must be finite and positive)".to_string());
        }
        let bleed = boxes.trim_x0;
        let media_w = boxes.media_w;
        let media_h = boxes.media_h;
        let trim_x0 = boxes.trim_x0;
        let trim_y0 = boxes.trim_y0;
        let trim_x1 = boxes.trim_x1;
        let trim_y1 = boxes.trim_y1;
        if page_indices.is_empty() {
            return Err("No pages selected to export".to_string());
        }
        for &p_idx in page_indices {
            if p_idx >= doc.pages.len() {
                return Err(format!(
                    "Selected page {} is out of range (document has {} page(s))",
                    p_idx + 1,
                    doc.pages.len()
                ));
            }
        }
        let page_count = page_indices.len();
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(0, page_count, "Preparing PDF");

        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n");
        out.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
        let mut obj_offsets = Vec::new();

        // Object 1 (the catalog) is emitted after the page contents have been
        // rendered, so a tagged build can reference its StructTreeRoot id.

        let mut next_obj_id = 3 + page_count;

        // The master page is always part of the printed output. Images are
        // deduplicated by (path, colour mode, crop, flip) so repeated frames
        // share one XObject and the content stream maps ElementId -> obj_id.
        // Only images from the selected pages (plus master) are embedded.
        let mut images: Vec<PageImageInfo> = Vec::new();
        let mut image_by_elem: HashMap<ElementId, usize> = HashMap::new();
        let mut key_to_obj: HashMap<VectorImageKey, usize> = HashMap::new();
        collect_vector_images(
            doc,
            doc.master_page.elements.values().chain(
                page_indices
                    .iter()
                    .filter_map(|&p| doc.pages.get(p))
                    .flat_map(|p| p.elements.values()),
            ),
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

        // Render every selected page's content first. Tagged builds need the
        // exact per-page MCID list before they can assign structure-tree object
        // ids; untagged builds stay identical because PageTagger is a no-op.
        let tagging = metadata.tagged;
        let mut page_contents: Vec<String> = Vec::with_capacity(page_count);
        let mut page_tag_data: Vec<PageTagData> = Vec::with_capacity(page_count);
        for (out_idx, &p_idx) in page_indices.iter().enumerate() {
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
            let page = doc
                .pages
                .get(p_idx)
                .ok_or_else(|| format!("Selected page {} is out of range", p_idx + 1))?;

            let mut stream_ops = String::new();
            stream_ops.push_str("q\n");
            if include_crop_marks && bleed > 0.0_f32 {
                if tagging {
                    stream_ops.push_str("/Artifact BMC\n");
                }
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
                if tagging {
                    stream_ops.push_str("EMC\n");
                }
            }

            let mut tagger = PageTagger::new(tagging);
            // Keep the original document page index for {#page}/{#total}/CSV
            // token expansion even when only a subset/order is exported.
            Self::render_page_elements_to_pdf(
                doc,
                page,
                p_idx,
                page_dim,
                &image_by_elem,
                &mut stream_ops,
                &mut tagger,
            );
            stream_ops.push_str("Q\n");
            page_contents.push(stream_ops);
            page_tag_data.push(tagger.into_data());
            progress(out_idx + 1, page_count, "Rendering pages");
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(page_count, page_count, "Finalizing PDF");

        // Tagged builds append the structure tree after the content streams, so
        // image and content object ids stay identical to the untagged build.
        let structure_plan = if tagging {
            Some(TaggedStructurePlan::new(&page_tag_data, next_obj_id))
        } else {
            None
        };
        let next_free = structure_plan
            .as_ref()
            .map(TaggedStructurePlan::next_object_id)
            .unwrap_or(next_obj_id);
        let outline_count = if metadata.bookmarks.is_empty() {
            0
        } else {
            metadata.bookmarks.len() + 1
        };
        let bookmark_root_id = if metadata.bookmarks.is_empty() {
            None
        } else {
            Some(next_free)
        };
        let output_intent_id = metadata
            .output_intent_icc
            .as_ref()
            .map(|_| next_free + outline_count);
        let profile_id = output_intent_id.map(|id| id + 1);
        let intent_count = if output_intent_id.is_some() { 2 } else { 0 };
        let link_base_id = next_free + outline_count + intent_count;
        let names_id = if metadata.named_destinations.is_empty() {
            None
        } else {
            Some(link_base_id + metadata.links.len())
        };
        let mut annots_by_page: Vec<Vec<usize>> = vec![Vec::new(); page_count];
        for (index, link) in metadata.links.iter().enumerate() {
            if link.page_index < page_count {
                annots_by_page[link.page_index].push(link_base_id + index);
            }
        }

        // 1: Catalog
        obj_offsets.push(out.len());
        let outline_entry = bookmark_root_id
            .map(|id| format!(" /Outlines {} 0 R", id))
            .unwrap_or_default();
        let output_intent_entry = output_intent_id
            .map(|id| format!(" /OutputIntents [{} 0 R]", id))
            .unwrap_or_default();
        let names_entry = names_id
            .map(|id| format!(" /Names << /Dests {} 0 R >>", id))
            .unwrap_or_default();
        let extra_catalog_entries =
            format!("{}{}{}", outline_entry, output_intent_entry, names_entry);
        let catalog_body = match &structure_plan {
            Some(plan) => format!(
                "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /Lang {} /ViewerPreferences << /DisplayDocTitle true >> /StructTreeRoot {} 0 R{} >>",
                PdfMetadata::pdf_string(metadata.effective_language()),
                plan.struct_tree_root_id,
                extra_catalog_entries
            ),
            None => format!(
                "<< /Type /Catalog /Pages 2 0 R{} >>",
                extra_catalog_entries
            ),
        };
        out.extend_from_slice(format!("1 0 obj\n{}\nendobj\n", catalog_body).as_bytes());

        // 2: Pages tree
        let mut kids_refs = String::new();
        for p in 0..page_count {
            kids_refs.push_str(&format!("{} 0 R ", 3 + p));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
                kids_refs, page_count
            )
            .as_bytes(),
        );

        // Emit Page objects (3 .. 3 + page_count). Tagged pages declare their
        // ParentTree key (/StructParents) and use structure-order tab order.
        for (idx, content_obj_id) in page_content_obj_ids.iter().enumerate() {
            let page_obj_id = 3 + idx;
            let content_obj_id = *content_obj_id;
            let tagging_attrs = if structure_plan.is_some() {
                format!(" /StructParents {idx} /Tabs /S")
            } else {
                String::new()
            };
            let annots = annots_by_page
                .get(idx)
                .filter(|ids| !ids.is_empty())
                .map(|ids| {
                    let refs: String = ids.iter().map(|id| format!("{} 0 R ", id)).collect();
                    format!(" /Annots [ {}]", refs)
                })
                .unwrap_or_default();
            let page_attrs = format!("{}{}", tagging_attrs, annots);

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
>> {xobject_dict}>> /Contents {} 0 R{} >>\nendobj\n",
                page_obj_id, content_obj_id, page_attrs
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

        // Emit Page Content Streams (rendered above, in page order).
        for (out_idx, content_obj_id) in page_content_obj_ids.iter().enumerate() {
            let stream_ops = &page_contents[out_idx];
            obj_offsets.push(out.len());
            out.extend_from_slice(
                format!(
                    "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                    content_obj_id,
                    stream_ops.len(),
                    stream_ops
                )
                .as_bytes(),
            );
        }

        // Tagged only: structure tree and ParentTree after the content objects.
        if let Some(plan) = &structure_plan {
            let page_object_ids: Vec<usize> = (0..page_count).map(|p| 3 + p).collect();
            append_tagged_structure(
                &mut out,
                &mut obj_offsets,
                plan,
                &page_tag_data,
                &page_object_ids,
            );
        }

        if let Some(root_id) = bookmark_root_id {
            append_pdf_bookmarks(&mut out, &mut obj_offsets, root_id, &metadata.bookmarks);
        }
        if let (Some(intent_id), Some(profile_id), Some(profile)) = (
            output_intent_id,
            profile_id,
            metadata.output_intent_icc.as_deref(),
        ) {
            append_pdf_output_intent(&mut out, &mut obj_offsets, intent_id, profile_id, profile);
        }
        if !metadata.links.is_empty() {
            append_pdf_links(&mut out, &mut obj_offsets, link_base_id, &metadata.links);
        }
        if let Some(id) = names_id {
            append_pdf_named_destinations(
                &mut out,
                &mut obj_offsets,
                id,
                &metadata.named_destinations,
            );
        }
        Ok(finalize_pdf(out, obj_offsets, metadata))
    }
    fn render_page_elements_to_pdf(
        doc: &PublisherDocument,
        page: &DocumentPage,
        idx: usize,
        page_dim: egui::Vec2,
        images_by_elem: &HashMap<ElementId, usize>,
        stream_ops: &mut String,
        tags: &mut PageTagger,
    ) {
        // The master page is always part of the printed output; the UI's
        // "show master" toggle is view-only.
        let story_scope = crate::text_story::StoryScope::new(doc);
        for elem in doc
            .master_page
            .elements
            .values()
            .chain(page.elements.values())
        {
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
                    cos,
                    sin,
                    -sin,
                    cos,
                    cx - (cos * cx - sin * cy),
                    cy - (sin * cx + cos * cy)
                ));
            }

            if let ElementPayload::TextFrame {
                text,
                style,
                text_path: Some(path_settings),
                ..
            } = &elem.payload
            {
                let display_text = doc.format_text_for_page(text, idx);
                if !display_text.trim().is_empty() {
                    if let Some(layout) = crate::curved_text::layout_text_path(
                        &display_text,
                        style,
                        path_settings,
                        elem.width,
                        elem.height,
                    ) {
                        tags.begin(stream_ops, text_frame_tag_role(doc, elem), None);
                        stream_ops.push_str("q\n");
                        let center_x = elem.x + elem.width * 0.5_f32;
                        let center_y = pdf_y + elem.height * 0.5_f32;
                        let family = vector_font_family(&style.font_family);
                        let font_tag = vector_font_tag(family, style.bold, style.italic);
                        let tr = style.color[0] as f32 / 255.0_f32;
                        let tg = style.color[1] as f32 / 255.0_f32;
                        let tb = style.color[2] as f32 / 255.0_f32;
                        for glyph in &layout.glyphs {
                            let px = center_x + glyph.baseline.0;
                            let py = center_y - glyph.baseline.1;
                            append_vector_curved_glyph(
                                stream_ops,
                                glyph.ch,
                                px,
                                py,
                                glyph.angle_rad,
                                font_tag,
                                layout.font_size,
                                style,
                                tr,
                                tg,
                                tb,
                            );
                        }
                        stream_ops.push_str("Q\n");
                        tags.end(stream_ops);
                    }
                }
                if is_rotated {
                    stream_ops.push_str("Q\n");
                }
                continue;
            }

            // Rich/threaded text: resolve the story for this frame and bypass
            // the legacy TextFrame path. On resolution failure fall back safely.
            let own_elements = story_scope.frame_elements(elem.id);
            if renders_with_rich_path(elem)
                || own_elements
                    .map(|map| crate::text_story::page_has_text_wrap_obstacles(doc, map))
                    .unwrap_or(false)
            {
                let measurer = Base14RichTextMeasurer;
                if let Some(story) = story_scope.layout_frame(idx, elem.id, &measurer) {
                    // A continuation frame renders its story slice and shows
                    // the story head's paragraph style; tag it with the head's
                    // semantic role so heading levels survive threading.
                    let head = story_scope.element(story.head_id).unwrap_or(elem);
                    tags.begin(stream_ops, text_frame_tag_role(doc, head), None);
                    append_rich_text_frame_pdf(stream_ops, elem, &story, pdf_y);
                    tags.end(stream_ops);
                    if is_rotated {
                        stream_ops.push_str("Q\n");
                    }
                    continue;
                }
            }

            match &elem.payload {
                ElementPayload::Shape {
                    kind,
                    fill,
                    stroke,
                    shadow,
                } => {
                    let overlay = doc.shape_overlays.get(&elem.id).copied();
                    let fill_value = overlay
                        .map(|effect| effect.apply_fill(*fill))
                        .unwrap_or(*fill);
                    let fill = &fill_value;
                    let stroke_value = overlay
                        .map(|effect| effect.apply_stroke(*stroke))
                        .unwrap_or(*stroke);
                    let stroke = &stroke_value;
                    // Shapes (and their drop shadows) are painting-only; they are
                    // artifacts so they never become structure elements.
                    tags.begin_artifact(stream_ops);
                    // Shape Drop Shadow in PDF
                    if shadow.enabled {
                        let sx = elem.x + shadow.offset_x;
                        let sy = pdf_y - shadow.offset_y;
                        let sr = shadow.color[0] as f32 / 255.0_f32;
                        let sg = shadow.color[1] as f32 / 255.0_f32;
                        let sb = shadow.color[2] as f32 / 255.0_f32;
                        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", sr, sg, sb));
                        match kind {
                            ShapeKind::Rectangle { corner_radius }
                            | ShapeKind::RoundedRect { corner_radius } => {
                                let max_r = (elem.width * 0.5_f32).min(elem.height * 0.5_f32);
                                let r = (*corner_radius).min(max_r).max(0.0_f32);
                                if r <= 0.5_f32 {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} {:.2} {:.2} re f\n",
                                        sx, sy, elem.width, elem.height
                                    ));
                                } else {
                                    let k = 0.552_284_8_f32 * r;
                                    stream_ops.push_str(&format!("{:.2} {:.2} m ", sx + r, sy));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} l ",
                                        sx + elem.width - r,
                                        sy
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                        sx + elem.width - r + k,
                                        sy,
                                        sx + elem.width,
                                        sy + r - k,
                                        sx + elem.width,
                                        sy + r
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} l ",
                                        sx + elem.width,
                                        sy + elem.height - r
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                        sx + elem.width,
                                        sy + elem.height - r + k,
                                        sx + elem.width - r + k,
                                        sy + elem.height,
                                        sx + elem.width - r,
                                        sy + elem.height
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} l ",
                                        sx + r,
                                        sy + elem.height
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                        sx + r - k,
                                        sy + elem.height,
                                        sx,
                                        sy + elem.height - r + k,
                                        sx,
                                        sy + elem.height - r
                                    ));
                                    stream_ops.push_str(&format!("{:.2} {:.2} l ", sx, sy + r));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h f\n",
                                        sx,
                                        sy + r - k,
                                        sx + r - k,
                                        sy,
                                        sx + r,
                                        sy
                                    ));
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

                    if let Some(path) = &elem.vector_path {
                        if path.nodes.len() >= 2 {
                            for (index, node) in path.nodes.iter().enumerate() {
                                let op = if index == 0 { "m" } else { "l" };
                                let px = elem.x + node.x.clamp(0.0_f32, 1.0_f32) * elem.width;
                                let py = pdf_y
                                    + elem.height * (1.0_f32 - node.y.clamp(0.0_f32, 1.0_f32));
                                stream_ops.push_str(&format!("{:.2} {:.2} {} ", px, py, op));
                            }
                            if path.closed {
                                stream_ops.push_str("h ");
                            }
                            let paint = if has_fill && stroke.width > 0.0_f32 {
                                "B\n"
                            } else if has_fill {
                                "f\n"
                            } else if stroke.width > 0.0_f32 {
                                "S\n"
                            } else {
                                ""
                            };
                            stream_ops.push_str(paint);
                            if !pdf_dash.is_empty() {
                                stream_ops.push_str("[] 0 d\n");
                            }
                            tags.end_artifact(stream_ops);
                            if is_rotated {
                                stream_ops.push_str("Q\n");
                            }
                            continue;
                        }
                    }

                    match kind {
                        ShapeKind::Rectangle { corner_radius }
                        | ShapeKind::RoundedRect { corner_radius } => {
                            let max_r = (elem.width * 0.5_f32).min(elem.height * 0.5_f32);
                            let r = (*corner_radius).min(max_r).max(0.0_f32);
                            if r <= 0.5_f32 {
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} re ",
                                    elem.x, pdf_y, elem.width, elem.height
                                ));
                            } else {
                                let x = elem.x;
                                let y = pdf_y;
                                let w = elem.width;
                                let h = elem.height;
                                let k = 0.552_284_8_f32 * r;
                                stream_ops.push_str(&format!("{:.2} {:.2} m ", x + r, y));
                                stream_ops.push_str(&format!("{:.2} {:.2} l ", x + w - r, y));
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                    x + w - r + k,
                                    y,
                                    x + w,
                                    y + r - k,
                                    x + w,
                                    y + r
                                ));
                                stream_ops.push_str(&format!("{:.2} {:.2} l ", x + w, y + h - r));
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                    x + w,
                                    y + h - r + k,
                                    x + w - r + k,
                                    y + h,
                                    x + w - r,
                                    y + h
                                ));
                                stream_ops.push_str(&format!("{:.2} {:.2} l ", x + r, y + h));
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                    x + r - k,
                                    y + h,
                                    x,
                                    y + h - r + k,
                                    x,
                                    y + h - r
                                ));
                                stream_ops.push_str(&format!("{:.2} {:.2} l ", x, y + r));
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ",
                                    x,
                                    y + r - k,
                                    x + r - k,
                                    y,
                                    x + r,
                                    y
                                ));
                            }
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Triangle => {
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h ",
                                elem.x + elem.width * 0.5_f32,
                                pdf_y + elem.height,
                                elem.x,
                                pdf_y,
                                elem.x + elem.width,
                                pdf_y
                            ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::RightTriangle => {
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h ",
                                elem.x,
                                pdf_y + elem.height,
                                elem.x + elem.width,
                                pdf_y,
                                elem.x,
                                pdf_y
                            ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Diamond => {
                            let cx = elem.x + elem.width * 0.5_f32;
                            let cy = pdf_y + elem.height * 0.5_f32;
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                cx,
                                pdf_y + elem.height,
                                elem.x + elem.width,
                                cy,
                                cx,
                                pdf_y,
                                elem.x,
                                cy
                            ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Trapezoid => {
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                elem.x + elem.width * 0.2,
                                pdf_y + elem.height,
                                elem.x + elem.width * 0.8,
                                pdf_y + elem.height,
                                elem.x + elem.width,
                                pdf_y,
                                elem.x,
                                pdf_y
                            ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Parallelogram => {
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h ",
                                elem.x + elem.width * 0.25,
                                pdf_y + elem.height,
                                elem.x + elem.width,
                                pdf_y + elem.height,
                                elem.x + elem.width * 0.75,
                                pdf_y,
                                elem.x,
                                pdf_y
                            ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Star4 | ShapeKind::Star5 | ShapeKind::Star6 => {
                            let points = match kind {
                                ShapeKind::Star4 => 4,
                                ShapeKind::Star5 => 5,
                                _ => 6,
                            };
                            let rx = elem.width * 0.5;
                            let ry = elem.height * 0.5;
                            let cx = elem.x + rx;
                            let cy = pdf_y + ry;
                            let inner_ratio = if points == 4 {
                                0.38
                            } else if points == 5 {
                                0.382
                            } else {
                                0.55
                            };
                            let total = points * 2;
                            for i in 0..total {
                                let ang = (i as f32) * (std::f32::consts::TAU / total as f32)
                                    - std::f32::consts::FRAC_PI_2;
                                let r_mult = if i % 2 == 0 { 1.0 } else { inner_ratio };
                                let px = cx + ang.cos() * rx * r_mult;
                                let py = cy + ang.sin() * ry * r_mult;
                                let op = if i == 0 { "m" } else { "l" };
                                stream_ops.push_str(&format!("{:.2} {:.2} {} ", px, py, op));
                            }
                            stream_ops.push_str("h ");
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }

                            // Top cap ellipse
                            stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c h ",
                                    cx + rx, cy_top,
                                    cx + rx, cy_top + ky, cx + kx, cy_top + ry, cx, cy_top + ry,
                                    cx - kx, cy_top + ry, cx - rx, cy_top + ky, cx - rx, cy_top,
                                    cx - rx, cy_top - ky, cx - kx, cy_top - ry, cx, cy_top - ry,
                                    cx + kx, cy_top - ry, cx + rx, cy_top - ky, cx + rx, cy_top
                                ));
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            let start_p =
                                (x + beziers[0].0 .0 * w, y + (1.0 - beziers[0].0 .1) * h);
                            stream_ops.push_str(&format!("{:.2} {:.2} m ", start_p.0, start_p.1));
                            for &(_, p1, p2, p3) in beziers {
                                let cp1 = (x + p1.0 * w, y + (1.0 - p1.1) * h);
                                let cp2 = (x + p2.0 * w, y + (1.0 - p2.1) * h);
                                let ep = (x + p3.0 * w, y + (1.0 - p3.1) * h);
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                                    cp1.0, cp1.1, cp2.0, cp2.1, ep.0, ep.1
                                ));
                            }
                            stream_ops.push_str("h ");
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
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
                            if has_fill {
                                stream_ops.push_str("B\n");
                            } else {
                                stream_ops.push_str("S\n");
                            }
                        }
                        ShapeKind::Line
                        | ShapeKind::Arrow
                        | ShapeKind::ArrowLeft
                        | ShapeKind::DoubleArrow
                        | ShapeKind::DimensionLine
                        | ShapeKind::OrthogonalConnector => {
                            if matches!(kind, ShapeKind::OrthogonalConnector) {
                                if let Some(route) =
                                    crate::connectors::smart_connector_route(doc, elem)
                                {
                                    for (index, point) in route.iter().enumerate() {
                                        let op = if index == 0 { "m" } else { "l" };
                                        stream_ops.push_str(&format!(
                                            "{:.2} {:.2} {} ",
                                            point.x,
                                            page_dim.y - point.y,
                                            op
                                        ));
                                    }
                                    stream_ops.push_str("S\n");
                                } else {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        elem.x,
                                        pdf_y,
                                        elem.x + elem.width,
                                        pdf_y + elem.height
                                    ));
                                }
                            } else {
                                stream_ops.push_str(&format!(
                                    "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                    elem.x,
                                    pdf_y,
                                    elem.x + elem.width,
                                    pdf_y + elem.height
                                ));
                            }
                        }
                    }
                    if !pdf_dash.is_empty() {
                        stream_ops.push_str("[] 0 d\n");
                    }
                    tags.end_artifact(stream_ops);
                }
                ElementPayload::TextFrame {
                    text,
                    style,
                    columns,
                    column_gutter_pt,
                    vertical_align,
                    padding_pt,
                    ..
                } => {
                    let display_text = doc.format_text_for_page(text, idx);
                    if !display_text.trim().is_empty() {
                        tags.begin(stream_ops, text_frame_tag_role(doc, elem), None);
                        // Clip text to the frame so overset text cannot spill
                        // outside the frame in the vector fallback either.
                        stream_ops.push_str(&format!(
                            "q\n{:.2} {:.2} {:.2} {:.2} re W n\n",
                            elem.x, pdf_y, elem.width, elem.height
                        ));
                        let tr = style.color[0] as f32 / 255.0_f32;
                        let tg = style.color[1] as f32 / 255.0_f32;
                        let tb = style.color[2] as f32 / 255.0_f32;

                        let family = vector_font_family(&style.font_family);
                        let font_tag = vector_font_tag(family, style.bold, style.italic);
                        let measurer = Base14TextMeasurer::from_style(style);
                        let layout_input = text_frame_layout_input(
                            &display_text,
                            elem,
                            style,
                            *columns,
                            *column_gutter_pt,
                            *padding_pt,
                        );
                        let (layout, meta) = layout_text_with_meta(&layout_input, &measurer);
                        let pad = layout_input.padding();
                        let col_count = layout_input.resolved_columns();
                        let col_w = layout_input.column_width();
                        let content_h = layout_input.content_height();
                        let font_size = layout.font_size;
                        let col_heights = text_column_heights(&layout.lines, col_count, pad[0]);
                        let justify_flags = if style.align == HorizontalAlign::Justified {
                            justified_line_flags(&layout.lines, &meta, col_count, col_w)
                        } else {
                            Vec::new()
                        };

                        for (c, &used_height) in col_heights.iter().enumerate() {
                            let has_lines = layout
                                .lines
                                .iter()
                                .any(|line| line.column == c && !line.text.is_empty());
                            if !has_lines {
                                continue;
                            }
                            let v_shift =
                                text_vertical_shift(*vertical_align, content_h, used_height);
                            for (line_idx, line) in layout.lines.iter().enumerate() {
                                if line.column != c || line.text.is_empty() {
                                    continue;
                                }
                                let pos_x = elem.x
                                    + line.x
                                    + text_align_offset(style.align, col_w, line.width);
                                let line_top = line.y + v_shift;
                                let baseline_y =
                                    pdf_y + elem.height - line_top - font_size * 0.78_f32;
                                let justified =
                                    justify_flags.get(line_idx).copied().unwrap_or(false);
                                if justified {
                                    if let Some(placements) =
                                        justify_line_words(&line.text, col_w, |t| {
                                            measurer.measure_width(t, font_size)
                                        })
                                    {
                                        for (word, offset) in &placements {
                                            append_vector_text_run(
                                                stream_ops,
                                                word,
                                                pos_x + offset,
                                                baseline_y,
                                                font_tag,
                                                font_size,
                                                style,
                                                tr,
                                                tg,
                                                tb,
                                            );
                                        }
                                        // Canvas bridges justified underlines/strikes
                                        // across the stretched gaps, so span the column.
                                        append_vector_text_decorations(
                                            stream_ops, pos_x, col_w, baseline_y, font_size, style,
                                            tr, tg, tb,
                                        );
                                        continue;
                                    }
                                }
                                append_vector_text_run(
                                    stream_ops, &line.text, pos_x, baseline_y, font_tag, font_size,
                                    style, tr, tg, tb,
                                );
                                append_vector_text_decorations(
                                    stream_ops, pos_x, line.width, baseline_y, font_size, style,
                                    tr, tg, tb,
                                );
                            }
                        }
                        stream_ops.push_str("Q\n");
                        tags.end(stream_ops);
                    }
                }
                ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    col_widths,
                    row_heights,
                    cell_padding_pt,
                    border_color,
                    border_width,
                    header_rows,
                    header_fill,
                    alt_row_fill,
                    merged_cells,
                    cell_formats,
                    ..
                } => {
                    // Table tagging: /Table -> one /TR per row -> one /TH or
                    // /TD per visible cell. The table's outer border is
                    // painting only, so it is an artifact; each cell's fill,
                    // border and text live inside that cell's marked content.
                    tags.begin_artifact(stream_ops);
                    let sw = border_width.max(0.5_f32);
                    let sr = border_color[0] as f32 / 255.0_f32;
                    let sg = border_color[1] as f32 / 255.0_f32;
                    let sb = border_color[2] as f32 / 255.0_f32;
                    stream_ops.push_str(&format!("{:.2} w {:.3} {:.3} {:.3} RG\n", sw, sr, sg, sb));
                    stream_ops.push_str(&format!(
                        "{:.2} {:.2} {:.2} {:.2} re S\n",
                        elem.x, pdf_y, elem.width, elem.height
                    ));
                    tags.end_artifact(stream_ops);

                    let eff_cols = (*cols).clamp(1, 512);
                    let eff_rows = (*rows).clamp(1, 512);
                    let eff_col_w: Vec<f32> = if col_widths.len() == eff_cols {
                        col_widths.clone()
                    } else {
                        vec![elem.width / (eff_cols as f32).max(1.0); eff_cols]
                    };
                    let eff_row_h: Vec<f32> = if row_heights.len() == eff_rows {
                        row_heights.clone()
                    } else {
                        vec![elem.height / (eff_rows as f32).max(1.0); eff_rows]
                    };
                    let col_scale = elem.width / eff_col_w.iter().sum::<f32>().max(1.0_f32);
                    let row_scale = elem.height / eff_row_h.iter().sum::<f32>().max(1.0_f32);
                    let scaled_w: Vec<f32> = eff_col_w.iter().map(|w| w * col_scale).collect();
                    let scaled_h: Vec<f32> = eff_row_h.iter().map(|h| h * row_scale).collect();
                    let mut col_x: Vec<f32> = Vec::with_capacity(eff_cols + 1);
                    let mut cx_acc = elem.x;
                    col_x.push(cx_acc);
                    for w in &scaled_w {
                        cx_acc += *w;
                        col_x.push(cx_acc);
                    }
                    let mut row_top: Vec<f32> = Vec::with_capacity(eff_rows + 1);
                    let mut ry_acc = pdf_y + elem.height;
                    row_top.push(ry_acc);
                    for h in &scaled_h {
                        ry_acc -= *h;
                        row_top.push(ry_acc);
                    }

                    let table_tag = tags.begin_table();
                    let row_tags: Vec<Option<usize>> =
                        (0..eff_rows).map(|_| tags.begin_row(table_tag)).collect();
                    // `header_rows` is the persisted semantic header count.
                    // Legacy tables created before that field existed store 0
                    // but still mark row 0 with `header_fill`; for those the
                    // first row is the header. A table with neither stays all
                    // data cells.
                    let effective_header_rows = if *header_rows > 0 {
                        (*header_rows).min(eff_rows)
                    } else if header_fill.is_some() {
                        1
                    } else {
                        0
                    };

                    for cell in visible_cells(eff_rows, eff_cols, merged_cells) {
                        let r = cell.row;
                        let c = cell.col;
                        let r_end = (r + cell.row_span).min(eff_rows);
                        let c_end = (c + cell.col_span).min(eff_cols);
                        if r >= r_end || c >= c_end {
                            continue;
                        }
                        let cur_x = col_x[c];
                        let right_x = col_x[c_end];
                        let cur_w = (right_x - cur_x).max(1.0_f32);
                        let top_y = row_top[r];
                        let cur_y = row_top[r_end];
                        let cur_h = (top_y - cur_y).max(1.0_f32);
                        let cell_role = if r < effective_header_rows {
                            TagRole::Th
                        } else {
                            TagRole::Td
                        };
                        tags.begin_cell(
                            stream_ops,
                            row_tags.get(r).copied().flatten(),
                            cell_role,
                            cell.row_span,
                            cell.col_span,
                        );
                        let fmt = format_at(cell_formats, r, c);
                        let default_fill = if r == 0 {
                            *header_fill
                        } else if r % 2 == 1 {
                            *alt_row_fill
                        } else {
                            None
                        };
                        let fill_opt = fmt.fill.or(default_fill);
                        if let Some(fc) = fill_opt {
                            stream_ops.push_str(&format!(
                                "{:.3} {:.3} {:.3} rg\n",
                                fc[0] as f32 / 255.0,
                                fc[1] as f32 / 255.0,
                                fc[2] as f32 / 255.0
                            ));
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} {:.2} {:.2} re B\n",
                                cur_x, cur_y, cur_w, cur_h
                            ));
                        } else {
                            stream_ops.push_str(&format!(
                                "{:.2} {:.2} {:.2} {:.2} re S\n",
                                cur_x, cur_y, cur_w, cur_h
                            ));
                        }

                        if let Some(raw_txt) = cells.get(r).and_then(|row| row.get(c)) {
                            let txt = doc.format_text_for_page(raw_txt, idx);
                            if !txt.trim().is_empty() {
                                // Defensive padding: non-finite values would put
                                // the text anchor at infinity and corrupt the
                                // content stream.
                                let pad = if (*cell_padding_pt).is_finite() {
                                    (*cell_padding_pt).max(0.0_f32)
                                } else {
                                    0.0_f32
                                };
                                let font_size = 10.0_f32;
                                let bold = r == 0 || fmt.bold;
                                let italic = fmt.italic;
                                let font_tag = match (bold, italic) {
                                    (false, false) => "/F1",
                                    (true, false) => "/F2",
                                    (false, true) => "/F3",
                                    (true, true) => "/F4",
                                };
                                let avail_w = (cur_w - pad * 2.0_f32).max(1.0_f32);
                                let align = fmt.align.unwrap_or(TableCellAlign::Left);
                                let tc = fmt.color.unwrap_or([30, 35, 45, 255]);
                                // Every text/underline run below stays inside
                                // this clip, including wrapped lines that
                                // overflow the cell's height.
                                stream_ops.push_str(&format!(
                                    "q\n{:.2} {:.2} {:.2} {:.2} re W n\n",
                                    cur_x, cur_y, cur_w, cur_h
                                ));
                                // Emit one text run (plus optional underline)
                                // with the existing per-cell alignment rules.
                                let mut emit_line =
                                    |line_text: &str, text_w: f32, baseline_y: f32| {
                                        let (text_x, underline_w) = match align {
                                            TableCellAlign::Left => {
                                                (cur_x + pad, text_w.min(avail_w))
                                            }
                                            TableCellAlign::Center => (
                                                cur_x
                                                    + pad
                                                    + (avail_w - text_w).max(0.0_f32) * 0.5_f32,
                                                text_w.min(avail_w),
                                            ),
                                            TableCellAlign::Right => (
                                                cur_x + pad + (avail_w - text_w).max(0.0_f32),
                                                text_w.min(avail_w),
                                            ),
                                        };
                                        let s_txt = escape_pdf_string(line_text);
                                        stream_ops.push_str(&format!(
                                            "BT {} {:.2} Tf {:.3} {:.3} {:.3} rg {:.2} {:.2} Td ({}) Tj ET\n",
                                            font_tag,
                                            font_size,
                                            tc[0] as f32 / 255.0,
                                            tc[1] as f32 / 255.0,
                                            tc[2] as f32 / 255.0,
                                            text_x,
                                            baseline_y,
                                            s_txt
                                        ));
                                        if fmt.underline && underline_w > 0.0_f32 {
                                            stream_ops.push_str(&format!(
                                                "{:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} 0.5 re f\n",
                                                tc[0] as f32 / 255.0,
                                                tc[1] as f32 / 255.0,
                                                tc[2] as f32 / 255.0,
                                                text_x,
                                                baseline_y - 1.5_f32,
                                                underline_w
                                            ));
                                        }
                                    };
                                // Wrap to the real inner width. A zero/negative
                                // inner width is handled by the helper as safe
                                // overflow (no character-by-character flood).
                                let wrapped = wrap_pdf_table_cell_text(
                                    &txt,
                                    cur_w - pad * 2.0_f32,
                                    font_size,
                                    bold,
                                );
                                if wrapped.len() <= 1 {
                                    // Preserve the legacy single-line output
                                    // byte for byte: original text, original
                                    // width estimate, original baseline.
                                    let text_w = estimate_pdf_text_width(&txt, font_size, bold);
                                    let baseline_y = cur_y
                                        + (cur_h * 0.5_f32 - font_size * 0.35_f32).max(2.0_f32);
                                    emit_line(&txt, text_w, baseline_y);
                                } else {
                                    // Multi-line policy: 1.2x font-size leading,
                                    // the whole line block centred vertically on
                                    // the cell centre, with the middle baseline
                                    // using the legacy centre offset. Lines that
                                    // fall outside the cell are clipped (and
                                    // skipped when they cannot touch it).
                                    let line_count = wrapped.len();
                                    let line_height = font_size * 1.2_f32;
                                    let center_y = cur_y + cur_h * 0.5_f32;
                                    let first_baseline = center_y
                                        - (line_count - 1) as f32 * line_height * 0.5_f32
                                        - font_size * 0.35_f32;
                                    for (line_idx, line) in wrapped.iter().enumerate() {
                                        if line.is_empty() {
                                            continue;
                                        }
                                        let baseline_y =
                                            first_baseline + line_idx as f32 * line_height;
                                        // The clip rectangle is authoritative;
                                        // skipping far-away lines only bounds
                                        // output for very long cell text.
                                        if baseline_y + font_size * 0.5_f32 < cur_y
                                            || baseline_y - font_size > cur_y + cur_h
                                        {
                                            continue;
                                        }
                                        let text_w = estimate_pdf_text_width(line, font_size, bold);
                                        emit_line(line, text_w, baseline_y);
                                    }
                                }
                                stream_ops.push_str("Q\n");
                            }
                        }
                        tags.end(stream_ops);
                    }
                }
                ElementPayload::PictureFrame {
                    stroke,
                    fill,
                    alt_text,
                    decorative,
                    ..
                } => {
                    let has_image = images_by_elem.contains_key(&elem.id);
                    let has_solid_fill = matches!(fill, FillStyle::Solid(_));
                    let has_border = stroke.width > 0.0_f32;
                    let paints = has_image || has_solid_fill || has_border;
                    let mut tagged_picture = false;
                    if paints {
                        if *decorative {
                            tags.begin_artifact(stream_ops);
                        } else {
                            let alt = if alt_text.trim().is_empty() {
                                None
                            } else {
                                Some(alt_text.clone())
                            };
                            tags.begin(stream_ops, TagRole::Figure, alt);
                            tagged_picture = true;
                        }
                    }
                    // Background fill if any (fill only; the border is drawn
                    // later so `re B` cannot inherit a stale pen from a
                    // previous element).
                    if let FillStyle::Solid(fc) = fill {
                        let fr = fc[0] as f32 / 255.0_f32;
                        let fg = fc[1] as f32 / 255.0_f32;
                        let fb = fc[2] as f32 / 255.0_f32;
                        stream_ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
                        stream_ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} re f\n",
                            elem.x, pdf_y, elem.width, elem.height
                        ));
                    }

                    // Draw the embedded image if one was collected for this
                    // element; otherwise draw nothing (matching the raster
                    // path) instead of an X placeholder that leaked ink.
                    if let Some(&obj_id) = images_by_elem.get(&elem.id) {
                        stream_ops.push_str(&format!(
                            "q\n{:.2} 0 0 {:.2} {:.2} {:.2} cm\n/Im{} Do\nQ\n",
                            elem.width, elem.height, elem.x, pdf_y, obj_id
                        ));
                    }

                    if stroke.width > 0.0_f32 {
                        let sw = stroke.width;
                        let sr = stroke.color[0] as f32 / 255.0_f32;
                        let sg = stroke.color[1] as f32 / 255.0_f32;
                        let sb = stroke.color[2] as f32 / 255.0_f32;
                        let pdf_dash = stroke.effective_dash_pattern().pdf_dash_op(sw);
                        stream_ops
                            .push_str(&format!("{:.2} w {:.3} {:.3} {:.3} RG\n", sw, sr, sg, sb));
                        if !pdf_dash.is_empty() {
                            stream_ops.push_str(&pdf_dash);
                        }
                        stream_ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} re S\n",
                            elem.x, pdf_y, elem.width, elem.height
                        ));
                        if !pdf_dash.is_empty() {
                            stream_ops.push_str("[] 0 d\n");
                        }
                    }
                    if paints {
                        if tagged_picture {
                            tags.end(stream_ops);
                        } else {
                            tags.end_artifact(stream_ops);
                        }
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
    pub fn build_nup_pdf_stream(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
    ) -> Result<Vec<u8>, String> {
        let cancel = AtomicBool::new(false);
        let opts = PdfExportOptions::default();
        let mut noop = |_: usize, _: usize, _: &str| {};
        build_nup_pdf_stream_with_options(doc, settings, &opts, &cancel, &mut noop)
    }

    /// Backwards-compatible vector N-up helper used by tests; no metadata,
    /// no progress/cancel.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn build_vector_nup_pdf_stream(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        grid: CalculatedTiledGrid,
        target_sheets: Vec<usize>,
        boxes: PdfPageBoxes,
    ) -> Result<Vec<u8>, String> {
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        Self::build_vector_nup_pdf_stream_inner(
            doc,
            settings,
            grid,
            target_sheets,
            boxes,
            &PdfMetadata::default(),
            &cancel,
            &mut noop,
        )
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    #[allow(clippy::too_many_arguments)]
    fn build_vector_nup_pdf_stream_inner(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        grid: CalculatedTiledGrid,
        target_sheets: Vec<usize>,
        boxes: PdfPageBoxes,
        metadata: &PdfMetadata,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> Result<Vec<u8>, String> {
        if settings.layout_mode == PrintLayoutMode::MixedTiles {
            return Err(
                "Mixed-size tile layout is not supported by the vector PDF builder in this release. Use raster PDF output."
                    .to_string(),
            );
        }
        boxes.validate()?;
        if target_sheets.is_empty() {
            return Err("No sheets selected to print".to_string());
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(0, target_sheets.len(), "Preparing PDF");
        let mut out = Vec::new();
        let sheet_w = boxes.media_w;
        let sheet_h = boxes.media_h;
        let sheet_count = target_sheets.len();

        out.extend_from_slice(b"%PDF-1.7\n");
        out.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
        let mut obj_offsets = Vec::new();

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

        let outline_count = if metadata.bookmarks.is_empty() {
            0
        } else {
            metadata.bookmarks.len() + 1
        };
        let bookmark_root_id = if metadata.bookmarks.is_empty() {
            None
        } else {
            Some(next_obj_id)
        };
        let output_intent_id = metadata
            .output_intent_icc
            .as_ref()
            .map(|_| next_obj_id + outline_count);
        let profile_id = output_intent_id.map(|id| id + 1);
        let intent_count = if output_intent_id.is_some() { 2 } else { 0 };
        let link_base_id = next_obj_id + outline_count + intent_count;
        let names_id = if metadata.named_destinations.is_empty() {
            None
        } else {
            Some(link_base_id + metadata.links.len())
        };
        let mut annots_by_page: Vec<Vec<usize>> = vec![Vec::new(); sheet_count];
        for (index, link) in metadata.links.iter().enumerate() {
            if link.page_index < sheet_count {
                annots_by_page[link.page_index].push(link_base_id + index);
            }
        }

        // 1: Catalog (bookmark/output-intent object IDs are known after image
        // and sheet-content allocation).
        obj_offsets.push(out.len());
        let mut extra_catalog = String::new();
        if let Some(root_id) = bookmark_root_id {
            extra_catalog.push_str(&format!(" /Outlines {} 0 R", root_id));
        }
        if let Some(intent_id) = output_intent_id {
            extra_catalog.push_str(&format!(" /OutputIntents [{} 0 R]", intent_id));
        }
        if let Some(id) = names_id {
            extra_catalog.push_str(&format!(" /Names << /Dests {} 0 R >>", id));
        }
        out.extend_from_slice(
            format!(
                "1 0 obj\n<< /Type /Catalog /Pages 2 0 R{} >>\nendobj\n",
                extra_catalog
            )
            .as_bytes(),
        );

        // 2: Pages tree
        let mut kids_refs = String::new();
        for s in 0..sheet_count {
            kids_refs.push_str(&format!("{} 0 R ", 3 + s));
        }
        obj_offsets.push(out.len());
        out.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Pages /Kids [ {}] /Count {} >>\nendobj\n",
                kids_refs, sheet_count
            )
            .as_bytes(),
        );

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
            let annots = annots_by_page
                .get(out_idx)
                .filter(|ids| !ids.is_empty())
                .map(|ids| {
                    let refs: String = ids.iter().map(|id| format!("{} 0 R ", id)).collect();
                    format!(" /Annots [ {}]", refs)
                })
                .unwrap_or_default();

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
>> {xobject_dict}>> /Contents {} 0 R{} >>\nendobj\n",
                page_obj_id, content_obj_id, annots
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

        let cols = grid.cols.max(1);
        let rows = grid.rows.max(1);
        let tiles_per_sheet = grid.tiles_per_sheet.max(1);
        let start_slot = (settings.start_row.clamp(1, rows) - 1) * cols
            + (settings.start_col.clamp(1, cols) - 1);
        let is_booklet = settings.layout_mode == PrintLayoutMode::Booklet;
        let sides = if is_booklet {
            crate::imposition::booklet_sides(doc.pages.len())
        } else {
            Vec::new()
        };

        // Emit Sheet Content Streams
        let sheet_total = target_sheets.len();
        for (out_idx, &s) in target_sheets.iter().enumerate() {
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
            let content_obj_id = sheet_content_obj_ids[out_idx];
            let mut stream_ops = String::new();
            let bleed = grid.cutting_bleed_pt;
            let content_scale = if bleed > 0.0_f32 {
                (grid.print_page_dim.x / grid.page_dim.x)
                    .max(grid.print_page_dim.y / grid.page_dim.y)
            } else {
                1.0_f32
            };
            let content_off_x = (grid.page_dim.x - grid.page_dim.x * content_scale) * 0.5_f32;
            let content_off_y = (grid.page_dim.y - grid.page_dim.y * content_scale) * 0.5_f32;

            // Mirror the entire sheet (tiles, cut guides and crop marks) when
            // requested, matching the raster path which flips the final image.
            if settings.mirror_image {
                stream_ops.push_str(&format!("q\n-1 0 0 1 {:.2} 0 cm\n", sheet_w));
            }

            for row in 0..rows {
                for col in 0..cols {
                    let Some(plan) = nup_slot_plan(
                        doc,
                        settings,
                        &grid,
                        &sides,
                        s,
                        row,
                        col,
                        cols,
                        tiles_per_sheet,
                        start_slot,
                    ) else {
                        continue;
                    };
                    let target_page = plan.page.and_then(|p| doc.pages.get(p));
                    let tile_x = plan.tile_x;
                    let tile_y = plan.tile_y;
                    let pdf_tile_bottom = sheet_h - tile_y - grid.page_dim.y;

                    if let Some(target_page) = target_page {
                        stream_ops.push_str("q\n");
                        stream_ops.push_str(&format!(
                            "1 0 0 1 {:.2} {:.2} cm\n",
                            tile_x, pdf_tile_bottom
                        ));
                        stream_ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} re W n\n",
                            -bleed, -bleed, grid.print_page_dim.x, grid.print_page_dim.y
                        ));
                        stream_ops.push_str(&format!(
                            "{:.6} 0 0 {:.6} {:.2} {:.2} cm\n",
                            content_scale, content_scale, content_off_x, content_off_y
                        ));
                        // Booklet uses the actual document page index; other modes
                        // keep the running tile index for serial numbering.
                        // N-up/booklet never emit tags (tagged exports reject N-up).
                        let mut tile_tags = PageTagger::new(false);
                        Self::render_page_elements_to_pdf(
                            doc,
                            target_page,
                            plan.text_idx,
                            grid.page_dim,
                            &image_by_elem,
                            &mut stream_ops,
                            &mut tile_tags,
                        );
                        stream_ops.push_str("Q\n");
                    }

                    // Booklet blank halves still occupy a slot on the side, so
                    // guides/marks are drawn for them too; other modes skip
                    // empty overflow tiles (existing behavior).
                    if plan.page.is_some() || is_booklet {
                        if settings.draw_cut_guides
                            && settings.layout_mode != PrintLayoutMode::OnePagePerSheet
                        {
                            stream_ops.push_str(&format!(
                                "0.5 w [2 2] 0 d 0.75 0.75 0.75 RG {:.2} {:.2} {:.2} {:.2} re S [] 0 d\n",
                                tile_x, pdf_tile_bottom, grid.page_dim.x, grid.page_dim.y
                            ));
                        }

                        if settings.draw_crop_marks {
                            // Per-edge mark reach: interior edges use half the
                            // gutter; outer edges use the sheet margin. Booklet
                            // passes its creep-adjusted gutter.
                            let (left, right, top, bottom) = tile_crop_mark_reach(
                                tile_x,
                                tile_y,
                                grid.page_dim.x,
                                grid.page_dim.y,
                                sheet_w,
                                sheet_h,
                                col,
                                row,
                                cols,
                                rows,
                                plan.gap_h + bleed * 2.0_f32,
                                settings.tile_gap_v + bleed * 2.0_f32,
                            );
                            if left > 0.0_f32
                                || right > 0.0_f32
                                || top > 0.0_f32
                                || bottom > 0.0_f32
                            {
                                let x0 = tile_x;
                                let x1 = tile_x + grid.page_dim.x;
                                let y0 = pdf_tile_bottom;
                                let y1 = pdf_tile_bottom + grid.page_dim.y;
                                stream_ops.push_str("0.5 w 0 0 0 RG\n");
                                if left > 0.0_f32 {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x0 - left,
                                        y0,
                                        x0,
                                        y0
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x0 - left,
                                        y1,
                                        x0,
                                        y1
                                    ));
                                }
                                if right > 0.0_f32 {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x1,
                                        y0,
                                        x1 + right,
                                        y0
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x1,
                                        y1,
                                        x1 + right,
                                        y1
                                    ));
                                }
                                if top > 0.0_f32 {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x0,
                                        y1,
                                        x0,
                                        y1 + top
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x1,
                                        y1,
                                        x1,
                                        y1 + top
                                    ));
                                }
                                if bottom > 0.0_f32 {
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x0,
                                        y0 - bottom,
                                        x0,
                                        y0
                                    ));
                                    stream_ops.push_str(&format!(
                                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                                        x1,
                                        y0 - bottom,
                                        x1,
                                        y0
                                    ));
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
            out.extend_from_slice(
                format!(
                    "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                    content_obj_id,
                    stream_ops.len(),
                    stream_ops
                )
                .as_bytes(),
            );
            progress(out_idx + 1, sheet_total, "Rendering sheets");
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(sheet_total, sheet_total, "Finalizing PDF");

        if let Some(root_id) = bookmark_root_id {
            append_pdf_bookmarks(&mut out, &mut obj_offsets, root_id, &metadata.bookmarks);
        }
        if let (Some(intent_id), Some(profile_id), Some(profile)) = (
            output_intent_id,
            profile_id,
            metadata.output_intent_icc.as_deref(),
        ) {
            append_pdf_output_intent(&mut out, &mut obj_offsets, intent_id, profile_id, profile);
        }
        if !metadata.links.is_empty() {
            append_pdf_links(&mut out, &mut obj_offsets, link_base_id, &metadata.links);
        }
        if let Some(id) = names_id {
            append_pdf_named_destinations(
                &mut out,
                &mut obj_offsets,
                id,
                &metadata.named_destinations,
            );
        }
        Ok(finalize_pdf(out, obj_offsets, metadata))
    }

    /// Associated convenience wrapper for the free function of the same name.
    pub fn build_pdf_stream_with_options(
        doc: &PublisherDocument,
        include_crop_marks: bool,
        dpi: f32,
        opts: &PdfExportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> Result<Vec<u8>, String> {
        crate::pdf_export::build_pdf_stream_with_options(
            doc,
            include_crop_marks,
            dpi,
            opts,
            cancel,
            progress,
        )
    }

    /// Associated convenience wrapper for the free function of the same name.
    pub fn build_nup_pdf_stream_with_options(
        doc: &PublisherDocument,
        settings: &PrintSetupSettings,
        opts: &PdfExportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> Result<Vec<u8>, String> {
        crate::pdf_export::build_nup_pdf_stream_with_options(doc, settings, opts, cancel, progress)
    }
}

/// Exports selected document pages as a PDF (single-page mode).
///
/// On Windows the default is deterministic raster output; set `opts.vector` to
/// force the experimental vector builder. Progress is reported at start, after
/// each page and at the end; cancellation is checked before each page and
/// returns `Err("Cancelled")`.
pub fn build_pdf_stream_with_options(
    doc: &PublisherDocument,
    include_crop_marks: bool,
    dpi: f32,
    opts: &PdfExportOptions,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<u8>, String> {
    validate_export_options(opts)?;
    crate::lut::register_luts(&doc.luts);
    if doc.pages.is_empty() {
        return Err("No pages to export".to_string());
    }
    let page_dim = doc.format.dimensions_pt();
    if !page_dim.x.is_finite()
        || !page_dim.y.is_finite()
        || page_dim.x <= 0.0_f32
        || page_dim.y <= 0.0_f32
    {
        return Err("Page dimensions are invalid (must be finite and positive)".to_string());
    }
    let selection = resolve_page_selection(doc, opts.page_indices.as_deref())?;
    let bleed = bleed_for_crop_marks(doc, include_crop_marks);
    let boxes = PdfPageBoxes::with_bleed(page_dim.x, page_dim.y, bleed);
    boxes.validate()?;
    let mut metadata = PdfMetadata::from_options(opts);
    metadata.bookmarks = pdf_bookmarks_for_pages(doc, &selection, opts.anchor_bookmarks);
    metadata.links = pdf_links_for_pages(doc, &selection, page_dim, boxes);
    metadata.named_destinations = pdf_named_destinations_for_pages(doc, &selection);

    #[cfg(target_os = "windows")]
    {
        if opts.vector && !opts.grayscale {
            return NativePdfExport::build_vector_pdf_stream_selected(
                doc,
                include_crop_marks,
                boxes,
                &selection,
                &metadata,
                cancel,
                progress,
            );
        }
        let dpi = sanitize_print_dpi(dpi);
        let quality = resolve_jpeg_quality(opts, dpi)?;
        let total = selection.len();
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(0, total, "Preparing PDF");
        let mut raster_pages = Vec::with_capacity(total);
        for (out_idx, &p_idx) in selection.iter().enumerate() {
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
            let (w, h, mut rgb) = NativePageRasterizer::render_page_layout_to_rgb_with_bleed(doc, p_idx, dpi, include_crop_marks)
                .ok_or_else(|| format!(
                    "Failed to rasterize page {} of {} at {:.0} DPI. Reduce page size or DPI and retry.",
                    p_idx + 1,
                    doc.pages.len(),
                    dpi
                ))?;
            if opts.grayscale {
                rgb_to_grayscale_rgb(&mut rgb);
            }
            let jpeg_bytes = encode_rgb_jpeg(&rgb, w, h, quality)
                .map_err(|e| format!("Page {}: {}", p_idx + 1, e))?;
            raster_pages.push(RasterPagePdfData {
                width_px: w,
                height_px: h,
                jpeg_bytes,
            });
            progress(out_idx + 1, total, "Rendering pages");
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let pdf = NativePdfExport::make_multi_image_pdf_with_info(&raster_pages, boxes, &metadata)?;
        progress(total, total, "Finalizing PDF");
        Ok(pdf)
    }

    #[cfg(not(target_os = "windows"))]
    {
        NativePdfExport::build_vector_pdf_stream_selected(
            doc,
            include_crop_marks,
            boxes,
            &selection,
            &metadata,
            cancel,
            progress,
        )
    }
}

/// Exports the current imposition layout (N-up / copies / booklet) as a PDF.
///
/// `opts.page_indices` is single-page-only and ignored here; sheet selection
/// comes from `settings` (`print_all_pages` / `page_range_text`). JPEG quality,
/// metadata and the experimental vector switch are honoured. Progress is
/// reported per sheet and cancellation returns `Err("Cancelled")`.
pub fn build_nup_pdf_stream_with_options(
    doc: &PublisherDocument,
    settings: &PrintSetupSettings,
    opts: &PdfExportOptions,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<u8>, String> {
    validate_export_options(opts)?;
    crate::lut::register_luts(&doc.luts);
    if opts.tagged {
        return Err(
            "Tagged PDF is only supported for single-page vector exports (layout: One page per sheet). Switch the print layout or turn off Tagged PDF."
                .to_string(),
        );
    }
    if doc.pages.is_empty() {
        return Err("No pages to print".to_string());
    }
    let grid = settings.calculate_grid(doc);
    let mixed = settings.layout_mode == PrintLayoutMode::MixedTiles;
    let target_sheets = settings.parse_range_indices(grid.total_sheets);
    if target_sheets.is_empty() {
        return Err("No sheets selected to print".to_string());
    }
    if !grid.sheet_dim.x.is_finite()
        || !grid.sheet_dim.y.is_finite()
        || grid.sheet_dim.x <= 0.0_f32
        || grid.sheet_dim.y <= 0.0_f32
    {
        return Err("Sheet dimensions are invalid (must be finite and positive)".to_string());
    }
    let boxes = PdfPageBoxes::full(grid.sheet_dim.x, grid.sheet_dim.y);
    boxes.validate()?;
    let mut metadata = PdfMetadata::from_options(opts);
    if !mixed {
        metadata.bookmarks = pdf_bookmarks_for_nup_sheets(doc, settings, &grid, &target_sheets);
        metadata.links =
            pdf_links_for_nup_sheets(doc, settings, &grid, &target_sheets, grid.sheet_dim.x);
        metadata.named_destinations =
            pdf_named_destinations_for_nup_sheets(doc, settings, &grid, &target_sheets);
    }

    #[cfg(target_os = "windows")]
    {
        if opts.vector && !opts.grayscale && !mixed {
            return NativePdfExport::build_vector_nup_pdf_stream_inner(
                doc,
                settings,
                grid,
                target_sheets,
                boxes,
                &metadata,
                cancel,
                progress,
            );
        }
        let dpi = sanitize_print_dpi(settings.print_dpi);
        let quality = resolve_jpeg_quality(opts, dpi)?;
        let total = target_sheets.len();
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        progress(0, total, "Preparing PDF");
        let mut raster_sheets = Vec::with_capacity(total);
        for (out_idx, &s_idx) in target_sheets.iter().enumerate() {
            if is_cancelled(cancel) {
                return Err(cancelled_error());
            }
            let (w, h, mut rgb) = NativePageRasterizer::render_sheet_layout_to_rgb(doc, settings, s_idx, dpi, false)
                .ok_or_else(|| format!(
                    "Failed to rasterize sheet {} of {} at {:.0} DPI. Reduce DPI, page size, or layout complexity and retry.",
                    s_idx + 1,
                    grid.total_sheets,
                    dpi
                ))?;
            if opts.grayscale {
                rgb_to_grayscale_rgb(&mut rgb);
            }
            let jpeg_bytes = encode_rgb_jpeg(&rgb, w, h, quality)
                .map_err(|e| format!("Sheet {}: {}", s_idx + 1, e))?;
            raster_sheets.push(RasterPagePdfData {
                width_px: w,
                height_px: h,
                jpeg_bytes,
            });
            progress(out_idx + 1, total, "Rendering sheets");
        }
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        let pdf =
            NativePdfExport::make_multi_image_pdf_with_info(&raster_sheets, boxes, &metadata)?;
        progress(total, total, "Finalizing PDF");
        Ok(pdf)
    }

    #[cfg(not(target_os = "windows"))]
    {
        if mixed {
            return Err(
                "Mixed-size tile layout requires Windows raster PDF output in this release."
                    .to_string(),
            );
        }
        NativePdfExport::build_vector_nup_pdf_stream_inner(
            doc,
            settings,
            grid,
            target_sheets,
            boxes,
            &metadata,
            cancel,
            progress,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_story::layout_story_for_frame;

    #[cfg(target_os = "windows")]
    #[test]
    fn preview_text_hint_is_cleartype_while_high_dpi_keeps_grayscale_aa() {
        assert_eq!(gdi_text_rendering_hint_for_dpi(96.0_f32), 5);
        assert_eq!(gdi_text_rendering_hint_for_dpi(150.0_f32), 5);
        assert_eq!(gdi_text_rendering_hint_for_dpi(300.0_f32), 4);
        assert_eq!(gdi_text_rendering_hint_for_dpi(600.0_f32), 4);
    }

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
        let line_end = after
            .iter()
            .position(|&b| b == b'\n')
            .expect("startxref line end");
        let xref_offset: usize = std::str::from_utf8(&after[..line_end])
            .expect("startxref ascii")
            .trim()
            .parse()
            .expect("startxref number");
        assert!(
            pdf[xref_offset..].starts_with(b"xref\n"),
            "startxref does not point at xref"
        );
        let xref_rest = &pdf[xref_offset + b"xref\n".len()..];
        let header_end = xref_rest
            .iter()
            .position(|&b| b == b'\n')
            .expect("xref header newline");
        let header = std::str::from_utf8(&xref_rest[..header_end]).expect("xref header ascii");
        let fields: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(
            fields.first().copied(),
            Some("0"),
            "xref must start at object 0"
        );
        let count: usize = fields
            .get(1)
            .expect("xref count")
            .parse()
            .expect("xref count number");
        let mut pos = xref_offset + b"xref\n".len() + header_end + 1;
        assert_eq!(
            &pdf[pos..pos + 20],
            b"0000000000 65535 f \n",
            "bad free xref entry"
        );
        pos += 20;
        for obj_id in 1..count {
            let entry = &pdf[pos..pos + 20];
            let offset: usize = std::str::from_utf8(&entry[..10])
                .expect("xref offset ascii")
                .parse()
                .expect("xref offset number");
            let expected = format!("{} 0 obj", obj_id);
            assert!(
                pdf.get(offset..)
                    .map(|s| s.starts_with(expected.as_bytes()))
                    .unwrap_or(false),
                "xref entry {} points to wrong bytes at offset {}",
                obj_id,
                offset
            );
            pos += 20;
        }
        let trailer_pos = find_subslice(&pdf[pos..], b"trailer")
            .map(|i| pos + i)
            .expect("missing trailer");
        let trailer = String::from_utf8_lossy(&pdf[trailer_pos..]);
        assert!(
            trailer.contains(&format!("/Size {}", count)),
            "trailer /Size mismatch: {}",
            trailer
        );
        assert!(
            trailer.contains("/Root 1 0 R"),
            "trailer missing /Root 1 0 R"
        );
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
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: [2.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };
        doc.master_page.elements.insert(elem.id, elem);
        doc
    }

    #[test]
    fn escape_pdf_string_winansi_and_unsupported() {
        assert_eq!(escape_pdf_string("A(B)\\C"), "A\\(B\\)\\\\C");
        // WinAnsi 0x80–0x9F equivalents.
        assert_eq!(escape_pdf_string("€…™"), "\\200\\205\\231");
        assert_eq!(
            escape_pdf_string("—–“”‘’•"),
            "\\227\\226\\223\\224\\221\\222\\225"
        );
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
        assert_eq!(
            bleed_for_crop_marks(&doc, true),
            18.0,
            "crop marks reserve at least 18 pt bleed"
        );
        assert_eq!(
            bleed_for_crop_marks(&doc, false),
            0.0,
            "no marks -> no bleed"
        );
        let tl = single_page_crop_mark_len(18.0);
        assert_eq!(tl, 14.0);
        assert!(
            tl + SHEET_CROP_MARK_GAP_PT <= 18.0,
            "single-page marks must fit inside bleed"
        );

        let with_bleed = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        assert_eq!(with_bleed.media_w, 648.0);
        assert_eq!(with_bleed.media_h, 828.0);
        assert_eq!((with_bleed.trim_x0, with_bleed.trim_y0), (18.0, 18.0));
        assert_eq!((with_bleed.trim_x1, with_bleed.trim_y1), (630.0, 810.0));
        assert!(with_bleed.validate().is_ok());

        let full = PdfPageBoxes::full(612.0, 792.0);
        assert_eq!(
            (full.trim_x0, full.trim_y0, full.trim_x1, full.trim_y1),
            (0.0, 0.0, 612.0, 792.0)
        );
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
        let (left, right, top, bottom) =
            tile_crop_mark_reach(20.0, 20.0, 100.0, 100.0, 595.0, 842.0, 0, 0, 2, 2, 0.0, 0.0);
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
            RasterPagePdfData {
                width_px: 2,
                height_px: 2,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
            RasterPagePdfData {
                width_px: 2,
                height_px: 2,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
        ];
        let boxes = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        let pdf = NativePdfExport::make_multi_image_pdf(&pages, boxes).expect("raster pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/MediaBox [0 0 648.00 828.00]"),
            "media box: {}",
            text
        );
        assert!(
            text.contains("/TrimBox [18.00 18.00 630.00 810.00]"),
            "trim box: {}",
            text
        );
        assert!(
            text.contains("/BleedBox [0 0 648.00 828.00]"),
            "bleed box: {}",
            text
        );
        assert!(
            text.contains("/CropBox [0 0 648.00 828.00]"),
            "crop box: {}",
            text
        );
        assert_eq!(text.matches("/Type /Page ").count(), 2, "page object count");
        assert!(text.contains("/Filter /DCTDecode"));
        assert!(text.contains("/Length 4"));

        let full = NativePdfExport::make_multi_image_pdf(&pages, PdfPageBoxes::full(612.0, 792.0))
            .expect("full boxes");
        assert_valid_pdf(&full);
        let full_text = String::from_utf8_lossy(&full);
        assert!(full_text.contains("/TrimBox [0.00 0.00 612.00 792.00]"));

        assert!(
            NativePdfExport::make_multi_image_pdf(&[], boxes).is_err(),
            "empty pages must be rejected"
        );
        let empty_jpeg = vec![RasterPagePdfData {
            width_px: 2,
            height_px: 2,
            jpeg_bytes: Vec::new(),
        }];
        assert!(
            NativePdfExport::make_multi_image_pdf(&empty_jpeg, boxes).is_err(),
            "empty JPEG must be rejected"
        );
        let zero_dims = vec![RasterPagePdfData {
            width_px: 0,
            height_px: 2,
            jpeg_bytes: vec![1],
        }];
        assert!(
            NativePdfExport::make_multi_image_pdf(&zero_dims, boxes).is_err(),
            "zero raster size must be rejected"
        );
    }

    #[test]
    fn vector_pdf_includes_master_and_trim_boxes_even_when_view_toggle_off() {
        let doc = master_text_doc(PageFormat::LetterPortrait, "MASTER");
        let boxes = PdfPageBoxes::with_bleed(612.0, 792.0, 18.0);
        let pdf = NativePdfExport::build_vector_pdf_stream(&doc, true, boxes).expect("vector pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(MASTER) Tj"),
            "master text not rendered:\n{}",
            text
        );
        assert!(text.contains("re W n"), "vector text frame clip missing");
        // bleed 18 -> 14 pt marks at a 4 pt gap (outer = 18 pt, inside the bleed).
        assert!(
            text.contains("-18.00 0 m -4.00 0 l s"),
            "single-page crop mark geometry missing:\n{}",
            text
        );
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
        let pdf =
            NativePdfExport::build_vector_nup_pdf_stream(&doc, &settings, grid, vec![0], boxes)
                .expect("nup vector pdf");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/MediaBox [0 0 595.28 841.89]"),
            "A4 media box expected:\n{}",
            text
        );
        assert!(
            text.contains("/TrimBox [0 0 595.28 841.89]"),
            "N-up trim must equal media"
        );
        assert!(
            text.contains("-1 0 0 1 595.28 0 cm"),
            "mirror transform missing:\n{}",
            text
        );
        assert!(
            text.contains("(NUP MASTER) Tj"),
            "master text missing in N-up vector"
        );
    }

    #[test]
    fn vector_builder_rejects_empty_pages() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.clear();
        let boxes = PdfPageBoxes::full(612.0, 792.0);
        assert!(NativePdfExport::build_vector_pdf_stream(&doc, false, boxes).is_err());
    }

    fn table_element_doc(
        cells: Vec<Vec<String>>,
        col_widths: Vec<f32>,
        row_heights: Vec<f32>,
        padding: f32,
        merged_cells: Vec<crate::table_ops::MergedCell>,
        cell_formats: Vec<crate::table_ops::TableCellFormatEntry>,
    ) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let rows = cells.len();
        let cols = cells.first().map(Vec::len).unwrap_or(0);
        let width: f32 = col_widths.iter().sum();
        let height: f32 = row_heights.iter().sum();
        let elem = LayoutElement {
            id: 1,
            name: "Table".to_string(),
            x: 72.0,
            y: 72.0,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: padding,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells,
                cell_formats,
            },
            smart_connector: None,

            vector_path: None,
        };
        doc.pages[0].elements.insert(elem.id, elem);
        doc
    }

    #[test]
    fn vector_pdf_table_wraps_multiline_cell_text_inside_cell_clip() {
        let doc = table_element_doc(
            vec![vec!["ALPHA BETA GAMMA".to_string()]],
            vec![80.0],
            vec![26.0],
            5.0,
            Vec::new(),
            Vec::new(),
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        // 70 pt of inner width: "ALPHA BETA" (65.54 pt, bold header row) fits,
        // adding "GAMMA" does not.
        assert!(
            text.contains("(ALPHA BETA) Tj"),
            "wrapped first line missing:\n{}",
            text
        );
        assert!(
            text.contains("(GAMMA) Tj"),
            "wrapped second line missing:\n{}",
            text
        );
        assert!(
            !text.contains("(ALPHA BETA GAMMA) Tj"),
            "cell text must not be drawn as one unwrapped line:\n{}",
            text
        );
        assert!(
            text.contains("re W n"),
            "wrapped table text must stay clipped to the cell"
        );
    }

    #[test]
    fn table_cells_resolve_live_page_tokens() {
        let doc = table_element_doc(
            vec![vec!["Page {#refpage:1}".to_string()]],
            vec![180.0],
            vec![28.0],
            5.0,
            Vec::new(),
            Vec::new(),
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("Page 00001"),
            "resolved table token missing:\n{text}"
        );
        assert!(
            !text.contains("{#refpage:1}"),
            "raw table token leaked into PDF"
        );
    }

    #[test]
    fn table_cell_cross_reference_creates_clickable_pdf_link() {
        let mut doc = table_element_doc(
            vec![vec!["See {#refpage:99}".to_string()]],
            vec![180.0],
            vec![28.0],
            5.0,
            Vec::new(),
            Vec::new(),
        );
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(99, simple_text_frame(99, "Target"));
        let opts = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![0, 1]),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(&doc, false, 150.0_f32, &opts, &cancel, &mut noop)
            .expect("table-linked vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/Annots"));
        assert!(text.contains("/Dest [4 0 R /Fit]"));
    }

    #[test]
    fn endnote_note_lines_create_clickable_pdf_links() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(2, "Second note".to_string());
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(2, simple_text_frame(2, "See{#endnote:2}"));
        let mut note_frame = simple_text_frame(10, "Footnotes\n1. Second note");
        note_frame.name = "Page Footnotes".to_string();
        doc.pages[0].elements.insert(10, note_frame);
        let page_dim = doc.format.dimensions_pt();
        let links = pdf_links_for_pages(
            &doc,
            &[0, 1],
            page_dim,
            PdfPageBoxes::full(page_dim.x, page_dim.y),
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].page_index, 0);
        assert!(matches!(links[0].target, PdfLinkTarget::Page(1)));
        assert!(links[0].rect[2] > links[0].rect[0]);
        assert!(links[0].rect[3] > links[0].rect[1]);
    }

    #[test]
    fn inline_endnote_marker_links_to_note_line_destination() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(2, "Second note".to_string());
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "See {#endnote:2}."));
        let mut endnotes_frame = simple_text_frame(10, "Endnotes\n1. Second note");
        endnotes_frame.name = "Endnotes".to_string();
        doc.pages[1].elements.insert(10, endnotes_frame);
        let page_dim = doc.format.dimensions_pt();
        let links = pdf_links_for_pages(
            &doc,
            &[0, 1],
            page_dim,
            PdfPageBoxes::full(page_dim.x, page_dim.y),
        );
        assert_eq!(links.len(), 2);
        let marker_link = links
            .iter()
            .find(|link| {
                link.page_index == 0
                    && matches!(link.target, PdfLinkTarget::PageAt { page_index: 1, .. })
            })
            .expect("inline marker should target the endnote line");
        assert!(marker_link.rect[2] > marker_link.rect[0]);
        assert!(marker_link.rect[3] > marker_link.rect[1]);
        assert!(links
            .iter()
            .any(|link| { link.page_index == 1 && matches!(link.target, PdfLinkTarget::Page(0)) }));
    }

    #[test]
    fn rotated_table_cell_external_hyperlink_creates_uri_annotation() {
        let mut doc = table_element_doc(
            vec![vec!["Visit example".to_string()]],
            vec![180.0],
            vec![28.0],
            5.0,
            Vec::new(),
            Vec::new(),
        );
        doc.pages[0]
            .elements
            .get_mut(&1)
            .expect("table element")
            .rotation_deg = 30.0_f32;
        doc.cell_hyperlinks.insert(
            PublisherDocument::cell_hyperlink_key(1, 0, 0),
            "https://example.com/cell".to_string(),
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/S /URI"));
        assert!(text.contains("/URI (https://example.com/cell)"));
    }

    #[test]
    fn vector_pdf_table_merged_cell_preserves_formatting_and_newlines() {
        let format = crate::table_ops::TableCellFormat {
            underline: true,
            align: Some(TableCellAlign::Center),
            ..Default::default()
        };
        let doc = table_element_doc(
            vec![
                vec!["ONE\nTWO".to_string(), String::new()],
                vec![String::new(), String::new()],
            ],
            vec![60.0, 60.0],
            vec![26.0, 26.0],
            5.0,
            vec![crate::table_ops::MergedCell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 2,
            }],
            vec![crate::table_ops::TableCellFormatEntry {
                row: 0,
                col: 0,
                format,
            }],
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        // Explicit newline yields two runs in the merged 120 pt-wide cell.
        assert!(text.contains("(ONE) Tj"), "first explicit line missing");
        assert!(text.contains("(TWO) Tj"), "second explicit line missing");
        assert!(
            text.contains("120.00 26.00 re W n"),
            "merged cell clip must span both columns:\n{}",
            text
        );
        // Underline is emitted once per non-empty wrapped line.
        assert_eq!(
            text.matches("0.5 re f").count(),
            2,
            "expected two per-line underlines in the merged cell"
        );
        // The header cell keeps the bold sans font tag.
        assert!(
            text.contains("BT /F2 10.00 Tf"),
            "bold font tag must survive wrapping:\n{}",
            text
        );
    }

    #[test]
    fn wrap_pdf_table_cell_text_fits_breaks_and_handles_edges() {
        let font_size = 10.0_f32;
        let bold = false;
        let measure = |s: &str| estimate_pdf_text_width(s, font_size, bold);

        // Fits without wrapping.
        assert_eq!(
            wrap_pdf_table_cell_text("hello", 100.0, font_size, bold),
            vec!["hello"]
        );
        // Breaks at whitespace; every line fits the requested width.
        let lines = wrap_pdf_table_cell_text("ALPHA BETA GAMMA", 70.0, font_size, bold);
        assert_eq!(lines, vec!["ALPHA BETA", "GAMMA"]);
        for line in &lines {
            assert!(measure(line) <= 70.0_f32 + 1e-3, "line {:?} too wide", line);
        }
        // Whitespace runs collapse to one space and trim at paragraph edges.
        assert_eq!(
            wrap_pdf_table_cell_text("  alpha\t\tbeta  ", 100.0, font_size, bold),
            vec!["alpha beta"]
        );
        // Explicit newlines (all three conventions), with blank lines preserved.
        assert_eq!(
            wrap_pdf_table_cell_text("one\r\ntwo\n\nthree\rfour", 500.0, font_size, bold),
            vec!["one", "two", "", "three", "four"]
        );
        // A long unbreakable word splits at character boundaries and fits.
        let long = "WWWWWWWWWWWWWWWWWWWW";
        let limit = measure("WWW");
        let lines = wrap_pdf_table_cell_text(long, limit, font_size, bold);
        assert!(lines.len() > 1, "long word must split");
        assert_eq!(lines.concat(), long, "splitting must not lose characters");
        for line in &lines {
            assert!(measure(line) <= limit + 1e-3, "chunk {:?} too wide", line);
            assert!(!line.is_empty());
        }
        // Unicode (multi-byte, no spaces): no non-char-boundary slicing, no loss.
        let cjk = "中文中文中文";
        let lines = wrap_pdf_table_cell_text(cjk, measure("中中"), font_size, bold);
        assert_eq!(lines.concat(), cjk);
        assert!(lines.len() >= 3);
        for line in &lines {
            assert!(measure(line) <= measure("中中") + 1e-3);
        }
        let emoji = "😀😀😀😀";
        let lines = wrap_pdf_table_cell_text(emoji, measure("😀"), font_size, bold);
        assert_eq!(lines.concat(), emoji);
        // A combining-mark sequence stays intact at the character level.
        let combining = "e\u{0301}e\u{0301}e\u{0301}";
        assert_eq!(
            wrap_pdf_table_cell_text(combining, 1000.0, font_size, bold),
            vec![combining]
        );
        // Zero, negative, and non-finite widths: safe overflow, no wrapping.
        for width in [0.0_f32, -5.0_f32, f32::NAN, f32::INFINITY] {
            assert_eq!(
                wrap_pdf_table_cell_text("ALPHA BETA GAMMA", width, font_size, bold),
                vec!["ALPHA BETA GAMMA"],
                "width {} must not wrap",
                width
            );
        }
        // Non-finite or non-positive font sizes measure as zero width.
        assert_eq!(
            wrap_pdf_table_cell_text("ALPHA BETA", 1.0, f32::NAN, bold),
            vec!["ALPHA BETA"]
        );
        assert_eq!(
            wrap_pdf_table_cell_text("ALPHA BETA", 1.0, 0.0, bold),
            vec!["ALPHA BETA"]
        );
        assert_eq!(
            wrap_pdf_table_cell_text("ALPHA BETA", 1.0, -1.0, bold),
            vec!["ALPHA BETA"]
        );
        // Narrower than one glyph: each character gets one line (progress, no panic).
        assert_eq!(
            wrap_pdf_table_cell_text("WXYZ", 0.01, font_size, bold),
            vec!["W", "X", "Y", "Z"]
        );
        // Empty input always yields at least one line.
        assert_eq!(
            wrap_pdf_table_cell_text("", 50.0, font_size, bold),
            vec![""]
        );
        // Bold measurement is used for wrapping decisions.
        let bold_limit = estimate_pdf_text_width("ALPHA", font_size, true) + 1.0;
        let lines = wrap_pdf_table_cell_text("ALPHA BETA", bold_limit, font_size, true);
        assert_eq!(lines, vec!["ALPHA", "BETA"]);
    }

    #[test]
    fn public_builders_reject_empty_documents_and_invalid_sheet_selection() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.clear();
        assert!(
            NativePdfExport::build_pdf_stream(&doc, false, 300.0).is_err(),
            "empty document must not build a PDF"
        );
        assert!(
            NativePdfExport::build_nup_pdf_stream(&doc, &PrintSetupSettings::default()).is_err(),
            "empty document must not build an N-up PDF"
        );

        let doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let settings = PrintSetupSettings {
            print_all_pages: false,
            page_range_text: String::new(),
            ..PrintSetupSettings::default()
        };
        assert!(
            NativePdfExport::build_nup_pdf_stream(&doc, &settings).is_err(),
            "empty custom range must be rejected, not treated as all pages"
        );
    }

    #[test]
    fn nup_image_page_selection_matches_rendered_pages() {
        // Small pages on A4 give a multi-tile grid; only pages that will be
        // rendered on the selected sheet(s) should be considered for images.
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 100.0,
            height_pt: 100.0,
        });
        for id in 2..=4_u64 {
            doc.pages
                .push(DocumentPage::new(id, format!("Page {}", id)));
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
        assert!(
            grid.tiles_per_sheet > 4,
            "expected a multi-tile grid, got {}",
            grid.tiles_per_sheet
        );
        let selected = selected_nup_page_indices(&doc, &settings, &grid, &[0]);
        assert_eq!(
            selected,
            vec![0, 1, 2, 3],
            "all four pages should be reachable on the first sheet"
        );

        settings.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        settings.source_page_idx = 2;
        settings.copies_count = 3;
        let grid = settings.calculate_grid(&doc);
        let selected = selected_nup_page_indices(&doc, &settings, &grid, &[0]);
        assert_eq!(selected, vec![2], "copies mode only needs the source page");
    }

    #[test]
    fn nup_bookmarks_map_heading_pages_to_exported_sheet_pages() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 100.0_f32,
            height_pt: 100.0_f32,
        });
        for id in 2..=4_u64 {
            doc.pages
                .push(DocumentPage::new(id, format!("Page {}", id)));
        }
        doc.text_styles.push(DocumentTextStyle {
            id: 1,
            name: "Heading 1".to_string(),
            ..Default::default()
        });
        let heading = LayoutElement {
            id: 1,
            name: "Chapter".to_string(),
            x: 10.0_f32,
            y: 10.0_f32,
            width: 80.0_f32,
            height: 20.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Chapter Two".to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: Default::default(),
                is_overset: false,
                paragraph_style_id: Some(1),
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0_f32,
                text_path: None,
            },
        };
        doc.pages[1].elements.insert(1, heading);
        let settings = PrintSetupSettings {
            target_paper: PageFormat::A4Portrait,
            auto_calculate_grid: true,
            layout_mode: PrintLayoutMode::MultiplePagesPerSheet,
            start_row: 1,
            start_col: 1,
            tile_gap_h: 0.0_f32,
            tile_gap_v: 0.0_f32,
            print_dpi: 72.0_f32,
            ..PrintSetupSettings::default()
        };
        let grid = settings.calculate_grid(&doc);
        let bookmarks = pdf_bookmarks_for_nup_sheets(&doc, &settings, &grid, &[0]);
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].title, "Chapter Two");
        assert_eq!(bookmarks[0].page_index, 0);

        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_nup_pdf_stream_with_options(&doc, &settings, &opts, &cancel, &mut noop)
            .expect("bookmarked vector N-up PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Outlines"));
        assert!(text.contains("/Title (Chapter Two)"));
    }

    #[test]
    fn named_anchors_can_be_added_as_pdf_bookmarks() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "Appendix target"));
        doc.anchors.insert("Appendix".to_string(), 1);
        assert!(pdf_bookmarks_for_pages(&doc, &[0], false).is_empty());
        let bookmarks = pdf_bookmarks_for_pages(&doc, &[0], true);
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].title, "Appendix");
        assert_eq!(bookmarks[0].level, 1);
        assert_eq!(bookmarks[0].page_index, 0);
    }

    // ---------------------------------------------------------------------
    // v1.3: options, quality, page selection, metadata, progress/cancel,
    // vector switch, booklet sides/blanks/creep.
    // ---------------------------------------------------------------------

    /// N pages, each with a text frame containing `template` (usually
    /// "PAGE {#page}"), with decimal page numbering so tokens expand to "1",
    /// "2", ... rather than the default zero-padded five-digit format.
    fn text_page_doc(format: PageFormat, pages: usize, template: &str) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(format);
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.page_numbering.start_number = 1;
        doc.page_numbering.show_on_first_page = true;
        for i in 0..pages {
            if i >= doc.pages.len() {
                doc.pages
                    .push(DocumentPage::new((i + 1) as u64, format!("Page {}", i + 1)));
            }
            let elem = LayoutElement {
                id: 1000 + i as u64,
                name: format!("Page number {}", i + 1),
                x: 24.0,
                y: 24.0,
                width: 300.0,
                height: 48.0,
                rotation_deg: 0.0,
                opacity: 1.0,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: template.to_string(),
                    style: TextStyle::default(),
                    columns: 1,
                    column_gutter_pt: 0.0,
                    padding_pt: [2.0; 4],
                    vertical_align: VerticalAlign::Top,
                    is_overset: false,
                    paragraph_style_id: None,
                    runs: Vec::new(),
                    hyphenate: false,
                    flow_prev: None,
                    flow_next: None,
                    artistic: false,
                    auto_size: crate::model::TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };
            doc.pages[i].elements.insert(elem.id, elem);
        }
        doc
    }

    #[allow(clippy::too_many_arguments)]
    fn text_frame_element(
        id: u64,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        style: TextStyle,
        columns: usize,
        column_gutter_pt: f32,
        vertical_align: VerticalAlign,
        padding_pt: [f32; 4],
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: "Text frame".to_string(),
            x,
            y,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style,
                columns,
                column_gutter_pt,
                padding_pt,
                vertical_align,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn single_text_frame_doc(
        format: PageFormat,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        style: TextStyle,
    ) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(format);
        let elem = text_frame_element(
            1,
            text,
            x,
            y,
            width,
            height,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        doc.pages[0].elements.insert(elem.id, elem);
        doc
    }

    /// Checks the `/Info` object exists and contains the expected rendered
    /// field values (e.g. `("Title", "(Smoke \\(Test\\) & Co)")`).
    fn assert_pdf_metadata(pdf: &[u8], fields: &[(&str, &str)]) {
        let text = String::from_utf8_lossy(pdf);
        let trailer_pos = text.rfind("trailer").expect("missing trailer");
        let trailer = &text[trailer_pos..];
        let info_idx = trailer
            .find("/Info ")
            .unwrap_or_else(|| panic!("trailer missing /Info: {}", trailer));
        let after_info = &trailer[info_idx + "/Info ".len()..];
        let info_id: usize = after_info
            .split_whitespace()
            .next()
            .expect("missing /Info object id")
            .parse()
            .expect("/Info object id");
        assert!(
            trailer.contains(&format!("/Info {} 0 R", info_id)),
            "trailer /Info reference malformed: {}",
            trailer
        );
        let marker = format!("{} 0 obj\n", info_id);
        let obj_start = text
            .find(&marker)
            .unwrap_or_else(|| panic!("Info object {} missing", info_id));
        let obj_end = text[obj_start..]
            .find("endobj")
            .map(|p| obj_start + p)
            .expect("Info endobj");
        let obj = &text[obj_start..obj_end];
        for (key, value) in fields {
            assert!(
                obj.contains(&format!("/{} {}", key, value)),
                "Info missing /{} {}: {}",
                key,
                value,
                obj
            );
        }
    }

    fn booklet_settings(creep_pt: f32) -> PrintSetupSettings {
        PrintSetupSettings {
            target_paper: PageFormat::LetterLandscape,
            layout_mode: PrintLayoutMode::Booklet,
            booklet_creep_pt: creep_pt,
            draw_crop_marks: false,
            draw_cut_guides: false,
            print_dpi: 300.0,
            ..PrintSetupSettings::default()
        }
    }

    fn booklet_doc(pages: usize) -> PublisherDocument {
        // 5.5 x 8.5 in pages fit two-up on Letter landscape (11 x 8.5 in).
        text_page_doc(
            PageFormat::Custom {
                width_pt: 396.0,
                height_pt: 612.0,
            },
            pages,
            "PAGE {#page}",
        )
    }

    #[cfg(target_os = "windows")]
    fn count_non_white_rect(
        rgb: &[u8],
        width_px: u32,
        height_px: u32,
        x0: u32,
        x1: u32,
        y0: u32,
        y1: u32,
    ) -> usize {
        let w = width_px as usize;
        let h = height_px as usize;
        let mut count = 0usize;
        for y in y0 as usize..(y1 as usize).min(h) {
            for x in x0 as usize..(x1 as usize).min(w) {
                let idx = (y * w + x) * 3;
                if rgb[idx] < 240 || rgb[idx + 1] < 240 || rgb[idx + 2] < 240 {
                    count += 1;
                }
            }
        }
        count
    }

    #[cfg(target_os = "windows")]
    fn count_non_white(rgb: &[u8], width_px: u32, height_px: u32, x0: u32, x1: u32) -> usize {
        count_non_white_rect(rgb, width_px, height_px, x0, x1, 0, height_px)
    }

    #[cfg(target_os = "windows")]
    fn non_white_bounds(rgb: &[u8], width_px: u32, height_px: u32) -> Option<(u32, u32, u32, u32)> {
        let w = width_px as usize;
        let h = height_px as usize;
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut found = false;
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) * 3;
                if rgb[idx] < 240 || rgb[idx + 1] < 240 || rgb[idx + 2] < 240 {
                    found = true;
                    min_x = min_x.min(x as u32);
                    min_y = min_y.min(y as u32);
                    max_x = max_x.max(x as u32);
                    max_y = max_y.max(y as u32);
                }
            }
        }
        found.then_some((min_x, min_y, max_x, max_y))
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn duplex_back_side_offset_moves_only_back_sheet() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 2, "PAGE {#page}");
        let mut settings = PrintSetupSettings {
            target_paper: PageFormat::LetterPortrait,
            layout_mode: PrintLayoutMode::OnePagePerSheet,
            draw_crop_marks: false,
            draw_cut_guides: false,
            print_dpi: 72.0,
            back_side_offset_enabled: true,
            back_side_offset_x_pt: 36.0,
            back_side_offset_y_pt: 18.0,
            ..PrintSetupSettings::default()
        };
        let (w, h, front_base) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 0, 72.0, false)
                .expect("front render");
        let (_, _, front_with_offset) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 0, 72.0, true)
                .expect("front compensated render");
        assert_eq!(
            front_base, front_with_offset,
            "front sheet must not be shifted"
        );

        let (_, _, back_base) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 1, 72.0, false)
                .expect("back render");
        let (_, _, back_shifted) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 1, 72.0, true)
                .expect("back compensated render");
        let (base_x, base_y, _, _) = non_white_bounds(&back_base, w, h).expect("back base ink");
        let (shifted_x, shifted_y, _, _) =
            non_white_bounds(&back_shifted, w, h).expect("back shifted ink");
        assert!(
            shifted_x >= base_x + 30,
            "back should shift right by roughly 36 px: {} -> {}",
            base_x,
            shifted_x
        );
        assert!(
            shifted_y >= base_y + 12,
            "back should shift down by roughly 18 px: {} -> {}",
            base_y,
            shifted_y
        );

        // PDF export uses no duplex compensation.
        settings.print_dpi = 72.0;
        let (_, _, pdf_sheet) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 1, 72.0, false)
                .expect("PDF-style render");
        assert_eq!(pdf_sheet, back_base);
    }

    #[test]
    fn pdf_export_options_default_quality_and_jpeg_bytes() {
        let opts = PdfExportOptions::default();
        assert_eq!(opts.jpeg_quality, None);
        assert!(!opts.vector);
        assert!(opts.page_indices.is_none());
        assert!(opts.metadata_title.is_none());
        assert!(opts.metadata_author.is_none());
        assert!(opts.metadata_creator.is_none());

        // Auto quality retains the existing 96/100 DPI split; explicit quality
        // overrides it and values outside 1..=100 are rejected.
        assert_eq!(resolve_jpeg_quality(&opts, 150.0).unwrap(), 96);
        assert_eq!(resolve_jpeg_quality(&opts, 300.0).unwrap(), 96);
        assert_eq!(resolve_jpeg_quality(&opts, 301.0).unwrap(), 100);
        assert_eq!(resolve_jpeg_quality(&opts, 600.0).unwrap(), 100);
        let high = PdfExportOptions {
            jpeg_quality: Some(92),
            ..Default::default()
        };
        assert_eq!(resolve_jpeg_quality(&high, 150.0).unwrap(), 92);
        for bad_quality in [0_u8, 101, 255] {
            let bad = PdfExportOptions {
                jpeg_quality: Some(bad_quality),
                ..Default::default()
            };
            assert!(
                resolve_jpeg_quality(&bad, 300.0).is_err(),
                "quality {} must be rejected",
                bad_quality
            );
            assert!(validate_export_options(&bad).is_err());
        }

        // A real JPEG encode at quality 10 vs 100 must produce different bytes
        // (and valid JPEG SOI markers). This is pure image-crate code, no GDI+.
        let (w, h) = (64_u32, 64_u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push((x * 4) as u8);
                rgb.push((y * 4) as u8);
                rgb.push(((x * 7 + y * 13) % 256) as u8);
            }
        }
        let low = encode_rgb_jpeg(&rgb, w, h, 10).unwrap();
        let high = encode_rgb_jpeg(&rgb, w, h, 100).unwrap();
        assert_eq!(&low[..2], &[0xFF, 0xD8], "quality-10 output is not a JPEG");
        assert_eq!(
            &high[..2],
            &[0xFF, 0xD8],
            "quality-100 output is not a JPEG"
        );
        assert_ne!(low, high, "JPEG quality option must change encoded bytes");
        assert!(
            high.len() > low.len(),
            "quality 100 should be larger than quality 10"
        );
        assert!(encode_rgb_jpeg(&rgb, w, h, 0).is_err());
        assert!(encode_rgb_jpeg(&rgb, w, h, 101).is_err());
        assert!(
            encode_rgb_jpeg(&rgb[..rgb.len() - 1], w, h, 80).is_err(),
            "size mismatch must fail"
        );

        // The export entry point rejects invalid quality before touching GDI+.
        let doc = text_page_doc(PageFormat::LetterPortrait, 1, "PAGE {#page}");
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let bad = PdfExportOptions {
            jpeg_quality: Some(0),
            ..Default::default()
        };
        let err = build_pdf_stream_with_options(&doc, false, 150.0, &bad, &cancel, &mut noop)
            .unwrap_err();
        assert!(
            err.contains("JPEG quality"),
            "unexpected invalid-quality error: {}",
            err
        );
    }

    #[test]
    fn single_page_progress_counts_and_cancel_before_second_page() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 3, "PAGE {#page}");
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let pdf = build_pdf_stream_with_options(
            &doc,
            false,
            300.0,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
            },
        )
        .expect("vector PDF");
        assert_valid_pdf(&pdf);
        assert_eq!(
            calls,
            vec![
                (0, 3, "Preparing PDF".to_string()),
                (1, 3, "Rendering pages".to_string()),
                (2, 3, "Rendering pages".to_string()),
                (3, 3, "Rendering pages".to_string()),
                (3, 3, "Finalizing PDF".to_string()),
            ]
        );

        // Cancel after page 1 completes: page 2 must never be rendered and the
        // export returns the exact "Cancelled" error.
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let result = build_pdf_stream_with_options(
            &doc,
            false,
            300.0,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
                if cur == 1 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert_eq!(
            calls,
            vec![
                (0, 3, "Preparing PDF".to_string()),
                (1, 3, "Rendering pages".to_string()),
            ],
            "cancel must stop before page 2"
        );

        // Already-cancelled before the job starts: no progress, no output.
        let cancel = AtomicBool::new(true);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let result = build_pdf_stream_with_options(
            &doc,
            false,
            300.0,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
            },
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert!(
            calls.is_empty(),
            "cancelled-before-start must not report progress"
        );
    }

    #[test]
    fn page_selection_preserves_numbering_and_metadata() {
        let mut doc = text_page_doc(PageFormat::LetterPortrait, 3, "PAGE {#page} {#Name}");
        doc.csv_headers = vec!["Name".to_string()];
        doc.csv_rows = vec![
            vec!["Alpha".to_string()],
            vec!["Beta".to_string()],
            vec!["Gamma".to_string()],
        ];
        let opts = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![2, 0]),
            metadata_title: Some("Smoke (Test) & Co".to_string()),
            metadata_author: Some("Oxide QA".to_string()),
            metadata_creator: Some("Oxide Studio Publisher".to_string()),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(&doc, false, 300.0, &opts, &cancel, &mut noop)
            .expect("selected vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(
            text.matches("/Type /Page ").count(),
            2,
            "selected page count"
        );
        assert!(
            text.contains("(PAGE 3 Gamma) Tj"),
            "original page 3 numbering/CSV missing:\n{}",
            text
        );
        assert!(
            text.contains("(PAGE 1 Alpha) Tj"),
            "original page 1 numbering/CSV missing:\n{}",
            text
        );
        assert!(
            !text.contains("(PAGE 2 Beta) Tj"),
            "unselected page 2 must not be rendered"
        );
        assert!(
            text.find("(PAGE 3 Gamma) Tj").unwrap() < text.find("(PAGE 1 Alpha) Tj").unwrap(),
            "selection order should be preserved"
        );
        // 2 pages, no images: objects 1..7 (catalog, pages, 2 page objects,
        // 2 content streams, Info); xref/trailer /Size 8.
        assert!(
            text.contains("trailer\n<< /Size 8 /Root 1 0 R /Info 7 0 R >>"),
            "trailer:\n{}",
            text
        );
        assert_pdf_metadata(
            &pdf,
            &[
                ("Title", "(Smoke \\(Test\\) & Co)"),
                ("Author", "(Oxide QA)"),
                ("Creator", "(Oxide Studio Publisher)"),
            ],
        );

        // Empty and out-of-range selections are rejected.
        let empty = PdfExportOptions {
            vector: true,
            page_indices: Some(Vec::new()),
            ..Default::default()
        };
        let err = build_pdf_stream_with_options(&doc, false, 300.0, &empty, &cancel, &mut noop)
            .unwrap_err();
        assert!(
            err.contains("empty"),
            "unexpected empty-selection error: {}",
            err
        );
        let out_of_range = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![3]),
            ..Default::default()
        };
        let err =
            build_pdf_stream_with_options(&doc, false, 300.0, &out_of_range, &cancel, &mut noop)
                .unwrap_err();
        assert!(
            err.contains("out of range"),
            "unexpected out-of-range error: {}",
            err
        );

        // Duplicate indices are de-duplicated while preserving first-seen order.
        let duplicate = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![1, 1]),
            ..Default::default()
        };
        let dup_pdf =
            build_pdf_stream_with_options(&doc, false, 300.0, &duplicate, &cancel, &mut noop)
                .expect("dedup PDF");
        let dup_text = String::from_utf8_lossy(&dup_pdf);
        assert_eq!(dup_text.matches("/Type /Page ").count(), 1);
        assert!(dup_text.contains("(PAGE 2 Beta) Tj"));

        // Default (None) selects all pages.
        let all = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let all_pdf = build_pdf_stream_with_options(&doc, false, 300.0, &all, &cancel, &mut noop)
            .expect("all pages PDF");
        let all_text = String::from_utf8_lossy(&all_pdf);
        assert_eq!(all_text.matches("/Type /Page ").count(), 3);
        assert!(
            all_text.contains("(PAGE 1 Alpha) Tj")
                && all_text.contains("(PAGE 2 Beta) Tj")
                && all_text.contains("(PAGE 3 Gamma) Tj")
        );
    }

    #[test]
    fn raster_pdf_metadata_is_emitted_and_absent_when_unset() {
        let pages = vec![RasterPagePdfData {
            width_px: 2,
            height_px: 2,
            jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
        }];
        let boxes = PdfPageBoxes::full(612.0, 792.0);
        let plain = NativePdfExport::make_multi_image_pdf(&pages, boxes).expect("plain raster PDF");
        assert_valid_pdf(&plain);
        assert!(
            !String::from_utf8_lossy(&plain).contains("/Info "),
            "no metadata -> no /Info"
        );

        let metadata = PdfMetadata {
            title: Some("Smoke (Test) & Co".to_string()),
            author: Some("Oxide QA".to_string()),
            creator: Some("Oxide Studio Publisher".to_string()),
            ..Default::default()
        };
        let pdf = NativePdfExport::make_multi_image_pdf_with_info(&pages, boxes, &metadata)
            .expect("metadata raster PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        // 1 page: catalog, pages, page, image, content, Info -> /Size 7.
        assert!(
            text.contains("trailer\n<< /Size 7 /Root 1 0 R /Info 6 0 R >>"),
            "trailer:\n{}",
            text
        );
        assert_pdf_metadata(
            &pdf,
            &[
                ("Title", "(Smoke \\(Test\\) & Co)"),
                ("Author", "(Oxide QA)"),
                ("Creator", "(Oxide Studio Publisher)"),
            ],
        );

        // Non-ASCII metadata is UTF-16BE with BOM so it is not flattened to '?'.
        let unicode = PdfMetadata {
            title: Some("Café".to_string()),
            author: None,
            creator: None,
            ..Default::default()
        };
        let unicode_pdf = NativePdfExport::make_multi_image_pdf_with_info(&pages, boxes, &unicode)
            .expect("unicode metadata PDF");
        assert_valid_pdf(&unicode_pdf);
        assert_pdf_metadata(&unicode_pdf, &[("Title", "<FEFF00430061006600E9>")]);
    }

    #[test]
    fn nup_progress_cancel_before_second_sheet() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 3, "PAGE {#page}");
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::OnePagePerSheet,
            draw_crop_marks: false,
            ..PrintSetupSettings::default()
        };
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let result = build_nup_pdf_stream_with_options(
            &doc,
            &settings,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
                if cur == 1 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert_eq!(
            calls,
            vec![
                (0, 3, "Preparing PDF".to_string()),
                (1, 3, "Rendering sheets".to_string()),
            ],
            "cancel must stop before sheet 2"
        );

        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let pdf = build_nup_pdf_stream_with_options(
            &doc,
            &settings,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
            },
        )
        .expect("N-up vector PDF");
        assert_valid_pdf(&pdf);
        assert_eq!(
            calls,
            vec![
                (0, 3, "Preparing PDF".to_string()),
                (1, 3, "Rendering sheets".to_string()),
                (2, 3, "Rendering sheets".to_string()),
                (3, 3, "Rendering sheets".to_string()),
                (3, 3, "Finalizing PDF".to_string()),
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn mixed_tile_raster_pdf_uses_sheet_count_and_forces_raster() {
        let doc = text_page_doc(
            PageFormat::Custom {
                width_pt: 72.0,
                height_pt: 72.0,
            },
            1,
            "ID {#page}",
        );
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MixedTiles,
            target_paper: PageFormat::Photo3RPortrait,
            mixed_tiles: vec![
                MixedTileSpec {
                    source_page_idx: 0,
                    width_pt: 72.0,
                    height_pt: 72.0,
                    copies: 4,
                    fill: false,
                },
                MixedTileSpec {
                    source_page_idx: 0,
                    width_pt: 144.0,
                    height_pt: 144.0,
                    copies: 1,
                    fill: true,
                },
            ],
            ..PrintSetupSettings::default()
        };
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_nup_pdf_stream_with_options(&doc, &settings, &opts, &cancel, &mut noop)
            .expect("mixed-size raster PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/Type /Page ").count(), 1);
        assert!(text.contains("/MediaBox [0 0 252.00 360.00]"));
        assert!(
            text.contains("/Subtype /Image"),
            "mixed-size output must force raster pages"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn pvc_id_sheet_uses_exact_physical_sheet_and_raster_dimensions() {
        let doc = text_page_doc(
            PageFormat::Custom {
                width_pt: 72.0,
                height_pt: 72.0,
            },
            1,
            "ID",
        );
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            target_paper: PageFormat::PvcIdSheet,
            auto_calculate_grid: true,
            copies_count: 1,
            ..PrintSetupSettings::default()
        };
        let grid = settings.calculate_grid(&doc);
        assert!((grid.sheet_dim.x - 200.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32);
        assert!((grid.sheet_dim.y - 300.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32);

        let (preview_w, preview_h, _) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 0, 96.0_f32, false)
                .expect("PVC ID sheet preview raster");
        assert_eq!((preview_w, preview_h), (756, 1134));

        let pdf = NativePdfExport::build_nup_pdf_stream(&doc, &settings)
            .expect("PVC ID sheet raster PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/MediaBox [0 0 566.93 850.39]"),
            "PVC ID Sheet PDF page must be 200 x 300 mm (566.93 x 850.39 pt)"
        );
        assert!(
            text.contains("/Width 2362 /Height 3543"),
            "300 DPI raster must match the 200 x 300 mm sheet"
        );
    }

    #[test]
    fn cutting_bleed_vector_nup_uses_enlarged_clip_and_scaled_content() {
        let doc = text_page_doc(
            PageFormat::Custom {
                width_pt: 72.0,
                height_pt: 72.0,
            },
            1,
            "ID",
        );
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            target_paper: PageFormat::Photo5RPortrait,
            auto_calculate_grid: true,
            copies_count: 1,
            center_on_sheet: false,
            cutting_bleed_pt: POINTS_PER_MM,
            ..PrintSetupSettings::default()
        };
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_nup_pdf_stream_with_options(&doc, &settings, &opts, &cancel, &mut noop)
            .expect("vector N-up PDF with cutting bleed");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 360.00 504.00]"));
        assert!(
            text.contains("-2.83 -2.83 77.67 77.67 re W n"),
            "vector N-up clip must include the bleed margin"
        );
        assert!(
            text.contains("1.078740 0 0 1.078740 -2.83 -2.83 cm"),
            "vector N-up page content must scale into the bleed"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn cutting_bleed_scales_tile_artwork_into_bleed_margin() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 72.0,
            height_pt: 72.0,
        });
        let mut shape = simple_text_frame(1, "");
        shape.x = 0.0_f32;
        shape.y = 0.0_f32;
        shape.width = 72.0_f32;
        shape.height = 72.0_f32;
        shape.payload = ElementPayload::Shape {
            kind: ShapeKind::Rectangle { corner_radius: 0.0 },
            fill: FillStyle::Solid([255, 0, 0, 255]),
            stroke: StrokeStyle::default(),
            shadow: ShadowEffect::default(),
        };
        doc.pages[0].elements.insert(1, shape);

        let base = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            target_paper: PageFormat::Photo5RPortrait,
            auto_calculate_grid: true,
            copies_count: 1,
            center_on_sheet: false,
            ..PrintSetupSettings::default()
        };
        let (w_plain, h_plain, rgb_plain) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &base, 0, 300.0, false)
                .expect("plain sheet raster");
        let with_bleed = PrintSetupSettings {
            cutting_bleed_pt: POINTS_PER_MM,
            ..base.clone()
        };
        let (w_bleed, h_bleed, rgb_bleed) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &with_bleed, 0, 300.0, false)
                .expect("bleed sheet raster");
        assert_eq!((w_plain, h_plain), (w_bleed, h_bleed));

        // Mid-point of the right bleed margin: inside the enlarged first tile but outside
        // its final trim. Without bleed it falls in an empty tile slot.
        let bleed_x = (21.6_f32 + 72.0_f32 + POINTS_PER_MM * 1.5_f32) * 300.0_f32 / POINTS_PER_INCH;
        let sample_x = bleed_x.round() as u32;
        let sample_y = 100_u32;
        let idx = ((sample_y * w_plain + sample_x) * 3) as usize;
        let plain = [rgb_plain[idx], rgb_plain[idx + 1], rgb_plain[idx + 2]];
        let bleed = [rgb_bleed[idx], rgb_bleed[idx + 1], rgb_bleed[idx + 2]];
        assert!(
            bleed[0] > 180 && bleed[1] < 100 && bleed[2] < 100,
            "bleed margin should show scaled red artwork, got {bleed:?}"
        );
        assert!(
            plain[0] > 220 && plain[1] > 220 && plain[2] > 220,
            "without bleed the same point should be empty white, got {plain:?}"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn mixed_tile_raster_renderer_draws_each_tile_at_its_own_size() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 72.0,
            height_pt: 72.0,
        });
        let mut shape = simple_text_frame(1, "");
        shape.x = 0.0_f32;
        shape.y = 0.0_f32;
        shape.width = 72.0_f32;
        shape.height = 72.0_f32;
        shape.payload = ElementPayload::Shape {
            kind: ShapeKind::Rectangle { corner_radius: 0.0 },
            fill: FillStyle::Solid([255, 0, 0, 255]),
            stroke: StrokeStyle::default(),
            shadow: ShadowEffect::default(),
        };
        doc.pages[0].elements.insert(1, shape);
        let settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MixedTiles,
            target_paper: PageFormat::Photo3RPortrait,
            mixed_tiles: vec![
                MixedTileSpec {
                    source_page_idx: 0,
                    width_pt: 72.0,
                    height_pt: 72.0,
                    copies: 4,
                    fill: false,
                },
                MixedTileSpec {
                    source_page_idx: 0,
                    width_pt: 144.0,
                    height_pt: 144.0,
                    copies: 1,
                    fill: false,
                },
            ],
            ..PrintSetupSettings::default()
        };
        let (w, h, rgb) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 0, 72.0_f32, false)
                .expect("mixed raster sheet");
        assert_eq!((w, h), (252, 360));
        for (x, y) in [
            (126usize, 108usize),
            (90, 216),
            (162, 216),
            (90, 288),
            (162, 288),
        ] {
            let idx = (y * w as usize + x) * 3;
            assert!(
                rgb[idx] > 200,
                "tile pixel should be red: {:?}",
                &rgb[idx..idx + 3]
            );
            assert!(rgb[idx + 1] < 50);
            assert!(rgb[idx + 2] < 50);
        }

        // A Passport tile with Fill enabled must center-crop instead of letterboxing.
        let passport_settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MixedTiles,
            target_paper: PageFormat::Photo3RPortrait,
            mixed_tiles: vec![MixedTileSpec {
                source_page_idx: 0,
                width_pt: MIXED_TILE_PASSPORT_W_PT,
                height_pt: MIXED_TILE_PASSPORT_H_PT,
                copies: 1,
                fill: true,
            }],
            ..PrintSetupSettings::default()
        };
        let layout = passport_settings.calculate_mixed_layout(&doc);
        let placement = layout.sheets[0].placements[0];
        let (pw, ph, prgb) = NativePageRasterizer::render_sheet_layout_to_rgb(
            &doc,
            &passport_settings,
            0,
            72.0_f32,
            false,
        )
        .expect("passport raster sheet");
        assert_eq!((pw, ph), (252, 360));
        let sample_x =
            ((placement.x_pt + placement.width_pt * 0.5_f32).round() as usize).min(pw as usize - 1);
        let sample_y = ((placement.y_pt + 8.0_f32).round() as usize).min(ph as usize - 1);
        let idx = (sample_y * pw as usize + sample_x) * 3;
        assert!(
            prgb[idx] > 200,
            "passport fill-crop top edge should be red: {:?}",
            &prgb[idx..idx + 3]
        );
        assert!(prgb[idx + 1] < 50);
        assert!(prgb[idx + 2] < 50);
    }

    #[test]
    fn booklet_slot_plan_mapping_blanks_and_creep() {
        let doc = booklet_doc(8);
        let settings = booklet_settings(12.0);
        let grid = settings.calculate_grid(&doc);
        assert_eq!((grid.total_sheets, grid.cols, grid.rows), (4, 2, 1));
        assert_eq!((grid.start_x, grid.start_y), (0.0, 0.0));
        assert_eq!((grid.step_x, grid.step_y), (396.0, 612.0));
        let sides = crate::imposition::booklet_sides(8);
        assert_eq!(sides.len(), 4);

        // Physical sheet 0 (outermost, no creep): 8|1 then 2|7.
        let plan = nup_slot_plan(&doc, &settings, &grid, &sides, 0, 0, 0, 2, 2, 0).unwrap();
        assert_eq!((plan.page, plan.text_idx, plan.tile_x), (Some(7), 7, 0.0));
        assert_eq!(plan.gap_h, 0.0);
        let plan = nup_slot_plan(&doc, &settings, &grid, &sides, 0, 0, 1, 2, 2, 0).unwrap();
        assert_eq!((plan.page, plan.text_idx, plan.tile_x), (Some(0), 0, 396.0));
        assert_eq!(plan.gap_h, 0.0);

        // Physical sheet 1 (innermost, creep ±12): 6|3 then 4|5. Left page
        // shifts right by 12, right page shifts left by 12, so the effective
        // gutter for crop-mark reach is -24 (no interior marks).
        let plan = nup_slot_plan(&doc, &settings, &grid, &sides, 2, 0, 0, 2, 2, 0).unwrap();
        assert_eq!((plan.page, plan.text_idx, plan.tile_x), (Some(5), 5, 12.0));
        assert_eq!(plan.gap_h, -24.0);
        let plan = nup_slot_plan(&doc, &settings, &grid, &sides, 2, 0, 1, 2, 2, 0).unwrap();
        assert_eq!((plan.page, plan.text_idx, plan.tile_x), (Some(2), 2, 384.0));
        assert_eq!(plan.gap_h, -24.0);

        // Creep makes the halves overlap, so interior crop marks must be
        // suppressed while the outer sheet-margin marks stay inside the sheet.
        let (left, right, top, bottom) = tile_crop_mark_reach(
            12.0, 0.0, 396.0, 612.0, 792.0, 612.0, 0, 0, 2, 1, -24.0, 0.0,
        );
        assert_eq!((left, right, top, bottom), (9.0, 0.0, 0.0, 0.0));
        let (left, right, top, bottom) = tile_crop_mark_reach(
            384.0, 0.0, 396.0, 612.0, 792.0, 612.0, 1, 0, 2, 1, -24.0, 0.0,
        );
        assert_eq!((left, right, top, bottom), (0.0, 9.0, 0.0, 0.0));

        // 5 pages pads to 8: blanks on the outer-left front, inner-right back
        // and inner-left front, while every real page remains reachable once.
        let short = booklet_doc(5);
        let short_grid = settings.calculate_grid(&short);
        assert_eq!(short_grid.total_sheets, 4);
        let sides = crate::imposition::booklet_sides(5);
        type SideExpect = ((Option<usize>, Option<usize>), (f32, f32));
        let expected: [SideExpect; 4] = [
            ((None, Some(0)), (0.0, 396.0)),
            ((Some(1), None), (0.0, 396.0)),
            ((None, Some(2)), (12.0, 384.0)),
            ((Some(3), Some(4)), (12.0, 384.0)),
        ];
        for (side_idx, ((left, right), (x_left, x_right))) in expected.into_iter().enumerate() {
            let left_plan = nup_slot_plan(
                &short,
                &settings,
                &short_grid,
                &sides,
                side_idx,
                0,
                0,
                2,
                2,
                0,
            )
            .unwrap();
            let right_plan = nup_slot_plan(
                &short,
                &settings,
                &short_grid,
                &sides,
                side_idx,
                0,
                1,
                2,
                2,
                0,
            )
            .unwrap();
            assert_eq!(
                (left_plan.page, left_plan.tile_x),
                (left, x_left),
                "side {} left",
                side_idx
            );
            assert_eq!(
                (right_plan.page, right_plan.tile_x),
                (right, x_right),
                "side {} right",
                side_idx
            );
        }
        assert_eq!(
            selected_nup_page_indices(&short, &settings, &short_grid, &[0]),
            vec![0]
        );
        assert_eq!(
            selected_nup_page_indices(&short, &settings, &short_grid, &[1]),
            vec![1]
        );
        assert_eq!(
            selected_nup_page_indices(&short, &settings, &short_grid, &[2]),
            vec![2]
        );
        assert_eq!(
            selected_nup_page_indices(&short, &settings, &short_grid, &[3]),
            vec![3, 4]
        );
        assert_eq!(
            selected_nup_page_indices(&short, &settings, &short_grid, &[0, 1, 2, 3]),
            vec![0, 1, 2, 3, 4]
        );
    }

    #[test]
    fn vector_booklet_renders_sides_blanks_creep_and_progress() {
        let doc = booklet_doc(5);
        let settings = booklet_settings(12.0);
        let opts = PdfExportOptions {
            vector: true,
            metadata_title: Some("Booklet QA".to_string()),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let pdf = build_nup_pdf_stream_with_options(
            &doc,
            &settings,
            &opts,
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
            },
        )
        .expect("booklet vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(
            text.matches("/Type /Page ").count(),
            4,
            "5 pages -> 4 booklet sides"
        );
        for n in 1..=5 {
            assert_eq!(
                text.matches(&format!("(PAGE {n}) Tj")).count(),
                1,
                "page {} must appear exactly once",
                n
            );
        }
        assert!(
            !text.contains("(PAGE 6) Tj"),
            "blank padding pages must not render content"
        );

        // Positions prove both left/right mapping and creep: side 0 right=396,
        // side 1 left=0, side 2 right=384 (no blank left content), side 3
        // left=12 and right=384. Blank halves emit no tile transform at all.
        assert_eq!(text.matches("1 0 0 1 396.00 0.00 cm").count(), 1);
        assert_eq!(text.matches("1 0 0 1 0.00 0.00 cm").count(), 1);
        assert_eq!(text.matches("1 0 0 1 12.00 0.00 cm").count(), 1);
        assert_eq!(text.matches("1 0 0 1 384.00 0.00 cm").count(), 2);
        assert_eq!(
            calls,
            vec![
                (0, 4, "Preparing PDF".to_string()),
                (1, 4, "Rendering sheets".to_string()),
                (2, 4, "Rendering sheets".to_string()),
                (3, 4, "Rendering sheets".to_string()),
                (4, 4, "Rendering sheets".to_string()),
                (4, 4, "Finalizing PDF".to_string()),
            ]
        );
        assert_pdf_metadata(&pdf, &[("Title", "(Booklet QA)")]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_default_is_raster_and_vector_option_forces_vector() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 2, "PAGE {#page}");
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let raster = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &PdfExportOptions::default(),
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
            },
        )
        .expect("default Windows raster PDF");
        assert_valid_pdf(&raster);
        let raster_text = String::from_utf8_lossy(&raster);
        assert!(
            raster_text.contains("/Filter /DCTDecode"),
            "default Windows export must be raster"
        );
        assert!(
            !raster_text.contains("/Font"),
            "raster pages must not contain vector fonts"
        );
        assert_eq!(raster_text.matches("/Type /Page ").count(), 2);
        assert_eq!(calls.len(), 4, "start + 2 pages + finalize");

        // Raster selection: only the selected page is rasterized and emitted.
        let selected_opts = PdfExportOptions {
            page_indices: Some(vec![1]),
            ..Default::default()
        };
        let selected = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &selected_opts,
            &cancel,
            &mut |_, _, _| {},
        )
        .expect("selected raster PDF");
        assert_valid_pdf(&selected);
        assert_eq!(
            String::from_utf8_lossy(&selected)
                .matches("/Type /Page ")
                .count(),
            1
        );

        // opts.vector forces the vector builder even on Windows.
        let vector_opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let vector = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &vector_opts,
            &cancel,
            &mut |_, _, _| {},
        )
        .expect("forced vector PDF on Windows");
        assert_valid_pdf(&vector);
        let vector_text = String::from_utf8_lossy(&vector);
        assert!(
            vector_text.contains("/Font"),
            "forced vector export must contain fonts"
        );
        assert!(
            !vector_text.contains("/Filter /DCTDecode"),
            "forced vector export must not be raster"
        );
        assert_eq!(vector_text.matches("/Type /Page ").count(), 2);
        assert!(vector_text.contains("(PAGE 1) Tj") && vector_text.contains("(PAGE 2) Tj"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_raster_export_cancels_between_pages() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 3, "PAGE {#page}");
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let result = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &PdfExportOptions::default(),
            &cancel,
            &mut |cur, total, stage| {
                calls.push((cur, total, stage.to_string()));
                if cur == 1 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert_eq!(
            calls,
            vec![
                (0, 3, "Preparing PDF".to_string()),
                (1, 3, "Rendering pages".to_string()),
            ],
            "raster cancel must stop before page 2"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_booklet_raster_uses_side_mapping_blanks_and_creep() {
        let doc = booklet_doc(5);
        let settings = booklet_settings(12.0);
        // 72 DPI: sheet = 792x612 pixels, page = 396x612 pixels.
        let (w, h, side0) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 0, 72.0, false)
                .expect("render booklet side 0");
        assert_eq!((w, h), (792, 612));
        // Side 0: only page 1 on the right half (x=396).
        assert_eq!(
            count_non_white(&side0, w, h, 0, 380),
            0,
            "side 0 left half must be blank"
        );
        assert!(
            count_non_white(&side0, w, h, 400, 790) > 0,
            "side 0 right half must contain page 1"
        );

        // Side 2: only page 3 on the right half; creep shifts it to x=384.
        let (_, _, side2) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 2, 72.0, false)
                .expect("render booklet side 2");
        assert_eq!(
            count_non_white(&side2, w, h, 0, 380),
            0,
            "side 2 left half must be blank (blank page)"
        );
        assert!(
            count_non_white(&side2, w, h, 400, 790) > 0,
            "side 2 right half must contain page 3"
        );

        // Side 3: pages 4 (left, creep-shifted to x=12) and 5 (right, x=384).
        let (_, _, side3) =
            NativePageRasterizer::render_sheet_layout_to_rgb(&doc, &settings, 3, 72.0, false)
                .expect("render booklet side 3");
        assert!(
            count_non_white(&side3, w, h, 0, 380) > 0,
            "side 3 creep-shifted left page missing"
        );
        assert!(
            count_non_white(&side3, w, h, 400, 790) > 0,
            "side 3 right page missing"
        );

        // End-to-end default (raster) N-up export in Booklet mode: four sides,
        // sheet-sized boxes and valid xref; progress is reported per side.
        let mut export_settings = settings;
        export_settings.print_dpi = 150.0;
        let cancel = AtomicBool::new(false);
        let mut calls: Vec<(usize, usize, String)> = Vec::new();
        let pdf = build_nup_pdf_stream_with_options(
            &doc,
            &export_settings,
            &PdfExportOptions::default(),
            &cancel,
            &mut |cur, total, stage| calls.push((cur, total, stage.to_string())),
        )
        .expect("raster booklet PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(
            text.matches("/Type /Page ").count(),
            4,
            "booklet must export one page per side"
        );
        assert!(
            text.contains("/MediaBox [0 0 792.00 612.00]"),
            "booklet sheet box missing"
        );
        assert!(
            text.contains("/TrimBox [0.00 0.00 792.00 612.00]"),
            "booklet trim must equal sheet"
        );
        assert!(
            text.contains("/Filter /DCTDecode"),
            "default Windows booklet export must be raster"
        );
        assert_eq!(calls.len(), 6, "start + 4 sides + finalize");
        assert_eq!(calls[0], (0, 4, "Preparing PDF".to_string()));
        assert_eq!(calls[1], (1, 4, "Rendering sheets".to_string()));
        assert_eq!(calls[5], (4, 4, "Finalizing PDF".to_string()));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_jpeg_quality_option_changes_pdf_bytes() {
        let doc = text_page_doc(
            PageFormat::Custom {
                width_pt: 200.0,
                height_pt: 200.0,
            },
            1,
            "PAGE {#page}",
        );
        let cancel = AtomicBool::new(false);
        let low_opts = PdfExportOptions {
            jpeg_quality: Some(10),
            ..Default::default()
        };
        let high_opts = PdfExportOptions {
            jpeg_quality: Some(100),
            ..Default::default()
        };
        let low = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &low_opts,
            &cancel,
            &mut |_, _, _| {},
        )
        .expect("low-quality raster PDF");
        let high = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &high_opts,
            &cancel,
            &mut |_, _, _| {},
        )
        .expect("high-quality raster PDF");
        assert_valid_pdf(&low);
        assert_valid_pdf(&high);
        assert_ne!(
            low, high,
            "JPEG quality option must change the generated PDF bytes"
        );
        assert!(
            high.len() > low.len(),
            "quality 100 PDF ({} bytes) should exceed quality 10 ({} bytes)",
            high.len(),
            low.len()
        );
    }

    // ---------------------------------------------------------------------
    // v1.3 follow-up: shared text layout in raster/vector export.
    // ---------------------------------------------------------------------

    fn build_vector_pdf(doc: &PublisherDocument) -> Vec<u8> {
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        build_pdf_stream_with_options(doc, false, 300.0, &opts, &cancel, &mut noop)
            .expect("vector PDF")
    }

    #[test]
    fn shared_text_layout_helpers_and_base14_measurer_follow_core() {
        // Base-14 estimate tables and key widths.
        assert_eq!(PDF_TIMES_R.len(), 95);
        assert_eq!(PDF_TIMES_B.len(), 95);
        let sans = Base14TextMeasurer {
            family: VectorFontFamily::Sans,
            bold: false,
        };
        let sans_bold = Base14TextMeasurer {
            family: VectorFontFamily::Sans,
            bold: true,
        };
        let serif = Base14TextMeasurer {
            family: VectorFontFamily::Serif,
            bold: false,
        };
        let serif_bold = Base14TextMeasurer {
            family: VectorFontFamily::Serif,
            bold: true,
        };
        let mono = Base14TextMeasurer {
            family: VectorFontFamily::Mono,
            bold: false,
        };
        assert!(
            (sans.measure_width("M", 10.0) - 8.33).abs() < 1e-3,
            "Helvetica M"
        );
        assert!(
            (sans.measure_width(" ", 10.0) - 2.78).abs() < 1e-3,
            "Helvetica space"
        );
        assert!(
            (sans_bold.measure_width("M", 10.0) - 8.33).abs() < 1e-3,
            "Helvetica-Bold M"
        );
        assert!(
            (serif.measure_width("M", 10.0) - 8.89).abs() < 1e-3,
            "Times-Roman M"
        );
        assert!(
            (serif_bold.measure_width("M", 10.0) - 9.44).abs() < 1e-3,
            "Times-Bold M"
        );
        assert!(
            (mono.measure_width("abcd", 10.0) - 24.0).abs() < 1e-3,
            "Courier 600/1000"
        );
        assert_eq!(sans.measure_width("", 10.0), 0.0);
        assert_eq!(sans.measure_width("M", f32::NAN), 0.0);
        assert_eq!(sans.measure_width("M", 0.0), 0.0);
        assert_eq!(
            vector_font_family("Times New Roman"),
            VectorFontFamily::Serif
        );
        assert_eq!(vector_font_family("Consolas"), VectorFontFamily::Mono);
        assert_eq!(vector_font_family("Segoe UI"), VectorFontFamily::Sans);
        assert_eq!(
            vector_font_family("Times New Roman Mono"),
            VectorFontFamily::Serif
        );
        assert_eq!(vector_font_tag(VectorFontFamily::Sans, false, false), "/F1");
        assert_eq!(vector_font_tag(VectorFontFamily::Serif, true, true), "/F8");
        assert_eq!(vector_font_tag(VectorFontFamily::Mono, true, true), "/F12");

        // Known frame: 100x40, padding [2,3,4,5] -> content 92x34; 2 columns,
        // gutter 10 -> column width 41; 10pt/1.0 line height -> 3 lines/column.
        let measurer = Base14TextMeasurer {
            family: VectorFontFamily::Sans,
            bold: false,
        };
        let input = TextLayoutInput {
            text: "aa\nbb\ncc\ndd\nee\nff\ngg",
            frame_width: 100.0,
            frame_height: 40.0,
            padding_pt: [2.0, 3.0, 4.0, 5.0],
            columns: 2,
            column_gutter_pt: 10.0,
            font_size: 10.0,
            line_height_factor: 1.0,
            auto_shrink: false,
        };
        let (result, meta) = layout_text_with_meta(&input, &measurer);
        let texts: Vec<&str> = result.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["aa", "bb", "cc", "dd", "ee", "ff", "gg"]);
        assert_eq!(result.total_lines, 7);
        assert_eq!(result.max_lines, 6);
        assert!(
            result.overflow,
            "7 lines in a 6-line frame must report overflow"
        );
        assert_eq!(meta.len(), 7);
        let expected: [(usize, f32, f32); 7] = [
            (0, 5.0, 2.0),
            (0, 5.0, 12.0),
            (0, 5.0, 22.0),
            (1, 56.0, 2.0),
            (1, 56.0, 12.0),
            (1, 56.0, 22.0),
            (1, 56.0, 32.0),
        ];
        for (line, &(col, x, y)) in result.lines.iter().zip(expected.iter()) {
            assert_eq!(line.column, col, "column for {:?}", line.text);
            assert!(
                (line.x - x).abs() < 1e-3,
                "x for {:?}: {}",
                line.text,
                line.x
            );
            assert!(
                (line.y - y).abs() < 1e-3,
                "y for {:?}: {}",
                line.text,
                line.y
            );
            assert!((line.line_height - 10.0).abs() < 1e-3);
        }
        let heights = text_column_heights(&result.lines, 2, 2.0);
        assert!((heights[0] - 30.0).abs() < 1e-3);
        assert!((heights[1] - 40.0).abs() < 1e-3);
        assert_eq!(text_vertical_shift(VerticalAlign::Top, 34.0, 30.0), 0.0);
        assert_eq!(text_vertical_shift(VerticalAlign::Center, 34.0, 30.0), 2.0);
        assert_eq!(text_vertical_shift(VerticalAlign::Bottom, 34.0, 20.0), 14.0);
        assert_eq!(
            text_vertical_shift(VerticalAlign::Center, 34.0, 40.0),
            0.0,
            "overflow pins to top"
        );
        assert_eq!(text_align_offset(HorizontalAlign::Left, 60.0, 22.24), 0.0);
        assert_eq!(
            text_align_offset(HorizontalAlign::Justified, 60.0, 22.24),
            0.0
        );
        assert!((text_align_offset(HorizontalAlign::Center, 60.0, 22.24) - 18.88).abs() < 1e-3);
        assert!((text_align_offset(HorizontalAlign::Right, 60.0, 22.24) - 37.76).abs() < 1e-3);
        // Line wider than its column follows canvas semantics (negative offset, no clamp).
        assert!((text_align_offset(HorizontalAlign::Right, 40.0, 100.0) + 60.0).abs() < 1e-3);

        // Auto-shrink: "hello world" is 4.946 em wide in Helvetica. Frame width
        // 90 => fitted size ~18.2pt, one line; at 20pt it wraps and overflows
        // the 20pt-tall frame. This exercises the shared min-size/binary search.
        let auto_input = TextLayoutInput {
            text: "hello world",
            frame_width: 90.0,
            frame_height: 20.0,
            padding_pt: [0.0; 4],
            columns: 1,
            column_gutter_pt: 0.0,
            font_size: 20.0,
            line_height_factor: 1.0,
            auto_shrink: true,
        };
        let (auto, auto_meta) = layout_text_with_meta(&auto_input, &measurer);
        assert!(!auto.overflow);
        assert_eq!(auto.total_lines, 1);
        assert!(
            auto.font_size > 18.0 && auto.font_size < 18.3,
            "fitted size {}",
            auto.font_size
        );
        assert!(auto.lines[0].width <= 90.0 + 0.01);
        assert_eq!(auto_meta.len(), 1);
        assert!(auto_meta[0].is_last_in_paragraph);

        // Justified consumer helpers mirror the canvas rules.
        let measure = |t: &str| t.chars().count() as f32 * 5.0;
        assert_eq!(
            justify_line_words("aa bb cc", 61.0, measure).unwrap(),
            vec![
                ("aa".to_string(), 0.0),
                ("bb".to_string(), 25.5),
                ("cc".to_string(), 51.0)
            ]
        );
        assert_eq!(
            justify_line_words("  aa bb", 40.0, measure).unwrap(),
            vec![("aa".to_string(), 10.0), ("bb".to_string(), 30.0)]
        );
        assert!(justify_line_words("word", 100.0, measure).is_none());
        assert!(justify_line_words("aa bb", 25.0, measure).is_none());
        assert!(justify_line_words("", 100.0, measure).is_none());

        let line = |text: &str, column: usize, y: f32, width: f32| TextLayoutLine {
            text: text.to_string(),
            column,
            x: 0.0,
            y,
            width,
            line_height: 10.0,
        };
        let flags_lines = vec![
            line("aa bb", 0, 0.0, 40.0),
            line("cc", 0, 10.0, 20.0),
            line("dd ee", 1, 0.0, 40.0),
            line("ff", 1, 10.0, 10.0),
        ];
        let flags_meta = vec![
            LineMeta {
                paragraph: 0,
                is_last_in_paragraph: false,
            },
            LineMeta {
                paragraph: 0,
                is_last_in_paragraph: true,
            },
            LineMeta {
                paragraph: 1,
                is_last_in_paragraph: false,
            },
            LineMeta {
                paragraph: 1,
                is_last_in_paragraph: true,
            },
        ];
        assert_eq!(
            justified_line_flags(&flags_lines, &flags_meta, 2, 50.0),
            vec![true, false, true, false]
        );
        // Full-width lines and single-word lines are never stretched.
        let full_lines = vec![line("aa bb", 0, 0.0, 50.0), line("cc", 0, 10.0, 20.0)];
        assert_eq!(
            justified_line_flags(&full_lines, &flags_meta[..2], 1, 50.0),
            vec![false, false]
        );
    }

    #[test]
    fn vector_text_uses_shared_layout_alignment_justification_and_auto_shrink() {
        // Justified: Helvetica 20pt "aa bb" is 50.04pt wide in a 60pt column,
        // so the line stretches "bb" to x=37.76 (frame x=100 -> 137.76); "cc"
        // wraps to the second line. Frame is at y=100, h=60 on 792pt Letter, so
        // baseline 0 is 676.40 and baseline 1 is 656.40.
        let style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            align: HorizontalAlign::Justified,
            ..TextStyle::default()
        };
        let doc = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "aa bb cc",
            100.0,
            100.0,
            60.0,
            60.0,
            style,
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(aa) Tj") && text.contains("(bb) Tj") && text.contains("(cc) Tj"),
            "word runs:\n{}",
            text
        );
        assert!(
            !text.contains("(aa bb) Tj"),
            "justified line should be drawn word-by-word"
        );
        assert!(
            text.contains("100.00 676.40 Td"),
            "first word expected at frame left:\n{}",
            text
        );
        assert!(
            text.contains("137.76 676.40 Td"),
            "stretched second word expected at 137.76:\n{}",
            text
        );
        assert!(
            text.contains("100.00 656.40 Td"),
            "wrapped second line expected on row 1:\n{}",
            text
        );

        // Center alignment: slack (60 - 22.24)/2 = 18.88 -> x=118.88.
        let center_style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            align: HorizontalAlign::Center,
            ..TextStyle::default()
        };
        let center = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "aa",
            100.0,
            100.0,
            60.0,
            60.0,
            center_style,
        );
        let center_text = String::from_utf8_lossy(&build_vector_pdf(&center)).into_owned();
        assert!(
            center_text.contains("118.88 676.40 Td"),
            "center alignment:\n{}",
            center_text
        );

        // Right alignment: slack 37.76 -> x=137.76.
        let right_style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            align: HorizontalAlign::Right,
            ..TextStyle::default()
        };
        let right = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "aa",
            100.0,
            100.0,
            60.0,
            60.0,
            right_style,
        );
        let right_text = String::from_utf8_lossy(&build_vector_pdf(&right)).into_owned();
        assert!(
            right_text.contains("137.76 676.40 Td"),
            "right alignment:\n{}",
            right_text
        );

        // Vertical center: two 20pt rows use 40 of 60pt content -> 10pt shift,
        // so the first baseline is 666.40 (and the second 646.40).
        let mut vertical = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "aa\nbb",
            100.0,
            100.0,
            60.0,
            60.0,
            TextStyle {
                font_size: 20.0,
                line_height_factor: 1.0,
                ..TextStyle::default()
            },
        );
        if let Some(elem) = vertical.pages[0].elements.get_mut(&1) {
            if let ElementPayload::TextFrame { vertical_align, .. } = &mut elem.payload {
                *vertical_align = VerticalAlign::Center;
            }
        }
        let vertical_text = String::from_utf8_lossy(&build_vector_pdf(&vertical)).into_owned();
        assert!(
            vertical_text.contains("100.00 666.40 Td"),
            "vertical center:\n{}",
            vertical_text
        );
        assert!(
            vertical_text.contains("100.00 646.40 Td"),
            "vertical center second row:\n{}",
            vertical_text
        );

        // Auto-shrink: "hello world" at 20pt needs 98.92pt; in a 90x20 frame
        // the shared core fits it on one line at ~18.2pt.
        let shrink_style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            auto_shrink_to_fit: true,
            ..TextStyle::default()
        };
        let shrink = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "hello world",
            100.0,
            100.0,
            90.0,
            20.0,
            shrink_style,
        );
        let shrink_pdf = build_vector_pdf(&shrink);
        assert_valid_pdf(&shrink_pdf);
        let shrink_text = String::from_utf8_lossy(&shrink_pdf);
        assert!(
            shrink_text.contains("(hello world) Tj"),
            "shared auto-shrink should keep one line:\n{}",
            shrink_text
        );
        assert!(
            !shrink_text.contains("(hello) Tj"),
            "auto-shrink must not leave two lines"
        );
        assert!(
            !shrink_text.contains("/F1 20.00 Tf"),
            "auto-shrink must reduce font size:\n{}",
            shrink_text
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn gdi_text_measurer_measures_with_selected_font_and_falls_back() {
        assert!(
            ensure_gdiplus_started(),
            "GDI+ must start for raster text measurement"
        );
        unsafe {
            assert!(
                GdipTextMeasurer::new(std::ptr::null_mut(), 0).is_none(),
                "missing family must report no measurer"
            );
            // Missing names resolve through create_font_family's Segoe UI/Arial fallback.
            let family = NativePageRasterizer::create_font_family("No Such Export Font 123")
                .expect("font family fallback (Segoe UI/Arial) should resolve");
            let measurer =
                GdipTextMeasurer::new(family, 0).expect("GDI+ measurer should construct");
            assert_eq!(measurer.measure_width("", 20.0), 0.0);
            let narrow = measurer.measure_width("iiii", 20.0);
            let wide = measurer.measure_width("WWWW", 20.0);
            assert!(
                narrow > 0.0 && wide > narrow * 1.5,
                "GDI+ widths narrow={} wide={}",
                narrow,
                wide
            );
            let at10 = measurer.measure_width("Hello", 10.0);
            let at20 = measurer.measure_width("Hello", 20.0);
            assert!(at10 > 0.0);
            assert!(
                at20 > at10 * 1.7 && at20 < at10 * 2.3,
                "GDI+ width should scale with font size: 10pt={} 20pt={}",
                at10,
                at20
            );
            assert_eq!(measurer.measure_width("Hello", f32::NAN), 0.0);

            // The same adapter drives the shared core for raster auto-shrink:
            // 20pt "Hello world" is wider than 90pt, so the fitted size must
            // drop and still fit on one line in a 20pt-tall frame.
            let input = TextLayoutInput {
                text: "Hello world",
                frame_width: 90.0,
                frame_height: 20.0,
                padding_pt: [0.0; 4],
                columns: 1,
                column_gutter_pt: 0.0,
                font_size: 20.0,
                line_height_factor: 1.0,
                auto_shrink: true,
            };
            let layout = layout_text_with_meta(&input, &measurer).0;
            assert!(
                !layout.overflow,
                "GDI+ auto-shrink should fit Hello world in 90x20"
            );
            assert_eq!(layout.total_lines, 1);
            assert!(
                layout.font_size < 20.0 && layout.font_size >= 5.0,
                "fitted {}",
                layout.font_size
            );
            assert!(layout.lines[0].width <= 90.0 + 0.5);
            drop(measurer);
            GdipDeleteFontFamily(family);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_raster_text_clips_to_frame_with_shared_layout() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 300.0,
            height_pt: 200.0,
        });
        let style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            ..TextStyle::default()
        };
        let elem = text_frame_element(
            1,
            "AAAA BBBB CCCC DDDD EEEE FFFF GGGG",
            80.0,
            60.0,
            80.0,
            30.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [2.0; 4],
        );
        doc.pages[0].elements.insert(elem.id, elem);
        let (w, h, rgb) = NativePageRasterizer::render_page_layout_to_rgb(&doc, 0, 72.0)
            .expect("raster text page");
        assert_eq!((w, h), (300, 200));
        // Content clip is x=82..158, y=62..88; text must stay inside it.
        assert!(
            count_non_white_rect(&rgb, w, h, 82, 158, 62, 88) > 0,
            "shared-layout text should be visible inside the frame content rect"
        );
        assert_eq!(
            count_non_white_rect(&rgb, w, h, 0, 300, 0, 60),
            0,
            "no text may spill above the frame"
        );
        assert_eq!(
            count_non_white_rect(&rgb, w, h, 0, 80, 0, 200),
            0,
            "no text may spill left of the frame"
        );
        assert_eq!(
            count_non_white_rect(&rgb, w, h, 160, 300, 0, 200),
            0,
            "no text may spill right of the frame"
        );
        assert_eq!(
            count_non_white_rect(&rgb, w, h, 0, 300, 90, 200),
            0,
            "overflow lines must be clipped below the frame"
        );
    }

    // ---------------------------------------------------------------------
    // v1.6: rich + threaded text rendering.
    // ---------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn set_frame_rich_fields(
        elem: &mut LayoutElement,
        runs: Vec<TextStyleRun>,
        hyphenate: bool,
        flow_prev: Option<ElementId>,
        flow_next: Option<ElementId>,
    ) {
        if let ElementPayload::TextFrame {
            runs: frame_runs,
            hyphenate: frame_hyphenate,
            flow_prev: frame_prev,
            flow_next: frame_next,
            ..
        } = &mut elem.payload
        {
            *frame_runs = runs;
            *frame_hyphenate = hyphenate;
            *frame_prev = flow_prev;
            *frame_next = flow_next;
        }
    }

    fn rich_span_doc() -> PublisherDocument {
        let style = TextStyle {
            font_size: 20.0,
            line_height_factor: 1.0,
            ..TextStyle::default()
        };
        let mut doc = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "Hello World",
            100.0,
            100.0,
            200.0,
            80.0,
            style,
        );
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Accent".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                color: Some([200, 0, 0, 255]),
                underline: Some(true),
                ..CharacterStyleOverrides::default()
            },
        });
        if let Some(elem) = doc.pages[0].elements.get_mut(&1) {
            if let ElementPayload::TextFrame { runs, .. } = &mut elem.payload {
                // "World" in "Hello World" (byte offsets 6..11).
                runs.push(TextStyleRun {
                    start: 6,
                    end: 11,
                    style_id: 1,
                });
            }
        }
        doc
    }

    fn story_visible_text(story: &StoryFrameLayout) -> String {
        story
            .lines
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.text.as_str()))
            .collect()
    }

    #[test]
    fn rich_text_helpers_and_measurers_map_styles() {
        assert_eq!(normalized_text_family(""), "Segoe UI");
        assert_eq!(normalized_text_family("  Arial "), "Arial");
        assert_eq!(gdi_text_style_bits(&TextStyle::default()), 0);
        let styled = TextStyle {
            bold: true,
            italic: true,
            underline: true,
            strikethrough: true,
            ..TextStyle::default()
        };
        assert_eq!(gdi_text_style_bits(&styled), 15);
        let bold_underline = TextStyle {
            bold: true,
            underline: true,
            ..TextStyle::default()
        };
        assert_eq!(gdi_text_style_bits(&bold_underline), 5);

        let (x, y) = rich_span_pdf_position(100.0, 692.0, 0.0, 51.12, 20.0);
        assert!((x - 151.12).abs() < 1e-3, "rich x {}", x);
        assert!((y - 676.40).abs() < 1e-3, "rich baseline {}", y);
        let (x, y) = rich_span_pdf_position(10.0, 700.0, 20.0, 5.0, 14.0);
        assert!((x - 15.0).abs() < 1e-3);
        assert!((y - 669.08).abs() < 1e-3, "second-row baseline {}", y);

        // Base-14 rich measurer uses each span's family/bold/size and ignores
        // color/underline (effect-only fields).
        let measurer = Base14RichTextMeasurer;
        let base = TextStyle {
            font_size: 20.0,
            ..TextStyle::default()
        };
        assert!((measurer.measure("aa", &base) - 22.24).abs() < 1e-3);
        let mut bold_red = base.clone();
        bold_red.bold = true;
        bold_red.color = [200, 0, 0, 255];
        bold_red.underline = true;
        assert!(
            (measurer.measure("aa", &bold_red) - 24.44).abs() < 1e-3,
            "bold Helvetica aa"
        );
        let mut serif = base.clone();
        serif.font_family = "Times New Roman".to_string();
        assert!(
            (measurer.measure("M", &serif) - 17.78).abs() < 1e-3,
            "Times M at 20pt"
        );
        let mut mono = base.clone();
        mono.font_family = "Consolas".to_string();
        assert!((measurer.measure("abcd", &mono) - 48.0).abs() < 1e-3);

        // Rich-path detection covers runs, hyphenation and flow links only.
        let plain = text_frame_element(
            1,
            "x",
            0.0,
            0.0,
            10.0,
            10.0,
            TextStyle::default(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        assert!(!renders_with_rich_path(&plain));
        let mut with_run = plain.clone();
        set_frame_rich_fields(
            &mut with_run,
            vec![TextStyleRun {
                start: 0,
                end: 1,
                style_id: 1,
            }],
            false,
            None,
            None,
        );
        assert!(renders_with_rich_path(&with_run));
        let mut with_hyphen = plain.clone();
        set_frame_rich_fields(&mut with_hyphen, Vec::new(), true, None, None);
        assert!(renders_with_rich_path(&with_hyphen));
        let mut with_next = plain.clone();
        set_frame_rich_fields(&mut with_next, Vec::new(), false, None, Some(2));
        assert!(renders_with_rich_path(&with_next));
        let mut with_prev = plain.clone();
        set_frame_rich_fields(&mut with_prev, Vec::new(), false, Some(2), None);
        assert!(renders_with_rich_path(&with_prev));

        // Story resolution picks the master map for master frames and the owning
        // page map for page frames (flow links are map-scoped).
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let master_elem = text_frame_element(
            10,
            "MASTER",
            0.0,
            0.0,
            100.0,
            20.0,
            TextStyle::default(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        doc.master_page.elements.insert(10, master_elem);
        let page_elem = text_frame_element(
            1,
            "PAGE",
            0.0,
            0.0,
            100.0,
            20.0,
            TextStyle::default(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        doc.pages[0].elements.insert(1, page_elem);
        let master_map = story_elements_for_frame(&doc, &doc.master_page.elements[&10]);
        assert!(master_map.contains_key(&10) && !master_map.contains_key(&1));
        let page_map = story_elements_for_frame(&doc, &doc.pages[0].elements[&1]);
        assert!(page_map.contains_key(&1) && !page_map.contains_key(&10));
    }

    #[test]
    fn vector_rich_spans_honor_style_and_positions() {
        let doc = rich_span_doc();
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);

        // "Hello" (Helvetica), " " and "World" (Helvetica-Bold red underline)
        // are separate rich spans at base-14 positions. Frame x=100, y=100,
        // h=80 on 792pt Letter -> frame top 692, line 0 baseline 676.40.
        assert!(text.contains("(Hello) Tj"), "base span missing:\n{}", text);
        assert!(
            text.contains("( ) Tj"),
            "whitespace span missing:\n{}",
            text
        );
        assert!(text.contains("(World) Tj"), "bold span missing:\n{}", text);
        assert!(
            !text.contains("(Hello World) Tj"),
            "rich frame must not fall back to whole-line legacy drawing"
        );
        assert!(
            text.contains("100.00 676.40 Td"),
            "Hello position:\n{}",
            text
        );
        assert!(
            text.contains("145.56 676.40 Td"),
            "space position:\n{}",
            text
        );
        assert!(
            text.contains("151.12 676.40 Td"),
            "World position:\n{}",
            text
        );
        assert!(text.contains("/F1 20.00 Tf"), "base Helvetica size missing");
        assert!(
            text.contains("/F2 20.00 Tf"),
            "bold run must use Helvetica-Bold:\n{}",
            text
        );
        assert!(
            text.contains("0.118 0.137 0.176 rg"),
            "base color missing:\n{}",
            text
        );
        assert!(
            text.contains("0.784 0.000 0.000 rg"),
            "per-span red color missing:\n{}",
            text
        );
        // World is 55.54pt wide in Helvetica-Bold at 20pt (x 151.12..206.66);
        // underline y = baseline - 0.14*20 = 673.60.
        assert!(
            text.contains("151.12 673.60 m 206.66 673.60 l S"),
            "span-width underline missing:\n{}",
            text
        );
    }

    #[test]
    fn vector_rich_heading_uses_baked_span_font_size() {
        let style = TextStyle {
            font_size: 28.0,
            line_height_factor: 1.0,
            ..TextStyle::default()
        };
        let mut doc = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "Heading",
            100.0,
            100.0,
            300.0,
            80.0,
            style,
        );
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Heading".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                color: Some([10, 20, 30, 255]),
                ..CharacterStyleOverrides::default()
            },
        });
        if let Some(elem) = doc.pages[0].elements.get_mut(&1) {
            if let ElementPayload::TextFrame { runs, .. } = &mut elem.payload {
                runs.push(TextStyleRun {
                    start: 0,
                    end: 7,
                    style_id: 1,
                });
            }
        }
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(Heading) Tj"),
            "heading run missing:\n{}",
            text
        );
        assert!(
            text.contains("/F2 28.00 Tf"),
            "heading bold size missing:\n{}",
            text
        );
        assert!(
            text.contains("100.00 670.16 Td"),
            "heading baseline:\n{}",
            text
        );
        assert!(
            text.contains("0.039 0.078 0.118 rg"),
            "heading color:\n{}",
            text
        );
    }

    #[test]
    fn vector_threaded_rich_text_flows_tokens_and_overflow() {
        let style = TextStyle {
            font_size: 14.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.page_numbering.show_on_first_page = true;
        let head_text = "one two three four five six seven eight nine ten {#page} eleven twelve";
        let mut head = text_frame_element(
            1,
            head_text,
            50.0,
            50.0,
            120.0,
            18.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut head, Vec::new(), false, None, Some(2));
        let mut cont = text_frame_element(
            2,
            "",
            50.0,
            100.0,
            120.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut cont, Vec::new(), false, Some(1), None);
        doc.pages[0].elements.insert(1, head);
        doc.pages[0].elements.insert(2, cont);

        let measurer = Base14RichTextMeasurer;
        let story1 = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &measurer)
            .expect("head story");
        let story2 = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 2, &measurer)
            .expect("continuation story");
        assert_eq!(
            story1.lines.len(),
            1,
            "18pt-tall frame fits one 17.5pt line"
        );
        assert!(story1.has_more);
        assert!(
            !story1.overflow,
            "intermediate frame must not report overset"
        );
        assert_eq!(
            story2.lines.len(),
            2,
            "40pt-tall continuation fits two lines"
        );
        assert!(story2.is_continuation);
        assert!(
            story2.overflow,
            "remaining 'twelve' must overset the last frame"
        );
        assert!(story2.has_more);

        let text1 = story_visible_text(&story1);
        let text2 = story_visible_text(&story2);
        assert!(text1.contains("one"), "head text: {text1:?}");
        assert!(text2.contains("five"), "continuation text: {text2:?}");
        assert!(
            text2.split_whitespace().any(|w| w == "1"),
            "token should expand and land in continuation text: {text2:?}"
        );
        assert!(
            !text2.contains("twelve"),
            "overflow word must remain undrawn: {text2:?}"
        );

        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let pdf_text = String::from_utf8_lossy(&pdf);
        let head_first = story1.lines[0]
            .spans
            .iter()
            .find(|span| !span.text.trim().is_empty())
            .map(|span| span.text.clone())
            .expect("head span");
        let head_needle = format!("({}) Tj", escape_pdf_string(&head_first));
        assert_eq!(
            pdf_text.matches(&head_needle).count(),
            1,
            "head text must appear exactly once, not duplicated in continuation:\n{}",
            pdf_text
        );
        for span in story2.lines.iter().flat_map(|line| line.spans.iter()) {
            if span.text.trim().is_empty() {
                continue;
            }
            let needle = format!("({}) Tj", escape_pdf_string(&span.text));
            assert!(
                pdf_text.contains(&needle),
                "continuation span {needle:?} missing from PDF:\n{}",
                pdf_text
            );
        }
        assert!(
            pdf_text.contains("(1) Tj"),
            "expanded #page token missing:\n{}",
            pdf_text
        );
        assert!(
            !pdf_text.contains("(twelve) Tj"),
            "overset text must not be drawn:\n{}",
            pdf_text
        );
        // Frame 1 top=742 -> baseline 731.08; frame 2 top=692 -> baseline 681.08.
        assert!(
            pdf_text.contains("50.00 731.08 Td"),
            "head baseline:\n{}",
            pdf_text
        );
        assert!(
            pdf_text.contains("50.00 681.08 Td"),
            "continuation baseline:\n{}",
            pdf_text
        );
    }

    #[test]
    fn vector_cross_page_story_renders_each_pages_portion_without_head_duplication() {
        let style = TextStyle {
            font_size: 14.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let head_text = "one two three four five six seven eight nine ten eleven twelve";
        let mut head = text_frame_element(
            1,
            head_text,
            50.0,
            50.0,
            120.0,
            18.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut head, Vec::new(), false, None, Some(2));
        let mut cont = text_frame_element(
            2,
            "",
            50.0,
            50.0,
            120.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut cont, Vec::new(), false, Some(1), None);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont);
        doc.next_element_id = 3;

        let measurer = Base14RichTextMeasurer;
        let scope = crate::text_story::StoryScope::new(&doc);
        let story1 = scope
            .layout_frame(0, 1, &measurer)
            .expect("page-1 head story");
        let story2 = scope
            .layout_frame(1, 2, &measurer)
            .expect("page-2 continuation story");
        assert!(story1.has_more, "story must continue onto page 2");
        assert!(
            !story1.overflow,
            "intermediate frame must not report overset"
        );
        assert!(story2.is_continuation);
        assert!(
            !story2.lines.is_empty(),
            "page-2 continuation must receive the rest of the story"
        );

        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let pdf_text = String::from_utf8_lossy(&pdf);
        let head_first = story1.lines[0]
            .spans
            .iter()
            .find(|span| !span.text.trim().is_empty())
            .map(|span| span.text.clone())
            .expect("head span");
        let head_needle = format!("({}) Tj", escape_pdf_string(&head_first));
        assert_eq!(
            pdf_text.matches(&head_needle).count(),
            1,
            "page-1 head text must not be duplicated onto page 2:\n{}",
            pdf_text
        );
        let mut continuation_spans = 0usize;
        for span in story2.lines.iter().flat_map(|line| line.spans.iter()) {
            if span.text.trim().is_empty() {
                continue;
            }
            let needle = format!("({}) Tj", escape_pdf_string(&span.text));
            assert_eq!(
                pdf_text.matches(&needle).count(),
                1,
                "page-2 continuation span {needle:?} must render exactly once:\n{}",
                pdf_text
            );
            continuation_spans += 1;
        }
        assert!(
            continuation_spans > 0,
            "continuation frame must render at least one span"
        );
        assert!(
            story2
                .lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| {
                    span.text.trim() != ""
                        && !story1
                            .lines
                            .iter()
                            .flat_map(|line| line.spans.iter())
                            .any(|head_span| head_span.text == span.text)
                }),
            "page 2 must contain text that is not part of the page-1 portion"
        );
    }

    #[test]
    fn rich_empty_and_finished_stories_draw_no_placeholder() {
        let style = TextStyle::default();
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut head = text_frame_element(
            1,
            "",
            50.0,
            50.0,
            120.0,
            40.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut head, Vec::new(), false, None, Some(2));
        let mut cont = text_frame_element(
            2,
            "",
            50.0,
            100.0,
            120.0,
            40.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut cont, Vec::new(), false, Some(1), None);
        doc.pages[0].elements.insert(1, head);
        doc.pages[0].elements.insert(2, cont);
        let measurer = Base14RichTextMeasurer;
        let empty_head = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &measurer)
            .expect("empty head");
        let empty_cont = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 2, &measurer)
            .expect("empty continuation");
        assert!(empty_head.empty_story);
        assert!(empty_head.lines.is_empty());
        assert!(empty_cont.is_continuation);
        assert!(empty_cont.lines.is_empty());
        let empty_pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&empty_pdf);
        let empty_text = String::from_utf8_lossy(&empty_pdf);
        assert!(
            !empty_text.contains("Tj"),
            "empty rich story must draw no text spans:\n{}",
            empty_text
        );
        assert!(
            !empty_text.contains("Click") && !empty_text.contains("placeholder"),
            "PDF export must not draw an editing placeholder"
        );

        // Head fits all text; continuation gets no lines and no placeholder.
        let mut doc2 = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut short_head = text_frame_element(
            1,
            "short",
            50.0,
            50.0,
            200.0,
            40.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut short_head, Vec::new(), false, None, Some(2));
        let mut short_cont = text_frame_element(
            2,
            "",
            50.0,
            100.0,
            200.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut short_cont, Vec::new(), false, Some(1), None);
        doc2.pages[0].elements.insert(1, short_head);
        doc2.pages[0].elements.insert(2, short_cont);
        let short_story2 = layout_story_for_frame(&doc2, &doc2.pages[0].elements, 0, 2, &measurer)
            .expect("short cont");
        assert!(short_story2.is_continuation);
        assert!(short_story2.lines.is_empty(), "no remaining story text");
        let short_pdf = build_vector_pdf(&doc2);
        assert_valid_pdf(&short_pdf);
        let short_text = String::from_utf8_lossy(&short_pdf);
        assert_eq!(
            short_text.matches("(short) Tj").count(),
            1,
            "head text once; continuation must not duplicate or invent placeholder:\n{}",
            short_text
        );
        assert!(!short_text.contains("Click") && !short_text.contains("placeholder"));
    }

    #[test]
    fn vector_rich_auto_shrink_uses_baked_span_sizes() {
        let style = TextStyle {
            font_size: 24.0,
            line_height_factor: 1.0,
            auto_shrink_to_fit: true,
            ..TextStyle::default()
        };
        let mut doc = single_text_frame_doc(
            PageFormat::LetterPortrait,
            "Hello World",
            100.0,
            100.0,
            120.0,
            30.0,
            style,
        );
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Accent".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                color: Some([200, 0, 0, 255]),
                ..CharacterStyleOverrides::default()
            },
        });
        if let Some(elem) = doc.pages[0].elements.get_mut(&1) {
            if let ElementPayload::TextFrame { runs, .. } = &mut elem.payload {
                runs.push(TextStyleRun {
                    start: 6,
                    end: 11,
                    style_id: 1,
                });
            }
        }
        let measurer = Base14RichTextMeasurer;
        let story =
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &measurer).expect("story");
        assert!(!story.overflow, "auto-shrink should fit the rich line");
        assert_eq!(story.lines.len(), 1);
        assert!(
            story.font_size < 24.0 && story.font_size > 20.0,
            "fitted {}",
            story.font_size
        );
        for span in story.lines.iter().flat_map(|line| line.spans.iter()) {
            if span.text.trim().is_empty() {
                continue;
            }
            assert!(
                (span.style.font_size - story.font_size).abs() < 0.01,
                "span {:?} size {} must equal fitted {}",
                span.text,
                span.style.font_size,
                story.font_size
            );
        }
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("(Hello) Tj") && text.contains("(World) Tj"));
        let fitted = format!("{:.2}", story.font_size);
        assert!(
            text.contains(&format!("/F1 {fitted} Tf")),
            "regular span must use fitted size {}:\n{}",
            fitted,
            text
        );
        assert!(
            text.contains(&format!("/F2 {fitted} Tf")),
            "bold span must use fitted size {}:\n{}",
            fitted,
            text
        );
        assert!(
            !text.contains("/F1 24.00 Tf"),
            "base 24pt must have been shrunk"
        );
    }

    #[test]
    fn vector_master_rich_frame_uses_master_story_and_page_tokens() {
        let style = TextStyle {
            font_size: 14.0,
            line_height_factor: 1.0,
            ..TextStyle::default()
        };
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.page_numbering.show_on_first_page = true;
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Master Strong".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                color: Some([200, 0, 0, 255]),
                ..CharacterStyleOverrides::default()
            },
        });
        let mut master = text_frame_element(
            10,
            "MASTER {#page}",
            50.0,
            50.0,
            300.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(
            &mut master,
            vec![TextStyleRun {
                start: 0,
                end: 6,
                style_id: 1,
            }],
            false,
            None,
            None,
        );
        doc.master_page.elements.insert(10, master);
        doc.pages[0].elements.clear();
        doc.pages[1].elements.clear();

        let measurer = Base14RichTextMeasurer;
        let page1 = layout_story_for_frame(&doc, &doc.master_page.elements, 0, 10, &measurer)
            .expect("master story on page 1");
        let page2 = layout_story_for_frame(&doc, &doc.master_page.elements, 1, 10, &measurer)
            .expect("master story on page 2");
        assert!(story_visible_text(&page1).contains("MASTER 1"));
        assert!(story_visible_text(&page2).contains("MASTER 2"));
        assert!(
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 10, &measurer).is_none(),
            "master frame id must not resolve inside a page map"
        );

        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(
            text.matches("(MASTER) Tj").count(),
            2,
            "master story should render once per page:\n{}",
            text
        );
        assert!(text.contains("(1) Tj"), "page-1 token missing:\n{}", text);
        assert!(text.contains("(2) Tj"), "page-2 token missing:\n{}", text);
        assert_eq!(
            text.matches("/F2 14.00 Tf").count(),
            2,
            "master rich bold run must render per page (would be /F1 on legacy fallback):\n{}",
            text
        );
        assert_eq!(
            text.matches("0.784 0.000 0.000 rg").count(),
            2,
            "master rich run color must render per page:\n{}",
            text
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn gdi_rich_text_measurer_matches_plain_gdi_font_metrics() {
        assert!(ensure_gdiplus_started());
        let rich = GdipRichTextMeasurer::default();
        let regular = TextStyle {
            font_size: 20.0,
            ..TextStyle::default()
        };
        let mut bold = regular.clone();
        bold.bold = true;
        let w_regular = rich.measure("Hello", &regular);
        let w_bold = rich.measure("Hello", &bold);
        assert!(w_regular > 0.0 && w_bold > 0.0);
        assert_ne!(
            w_bold, w_regular,
            "bold style must use a different GDI+ font"
        );
        unsafe {
            let family =
                NativePageRasterizer::create_font_family("Segoe UI").expect("Segoe UI/Arial");
            let direct = GdipTextMeasurer::new(family, 0).expect("direct regular measurer");
            let direct_regular = direct.measure_width("Hello", 20.0);
            drop(direct);
            let direct_bold = GdipTextMeasurer::new(family, 1).expect("direct bold measurer");
            let direct_bold_w = direct_bold.measure_width("Hello", 20.0);
            drop(direct_bold);
            GdipDeleteFontFamily(family);
            assert!(
                (w_regular - direct_regular).abs() < 0.01,
                "rich regular {} vs direct {}",
                w_regular,
                direct_regular
            );
            assert!(
                (w_bold - direct_bold_w).abs() < 0.01,
                "rich bold {} vs direct {}",
                w_bold,
                direct_bold_w
            );
            // Missing family names resolve through the existing fallback path.
            let mut missing = regular.clone();
            missing.font_family = "No Such Export Rich Font 123".to_string();
            assert!(rich.measure("Hello", &missing) > 0.0);
            assert!(!rich.family_for("No Such Export Rich Font 456").is_null());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_raster_rich_text_renders_spans() {
        let doc = rich_span_doc();
        let (w, h, rgb) = NativePageRasterizer::render_page_layout_to_rgb(&doc, 0, 72.0)
            .expect("raster rich page");
        assert_eq!((w, h), (612, 792));
        let mut red_pixels = 0usize;
        let mut dark_pixels = 0usize;
        for y in 100..150usize {
            for x in 100..320usize {
                let idx = (y * w as usize + x) * 3;
                let (r, g, b) = (rgb[idx], rgb[idx + 1], rgb[idx + 2]);
                if r > 150 && g < 100 && b < 100 {
                    red_pixels += 1;
                }
                if r < 80 && g < 80 && b < 80 {
                    dark_pixels += 1;
                }
            }
        }
        assert!(red_pixels > 0, "the red bold run must render in raster");
        assert!(dark_pixels > 0, "the base dark run must render in raster");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_raster_threaded_rich_text_renders_continuation() {
        let style = TextStyle {
            font_size: 14.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut head = text_frame_element(
            1,
            "one two three four five six seven eight nine ten eleven twelve",
            50.0,
            50.0,
            120.0,
            18.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut head, Vec::new(), false, None, Some(2));
        let mut cont = text_frame_element(
            2,
            "",
            50.0,
            100.0,
            120.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut cont, Vec::new(), false, Some(1), None);
        doc.pages[0].elements.insert(1, head);
        doc.pages[0].elements.insert(2, cont);
        let (w, h, rgb) = NativePageRasterizer::render_page_layout_to_rgb(&doc, 0, 72.0)
            .expect("raster thread page");
        assert_eq!((w, h), (612, 792));
        assert!(
            count_non_white_rect(&rgb, w, h, 50, 170, 50, 68) > 0,
            "story head text must render in its frame"
        );
        assert!(
            count_non_white_rect(&rgb, w, h, 50, 170, 100, 140) > 0,
            "continuation frame must render its own story slice, not a placeholder"
        );
    }

    // ---------------------------------------------------------------------
    // Tagged/accessible PDF (basic structure tree + marked content).
    // ---------------------------------------------------------------------

    fn layout_element_from_json(value: serde_json::Value) -> LayoutElement {
        serde_json::from_value(value).expect("layout element json")
    }

    /// Vector PDF with tagging enabled. `language = None` exercises the
    /// exporter's `en-US` default.
    fn tagged_vector_pdf_with_language(doc: &PublisherDocument, language: Option<&str>) -> Vec<u8> {
        let opts = PdfExportOptions {
            vector: true,
            tagged: true,
            tagged_language: language.map(str::to_string),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        build_pdf_stream_with_options(doc, false, 300.0, &opts, &cancel, &mut noop)
            .expect("tagged vector PDF")
    }

    fn set_text_frame_paragraph_style(elem: &mut LayoutElement, style_id: Option<u64>) {
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut elem.payload
        {
            *paragraph_style_id = style_id;
        }
    }

    /// Body of an indirect PDF object, for structure-tree hierarchy assertions.
    fn pdf_object_body(pdf: &str, object_id: usize) -> &str {
        let marker = format!("{object_id} 0 obj\n");
        let start = pdf
            .find(&marker)
            .unwrap_or_else(|| panic!("PDF object {object_id} not found"))
            + marker.len();
        let end = pdf[start..]
            .find("\nendobj\n")
            .map(|offset| start + offset)
            .expect("PDF object end");
        &pdf[start..end]
    }

    /// Finds the object containing `needle` and returns its id and body.
    fn pdf_struct_object_containing<'a>(pdf: &'a str, needle: &str) -> (usize, &'a str) {
        let pos = pdf
            .find(needle)
            .unwrap_or_else(|| panic!("missing structure marker {needle}"));
        let header_end = pdf[..pos]
            .rfind(" 0 obj\n")
            .expect("object header before structure marker");
        let digits_start = pdf[..header_end]
            .rfind(|ch: char| !ch.is_ascii_digit())
            .map(|idx| idx + 1)
            .unwrap_or(0);
        let id: usize = pdf[digits_start..header_end].parse().expect("object id");
        (id, pdf_object_body(pdf, id))
    }

    /// Parses `N 0 R` references between `marker` and the closing `]`; all
    /// references in these arrays are indirect object references.
    fn pdf_reference_ids_after(body: &str, marker: &str) -> Vec<usize> {
        let start = body
            .find(marker)
            .unwrap_or_else(|| panic!("missing marker {marker} in {body}"))
            + marker.len();
        let end = body[start..]
            .find(']')
            .map(|offset| start + offset)
            .expect("reference array end");
        body[start..end]
            .split_whitespace()
            .filter_map(|token| token.parse::<usize>().ok())
            .step_by(2)
            .collect()
    }

    /// Parses the first object id after a `/Key ` reference marker.
    fn pdf_object_id_after_reference(body: &str, marker: &str) -> usize {
        let start = body
            .find(marker)
            .unwrap_or_else(|| panic!("missing reference marker {marker} in {body}"))
            + marker.len();
        body[start..]
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect::<String>()
            .parse()
            .expect("reference object id")
    }

    /// ParentTree owners for one page, in MCID order.
    fn pdf_parent_tree_owners(pdf: &str, page: usize) -> Vec<usize> {
        let nums = pdf.find("/Nums [ ").expect("ParentTree /Nums") + "/Nums [ ".len();
        let marker = format!("{page} [ ");
        let start = pdf[nums..]
            .find(&marker)
            .unwrap_or_else(|| panic!("ParentTree page {page} array missing"))
            + nums
            + marker.len();
        let end = pdf[start..]
            .find(']')
            .map(|offset| start + offset)
            .expect("ParentTree page array end");
        pdf[start..end]
            .split_whitespace()
            .filter_map(|token| token.parse::<usize>().ok())
            .step_by(2)
            .collect()
    }

    /// Returns `(table_id, row_ids, cell_ids_per_row, flattened_cell_ids)` for
    /// the single `/Table` in `pdf`, asserting the parent chain on the way.
    fn pdf_table_structure(pdf: &str) -> (usize, Vec<usize>, Vec<Vec<usize>>, Vec<usize>) {
        let (table_id, table_body) =
            pdf_struct_object_containing(pdf, "/Type /StructElem /S /Table");
        let row_ids = pdf_reference_ids_after(table_body, "/K [ ");
        let mut rows = Vec::new();
        let mut flat = Vec::new();
        for row_id in &row_ids {
            let row_body = pdf_object_body(pdf, *row_id);
            assert!(
                row_body.contains("/Type /StructElem /S /TR"),
                "row {row_id} is not a TR: {row_body}"
            );
            assert!(
                row_body.contains(&format!("/P {table_id} 0 R")),
                "row {row_id} parent is not the table: {row_body}"
            );
            let cells = pdf_reference_ids_after(row_body, "/K [ ");
            for cell_id in &cells {
                let cell_body = pdf_object_body(pdf, *cell_id);
                assert!(
                    cell_body.contains(&format!("/P {row_id} 0 R")),
                    "cell {cell_id} parent is not row {row_id}: {cell_body}"
                );
            }
            flat.extend(cells.iter().copied());
            rows.push(cells);
        }
        (table_id, row_ids, rows, flat)
    }

    #[test]
    fn tagged_pdf_requires_vector_and_is_rejected_for_nup() {
        assert!(!PdfExportOptions::default().tagged);
        assert!(PdfExportOptions::default().tagged_language.is_none());

        let doc = text_page_doc(PageFormat::LetterPortrait, 1, "PAGE {#page}");
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};

        // A tagged request without the vector builder must error, never fall
        // back to an untagged raster file.
        let raster_tagged = PdfExportOptions {
            tagged: true,
            ..Default::default()
        };
        let err =
            build_pdf_stream_with_options(&doc, false, 150.0, &raster_tagged, &cancel, &mut noop)
                .expect_err("tagged + non-vector must be rejected");
        assert!(
            err.contains("Tagged PDF requires the experimental Vector PDF option"),
            "unexpected error: {err}"
        );

        // N-up/booklet imposition is not tagged; the request must be explicit
        // rather than silently producing an untagged imposed file.
        let nup_tagged = PdfExportOptions {
            vector: true,
            tagged: true,
            ..Default::default()
        };
        let settings = PrintSetupSettings::default();
        let err =
            build_nup_pdf_stream_with_options(&doc, &settings, &nup_tagged, &cancel, &mut noop)
                .expect_err("tagged + N-up must be rejected");
        assert!(
            err.contains("only supported for single-page vector exports"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn tag_off_vector_output_has_no_tagging_artifacts() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 1, "PAGE {#page}");
        let untagged = build_vector_pdf(&doc);
        assert_valid_pdf(&untagged);
        let untagged_text = String::from_utf8_lossy(&untagged);
        assert!(
            untagged_text.contains("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"),
            "default catalog must stay unchanged when tagging is off"
        );
        for marker in [
            "/MarkInfo",
            "/StructTreeRoot",
            "/StructParents",
            "/MCID",
            "/Artifact BMC",
            "/Lang",
            "/ViewerPreferences",
        ] {
            assert!(
                !untagged_text.contains(marker),
                "untagged vector output unexpectedly contains {marker}"
            );
        }

        // The language option alone must not alter the untagged output.
        let opts = PdfExportOptions {
            vector: true,
            tagged_language: Some("de-DE".to_string()),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let with_language =
            build_pdf_stream_with_options(&doc, false, 300.0, &opts, &cancel, &mut noop)
                .expect("untagged vector PDF with unused language");
        assert_eq!(
            untagged, with_language,
            "tagged_language must not affect output unless tagged is enabled"
        );
    }

    #[test]
    fn tagged_vector_pdf_catalog_structure_tree_and_parent_tree_match_pages() {
        // Two pages, each with the same master text frame plus its own page
        // text frame: every exported page has two MCIDs (master in paint order
        // first, then the page element).
        let mut doc = text_page_doc(PageFormat::LetterPortrait, 2, "PAGE {#page}");
        let master = layout_element_from_json(serde_json::json!({
            "id": 9000u64,
            "name": "Master footer",
            "x": 24.0,
            "y": 700.0,
            "width": 200.0,
            "height": 30.0,
            "payload": { "TextFrame": { "text": "MASTER" } }
        }));
        doc.master_page.elements.insert(9000, master);

        let pdf = tagged_vector_pdf_with_language(&doc, Some("fr-CA"));
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);

        // Catalog.
        assert!(text.contains("/MarkInfo << /Marked true >>"), "{text}");
        assert!(text.contains("/Lang (fr-CA)"), "{text}");
        assert!(
            text.contains("/ViewerPreferences << /DisplayDocTitle true >>"),
            "{text}"
        );
        assert!(text.contains("/StructTreeRoot "), "{text}");

        // Document -> Sect -> StructElem chain and page keys.
        assert!(text.contains("/Type /StructTreeRoot"), "{text}");
        assert!(text.contains("/S /Document"), "{text}");
        assert_eq!(
            text.matches("/Type /StructElem /S /Sect").count(),
            2,
            "one Sect per exported page"
        );
        assert_eq!(
            text.matches("/StructElem /S /P").count(),
            4,
            "two text frames per page (master + page content)"
        );
        assert_eq!(text.matches("/StructParents 0").count(), 1);
        assert_eq!(text.matches("/StructParents 1").count(), 1);
        assert_eq!(text.matches("/Tabs /S").count(), 2);

        // Content streams use page-local MCIDs and paint master content before
        // the page content (the existing paint order).
        assert_eq!(text.matches("/P << /MCID 0 >> BDC").count(), 2);
        assert_eq!(text.matches("/P << /MCID 1 >> BDC").count(), 2);
        let master_pos = text.find("(MASTER) Tj").expect("master text");
        let page_one_pos = text.find("(PAGE 1) Tj").expect("page 1 text");
        let page_two_pos = text.find("(PAGE 2) Tj").expect("page 2 text");
        assert!(
            master_pos < page_one_pos,
            "master content must be painted before page content"
        );
        // Page 2 has its own copy of the master content, tagged on that page.
        assert!(master_pos < page_two_pos);
        assert_eq!(text.matches("(MASTER) Tj").count(), 2);

        // ParentTree: key 0 and key 1 each map to a two-entry element array.
        let nums_start = text.find("/Nums [ ").expect("ParentTree /Nums");
        let nums_end = text[nums_start..]
            .find("] >>")
            .map(|offset| nums_start + offset)
            .expect("ParentTree /Nums end");
        let nums = &text[nums_start..nums_end];
        assert!(nums.contains("0 [ "), "ParentTree key 0 missing: {nums}");
        assert!(nums.contains(" ] 1 [ "), "ParentTree key 1 missing: {nums}");
        assert_eq!(
            nums.matches(" 0 R").count(),
            4,
            "two structure elements per page in the ParentTree: {nums}"
        );
        assert!(
            text.contains("/ParentTreeNextKey 2"),
            "ParentTreeNextKey must cover both pages: {text}"
        );
    }

    #[test]
    fn tagged_vector_pdf_tags_text_table_and_figures_and_artifacts_decoration() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let text = layout_element_from_json(serde_json::json!({
            "id": 10u64, "name": "Tagged text",
            "x": 40.0, "y": 40.0, "width": 300.0, "height": 40.0,
            "payload": { "TextFrame": { "text": "Hello tagged" } }
        }));
        let table = layout_element_from_json(serde_json::json!({
            "id": 11u64, "name": "Tagged table",
            "x": 40.0, "y": 100.0, "width": 260.0, "height": 80.0,
            "payload": { "Table": { "rows": 1, "cols": 1, "cells": [["cell"]] } }
        }));
        let figure = layout_element_from_json(serde_json::json!({
            "id": 12u64, "name": "Described picture",
            "x": 40.0, "y": 200.0, "width": 120.0, "height": 80.0,
            "payload": { "PictureFrame": {
                "fill": { "Solid": [255, 0, 0, 255] },
                "alt_text": "A red bicycle (test)",
                "decorative": false
            } }
        }));
        let decorative = layout_element_from_json(serde_json::json!({
            "id": 13u64, "name": "Decorative picture",
            "x": 180.0, "y": 200.0, "width": 120.0, "height": 80.0,
            "payload": { "PictureFrame": {
                "fill": { "Solid": [0, 0, 255, 255] },
                "alt_text": "ignored decorative alt",
                "decorative": true
            } }
        }));
        let shape = layout_element_from_json(serde_json::json!({
            "id": 14u64, "name": "Decorative shape",
            "x": 40.0, "y": 300.0, "width": 120.0, "height": 80.0,
            "payload": { "Shape": { "fill": { "Solid": [0, 200, 0, 255] } } }
        }));
        for elem in [text, table, figure, decorative, shape] {
            doc.pages[0].elements.insert(elem.id, elem);
        }

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);

        // Default language when none is configured.
        assert!(text.contains("/Lang (en-US)"), "{text}");

        // The text frame stays /P; the table now emits /Table -> /TR -> /TD
        // with per-cell marked content.
        assert_eq!(
            text.matches("/StructElem /S /P").count(),
            1,
            "text frame only"
        );
        assert_eq!(text.matches("/StructElem /S /Table").count(), 1);
        assert_eq!(text.matches("/StructElem /S /TR").count(), 1);
        assert_eq!(text.matches("/StructElem /S /TD").count(), 1);
        assert_eq!(text.matches("/P << /MCID 0 >> BDC").count(), 1);
        assert_eq!(text.matches("/TD << /MCID 1 >> BDC").count(), 1);
        // Non-decorative picture is a Figure with escaped Alt text.
        assert_eq!(text.matches("/StructElem /S /Figure").count(), 1);
        assert!(text.contains("/Alt (A red bicycle \\(test\\))"), "{text}");
        assert!(
            !text.contains("ignored decorative alt"),
            "decorative picture alt text must not be emitted"
        );
        // Decorative picture and shape are artifacts, not structure elements.
        assert_eq!(
            text.matches("/Artifact BMC").count(),
            3,
            "shape + decorative picture + table outer border are artifacts"
        );
        assert_eq!(
            text.matches("/Figure << /MCID").count(),
            1,
            "only the described picture gets a Figure marked-content item"
        );
    }

    #[test]
    fn tagged_language_and_alt_text_escape_and_encode_pdf_strings() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let ascii_alt = layout_element_from_json(serde_json::json!({
            "id": 20u64, "name": "ASCII alt picture",
            "x": 40.0, "y": 40.0, "width": 120.0, "height": 80.0,
            "payload": { "PictureFrame": {
                "fill": { "Solid": [255, 0, 0, 255] },
                "alt_text": "A (plain) photo",
                "decorative": false
            } }
        }));
        let unicode_alt = layout_element_from_json(serde_json::json!({
            "id": 21u64, "name": "Unicode alt picture",
            "x": 40.0, "y": 140.0, "width": 120.0, "height": 80.0,
            "payload": { "PictureFrame": {
                "fill": { "Solid": [0, 0, 255, 255] },
                "alt_text": "Café",
                "decorative": false
            } }
        }));
        doc.pages[0].elements.insert(20, ascii_alt);
        doc.pages[0].elements.insert(21, unicode_alt);

        // Parentheses in the language tag must be escaped as a PDF literal
        // string; non-ASCII alt text uses the project's UTF-16BE + BOM scheme.
        let pdf = tagged_vector_pdf_with_language(&doc, Some("en-US (test)"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Lang (en-US \\(test\\))"), "{text}");
        assert!(text.contains("/Alt (A \\(plain\\) photo)"), "{text}");
        assert!(
            text.contains("/Alt <FEFF00430061006600E9>"),
            "non-ASCII alt text must be UTF-16BE: {text}"
        );
    }

    #[test]
    fn tagged_pdf_default_language_falls_back_when_setting_is_blank() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 1, "PAGE {#page}");
        for language in [None, Some(""), Some("   ")] {
            let pdf = tagged_vector_pdf_with_language(&doc, language);
            let text = String::from_utf8_lossy(&pdf);
            assert!(
                text.contains("/Lang (en-US)"),
                "blank language must fall back to en-US: {text}"
            );
        }
    }

    #[test]
    fn tagged_vector_pdf_tags_rich_text_and_marks_crop_marks_as_artifacts() {
        let doc = rich_span_doc();
        let opts = PdfExportOptions {
            vector: true,
            tagged: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(&doc, true, 300.0, &opts, &cancel, &mut noop)
            .expect("tagged rich-text PDF with crop marks");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        // The rich/threaded render path bypasses the legacy TextFrame branch; it
        // still gets exactly one /P structure element and matching MCID.
        assert_eq!(text.matches("/StructElem /S /P").count(), 1);
        assert_eq!(text.matches("/P << /MCID 0 >> BDC").count(), 1);
        // The crop-mark tick group is wrapped as an artifact, not a structure
        // element (18 pt bleed reserve is the existing crop-mark geometry).
        assert_eq!(text.matches("/Artifact BMC").count(), 1);
        assert!(
            text.contains("/Artifact BMC\n1 0 0 1 18.00 18.00 cm\n"),
            "crop marks must be an artifact sequence: {text}"
        );
    }

    #[test]
    fn tagged_vector_pdf_handles_blank_page_with_empty_parent_tree_entry() {
        // A clean document page has no elements: it still gets a Sect and a
        // ParentTree key, but an empty element array and no MCIDs.
        let doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/StructParents 0"), "{text}");
        assert_eq!(text.matches("/Type /StructElem /S /Sect").count(), 1);
        assert!(text.contains("/S /Sect"), "{text}");
        assert!(
            text.contains("/Nums [ 0 []"),
            "blank page must map to an empty ParentTree array: {text}"
        );
        assert_eq!(text.matches("/StructElem /S /P").count(), 0);
        assert_eq!(text.matches("/StructElem /S /Figure").count(), 0);
        assert!(!text.contains("/MCID"), "blank page has no marked content");
        assert!(!text.contains("BDC"), "blank page has no marked content");
    }

    #[test]
    fn heading_role_mapping_uses_style_names_only() {
        assert_eq!(heading_role_for_style_name("Heading 1"), Some(TagRole::H1));
        assert_eq!(
            heading_role_for_style_name("  heading 2  "),
            Some(TagRole::H2)
        );
        assert_eq!(heading_role_for_style_name("HEADING3"), Some(TagRole::H3));
        assert_eq!(heading_role_for_style_name("heading\t4"), Some(TagRole::H4));
        assert_eq!(heading_role_for_style_name("Heading 5"), Some(TagRole::H5));
        assert_eq!(heading_role_for_style_name("heading6"), Some(TagRole::H6));
        assert_eq!(heading_role_for_style_name("Title"), Some(TagRole::Title));
        assert_eq!(
            heading_role_for_style_name(" subtitle "),
            Some(TagRole::Subtitle)
        );
        // Only the documented names map; a big/bold "body" style and a
        // near-miss name both stay out of the heading roles.
        for name in ["Body", "Heading 7", "My Heading 1", "Headings", ""] {
            assert_eq!(heading_role_for_style_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn tagged_vector_pdf_maps_linked_paragraph_styles_to_heading_roles() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "Heading 1".to_string(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "  heading2  ".to_string(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 3,
                name: "TITLE".to_string(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 4,
                name: " subtitle ".to_string(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 5,
                name: "Body".to_string(),
                // Visually large and bold, but the name is not a heading name:
                // layout properties must never promote it.
                style: TextStyle {
                    bold: true,
                    font_size: 30.0,
                    ..Default::default()
                },
                ..Default::default()
            },
        ];
        let frames = [
            (1u64, "ONE", Some(1u64)),
            (2, "TWO", Some(2)),
            (3, "THREE", Some(3)),
            (4, "FOUR", Some(4)),
            (5, "FIVE", Some(5)),
            (6, "SIX", None),
        ];
        for (idx, (id, text, style_id)) in frames.into_iter().enumerate() {
            let style = if id >= 5 {
                TextStyle {
                    bold: true,
                    font_size: 30.0,
                    ..Default::default()
                }
            } else {
                TextStyle::default()
            };
            let mut elem = text_frame_element(
                id,
                text,
                40.0,
                40.0 + idx as f32 * 50.0,
                200.0,
                36.0,
                style,
                1,
                0.0,
                VerticalAlign::Top,
                [0.0; 4],
            );
            set_text_frame_paragraph_style(&mut elem, style_id);
            doc.pages[0].elements.insert(id, elem);
        }

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);

        // Structure roles come from the linked style names.
        assert_eq!(text.matches("/StructElem /S /H1").count(), 1);
        assert_eq!(text.matches("/StructElem /S /H2").count(), 1);
        assert_eq!(text.matches("/StructElem /S /Title").count(), 1);
        assert_eq!(text.matches("/StructElem /S /Subtitle").count(), 1);
        assert_eq!(
            text.matches("/StructElem /S /P").count(),
            2,
            "body style and unlinked frame stay /P"
        );
        assert!(!text.contains("/StructElem /S /H3"), "{text}");

        // Each marked-content BDC uses the same role and MCID as its structure
        // element, in paint order (frame id order).
        assert_eq!(text.matches("/H1 << /MCID 0 >> BDC").count(), 1);
        assert_eq!(text.matches("/H2 << /MCID 1 >> BDC").count(), 1);
        assert_eq!(text.matches("/Title << /MCID 2 >> BDC").count(), 1);
        assert_eq!(text.matches("/Subtitle << /MCID 3 >> BDC").count(), 1);
        assert_eq!(text.matches("/P << /MCID 4 >> BDC").count(), 1);
        assert_eq!(text.matches("/P << /MCID 5 >> BDC").count(), 1);
        assert_eq!(text.matches("/MCID").count(), 6);
    }

    #[test]
    fn tagged_vector_pdf_threaded_continuation_uses_story_head_heading_role() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "Heading 2".to_string(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "Body".to_string(),
                ..Default::default()
            },
        ];
        let style = TextStyle {
            font_size: 14.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut head = text_frame_element(
            1,
            "one two three four five six seven eight nine ten eleven twelve",
            50.0,
            50.0,
            120.0,
            18.0,
            style.clone(),
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut head, Vec::new(), false, None, Some(2));
        set_text_frame_paragraph_style(&mut head, Some(1));
        let mut cont = text_frame_element(
            2,
            "",
            50.0,
            100.0,
            120.0,
            40.0,
            style,
            1,
            0.0,
            VerticalAlign::Top,
            [0.0; 4],
        );
        set_frame_rich_fields(&mut cont, Vec::new(), false, Some(1), None);
        // The continuation is explicitly linked to Body; the resolved story
        // head is Heading 2, and layout/role both follow the head.
        set_text_frame_paragraph_style(&mut cont, Some(2));
        doc.pages[0].elements.insert(1, head);
        doc.pages[0].elements.insert(2, cont);

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/StructElem /S /H2").count(), 2);
        assert_eq!(
            text.matches("/StructElem /S /P").count(),
            0,
            "the continuation's Body link must not override the story head"
        );
        assert_eq!(text.matches("/H2 << /MCID 0 >> BDC").count(), 1);
        assert_eq!(text.matches("/H2 << /MCID 1 >> BDC").count(), 1);
    }

    #[test]
    fn tagged_table_structure_has_rows_cells_and_matching_parent_tree() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table = layout_element_from_json(serde_json::json!({
            "id": 30u64, "name": "Tagged header table",
            "x": 40.0, "y": 40.0, "width": 160.0, "height": 52.0,
            "payload": { "Table": {
                "rows": 2, "cols": 2,
                "cells": [["Head A", "Head B"], ["Cell A", "Cell B"]],
                "col_widths": [80.0, 80.0],
                "row_heights": [26.0, 26.0],
                "header_rows": 1
            } }
        }));
        doc.pages[0].elements.insert(30, table);

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/StructElem /S /Table").count(), 1);
        assert_eq!(text.matches("/StructElem /S /TR").count(), 2);
        assert_eq!(text.matches("/StructElem /S /TH").count(), 2);
        assert_eq!(text.matches("/StructElem /S /TD").count(), 2);
        assert!(
            !text.contains("/Table <<"),
            "a Table is a grouping element and owns no marked content: {text}"
        );

        // Document -> Sect -> Table -> TR -> cells, with every cell pointing
        // back at its row and the table listed under the page Sect.
        let (table_id, _, rows, cell_ids) = pdf_table_structure(&text);
        let (_, table_body) = pdf_struct_object_containing(&text, "/Type /StructElem /S /Table");
        let sect_id = pdf_object_id_after_reference(table_body, "/P ");
        let (sect_found_id, sect_body) =
            pdf_struct_object_containing(&text, "/Type /StructElem /S /Sect");
        assert_eq!(sect_found_id, sect_id);
        assert!(
            sect_body.contains(&format!("{} 0 R", table_id)),
            "Table must be a top-level child of the page Sect: {sect_body}"
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
        assert_eq!(rows[1].len(), 2);
        assert_eq!(cell_ids.len(), 4);
        let roles: Vec<&str> = cell_ids
            .iter()
            .map(|cell_id| {
                let body = pdf_object_body(&text, *cell_id);
                if body.contains("/S /TH") {
                    "TH"
                } else if body.contains("/S /TD") {
                    "TD"
                } else {
                    panic!("cell {cell_id} is neither TH nor TD: {body}");
                }
            })
            .collect();
        assert_eq!(roles, vec!["TH", "TH", "TD", "TD"]);
        for (mcid, cell_id) in cell_ids.iter().enumerate() {
            let body = pdf_object_body(&text, *cell_id);
            assert!(
                body.contains(&format!("/K {mcid} >>")),
                "cell {cell_id} must own MCID {mcid}: {body}"
            );
        }
        // ParentTree is indexed by MCID and names the four cells in reading
        // order; the content stream has the same role+MCID pairs.
        assert_eq!(pdf_parent_tree_owners(&text, 0), cell_ids);
        assert_eq!(text.matches("/TH << /MCID 0 >> BDC").count(), 1);
        assert_eq!(text.matches("/TH << /MCID 1 >> BDC").count(), 1);
        assert_eq!(text.matches("/TD << /MCID 2 >> BDC").count(), 1);
        assert_eq!(text.matches("/TD << /MCID 3 >> BDC").count(), 1);

        // Row-major reading order and no duplicated cell text.
        let order = ["(Head A) Tj", "(Head B) Tj", "(Cell A) Tj", "(Cell B) Tj"];
        let positions: Vec<usize> = order
            .iter()
            .map(|needle| {
                assert_eq!(text.matches(needle).count(), 1, "{needle} duplicated");
                text.find(needle)
                    .unwrap_or_else(|| panic!("{needle} missing"))
            })
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));

        // With tagging off the table content stream is the old, untagged one.
        let untagged = build_vector_pdf(&doc);
        assert_valid_pdf(&untagged);
        let untagged_text = String::from_utf8_lossy(&untagged);
        assert!(untagged_text.contains("(Head A) Tj"));
        for marker in [
            "/StructTreeRoot",
            "/MCID",
            "/Artifact BMC",
            "/S /Table",
            "/S /TR",
            "/S /TH",
            "/S /TD",
        ] {
            assert!(
                !untagged_text.contains(marker),
                "untagged table output unexpectedly contains {marker}"
            );
        }
    }

    #[test]
    fn tagged_table_merges_and_empty_cells_keep_structure_and_mcid_mapping() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table = layout_element_from_json(serde_json::json!({
            "id": 31u64, "name": "Merged tagged table",
            "x": 40.0, "y": 40.0, "width": 180.0, "height": 78.0,
            "payload": { "Table": {
                "rows": 3, "cols": 3,
                "cells": [
                    ["H0", "MERGE", ""],
                    ["A", "VERT", ""],
                    ["", "", "E3"]
                ],
                "col_widths": [60.0, 60.0, 60.0],
                "row_heights": [26.0, 26.0, 26.0],
                "header_rows": 1,
                "merged_cells": [
                    { "row": 0, "col": 1, "row_span": 1, "col_span": 2 },
                    { "row": 1, "col": 1, "row_span": 2, "col_span": 1 }
                ]
            } }
        }));
        doc.pages[0].elements.insert(31, table);

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/StructElem /S /Table").count(), 1);
        assert_eq!(text.matches("/StructElem /S /TR").count(), 3);
        assert_eq!(text.matches("/StructElem /S /TH").count(), 2);
        assert_eq!(text.matches("/StructElem /S /TD").count(), 5);

        let (_, _, rows, cell_ids) = pdf_table_structure(&text);
        // One TR per logical row; merged cells reduce the cell count per row.
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 3, 2]);
        assert_eq!(cell_ids.len(), 7, "covered cells must not become cells");

        // Roles and MCIDs follow row-major visible-cell order: the header merge
        // is TH with /ColSpan 2, the data merge is TD with /RowSpan 2. Empty
        // origin cells still get a cell element and an MCID.
        let expected_roles = ["TH", "TH", "TD", "TD", "TD", "TD", "TD"];
        for (mcid, (cell_id, role)) in cell_ids.iter().zip(expected_roles).enumerate() {
            let body = pdf_object_body(&text, *cell_id);
            assert!(body.contains(&format!("/S /{role}")), "{body}");
            assert!(body.contains(&format!("/K {mcid} >>")), "{body}");
        }
        let header_merge = pdf_object_body(&text, cell_ids[1]);
        assert!(
            header_merge.contains("/A << /O /Table /ColSpan 2 >>"),
            "{header_merge}"
        );
        let data_merge = pdf_object_body(&text, cell_ids[3]);
        assert!(
            data_merge.contains("/A << /O /Table /RowSpan 2 >>"),
            "{data_merge}"
        );
        assert_eq!(
            text.matches("/A << /O /Table").count(),
            2,
            "only the two merged cells carry span attributes"
        );
        // ParentTree maps all seven MCIDs to the cell elements in order.
        assert_eq!(pdf_parent_tree_owners(&text, 0), cell_ids);
        for (mcid, role) in expected_roles.iter().enumerate() {
            assert_eq!(
                text.matches(&format!("/{role} << /MCID {mcid} >> BDC"))
                    .count(),
                1,
                "{role} MCID {mcid} missing from content stream"
            );
        }
        // Empty cells are real structure elements even though they draw no text.
        assert!(cell_ids.len() > 4);
        for (mcid, cell_id) in [cell_ids[4], cell_ids[5]].into_iter().enumerate() {
            let body = pdf_object_body(&text, cell_id);
            assert!(body.contains(&format!("/K {} >>", mcid + 4)), "{body}");
        }
        // The merged-cell geometry and text are unchanged by tagging.
        assert!(text.contains("(MERGE) Tj"), "{text}");
        assert!(text.contains("(VERT) Tj"), "{text}");
        assert!(
            text.contains("120.00 26.00 re W n"),
            "header merge clip: {text}"
        );
        assert!(
            text.contains("60.00 52.00 re W n"),
            "vertical merge clip: {text}"
        );
    }

    #[test]
    fn tagged_table_header_cells_use_header_rows_then_header_fill_fallback() {
        let render = |table_payload: serde_json::Value| -> String {
            let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
            let table = layout_element_from_json(serde_json::json!({
                "id": 40u64, "name": "Header selection table",
                "x": 40.0, "y": 40.0, "width": 160.0, "height": 52.0,
                "payload": { "Table": table_payload }
            }));
            doc.pages[0].elements.insert(40, table);
            let pdf = tagged_vector_pdf_with_language(&doc, None);
            assert_valid_pdf(&pdf);
            String::from_utf8_lossy(&pdf).into_owned()
        };

        // Persisted header_rows = 2 wins; no header_fill is needed.
        let explicit = render(serde_json::json!({
            "rows": 2, "cols": 2,
            "cells": [["a", "b"], ["c", "d"]],
            "header_rows": 2
        }));
        assert_eq!(explicit.matches("/StructElem /S /TH").count(), 4);
        assert_eq!(explicit.matches("/StructElem /S /TD").count(), 0);
        assert_eq!(explicit.matches("/StructElem /S /TR").count(), 2);
        assert_eq!(explicit.matches("/TH << /MCID").count(), 4);

        // Legacy table: header_rows defaults to 0, but header_fill styles row
        // 0 as the header, so the fallback makes that row TH.
        let fallback = render(serde_json::json!({
            "rows": 2, "cols": 2,
            "cells": [["a", "b"], ["c", "d"]],
            "header_fill": [220, 235, 252, 255]
        }));
        assert_eq!(fallback.matches("/StructElem /S /TH").count(), 2);
        assert_eq!(fallback.matches("/StructElem /S /TD").count(), 2);
        assert_eq!(fallback.matches("/TH << /MCID 0 >> BDC").count(), 1);
        assert_eq!(fallback.matches("/TH << /MCID 1 >> BDC").count(), 1);
        assert_eq!(fallback.matches("/TD << /MCID 2 >> BDC").count(), 1);
        assert_eq!(fallback.matches("/TD << /MCID 3 >> BDC").count(), 1);

        // Neither header_rows nor header_fill: all cells are data cells.
        let plain = render(serde_json::json!({
            "rows": 2, "cols": 2,
            "cells": [["a", "b"], ["c", "d"]]
        }));
        assert_eq!(plain.matches("/StructElem /S /TH").count(), 0);
        assert_eq!(plain.matches("/StructElem /S /TD").count(), 4);
        assert_eq!(plain.matches("/TD << /MCID").count(), 4);
    }

    #[test]
    fn tagged_table_fully_covered_row_still_gets_a_tr() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table = layout_element_from_json(serde_json::json!({
            "id": 32u64, "name": "Row-covered table",
            "x": 40.0, "y": 40.0, "width": 160.0, "height": 78.0,
            "payload": { "Table": {
                "rows": 3, "cols": 2,
                "cells": [["SPAN", ""], ["", ""], ["", ""]],
                "col_widths": [80.0, 80.0],
                "row_heights": [26.0, 26.0, 26.0],
                "merged_cells": [
                    { "row": 0, "col": 0, "row_span": 3, "col_span": 2 }
                ]
            } }
        }));
        doc.pages[0].elements.insert(32, table);

        let pdf = tagged_vector_pdf_with_language(&doc, None);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/StructElem /S /Table").count(), 1);
        assert_eq!(text.matches("/StructElem /S /TR").count(), 3);
        assert_eq!(text.matches("/StructElem /S /TD").count(), 1);
        assert!(
            text.contains("/A << /O /Table /ColSpan 2 /RowSpan 3 >>"),
            "{text}"
        );
        let (_, table_body) = pdf_struct_object_containing(&text, "/Type /StructElem /S /Table");
        let row_ids = pdf_reference_ids_after(table_body, "/K [ ");
        assert_eq!(row_ids.len(), 3);
        let row0 = pdf_object_body(&text, row_ids[0]);
        assert!(row0.contains("/K [ "), "{row0}");
        for row_id in &row_ids[1..] {
            let row = pdf_object_body(&text, *row_id);
            assert!(
                !row.contains("/K"),
                "a row fully covered by a merge has no cells: {row}"
            );
        }
        // Only the merge origin owns marked content; the empty TRs are
        // structure-only (no fake MCIDs or ParentTree entries).
        assert_eq!(text.matches("/TD << /MCID 0 >> BDC").count(), 1);
        assert_eq!(text.matches("/MCID").count(), 1);
        assert_eq!(text.matches("BDC").count(), 1);
        assert_eq!(pdf_parent_tree_owners(&text, 0).len(), 1);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_raster_output_is_never_tagged() {
        let doc = text_page_doc(PageFormat::LetterPortrait, 2, "PAGE {#page}");
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(
            &doc,
            false,
            150.0,
            &PdfExportOptions::default(),
            &cancel,
            &mut noop,
        )
        .expect("default Windows raster PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Filter /DCTDecode"));
        for marker in [
            "/MarkInfo",
            "/StructTreeRoot",
            "/StructParents",
            "/MCID",
            "/Lang",
        ] {
            assert!(
                !text.contains(marker),
                "raster pages must stay untagged, found {marker}"
            );
        }
    }

    #[test]
    fn grayscale_conversion_keeps_equal_channels_and_luminance() {
        let mut rgb = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        rgb_to_grayscale_rgb(&mut rgb);
        assert_eq!(&rgb[0..3], &[54, 54, 54]);
        assert_eq!(&rgb[3..6], &[182, 182, 182]);
        assert_eq!(&rgb[6..9], &[18, 18, 18]);
        assert_eq!(&rgb[9..12], &[255, 255, 255]);
        let mut soft_proof = vec![255, 0, 0, 0, 255, 0];
        grayscale_soft_proof_rgb(&mut soft_proof);
        assert_eq!(soft_proof, vec![54, 54, 54, 182, 182, 182]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn heading_pdf_bookmarks_are_emitted_for_raster_and_vector() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.text_styles.push(crate::model::DocumentTextStyle {
            id: 1,
            name: "Heading 1".to_string(),
            ..Default::default()
        });
        let elem = LayoutElement {
            id: 1,
            name: "Chapter".to_string(),
            x: 40.0_f32,
            y: 50.0_f32,
            width: 400.0_f32,
            height: 40.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Chapter One".to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: Default::default(),
                is_overset: false,
                paragraph_style_id: Some(1),
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0_f32,
                text_path: None,
            },
        };
        doc.pages[0].elements.insert(1, elem);
        for vector in [false, true] {
            let opts = PdfExportOptions {
                vector,
                page_indices: Some(vec![0]),
                metadata_title: Some("Bookmark Test".to_string()),
                ..Default::default()
            };
            let cancel = AtomicBool::new(false);
            let mut noop = |_: usize, _: usize, _: &str| {};
            let pdf =
                build_pdf_stream_with_options(&doc, false, 150.0_f32, &opts, &cancel, &mut noop)
                    .expect("bookmarked PDF");
            assert_valid_pdf(&pdf);
            let text = String::from_utf8_lossy(&pdf);
            assert!(text.contains("/Type /Outlines"), "missing outlines: {text}");
            assert!(
                text.contains("/Title (Chapter One)"),
                "missing heading bookmark: {text}"
            );
        }
    }

    #[test]
    fn bookmark_levels_build_nested_outline_objects() {
        let mut out = Vec::new();
        let mut offsets = Vec::new();
        let bookmarks = vec![
            PdfBookmark {
                title: "Parent A".to_string(),
                level: 1,
                page_index: 0,
            },
            PdfBookmark {
                title: "Child B".to_string(),
                level: 2,
                page_index: 0,
            },
            PdfBookmark {
                title: "Parent C".to_string(),
                level: 1,
                page_index: 0,
            },
        ];
        append_pdf_bookmarks(&mut out, &mut offsets, 1, &bookmarks);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/Type /Outlines /First 2 0 R /Last 4 0 R /Count 3"));
        assert!(text.contains("/Title (Child B) /Parent 2 0 R"));
        assert!(text.contains("/First 3 0 R /Last 3 0 R /Count 1"));
        assert_eq!(offsets.len(), 4);
    }

    #[test]
    fn custom_rgb_icc_validation_and_override_srgb() {
        let mut profile = vec![0u8; 132];
        profile[0..4].copy_from_slice(&(132u32).to_be_bytes());
        profile[16..20].copy_from_slice(b"RGB ");
        profile[36..40].copy_from_slice(b"acsp");
        assert!(rgb_icc_profile_valid(&profile));
        profile[16..20].copy_from_slice(b"CMYK");
        assert!(!rgb_icc_profile_valid(&profile));
        let opts = PdfExportOptions {
            srgb_output_intent: true,
            custom_output_intent_icc: Some(vec![1, 2, 3, 4]),
            ..Default::default()
        };
        assert_eq!(
            PdfMetadata::from_options(&opts).output_intent_icc,
            Some(vec![1, 2, 3, 4])
        );
    }

    #[test]
    fn soft_proof_transform_accepts_srgb_and_rejects_invalid_bytes() {
        let proof = MoxColorProfile::new_srgb();
        let mut pixels = vec![64, 128, 192, 240, 32, 8];
        assert!(soft_proof_rgb_with_profile_and_gamut(
            &mut pixels,
            &proof,
            false
        ));
        assert_eq!(pixels.len(), 6);
        for (actual, expected) in pixels.iter().zip([64u8, 128, 192, 240, 32, 8]) {
            assert!((*actual as i32 - expected as i32).abs() <= 3);
        }
        let mut invalid = vec![1, 2, 3];
        assert!(!soft_proof_rgb_with_icc(&mut invalid, &[1, 2, 3]));
    }

    #[test]
    fn gamut_warning_overlay_flags_shifted_pixels_only() {
        assert!(gamut_warning_pixel(&[100, 100, 100], &[100, 100, 100]).is_none());
        assert!(gamut_warning_pixel(&[100, 100, 100], &[110, 100, 100]).is_none());
        let overlay = gamut_warning_pixel(&[255, 0, 0], &[200, 0, 0])
            .expect("shifted pixel should be flagged");
        assert!(overlay[0] > 200);
        assert_eq!(overlay[1], 0);
        assert!(overlay[2] > 0);
    }

    #[test]
    fn output_intent_embeds_rgb_profile_in_raster_pdf() {
        let pages = vec![RasterPagePdfData {
            width_px: 2,
            height_px: 2,
            jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
        }];
        let metadata = PdfMetadata {
            output_intent_icc: Some(vec![1, 2, 3, 4]),
            ..Default::default()
        };
        let pdf = NativePdfExport::make_multi_image_pdf_with_info(
            &pages,
            PdfPageBoxes::full(612.0, 792.0),
            &metadata,
        )
        .expect("output intent PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/OutputIntents [6 0 R]"));
        assert!(text.contains("/Type /OutputIntent"));
        assert!(text.contains("/N 3 /Alternate /DeviceRGB"));
        assert!(text.contains("/DestOutputProfile 7 0 R"));
    }

    #[test]
    fn output_intent_embeds_rgb_profile_in_vector_pdf() {
        let doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let page_dim = doc.format.dimensions_pt();
        let boxes = PdfPageBoxes::full(page_dim.x, page_dim.y);
        let metadata = PdfMetadata {
            output_intent_icc: Some(vec![1, 2, 3, 4]),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = NativePdfExport::build_vector_pdf_stream_selected(
            &doc,
            false,
            boxes,
            &[0],
            &metadata,
            &cancel,
            &mut noop,
        )
        .expect("vector output intent PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/OutputIntents [5 0 R]"));
        assert!(text.contains("/Type /OutputIntent"));
        assert!(text.contains("/DestOutputProfile 6 0 R"));
    }

    fn simple_text_frame(id: ElementId, text: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: "Text".to_string(),
            x: 40.0_f32,
            y: 50.0_f32,
            width: 400.0_f32,
            height: 40.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: Default::default(),
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0_f32,
                text_path: None,
            },
        }
    }

    #[test]
    fn vector_pdf_adds_clickable_link_for_cross_reference_frame() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "See page {#refpage:99}"));
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(99, simple_text_frame(99, "Target"));
        doc.anchors.insert("Target Anchor".to_string(), 99);
        let opts = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![0, 1]),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(&doc, false, 150.0_f32, &opts, &cancel, &mut noop)
            .expect("linked vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"), "link annotation missing");
        assert!(text.contains("/Annots"), "page annots missing");
        assert!(
            text.contains("/Dest [4 0 R /Fit]"),
            "link target should be the second exported page"
        );
        assert!(text.contains("/Names << /Dests"));
        assert!(text.contains("(Target Anchor) [4 0 R /Fit]"));
    }

    #[test]
    fn vector_pdf_adds_clickable_link_for_title_reference_frame() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "See {#reftitle:99}"));
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(99, simple_text_frame(99, "Target"));
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"), "link annotation missing");
        assert!(text.contains("/Annots"), "page annots missing");
    }

    #[test]
    fn vector_pdf_rotated_hyperlinked_frame_emits_uri_link() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let mut frame = simple_text_frame(1, "Rotated link");
        frame.rotation_deg = 45.0_f32;
        doc.pages[0].elements.insert(1, frame);
        doc.hyperlinks
            .insert(1, "https://example.com/rotated".to_string());
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/S /URI"));
        assert!(text.contains("/URI (https://example.com/rotated)"));
    }

    #[test]
    fn vector_pdf_adds_external_uri_link_for_hyperlinked_frame() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "Visit example"));
        doc.hyperlinks
            .insert(1, "https://example.com/docs".to_string());
        let opts = PdfExportOptions {
            vector: true,
            page_indices: Some(vec![0]),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_pdf_stream_with_options(&doc, false, 150.0_f32, &opts, &cancel, &mut noop)
            .expect("hyperlink vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/S /URI"));
        assert!(text.contains("/URI (https://example.com/docs)"));
    }

    #[test]
    fn raster_pdf_emits_metadata_links_on_page_objects() {
        let pages = vec![
            RasterPagePdfData {
                width_px: 2,
                height_px: 2,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
            RasterPagePdfData {
                width_px: 2,
                height_px: 2,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
        ];
        let metadata = PdfMetadata {
            links: vec![
                PdfLinkAnnotation {
                    page_index: 0,
                    rect: [10.0, 20.0, 30.0, 40.0],
                    target: PdfLinkTarget::Page(1),
                },
                PdfLinkAnnotation {
                    page_index: 0,
                    rect: [50.0, 60.0, 70.0, 80.0],
                    target: PdfLinkTarget::PageAt {
                        page_index: 1,
                        x: 42.0,
                        y: 99.0,
                    },
                },
            ],
            named_destinations: vec![("Anchor".to_string(), 1)],
            ..Default::default()
        };
        let pdf = NativePdfExport::make_multi_image_pdf_with_info(
            &pages,
            PdfPageBoxes::full(612.0, 792.0),
            &metadata,
        )
        .expect("linked raster PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/Annots"));
        assert!(text.contains("/Dest [4 0 R /Fit]"));
        assert!(text.contains("/Dest [4 0 R /XYZ 42.00 99.00 null]"));
        assert!(text.contains("/Names << /Dests"));
        assert!(text.contains("(Anchor) [4 0 R /Fit]"));
    }

    #[test]
    fn vector_nup_pdf_adds_uri_and_cross_reference_links() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[0]
            .elements
            .insert(1, simple_text_frame(1, "Visit example"));
        doc.hyperlinks
            .insert(1, "https://example.com/nup".to_string());
        doc.pages[0]
            .elements
            .insert(2, simple_text_frame(2, "See page {#refpage:99}"));
        doc.pages[1]
            .elements
            .insert(99, simple_text_frame(99, "Target"));
        doc.anchors.insert("Nup Target".to_string(), 99);
        let settings = PrintSetupSettings {
            target_paper: PageFormat::Custom {
                width_pt: 1300.0_f32,
                height_pt: 900.0_f32,
            },
            auto_calculate_grid: true,
            layout_mode: PrintLayoutMode::MultiplePagesPerSheet,
            start_row: 1,
            start_col: 1,
            ..PrintSetupSettings::default()
        };
        let opts = PdfExportOptions {
            vector: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut noop = |_: usize, _: usize, _: &str| {};
        let pdf = build_nup_pdf_stream_with_options(&doc, &settings, &opts, &cancel, &mut noop)
            .expect("linked N-up vector PDF");
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/S /URI"));
        assert!(
            text.contains("/Dest [3 0 R /Fit]"),
            "N-up link should target the sheet containing the referenced page"
        );
        assert!(text.contains("/Names << /Dests"));
        assert!(text.contains("(Nup Target) [3 0 R /Fit]"));
    }

    #[test]
    fn vector_pdf_uses_shape_color_overlay_for_fill_and_stroke() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0].elements.insert(
            1,
            LayoutElement {
                id: 1,
                name: "Shape".to_string(),
                x: 72.0_f32,
                y: 72.0_f32,
                width: 100.0_f32,
                height: 80.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::Shape {
                    kind: ShapeKind::Rectangle {
                        corner_radius: 0.0_f32,
                    },
                    fill: FillStyle::Solid([255, 0, 0, 255]),
                    stroke: StrokeStyle {
                        color: [0, 0, 255, 255],
                        width: 1.0_f32,
                        ..StrokeStyle::default()
                    },
                    shadow: ShadowEffect::default(),
                },
                smart_connector: None,
                vector_path: None,
            },
        );
        doc.shape_overlays.insert(
            1,
            ColorOverlay {
                color: [0, 255, 0, 255],
                opacity: 1.0_f32,
                blend: OverlayBlendMode::Normal,
            },
        );
        let pdf = build_vector_pdf(&doc);
        assert_valid_pdf(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("0.000 1.000 0.000 rg"),
            "overlay fill missing"
        );
        assert!(
            text.contains("0.000 1.000 0.000 RG"),
            "overlay stroke missing"
        );
    }
}
