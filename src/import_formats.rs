//! Flattened import for PSD, PDF, and camera RAW files.
//!
//! These formats are deliberately treated as raster picture sources: PSD layers, PDF text/objects,
//! and RAW development controls are not editable in the document. PDF pages are rendered at
//! [`PDF_IMPORT_DPI`], with page 1 as the import target.

use crate::win32_media::{
    image_dims_within_limits, MAX_IMAGE_EDGE, MAX_IMAGE_FILE_BYTES, MAX_IMAGE_PIXELS,
};
use std::io::Read as _;
use std::path::Path;

/// Rasterization resolution for PDF page import. Imported pages therefore have a 300 DPI
/// intrinsic resolution for sizing and preflight.
pub const PDF_IMPORT_DPI: f32 = 300.0_f32;
/// Default intrinsic resolution for PSD/RAW imports, which usually carry no paper-size DPI.
pub const OTHER_IMPORT_DPI: f32 = 300.0_f32;
/// Aggregate pixel budget for one multi-page PDF render. The per-page limit alone would still
/// let a large range allocate many hundreds of megabytes at once.
const MAX_PDF_IMPORT_PIXELS: usize = 250_000_000;

/// Camera RAW extensions decoded by the bundled FlashRaw decoder.
pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "ari", "arw", "cr2", "cr3", "crw", "dcr", "dcs", "dng", "erf", "fff", "iiq", "kdc",
    "mdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "rw2", "sr2", "srf", "srw",
    "x3f",
];

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn is_pdf_path(path: &Path) -> bool {
    extension_lower(path) == "pdf"
}

pub fn is_psd_path(path: &Path) -> bool {
    extension_lower(path) == "psd"
}

pub fn is_raw_extension(ext: &str) -> bool {
    RAW_EXTENSIONS.contains(&ext)
}

pub fn is_raw_path(path: &Path) -> bool {
    is_raw_extension(&extension_lower(path))
}

/// Windows file-dialog pattern for the bundled camera RAW extensions.
pub fn raw_filter_pattern() -> String {
    RAW_EXTENSIONS
        .iter()
        .map(|ext| format!("*.{}", ext))
        .collect::<Vec<_>>()
        .join(";")
}

/// Extensions accepted by the image picker and drag/drop handler.
pub fn is_import_format_extension(ext: &str) -> bool {
    ext == "pdf" || ext == "psd" || is_raw_extension(ext)
}

fn header_file_bytes(path: &Path, max: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return None;
    }
    std::fs::read(path).ok()
}

fn read_header(path: &Path, max: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref().take(26).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

// ============================================================================
// PSD (flattened composite only)
// ============================================================================

/// Parse the PSD header and validate the flat-import subset: 8-bit RGB or grayscale, with 3/4
/// channels for RGB or 1/2 for grayscale. Layer/mask data is ignored.
fn psd_header_dimensions(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return None;
    }
    if u16::from_be_bytes(bytes[4..6].try_into().ok()?) != 1 {
        return None;
    }
    let channels = u16::from_be_bytes(bytes[12..14].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[14..18].try_into().ok()?) as usize;
    let width = u32::from_be_bytes(bytes[18..22].try_into().ok()?) as usize;
    let depth = u16::from_be_bytes(bytes[22..24].try_into().ok()?);
    let color_mode = u16::from_be_bytes(bytes[24..26].try_into().ok()?);
    if depth != 8 || !image_dims_within_limits(width, height) {
        return None;
    }
    let channels_ok = match color_mode {
        1 => channels == 1 || channels == 2,
        3 => channels == 3 || channels == 4,
        _ => false,
    };
    channels_ok.then_some((width, height))
}

pub fn probe_psd_dimensions(path: &Path) -> Option<(usize, usize)> {
    let header = read_header(path, MAX_IMAGE_FILE_BYTES)?;
    psd_header_dimensions(&header)
}

pub fn load_psd_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let (width, height) = psd_header_dimensions(bytes)?;
    let psd = psd::Psd::from_bytes(bytes).ok()?;
    if psd.depth() != psd::PsdDepth::Eight {
        return None;
    }
    if !matches!(
        psd.color_mode(),
        psd::ColorMode::Rgb | psd::ColorMode::Grayscale
    ) {
        return None;
    }
    if (psd.width() as usize, psd.height() as usize) != (width, height) {
        return None;
    }
    let rgba = psd.rgba();
    if rgba.len() != width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    Some((width, height, rgba))
}

// ============================================================================
// PDF (flattened page 1 at 300 DPI)
// ============================================================================

fn pdf_page_pixel_dimensions(
    page: &hayro::hayro_syntax::page::Page<'_>,
    dpi: f32,
) -> Option<(usize, usize)> {
    let (width_pt, height_pt) = page.render_dimensions();
    if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0.0 || height_pt <= 0.0 {
        return None;
    }
    let scale = dpi / 72.0_f32;
    let width = (width_pt * scale) as usize;
    let height = (height_pt * scale) as usize;
    if width == 0 || height == 0 || !image_dims_within_limits(width, height) {
        return None;
    }
    Some((width, height))
}

pub fn probe_pdf_dimensions(path: &Path) -> Option<(usize, usize)> {
    let bytes = header_file_bytes(path, MAX_IMAGE_FILE_BYTES)?;
    let pdf = hayro::hayro_syntax::Pdf::new(bytes).ok()?;
    let page = pdf.pages().iter().next()?;
    pdf_page_pixel_dimensions(page, PDF_IMPORT_DPI)
}

/// Rendered PDF page, including its source dimensions in PDF points.
#[derive(Clone, Debug)]
pub struct PdfPageRaster {
    pub source_page: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub fn pdf_page_count_from_bytes(bytes: &[u8]) -> Option<usize> {
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).ok()?;
    Some(pdf.pages().len())
}

fn render_pdf_page<'a>(
    page: &'a hayro::hayro_syntax::page::Page<'a>,
    cache: &hayro::RenderCache<'a>,
    interpreter_settings: &hayro::hayro_interpret::InterpreterSettings,
    render_settings: &hayro::RenderSettings,
    dpi: f32,
) -> Option<(usize, usize, Vec<u8>)> {
    let (expected_w, expected_h) = pdf_page_pixel_dimensions(page, dpi)?;
    let pixmap_settings = hayro::PixmapSettings {
        x_scale: dpi / 72.0_f32,
        y_scale: dpi / 72.0_f32,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    let pixmap = hayro::render(
        page,
        cache,
        interpreter_settings,
        render_settings,
        &pixmap_settings,
    );
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    if (width, height) != (expected_w, expected_h) || !image_dims_within_limits(width, height) {
        return None;
    }
    let rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
    if rgba.len() != width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    Some((width, height, rgba))
}

/// Render selected zero-based PDF pages at `dpi`. All selected pages are validated against the
/// image limits before any pixels are allocated.
pub fn render_pdf_pages(bytes: &[u8], pages: &[usize], dpi: f32) -> Option<Vec<PdfPageRaster>> {
    if pages.is_empty() || !dpi.is_finite() || !(72.0_f32..=600.0_f32).contains(&dpi) {
        return None;
    }
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).ok()?;
    let page_slice = pdf.pages();
    let mut total_pixels = 0usize;
    for &index in pages {
        let page = page_slice.get(index)?;
        let (width, height) = pdf_page_pixel_dimensions(page, dpi)?;
        total_pixels = total_pixels.checked_add(width.checked_mul(height)?)?;
        if total_pixels > MAX_PDF_IMPORT_PIXELS {
            return None;
        }
    }

    let cache = hayro::RenderCache::new();
    let interpreter_settings = hayro::hayro_interpret::InterpreterSettings::default();
    let render_settings = hayro::RenderSettings::default();
    let mut rendered = Vec::with_capacity(pages.len());
    for &index in pages {
        let page = page_slice.get(index)?;
        let (width_pt, height_pt) = page.render_dimensions();
        let (width, height, rgba) =
            render_pdf_page(page, &cache, &interpreter_settings, &render_settings, dpi)?;
        rendered.push(PdfPageRaster {
            source_page: index,
            width_pt,
            height_pt,
            width,
            height,
            rgba,
        });
    }
    Some(rendered)
}

pub fn load_pdf_rgba(bytes: Vec<u8>) -> Option<(usize, usize, Vec<u8>)> {
    let pdf = hayro::hayro_syntax::Pdf::new(bytes).ok()?;
    let page = pdf.pages().iter().next()?;
    let cache = hayro::RenderCache::new();
    let interpreter_settings = hayro::hayro_interpret::InterpreterSettings::default();
    let render_settings = hayro::RenderSettings::default();
    render_pdf_page(
        page,
        &cache,
        &interpreter_settings,
        &render_settings,
        PDF_IMPORT_DPI,
    )
}

/// Parse a 1-based PDF page range such as `1`, `1-5`, `2,4,7-9`, or `all`.
pub fn parse_pdf_page_range(input: &str, page_count: usize) -> Result<Vec<usize>, String> {
    let trimmed = input.trim();
    if page_count == 0 {
        return Err("The PDF has no pages.".to_string());
    }
    if trimmed.is_empty() {
        return Err("Enter a page range, for example 1-3 or 2,4,7-9.".to_string());
    }
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok((0..page_count).collect());
    }
    let mut pages = Vec::new();
    for part in trimmed.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("Empty page range item.".to_string());
        }
        let (start, end) = if let Some((start, end)) = part.split_once('-') {
            let start: usize = start
                .trim()
                .parse()
                .map_err(|_| format!("Invalid page number '{}'.", part))?;
            let end: usize = end
                .trim()
                .parse()
                .map_err(|_| format!("Invalid page number '{}'.", part))?;
            if start == 0 || end == 0 || start > end {
                return Err(format!("Invalid page range '{}'.", part));
            }
            (start, end)
        } else {
            let value: usize = part
                .parse()
                .map_err(|_| format!("Invalid page number '{}'.", part))?;
            if value == 0 {
                return Err("Pages are numbered from 1.".to_string());
            }
            (value, value)
        };
        if end > page_count {
            return Err(format!(
                "Page {} is out of range (the PDF has {} pages).",
                end, page_count
            ));
        }
        for value in start..=end {
            if !pages.contains(&(value - 1)) {
                pages.push(value - 1);
            }
        }
        if pages.len() > 200 {
            return Err("A single import is limited to 200 pages.".to_string());
        }
    }
    pages.sort_unstable();
    Ok(pages)
}

pub fn save_png_rgba(path: &Path, width: usize, height: usize, rgba: &[u8]) -> bool {
    let Some(image) = image::RgbaImage::from_raw(width as u32, height as u32, rgba.to_vec()) else {
        return false;
    };
    image.save(path).is_ok()
}

// ============================================================================
// Camera RAW (bundled FlashRaw decoder)
// ============================================================================

fn raw_limits() -> flashraw::Limits {
    let mut limits = flashraw::Limits::default();
    limits.max_samples = 200_000_000;
    limits.max_dimension = MAX_IMAGE_EDGE as u32;
    limits.max_output_pixels = Some(MAX_IMAGE_PIXELS as u64);
    limits.max_memory = Some(4 * 1024 * 1024 * 1024);
    limits
}

fn raw_metadata_dimensions(metadata: &flashraw::RawMetadata) -> Option<(usize, usize)> {
    let (mut width, mut height) = (metadata.width as usize, metadata.height as usize);
    if metadata.orientation.swaps_dimensions() {
        std::mem::swap(&mut width, &mut height);
    }
    (width > 0 && height > 0 && image_dims_within_limits(width, height)).then_some((width, height))
}

pub fn probe_raw_dimensions(path: &Path) -> Option<(usize, usize)> {
    let bytes = header_file_bytes(path, MAX_IMAGE_FILE_BYTES)?;
    let raw = flashraw::FlashRaw::open_with(bytes.as_slice(), raw_limits()).ok()?;
    raw_metadata_dimensions(raw.metadata())
}

pub fn load_raw_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let raw = flashraw::FlashRaw::open_with(bytes, raw_limits()).ok()?;
    let mut options = flashraw::DecodeOptions::new(flashraw::OutputFormat::Rgba8);
    options.limits = raw_limits();
    let frame = raw.decode(options).ok()?;
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    if !image_dims_within_limits(width, height) {
        return None;
    }
    let rgba = frame.as_u8()?.to_vec();
    if rgba.len() != width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    Some((width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_psd_2x2() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"8BPS");
        v.extend_from_slice(&1u16.to_be_bytes());
        v.extend_from_slice(&[0u8; 6]);
        v.extend_from_slice(&4u16.to_be_bytes());
        v.extend_from_slice(&2u32.to_be_bytes());
        v.extend_from_slice(&2u32.to_be_bytes());
        v.extend_from_slice(&8u16.to_be_bytes());
        v.extend_from_slice(&3u16.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u16.to_be_bytes());
        v.extend_from_slice(&[255, 0, 0, 0]);
        v.extend_from_slice(&[0, 255, 0, 0]);
        v.extend_from_slice(&[0, 0, 255, 0]);
        v.extend_from_slice(&[255, 128, 255, 0]);
        v
    }

    fn minimal_pdf_2x2() -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let content = b"1 0 0 rg 0 0 2 2 re f";
        let content_obj = format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            content.len(),
            String::from_utf8_lossy(content)
        );
        let objects: Vec<Vec<u8>> = vec![
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2 2] /Contents 4 0 R /Resources << >> >>\nendobj\n".to_vec(),
            content_obj.into_bytes(),
        ];
        let mut offsets = Vec::with_capacity(objects.len());
        for object in &objects {
            offsets.push(out.len());
            out.extend_from_slice(object);
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", offset).as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objects.len() + 1,
                xref
            )
            .as_bytes(),
        );
        out
    }

    fn minimal_pdf_two_pages() -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let contents = [
            b"1 0 0 rg 0 0 2 2 re f".as_slice(),
            b"0 1 0 rg 0 0 2 2 re f".as_slice(),
        ];
        let mut objects: Vec<Vec<u8>> = vec![
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n".to_vec(),
        ];
        for (index, _content) in contents.iter().enumerate() {
            objects.push(
                format!(
                    "{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2 2] /Contents {} 0 R /Resources << >> >>\nendobj\n",
                    3 + index,
                    5 + index
                )
                .into_bytes(),
            );
        }
        for (index, content) in contents.iter().enumerate() {
            objects.push(
                format!(
                    "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                    5 + index,
                    content.len(),
                    String::from_utf8_lossy(content)
                )
                .into_bytes(),
            );
        }
        let mut offsets = Vec::with_capacity(objects.len());
        for object in &objects {
            offsets.push(out.len());
            out.extend_from_slice(object);
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", offset).as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objects.len() + 1,
                xref
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn psd_composite_and_alpha_load() {
        let (w, h, rgba) = load_psd_rgba(&minimal_psd_2x2()).expect("PSD composite");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 128]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[12..16], &[0, 0, 0, 0]);
    }

    #[test]
    fn pdf_page_probe_and_render() {
        let (w, h, rgba) = load_pdf_rgba(minimal_pdf_2x2()).expect("PDF page renders");
        assert!(w > 0 && h > 0);
        let center = ((h / 2) * w + (w / 2)) * 4;
        assert_eq!(&rgba[center..center + 3], &[255, 0, 0]);
    }

    #[test]
    fn probe_paths_for_psd_and_pdf() {
        let dir = std::env::temp_dir().join(format!("oxide_import_probe_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let psd = dir.join("probe.psd");
        let pdf = dir.join("probe.pdf");
        std::fs::write(&psd, minimal_psd_2x2()).unwrap();
        std::fs::write(&pdf, minimal_pdf_2x2()).unwrap();
        assert_eq!(probe_psd_dimensions(&psd), Some((2, 2)));
        let pdf_dims = probe_pdf_dimensions(&pdf).expect("PDF probe");
        assert_eq!(pdf_dims, (8, 8));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recognizes_new_extensions() {
        assert!(is_psd_path(Path::new("x.PSD")));
        assert!(is_pdf_path(Path::new("x.pdf")));
        assert!(is_raw_path(Path::new("x.CR3")));
        assert!(!is_raw_path(Path::new("x.png")));
    }

    #[test]
    fn raw_loader_reads_a_minimal_dng() {
        let plane = [0u16, 1, 2, 3];
        let mut options = irradiance::dng::write::WriteOptions::default();
        options.unique_camera_model = Some("Oxide Test Camera");
        let bytes =
            irradiance::dng::write::write_to_vec(&plane, 2, 2, &options, 4).expect("write DNG");
        let (w, h, rgba) = load_raw_rgba(&bytes).expect("decode DNG");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);
    }

    #[test]
    fn main_loader_recognizes_psd_pdf_and_dng_files() {
        let dir = std::env::temp_dir().join(format!("oxide_import_main_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let psd = dir.join("sample.psd");
        let pdf = dir.join("sample.pdf");
        let dng = dir.join("sample.dng");
        std::fs::write(&psd, minimal_psd_2x2()).unwrap();
        std::fs::write(&pdf, minimal_pdf_2x2()).unwrap();
        let plane = [0u16, 1, 2, 3];
        let mut options = irradiance::dng::write::WriteOptions::default();
        options.unique_camera_model = Some("Oxide Test Camera");
        let dng_bytes = irradiance::dng::write::write_to_vec(&plane, 2, 2, &options, 4).unwrap();
        std::fs::write(&dng, dng_bytes).unwrap();

        assert!(crate::app::OxidePublisherApp::is_supported_image_path(&psd));
        assert!(crate::app::OxidePublisherApp::is_supported_image_path(&pdf));
        assert!(crate::app::OxidePublisherApp::is_supported_image_path(&dng));
        assert_eq!(
            crate::win32_media::probe_image_dimensions(&psd.to_string_lossy()),
            Some((2, 2))
        );
        assert_eq!(
            crate::win32_media::probe_image_dimensions(&dng.to_string_lossy()),
            Some((2, 2))
        );
        assert!(crate::win32_media::load_image_bytes(&psd.to_string_lossy()).is_some());
        assert!(crate::win32_media::load_image_bytes(&pdf.to_string_lossy()).is_some());
        assert!(crate::win32_media::load_image_bytes(&dng.to_string_lossy()).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_page_range_parser_accepts_ranges_and_rejects_out_of_bounds() {
        assert_eq!(parse_pdf_page_range("1", 3), Ok(vec![0]));
        assert_eq!(parse_pdf_page_range("1-3,5", 5), Ok(vec![0, 1, 2, 4]));
        assert_eq!(parse_pdf_page_range("all", 3), Ok(vec![0, 1, 2]));
        assert_eq!(parse_pdf_page_range("3,1,3", 3), Ok(vec![0, 2]));
        assert!(parse_pdf_page_range("0", 3).is_err());
        assert!(parse_pdf_page_range("4", 3).is_err());
        assert!(parse_pdf_page_range("3-1", 3).is_err());
        assert!(parse_pdf_page_range("", 3).is_err());
    }

    #[test]
    fn renders_selected_multipage_pdf_pages_in_order() {
        let bytes = minimal_pdf_two_pages();
        assert_eq!(pdf_page_count_from_bytes(&bytes), Some(2));
        let rendered = render_pdf_pages(&bytes, &[1, 0], 150.0).expect("render pages");
        assert_eq!(rendered.len(), 2);
        assert_eq!(rendered[0].source_page, 1);
        assert_eq!(rendered[1].source_page, 0);
        assert_eq!((rendered[0].width, rendered[0].height), (4, 4));
        let center = ((rendered[0].height / 2) * rendered[0].width + rendered[0].width / 2) * 4;
        assert_eq!(&rendered[0].rgba[center..center + 3], &[0, 255, 0]);
        assert_eq!(&rendered[1].rgba[center..center + 3], &[255, 0, 0]);
    }
}
