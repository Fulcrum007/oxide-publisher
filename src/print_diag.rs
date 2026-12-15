//! Runtime, printer, DirectML, and ONNX diagnostics report.
//!
//! `collect_print_diagnostics()` is used by the `oxide-diag print-diagnostics` CLI and by the
//! manual printer test matrix. It queries Windows printers/drivers/DEVMODE/DeviceCapabilities
//! and the default printer's printable area, reports whether `DirectML.dll` is present/loaded
//! (the executable imports it at load time through the statically linked ONNX Runtime), and
//! reports ONNX Runtime status without running inference.

use std::fmt::Write as _;

/// Collects a complete human-readable diagnostics report. Never panics on missing printers,
/// missing DirectML, or unavailable ONNX Runtime; every section reports its availability.
pub fn collect_print_diagnostics() -> String {
    let data = gather_diagnostics();
    format_report(&data)
}

// ============================================================================
// Pure formatting helpers (unit-testable without any Win32 calls)
// ============================================================================

#[derive(Clone, Debug, Default)]
struct DevModeInfo {
    dm_size: u16,
    dm_driver_extra: u16,
    dm_fields: u32,
    orientation: Option<i16>,
    paper_size: Option<i16>,
    paper_length: Option<i16>,
    paper_width: Option<i16>,
    copies: Option<i16>,
    color: Option<i16>,
    duplex: Option<i16>,
}

#[derive(Clone, Debug, Default)]
struct DiagnosticsData {
    generated_utc: String,
    app_version: String,
    build_profile: String,
    exe_path: String,
    os_description: String,
    arch: String,
    directml_lines: Vec<String>,
    onnx_model_bytes: usize,
    onnx_status: String,
    default_printer: Option<String>,
    printer_enum_note: Option<String>,
    printers: Vec<String>,
    driver: Option<String>,
    port: Option<String>,
    device: Option<String>,
    printdlg_error: Option<String>,
    devmode_lines: Vec<String>,
    papers: Vec<String>,
    papers_note: Option<String>,
    caps_lines: Vec<String>,
    caps_note: Option<String>,
}

/// Formats a Unix timestamp (seconds) as `YYYY-MM-DD HH:MM:SS UTC` using the civil-from-days
/// algorithm (no external date dependency).
fn format_utc_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        year,
        month,
        day,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's civil_from_days: converts days since 1970-01-01 to (year, month, day).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn format_current_utc() -> String {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => format_utc_timestamp(d.as_secs()),
        Err(_) => "unknown (system clock before Unix epoch)".to_string(),
    }
}

fn format_dc_orientation(raw: u32) -> String {
    match raw {
        0 => "0 (portrait only; no landscape orientation)".to_string(),
        90 => {
            "90 (portrait is rotated 90 degrees counterclockwise to produce landscape)".to_string()
        }
        270 => "270 (portrait is rotated 270 degrees counterclockwise to produce landscape)"
            .to_string(),
        other => format!("{} (driver-specific)", other),
    }
}

fn format_dm_orientation(raw: i16) -> &'static str {
    match raw {
        1 => "Portrait",
        2 => "Landscape",
        _ => "Unknown",
    }
}

fn format_dm_color(raw: i16) -> &'static str {
    match raw {
        1 => "Monochrome",
        2 => "Color",
        _ => "Unknown",
    }
}

fn format_dm_duplex(raw: i16) -> &'static str {
    match raw {
        1 => "Simplex",
        2 => "Horizontal duplex",
        3 => "Vertical duplex",
        _ => "Unknown",
    }
}

fn dm_paper_name(id: i16) -> Option<&'static str> {
    match id {
        1 => Some("Letter 8.5 x 11 in"),
        3 => Some("Tabloid 11 x 17 in"),
        5 => Some("Legal 8.5 x 14 in"),
        8 => Some("A3"),
        9 => Some("A4"),
        11 => Some("A5"),
        14 => Some("Folio 8.5 x 13 in"),
        256 => Some("User-defined"),
        _ => None,
    }
}

fn format_dm_paper(id: i16) -> String {
    match dm_paper_name(id) {
        Some(name) => format!("DMPAPER {} ({})", id, name),
        None => format!("DMPAPER {}", id),
    }
}

fn format_dm_fields(fields: u32) -> String {
    const BITS: &[(u32, &str)] = &[
        (0x0000_0001, "DM_ORIENTATION"),
        (0x0000_0002, "DM_PAPERSIZE"),
        (0x0000_0004, "DM_PAPERLENGTH"),
        (0x0000_0008, "DM_PAPERWIDTH"),
        (0x0000_0010, "DM_SCALE"),
        (0x0000_0100, "DM_COPIES"),
        (0x0000_0200, "DM_DEFAULTSOURCE"),
        (0x0000_0400, "DM_PRINTQUALITY"),
        (0x0000_0800, "DM_COLOR"),
        (0x0000_1000, "DM_DUPLEX"),
        (0x0000_2000, "DM_YRESOLUTION"),
        (0x0000_4000, "DM_TTOPTION"),
        (0x0000_8000, "DM_COLLATE"),
        (0x0001_0000, "DM_FORMNAME"),
        (0x0002_0000, "DM_LOGPIXELS"),
        (0x0004_0000, "DM_BITSPERPEL"),
        (0x0008_0000, "DM_PELSWIDTH"),
        (0x0010_0000, "DM_PELSHEIGHT"),
        (0x0020_0000, "DM_DISPLAYFLAGS"),
        (0x0040_0000, "DM_DISPLAYFREQUENCY"),
    ];
    let names: Vec<&str> = BITS
        .iter()
        .filter(|(bit, _)| fields & *bit != 0)
        .map(|(_, name)| *name)
        .collect();
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

fn format_media_entry(id: u16, name: &str, width_tenths_mm: i32, height_tenths_mm: i32) -> String {
    let clean_name = name.replace('"', "'");
    let label = if clean_name.trim().is_empty() {
        String::new()
    } else {
        format!("\"{}\"", clean_name.trim())
    };
    format!(
        "id={:<4} {:<32} {:.1} x {:.1} mm  (raw {} x {} tenths-mm)",
        id,
        label,
        width_tenths_mm as f32 / 10.0,
        height_tenths_mm as f32 / 10.0,
        width_tenths_mm,
        height_tenths_mm
    )
}

fn format_devmode_lines(dm: &DevModeInfo) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "dmSize={} dmDriverExtra={} dmFields=0x{:08X} ({})",
        dm.dm_size,
        dm.dm_driver_extra,
        dm.dm_fields,
        format_dm_fields(dm.dm_fields)
    ));
    if let Some(v) = dm.orientation {
        lines.push(format!(
            "Orientation: {} (dmOrientation={}){}",
            format_dm_orientation(v),
            v,
            if dm.dm_fields & 0x1 != 0 {
                " [DM_ORIENTATION set]"
            } else {
                ""
            }
        ));
    }
    if let Some(v) = dm.paper_size {
        lines.push(format!(
            "Default paper: {}{}",
            format_dm_paper(v),
            if dm.dm_fields & 0x2 != 0 {
                " [DM_PAPERSIZE set]"
            } else {
                ""
            }
        ));
    }
    if let (Some(len), Some(wid)) = (dm.paper_length, dm.paper_width) {
        if dm.dm_fields & (0x4 | 0x8) != 0 {
            lines.push(format!(
                "Custom paper dimensions: {:.1} x {:.1} mm (dmPaperLength={} dmPaperWidth={} tenths-mm)",
                len as f32 / 10.0,
                wid as f32 / 10.0,
                len,
                wid
            ));
        }
    }
    if let Some(v) = dm.copies {
        lines.push(format!(
            "Default copies: {}{}",
            v,
            if dm.dm_fields & 0x100 != 0 {
                " [DM_COPIES set]"
            } else {
                ""
            }
        ));
    }
    if let Some(v) = dm.color {
        lines.push(format!(
            "Color: {} (dmColor={}){}",
            format_dm_color(v),
            v,
            if dm.dm_fields & 0x800 != 0 {
                " [DM_COLOR set]"
            } else {
                ""
            }
        ));
    }
    if let Some(v) = dm.duplex {
        lines.push(format!(
            "Duplex: {} (dmDuplex={}){}",
            format_dm_duplex(v),
            v,
            if dm.dm_fields & 0x1000 != 0 {
                " [DM_DUPLEX set]"
            } else {
                ""
            }
        ));
    }
    lines
}

fn format_report(data: &DiagnosticsData) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Oxide Studio Publisher - Print & Runtime Diagnostics");
    let _ = writeln!(out, "Generated: {}", data.generated_utc);
    let _ = writeln!(out, "{}", "=".repeat(72));

    let _ = writeln!(out, "\n[Application]");
    let _ = writeln!(out, "  Version: {}", data.app_version);
    let _ = writeln!(out, "  Build profile: {}", data.build_profile);
    let _ = writeln!(out, "  Executable: {}", data.exe_path);

    let _ = writeln!(out, "\n[Operating System]");
    let _ = writeln!(out, "  {}", data.os_description);
    let _ = writeln!(out, "  Process architecture: {}", data.arch);

    let _ = writeln!(out, "\n[DirectML]");
    if data.directml_lines.is_empty() {
        let _ = writeln!(out, "  (not checked)");
    } else {
        for line in &data.directml_lines {
            let _ = writeln!(out, "  {}", line);
        }
    }

    let _ = writeln!(out, "\n[ONNX Runtime]");
    let _ = writeln!(
        out,
        "  Embedded model: u2netp.onnx ({} bytes)",
        data.onnx_model_bytes
    );
    let _ = writeln!(out, "  Runtime status: {}", data.onnx_status);
    let _ = writeln!(
        out,
        "  Inference: not executed by diagnostics (session/model load only; background removal remains a CPU job)"
    );

    let _ = writeln!(out, "\n[Default Printer]");
    match (
        &data.default_printer,
        &data.driver,
        &data.port,
        &data.device,
    ) {
        (Some(name), driver, port, _) => {
            let _ = writeln!(out, "  Name: {}", name);
            let _ = writeln!(
                out,
                "  Driver: {}",
                driver.as_deref().unwrap_or("(not reported)")
            );
            let _ = writeln!(
                out,
                "  Port: {}",
                port.as_deref().unwrap_or("(not reported)")
            );
        }
        (None, driver, port, device) => {
            if driver.is_none() && port.is_none() && device.is_none() {
                let _ = writeln!(out, "  (no default printer configured)");
            } else {
                let _ = writeln!(out, "  Name: (default printer name unavailable)");
                let _ = writeln!(
                    out,
                    "  Driver: {}",
                    driver.as_deref().unwrap_or("(not reported)")
                );
                let _ = writeln!(
                    out,
                    "  Port: {}",
                    port.as_deref().unwrap_or("(not reported)")
                );
            }
        }
    }
    if let Some(err) = &data.printdlg_error {
        let _ = writeln!(out, "  DEVMODE/DEVNAMES query: {}", err);
    }

    let _ = writeln!(out, "\n[Printers ({})]", data.printers.len());
    if data.printers.is_empty() {
        let _ = writeln!(out, "  (none reported)");
    } else {
        for name in &data.printers {
            let marker = if data.default_printer.as_deref() == Some(name.as_str()) {
                "*"
            } else {
                " "
            };
            let _ = writeln!(out, "  {} {}", marker, name);
        }
        let _ = writeln!(out, "  (* = default printer)");
    }
    if let Some(note) = &data.printer_enum_note {
        let _ = writeln!(out, "  Note: {}", note);
    }

    let _ = writeln!(out, "\n[DEVMODE - default printer]");
    if data.devmode_lines.is_empty() {
        let _ = writeln!(out, "  (unavailable)");
    } else {
        for line in &data.devmode_lines {
            let _ = writeln!(out, "  {}", line);
        }
    }

    let _ = writeln!(out, "\n[Paper sizes / media - default printer]");
    if data.papers.is_empty() {
        let _ = writeln!(out, "  (none reported)");
    } else {
        for line in &data.papers {
            let _ = writeln!(out, "  {}", line);
        }
    }
    if let Some(note) = &data.papers_note {
        let _ = writeln!(out, "  Note: {}", note);
    }

    let _ = writeln!(out, "\n[Printable area - default printer]");
    if data.caps_lines.is_empty() {
        let _ = writeln!(out, "  (unavailable)");
    } else {
        for line in &data.caps_lines {
            let _ = writeln!(out, "  {}", line);
        }
    }
    if let Some(note) = &data.caps_note {
        let _ = writeln!(out, "  Note: {}", note);
    }

    let _ = writeln!(out, "\n[Notes]");
    let _ = writeln!(
        out,
        "  DirectML.dll is a load-time import of the executable (ONNX Runtime is statically linked with the DirectML EP). Windows 11 provides it in System32; Windows 10 needs the DirectML redistributable. Never ship a 0-byte placeholder."
    );
    let _ = writeln!(
        out,
        "  HEIC/HEIF/RAW decoding depends on installed Windows WIC/HEIF codecs. EXIF orientation is applied only on the image-crate decode path (JPEG/TIFF/WebP), not on WIC/GDI+ fallbacks."
    );
    let _ = writeln!(
        out,
        "  Printer names, paper lists, and printable areas are driver/device dependent; verify hardware output with docs/PRINT_TEST_MATRIX.md."
    );
    out
}

// ============================================================================
// Windows implementation
// ============================================================================

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use crate::win32_media::{DEVNAMES, PRINTDLGW};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    const PRINTER_ENUM_LOCAL: u32 = 0x0000_0002;
    const PRINTER_ENUM_CONNECTIONS: u32 = 0x0000_0004;
    const PD_RETURNDEFAULT: u32 = 0x0000_0400;

    const DC_PAPERS: u16 = 2;
    const DC_PAPERSIZE: u16 = 3;
    const DC_PAPERNAMES: u16 = 16;
    const DC_ORIENTATION: u16 = 17;
    const DC_COPIES: u16 = 18;

    const HORZRES: i32 = 8;
    const VERTRES: i32 = 10;
    const BITSPIXEL: i32 = 12;
    const PLANES: i32 = 14;
    const NUMCOLORS: i32 = 24;
    const TECHNOLOGY: i32 = 2;
    const RASTERCAPS: i32 = 38;
    const HORZSIZE: i32 = 4;
    const VERTSIZE: i32 = 6;
    const LOGPIXELSX: i32 = 88;
    const LOGPIXELSY: i32 = 90;
    const PHYSICALWIDTH: i32 = 110;
    const PHYSICALHEIGHT: i32 = 111;
    const PHYSICALOFFSETX: i32 = 112;
    const PHYSICALOFFSETY: i32 = 113;

    const PAPER_NAME_STRIDE: usize = 64; // DC_PAPERNAMES strings are 64 WCHARs each
    const MAX_PAPERS: usize = 2048;
    const MAX_PRINTERS: usize = 512;

    #[repr(C)]
    struct PrinterInfo4W {
        printer_name: *const u16,
        server_name: *const u16,
        attributes: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct WinPoint {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd_version: [u16; 128],
    }

    #[repr(C)]
    struct VsFixedFileInfo {
        signature: u32,
        struct_version: u32,
        file_version_ms: u32,
        file_version_ls: u32,
        product_version_ms: u32,
        product_version_ls: u32,
        file_flags_mask: u32,
        file_flags: u32,
        file_os: u32,
        file_type: u32,
        file_subtype: u32,
        file_date_ms: u32,
        file_date_ls: u32,
    }

    #[derive(Default)]
    struct DeviceCaps {
        horzres: i32,
        vertres: i32,
        physical_width: i32,
        physical_height: i32,
        physical_offset_x: i32,
        physical_offset_y: i32,
        logpixels_x: i32,
        logpixels_y: i32,
        horzsize_mm: i32,
        vertsize_mm: i32,
        bits_pixel: i32,
        planes: i32,
        num_colors: i32,
        technology: i32,
        raster_caps: i32,
    }

    struct DevNamesInfo {
        driver: String,
        device: String,
        port: String,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(hModule: *mut c_void, lpFilename: *mut u16, nSize: u32) -> u32;
        fn GetSystemDirectoryW(lpBuffer: *mut u16, uSize: u32) -> u32;
        fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(hMem: *mut c_void) -> i32;
        fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
        fn GlobalSize(hMem: *mut c_void) -> usize;
    }

    #[link(name = "winspool")]
    extern "system" {
        fn GetDefaultPrinterW(pszBuffer: *mut u16, pcchBuffer: *mut u32) -> i32;
        fn EnumPrintersW(
            flags: u32,
            name: *const u16,
            level: u32,
            printer_enum: *mut u8,
            cb_buf: u32,
            pcb_needed: *mut u32,
            pc_returned: *mut u32,
        ) -> i32;
        fn DeviceCapabilitiesW(
            device: *const u16,
            port: *const u16,
            capability: u16,
            output: *mut c_void,
            dev_mode: *const c_void,
        ) -> u32;
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn PrintDlgW(print_dlg: *mut PRINTDLGW) -> i32;
        fn CommDlgExtendedError() -> u32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDCW(
            driver: *const u16,
            device: *const u16,
            port: *const u16,
            dev_mode: *const c_void,
        ) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn GetDeviceCaps(hdc: *mut c_void, index: i32) -> i32;
    }

    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(filename: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(
            filename: *const u16,
            handle: u32,
            len: u32,
            data: *mut c_void,
        ) -> i32;
        fn VerQueryValueW(
            block: *const c_void,
            sub_block: *const u16,
            buffer: *mut *mut c_void,
            len: *mut u32,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    fn wide_nul(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn wide_buf_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    unsafe fn wide_ptr_to_string(ptr: *const u16, max_chars: usize) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while len < max_chars {
            let ch = std::ptr::read_unaligned(ptr.add(len));
            if ch == 0 {
                break;
            }
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }

    fn os_description() -> String {
        unsafe {
            let mut info = OsVersionInfoW {
                size: std::mem::size_of::<OsVersionInfoW>() as u32,
                major: 0,
                minor: 0,
                build: 0,
                platform_id: 0,
                csd_version: [0u16; 128],
            };
            let status = RtlGetVersion(&mut info);
            if status == 0 && info.major != 0 {
                let name = if info.major == 10 && info.build >= 22_000 {
                    "Windows 11"
                } else if info.major == 10 {
                    "Windows 10"
                } else if info.major == 6 && info.minor == 3 {
                    "Windows 8.1"
                } else if info.major == 6 && info.minor == 2 {
                    "Windows 8"
                } else if info.major == 6 && info.minor == 1 {
                    "Windows 7"
                } else {
                    "Windows"
                };
                return format!("{} ({}.{}.{})", name, info.major, info.minor, info.build);
            }
        }
        format!("Windows (version query failed; {})", std::env::consts::OS)
    }

    fn file_version(path: &Path) -> Option<String> {
        let wide = wide_nul(&path.to_string_lossy());
        unsafe {
            let mut handle: u32 = 0;
            let size = GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle);
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            if GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr() as *mut c_void) == 0 {
                return None;
            }
            let mut ptr: *mut c_void = std::ptr::null_mut();
            let mut len: u32 = 0;
            let sub = wide_nul("\\");
            if VerQueryValueW(
                buf.as_ptr() as *const c_void,
                sub.as_ptr(),
                &mut ptr,
                &mut len,
            ) == 0
                || ptr.is_null()
                || (len as usize) < std::mem::size_of::<VsFixedFileInfo>()
            {
                return None;
            }
            let info = std::ptr::read_unaligned(ptr as *const VsFixedFileInfo);
            if info.signature != 0xFEEF_04BD {
                return None;
            }
            Some(format!(
                "{}.{}.{}.{}",
                (info.file_version_ms >> 16) & 0xFFFF,
                info.file_version_ms & 0xFFFF,
                (info.file_version_ls >> 16) & 0xFFFF,
                info.file_version_ls & 0xFFFF
            ))
        }
    }

    fn file_info(path: &Path) -> String {
        match std::fs::metadata(path) {
            Ok(meta) => {
                let size = meta.len();
                match file_version(path) {
                    Some(version) => format!("{} bytes, version {}", size, version),
                    None => format!("{} bytes, version unavailable", size),
                }
            }
            Err(e) => format!("unavailable ({})", e),
        }
    }

    fn gather_directml() -> Vec<String> {
        let mut lines = Vec::new();
        let system32 = system32_dir().join("DirectML.dll");
        let sys_meta = std::fs::metadata(&system32).ok();
        let sys_present = sys_meta.is_some();
        let sys_size = sys_meta.as_ref().map(|m| m.len());
        let sys_version = if sys_present {
            file_version(&system32)
        } else {
            None
        };

        // GetModuleHandleW does not load the DLL; if present, the exe import already loaded it.
        let loaded = unsafe {
            let name = wide_nul("DirectML.dll");
            let module = GetModuleHandleW(name.as_ptr());
            if module.is_null() {
                None
            } else {
                let mut buf = vec![0u16; 32_768];
                let len = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32);
                if len == 0 {
                    Some(String::new())
                } else {
                    Some(wide_buf_to_string(&buf[..len as usize]))
                }
            }
        };

        let status = if loaded.is_some() || sys_present {
            "available"
        } else {
            "MISSING (default printer/runtime checks may fail; DirectML import is required at startup)"
        };
        lines.push(format!("Status: {}", status));
        lines.push(format!(
            "System32: {} - {}",
            system32.display(),
            if let Some(size) = sys_size {
                format!(
                    "present ({} bytes, version {})",
                    size,
                    sys_version.as_deref().unwrap_or("unavailable")
                )
            } else {
                "MISSING".to_string()
            }
        ));
        lines.push(match &loaded {
            Some(path) if !path.is_empty() => {
                let ver = file_version(Path::new(path));
                format!(
                    "Loaded in current process: yes - {} (version {})",
                    path,
                    ver.as_deref().unwrap_or("unavailable")
                )
            }
            Some(_) => "Loaded in current process: yes (path unavailable)".to_string(),
            None => "Loaded in current process: no".to_string(),
        });

        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        match exe_dir {
            Some(dir) => {
                let beside = dir.join("DirectML.dll");
                match std::fs::symlink_metadata(&beside) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        let target = std::fs::canonicalize(&beside).ok();
                        let target_size = std::fs::metadata(&beside).map(|m| m.len()).ok();
                        let target_ver = target.as_deref().and_then(file_version);
                        lines.push(format!(
                            "Beside executable: {} - symlink to {} ({} bytes, version {}); not for packaging",
                            beside.display(),
                            target
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "unknown target".to_string()),
                            target_size.map(|n| n.to_string()).unwrap_or_else(|| "?".to_string()),
                            target_ver.as_deref().unwrap_or("unavailable")
                        ));
                    }
                    Ok(_) => {
                        let size = std::fs::metadata(&beside).map(|m| m.len()).unwrap_or(0);
                        if size == 0 {
                            lines.push(format!(
                                "Beside executable: {} - WARNING: 0-byte placeholder (invalid; remove it)",
                                beside.display()
                            ));
                        } else {
                            lines.push(format!(
                                "Beside executable: {} - present ({}); real DirectML can be provided here or in System32",
                                beside.display(),
                                file_info(&beside)
                            ));
                        }
                    }
                    Err(_) => {
                        lines.push(format!("Beside executable: {} - absent", beside.display()));
                    }
                }
            }
            None => lines.push("Beside executable: executable path unavailable".to_string()),
        }

        lines.push(
            "Requirement: the executable imports DirectML.dll at load time (statically linked ONNX Runtime with DirectML EP). Windows 11 supplies it in System32; Windows 10 requires the DirectML redistributable. Never ship a 0-byte DirectML.dll."
                .to_string(),
        );
        lines
    }

    fn system32_dir() -> PathBuf {
        unsafe {
            let needed = GetSystemDirectoryW(std::ptr::null_mut(), 0);
            if needed > 0 {
                let mut buf = vec![0u16; needed as usize + 1];
                let len = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32);
                if len > 0 {
                    buf.truncate(len as usize);
                    let s = wide_buf_to_string(&buf);
                    if !s.is_empty() {
                        return PathBuf::from(s);
                    }
                }
            }
        }
        PathBuf::from(r"C:\Windows\System32")
    }

    fn get_default_printer_name() -> Option<String> {
        unsafe {
            let mut needed: u32 = 0;
            let _ = GetDefaultPrinterW(std::ptr::null_mut(), &mut needed);
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u16; needed as usize + 1];
            let mut size = buf.len() as u32;
            if GetDefaultPrinterW(buf.as_mut_ptr(), &mut size) == 0 {
                return None;
            }
            let name = wide_buf_to_string(&buf);
            if name.is_empty() {
                None
            } else {
                Some(name)
            }
        }
    }

    fn enum_printers() -> (Vec<String>, Option<String>) {
        unsafe {
            let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
            let mut needed: u32 = 0;
            let mut returned: u32 = 0;
            let _ = EnumPrintersW(
                flags,
                std::ptr::null(),
                4,
                std::ptr::null_mut(),
                0,
                &mut needed,
                &mut returned,
            );
            if needed == 0 {
                let err = std::io::Error::last_os_error();
                let code = err.raw_os_error().unwrap_or(0);
                // ERROR_INSUFFICIENT_BUFFER(122) with zero printers is unusual; report the code.
                if code != 0 && code != 122 {
                    return (
                        Vec::new(),
                        Some(format!("EnumPrintersW failed (Win32 error {})", code)),
                    );
                }
                return (Vec::new(), None);
            }
            let mut buf = vec![0u8; needed as usize];
            let ok = EnumPrintersW(
                flags,
                std::ptr::null(),
                4,
                buf.as_mut_ptr(),
                needed,
                &mut needed,
                &mut returned,
            );
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                return (
                    Vec::new(),
                    Some(format!(
                        "EnumPrintersW failed (Win32 error {})",
                        err.raw_os_error().unwrap_or(0)
                    )),
                );
            }
            let entry_size = std::mem::size_of::<PrinterInfo4W>();
            let max_entries = buf.len() / entry_size;
            let count = (returned as usize).min(MAX_PRINTERS).min(max_entries);
            let mut names = Vec::with_capacity(count);
            for i in 0..count {
                let info = std::ptr::read_unaligned(
                    buf.as_ptr().add(i * entry_size) as *const PrinterInfo4W
                );
                if info.printer_name.is_null() {
                    continue;
                }
                let name = wide_ptr_to_string(info.printer_name, 1024);
                if !name.is_empty() {
                    names.push(name);
                }
            }
            (names, None)
        }
    }

    /// Reads a NUL-terminated UTF-16 string from a DEVNAMES HGLOBAL block. DEVNAMES offsets are
    /// in UTF-16 code units (characters), not bytes: the 8-byte header is 4 characters, so the
    /// first string typically starts at offset 4.
    unsafe fn read_block_string(
        base: *const u8,
        block_size: usize,
        off_chars: usize,
    ) -> Option<String> {
        let start = off_chars.checked_mul(2)?;
        if start >= block_size {
            return None;
        }
        let mut pos = start;
        let mut units: Vec<u16> = Vec::new();
        while pos + 2 <= block_size {
            let ch = std::ptr::read_unaligned(base.add(pos) as *const u16);
            if ch == 0 {
                return Some(String::from_utf16_lossy(&units));
            }
            if units.len() >= 4096 {
                return None;
            }
            units.push(ch);
            pos += 2;
        }
        None
    }

    unsafe fn parse_devnames(h_dev_names: *mut c_void) -> Option<DevNamesInfo> {
        let size = GlobalSize(h_dev_names);
        if size < std::mem::size_of::<DEVNAMES>() {
            return None;
        }
        let base = GlobalLock(h_dev_names) as *const u8;
        if base.is_null() {
            return None;
        }
        let result = (|| {
            const DEVNAMES_CHARS: usize = std::mem::size_of::<DEVNAMES>() / 2;
            let dn = std::ptr::read_unaligned(base as *const DEVNAMES);
            let driver_off = dn.wDriverOffset as usize;
            let device_off = dn.wDeviceOffset as usize;
            let port_off = dn.wOutputOffset as usize;
            if driver_off < DEVNAMES_CHARS
                || device_off < DEVNAMES_CHARS
                || port_off < DEVNAMES_CHARS
            {
                return None;
            }
            let driver = read_block_string(base, size, driver_off)?;
            let device = read_block_string(base, size, device_off)?;
            let port = read_block_string(base, size, port_off)?;
            Some(DevNamesInfo {
                driver,
                device,
                port,
            })
        })();
        GlobalUnlock(h_dev_names);
        result
    }

    fn read_u16(base: *const u8, off: usize) -> u16 {
        unsafe { u16::from_le_bytes([*base.add(off), *base.add(off + 1)]) }
    }

    fn read_i16(base: *const u8, off: usize) -> i16 {
        read_u16(base, off) as i16
    }

    fn read_u32(base: *const u8, off: usize) -> u32 {
        unsafe {
            u32::from_le_bytes([
                *base.add(off),
                *base.add(off + 1),
                *base.add(off + 2),
                *base.add(off + 3),
            ])
        }
    }

    unsafe fn parse_devmode(h_dev_mode: *mut c_void) -> Option<DevModeInfo> {
        let size = GlobalSize(h_dev_mode);
        if size < 76 {
            return None;
        }
        let base = GlobalLock(h_dev_mode) as *const u8;
        if base.is_null() {
            return None;
        }
        let result = (|| {
            let dm_size = read_u16(base, 68);
            if dm_size < 76 {
                return None;
            }
            let limit = size.min(dm_size as usize);
            let dm_fields = read_u32(base, 72);
            let opt_i16 = |off: usize| -> Option<i16> {
                if limit >= off + 2 {
                    Some(read_i16(base, off))
                } else {
                    None
                }
            };
            Some(DevModeInfo {
                dm_size,
                dm_driver_extra: read_u16(base, 70),
                dm_fields,
                orientation: opt_i16(76),
                paper_size: opt_i16(78),
                paper_length: opt_i16(80),
                paper_width: opt_i16(82),
                copies: opt_i16(86),
                color: opt_i16(92),
                duplex: opt_i16(94),
            })
        })();
        GlobalUnlock(h_dev_mode);
        result
    }

    struct PrintDlgData {
        devnames: Option<DevNamesInfo>,
        devmode: Option<DevModeInfo>,
        error: Option<String>,
    }

    fn query_print_dlg() -> PrintDlgData {
        unsafe {
            let mut pd: PRINTDLGW = std::mem::zeroed();
            pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
            pd.Flags = PD_RETURNDEFAULT;
            let ok = PrintDlgW(&mut pd);
            let mut data = PrintDlgData {
                devnames: None,
                devmode: None,
                error: None,
            };
            if ok == 0 {
                let code = CommDlgExtendedError();
                data.error = Some(if code == 0 {
                    "PrintDlgW(PD_RETURNDEFAULT) failed (no default printer?)".to_string()
                } else {
                    format!(
                        "PrintDlgW(PD_RETURNDEFAULT) failed (CommDlgExtendedError=0x{:04X})",
                        code
                    )
                });
            }
            if !pd.hDevNames.is_null() {
                data.devnames = parse_devnames(pd.hDevNames);
                GlobalFree(pd.hDevNames);
            }
            if !pd.hDevMode.is_null() {
                data.devmode = parse_devmode(pd.hDevMode);
                GlobalFree(pd.hDevMode);
            }
            data
        }
    }

    fn query_caps(
        driver: Option<&str>,
        device: &str,
        port: Option<&str>,
    ) -> (Option<DeviceCaps>, Option<String>) {
        unsafe {
            let dev_wide = wide_nul(device);
            let drv_wide = match driver {
                Some(d) if !d.trim().is_empty() => wide_nul(d),
                _ => wide_nul("WINSPOOL"),
            };
            let port_wide = port.filter(|p| !p.trim().is_empty()).map(wide_nul);
            let mut hdc = CreateDCW(
                drv_wide.as_ptr(),
                dev_wide.as_ptr(),
                port_wide.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                std::ptr::null(),
            );
            if hdc.is_null() && port_wide.is_some() {
                // Some drivers fail when given a stale port; retry without it.
                hdc = CreateDCW(
                    drv_wide.as_ptr(),
                    dev_wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                );
            }
            if hdc.is_null() {
                let winspool = wide_nul("WINSPOOL");
                hdc = CreateDCW(
                    winspool.as_ptr(),
                    dev_wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                );
            }
            if hdc.is_null() {
                let err = std::io::Error::last_os_error();
                return (
                    None,
                    Some(format!(
                        "CreateDCW failed for '{}' (Win32 error {})",
                        device,
                        err.raw_os_error().unwrap_or(0)
                    )),
                );
            }
            let get = |index: i32| GetDeviceCaps(hdc, index);
            let caps = DeviceCaps {
                horzres: get(HORZRES),
                vertres: get(VERTRES),
                physical_width: get(PHYSICALWIDTH),
                physical_height: get(PHYSICALHEIGHT),
                physical_offset_x: get(PHYSICALOFFSETX),
                physical_offset_y: get(PHYSICALOFFSETY),
                logpixels_x: get(LOGPIXELSX),
                logpixels_y: get(LOGPIXELSY),
                horzsize_mm: get(HORZSIZE),
                vertsize_mm: get(VERTSIZE),
                bits_pixel: get(BITSPIXEL),
                planes: get(PLANES),
                num_colors: get(NUMCOLORS),
                technology: get(TECHNOLOGY),
                raster_caps: get(RASTERCAPS),
            };
            DeleteDC(hdc);
            (Some(caps), None)
        }
    }

    fn format_caps(caps: &DeviceCaps) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "HORZRES={} px, VERTRES={} px (printable area)",
            caps.horzres, caps.vertres
        ));
        lines.push(format!(
            "PHYSICALOFFSETX={} px, PHYSICALOFFSETY={} px (unprintable margins)",
            caps.physical_offset_x, caps.physical_offset_y
        ));
        lines.push(format!(
            "PHYSICALWIDTH={} px, PHYSICALHEIGHT={} px",
            caps.physical_width, caps.physical_height
        ));
        lines.push(format!(
            "LOGPIXELSX={} dpi, LOGPIXELSY={} dpi",
            caps.logpixels_x, caps.logpixels_y
        ));
        lines.push(format!(
            "HORZSIZE={} mm, VERTSIZE={} mm",
            caps.horzsize_mm, caps.vertsize_mm
        ));
        lines.push(format!(
            "BITSPIXEL={}, PLANES={}, NUMCOLORS={}, TECHNOLOGY={}, RASTERCAPS=0x{:X}",
            caps.bits_pixel, caps.planes, caps.num_colors, caps.technology, caps.raster_caps
        ));
        if caps.horzres > 0 && caps.logpixels_x > 0 && caps.vertres > 0 && caps.logpixels_y > 0 {
            lines.push(format!(
                "Printable area in physical units: {:.1} x {:.1} in ({:.1} x {:.1} mm)",
                caps.horzres as f32 / caps.logpixels_x as f32,
                caps.vertres as f32 / caps.logpixels_y as f32,
                caps.horzres as f32 / caps.logpixels_x as f32 * 25.4,
                caps.vertres as f32 / caps.logpixels_y as f32 * 25.4
            ));
        }
        lines
    }

    fn query_papers(device: &str, port: &str) -> (Vec<String>, Option<String>) {
        unsafe {
            let dev = wide_nul(device);
            let port_w = wide_nul(port);
            let n_papers = DeviceCapabilitiesW(
                dev.as_ptr(),
                port_w.as_ptr(),
                DC_PAPERS,
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            let n_sizes = DeviceCapabilitiesW(
                dev.as_ptr(),
                port_w.as_ptr(),
                DC_PAPERSIZE,
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if n_papers == u32::MAX || n_sizes == u32::MAX {
                return (
                    Vec::new(),
                    Some("DeviceCapabilitiesW(DC_PAPERS/DC_PAPERSIZE) failed for the default printer".to_string()),
                );
            }
            if n_papers == 0 {
                return (
                    Vec::new(),
                    Some("printer driver reported zero paper sizes".to_string()),
                );
            }
            if n_papers as usize > MAX_PAPERS {
                return (
                    Vec::new(),
                    Some(format!(
                        "printer driver reported {} paper sizes; skipping the list (cap {})",
                        n_papers, MAX_PAPERS
                    )),
                );
            }
            let count = n_papers as usize;
            let slack = 16usize;
            let alloc = count + slack;
            let mut ids = vec![0u16; alloc];
            let mut points = vec![WinPoint { x: 0, y: 0 }; alloc];
            let r1 = DeviceCapabilitiesW(
                dev.as_ptr(),
                port_w.as_ptr(),
                DC_PAPERS,
                ids.as_mut_ptr() as *mut c_void,
                std::ptr::null(),
            );
            let r2 = DeviceCapabilitiesW(
                dev.as_ptr(),
                port_w.as_ptr(),
                DC_PAPERSIZE,
                points.as_mut_ptr() as *mut c_void,
                std::ptr::null(),
            );
            if r1 == u32::MAX || r2 == u32::MAX || r1 as usize > alloc || r2 as usize > alloc {
                return (
                    Vec::new(),
                    Some("DeviceCapabilitiesW returned an unexpected paper count".to_string()),
                );
            }
            let usable = count.min(r1 as usize).min(r2 as usize);

            // Optional human-readable names; each entry is 64 UTF-16 chars (zero padded).
            let n_names = DeviceCapabilitiesW(
                dev.as_ptr(),
                port_w.as_ptr(),
                DC_PAPERNAMES,
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            let mut names: Vec<String> = Vec::new();
            if n_names != u32::MAX && n_names > 0 && (n_names as usize) <= MAX_PAPERS {
                let name_count = n_names as usize;
                let mut raw_names = vec![0u16; name_count * PAPER_NAME_STRIDE];
                let rn = DeviceCapabilitiesW(
                    dev.as_ptr(),
                    port_w.as_ptr(),
                    DC_PAPERNAMES,
                    raw_names.as_mut_ptr() as *mut c_void,
                    std::ptr::null(),
                );
                if rn != u32::MAX && rn as usize <= name_count {
                    for i in 0..(rn as usize).min(usable) {
                        let slice = &raw_names[i * PAPER_NAME_STRIDE..(i + 1) * PAPER_NAME_STRIDE];
                        let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                        names.push(String::from_utf16_lossy(&slice[..len]));
                    }
                }
            }

            let mut out = Vec::with_capacity(usable);
            for i in 0..usable {
                let name = names.get(i).map(|s| s.as_str()).unwrap_or("");
                out.push(format_media_entry(ids[i], name, points[i].x, points[i].y));
            }
            let note = if n_papers != n_sizes {
                Some(format!(
                    "DC_PAPERS count ({}) differs from DC_PAPERSIZE count ({}); listing the common prefix",
                    n_papers, n_sizes
                ))
            } else {
                None
            };
            (out, note)
        }
    }

    pub(super) fn gather_diagnostics() -> DiagnosticsData {
        let mut data = DiagnosticsData {
            generated_utc: format_current_utc(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            build_profile: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
            .to_string(),
            exe_path: std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "(unavailable)".to_string()),
            os_description: os_description(),
            arch: std::env::consts::ARCH.to_string(),
            directml_lines: gather_directml(),
            onnx_model_bytes: crate::win32_media::onnx_model_bytes(),
            onnx_status: crate::win32_media::onnx_runtime_status(),
            ..DiagnosticsData::default()
        };

        let default_name = get_default_printer_name();
        let (printers, enum_err) = enum_printers();
        data.printers = printers;
        data.default_printer = default_name;
        data.printer_enum_note = enum_err.map(|e| format!("Printer enumeration: {}", e));

        let dlg = query_print_dlg();
        if let Some(err) = &dlg.error {
            data.printdlg_error = Some(err.clone());
        }
        if let Some(dn) = &dlg.devnames {
            if !dn.driver.is_empty() {
                data.driver = Some(dn.driver.clone());
            }
            if !dn.port.is_empty() {
                data.port = Some(dn.port.clone());
            }
            if !dn.device.is_empty() {
                data.device = Some(dn.device.clone());
                // DEVNAMES is the most authoritative default printer name.
                data.default_printer = Some(dn.device.clone());
            }
        }
        if data.device.is_none() {
            data.device = data.default_printer.clone();
        }
        if let Some(dm) = &dlg.devmode {
            data.devmode_lines = format_devmode_lines(dm);
        }
        if let Some(dev) = data.device.clone() {
            if let Some(port) = data.port.clone() {
                let (papers, papers_note) = query_papers(&dev, &port);
                data.papers = papers;
                data.papers_note = papers_note;
                let dev_w = wide_nul(&dev);
                let port_w = wide_nul(&port);
                let dc_orientation = unsafe {
                    DeviceCapabilitiesW(
                        dev_w.as_ptr(),
                        port_w.as_ptr(),
                        DC_ORIENTATION,
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    )
                };
                if dc_orientation != u32::MAX {
                    data.devmode_lines.push(format!(
                        "DC_ORIENTATION: {}",
                        format_dc_orientation(dc_orientation)
                    ));
                }
                let dc_copies = unsafe {
                    DeviceCapabilitiesW(
                        dev_w.as_ptr(),
                        port_w.as_ptr(),
                        DC_COPIES,
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    )
                };
                if dc_copies != u32::MAX {
                    data.devmode_lines
                        .push(format!("Maximum copies (DC_COPIES): {}", dc_copies));
                }
            } else {
                data.papers_note =
                    Some("port name unavailable; driver paper list skipped".to_string());
            }

            let (caps, caps_err) = query_caps(data.driver.as_deref(), &dev, data.port.as_deref());
            if let Some(c) = caps {
                data.caps_lines = format_caps(&c);
                data.caps_lines.insert(
                    0,
                    format!(
                        "Driver/device/port: {} / {} / {}",
                        data.driver.as_deref().unwrap_or("(not reported)"),
                        dev,
                        data.port.as_deref().unwrap_or("(not reported)")
                    ),
                );
            } else if let Some(err) = caps_err {
                data.caps_note = Some(err);
            }
        } else {
            data.papers_note =
                Some("no default printer; paper sizes and printable area unavailable".to_string());
            data.caps_note = Some("no default printer; printable area unavailable".to_string());
        }
        if data.devmode_lines.is_empty() {
            data.devmode_lines
                .push("(no DEVMODE returned; see default printer section)".to_string());
        }
        data
    }
}

#[cfg(not(target_os = "windows"))]
fn gather_diagnostics() -> DiagnosticsData {
    DiagnosticsData {
        generated_utc: format_current_utc(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        build_profile: if cfg!(debug_assertions) { "debug" } else { "release" }.to_string(),
        exe_path: std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "(unavailable)".to_string()),
        os_description: format!(
            "{} ({}) - printer/DirectML diagnostics are Windows-only",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        arch: std::env::consts::ARCH.to_string(),
        directml_lines: vec![
            "Status: not applicable on this platform (DirectML is Windows-only)".to_string(),
            "The Windows executable imports DirectML.dll at load time; never ship a 0-byte placeholder."
                .to_string(),
        ],
        onnx_model_bytes: crate::win32_media::onnx_model_bytes(),
        onnx_status: crate::win32_media::onnx_runtime_status(),
        papers_note: Some("printer diagnostics are Windows-only".to_string()),
        caps_note: Some("printer diagnostics are Windows-only".to_string()),
        devmode_lines: vec!["(printer diagnostics are Windows-only)".to_string()],
        ..DiagnosticsData::default()
    }
}

#[cfg(target_os = "windows")]
use platform::gather_diagnostics;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_timestamp_formatting() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_utc_timestamp(1_709_164_800),
            "2024-02-29 00:00:00 UTC"
        );
        assert_eq!(
            format_utc_timestamp(1_700_000_000),
            "2023-11-14 22:13:20 UTC"
        );
        assert_eq!(format_utc_timestamp(86_399), "1970-01-01 23:59:59 UTC");
        assert_eq!(format_utc_timestamp(86_400), "1970-01-02 00:00:00 UTC");
    }

    #[test]
    fn print_capability_formatters() {
        assert!(format_dc_orientation(0).contains("portrait only"));
        assert!(format_dc_orientation(90).contains("90"));
        assert!(format_dc_orientation(270).contains("270"));
        assert!(format_dc_orientation(270).contains("landscape"));
        assert_eq!(format_dm_orientation(1), "Portrait");
        assert_eq!(format_dm_orientation(2), "Landscape");
        assert_eq!(format_dm_color(1), "Monochrome");
        assert_eq!(format_dm_color(2), "Color");
        assert_eq!(format_dm_duplex(1), "Simplex");
        assert_eq!(format_dm_duplex(2), "Horizontal duplex");
        assert!(format_dm_paper(9).contains("A4"));
        assert!(format_dm_paper(14).contains("Folio"));
        assert!(format_dm_paper(256).contains("User-defined"));
        assert!(format_dm_paper(1234).contains("1234"));
        let fields = format_dm_fields(0x1 | 0x2 | 0x100 | 0x800 | 0x1000);
        assert!(fields.contains("DM_ORIENTATION"));
        assert!(fields.contains("DM_PAPERSIZE"));
        assert!(fields.contains("DM_COPIES"));
        assert!(fields.contains("DM_DUPLEX"));
        assert_eq!(format_dm_fields(0), "none");
        let media = format_media_entry(9, "A4 210 x 297 mm", 2100, 2970);
        assert!(media.contains("id=9"));
        assert!(media.contains("A4 210 x 297 mm"));
        assert!(media.contains("210.0 x 297.0 mm"));
        assert!(media.contains("2100 x 2970"));
    }

    #[test]
    fn devmode_lines_include_flags_and_values() {
        let dm = DevModeInfo {
            dm_size: 220,
            dm_driver_extra: 7972,
            dm_fields: 0x1 | 0x2 | 0x4 | 0x8 | 0x100 | 0x800 | 0x1000,
            orientation: Some(1),
            paper_size: Some(9),
            paper_length: Some(2970),
            paper_width: Some(2100),
            copies: Some(2),
            color: Some(2),
            duplex: Some(1),
        };
        let lines = format_devmode_lines(&dm).join("\n");
        assert!(lines.contains("dmSize=220"));
        assert!(lines.contains("dmFields=0x0000190F"));
        assert!(lines.contains("Orientation: Portrait (dmOrientation=1)"));
        assert!(lines.contains("DMPAPER 9 (A4)"));
        assert!(lines.contains("Custom paper dimensions: 297.0 x 210.0 mm"));
        assert!(lines.contains("Default copies: 2"));
        assert!(lines.contains("Color: Color (dmColor=2)"));
        assert!(lines.contains("Duplex: Simplex (dmDuplex=1)"));
    }

    #[test]
    fn report_contains_all_sections_and_marks_default_printer() {
        let data = DiagnosticsData {
            generated_utc: "2026-01-02 03:04:05 UTC".to_string(),
            app_version: "9.9.9".to_string(),
            build_profile: "release".to_string(),
            exe_path: "C:\\Program Files\\Oxide\\oxide-studio-publisher.exe".to_string(),
            os_description: "Windows 11 (10.0.26100)".to_string(),
            arch: "x86_64".to_string(),
            directml_lines: vec![
                "Status: available".to_string(),
                "System32: C:\\Windows\\System32\\DirectML.dll - present".to_string(),
            ],
            onnx_model_bytes: 4_574_861,
            onnx_status: "ready — test".to_string(),
            default_printer: Some("Office Printer".to_string()),
            printer_enum_note: None,
            printers: vec!["Office Printer".to_string(), "PDF Printer".to_string()],
            driver: Some("winspool".to_string()),
            port: Some("USB001".to_string()),
            device: Some("Office Printer".to_string()),
            printdlg_error: None,
            devmode_lines: vec!["dmSize=220".to_string()],
            papers: vec!["id=9    \"A4\"  210.0 x 297.0 mm".to_string()],
            papers_note: None,
            caps_lines: vec!["HORZRES=5952 px, VERTRES=7752 px".to_string()],
            caps_note: None,
        };
        let report = format_report(&data);
        for section in [
            "Oxide Studio Publisher - Print & Runtime Diagnostics",
            "Generated: 2026-01-02 03:04:05 UTC",
            "[Application]",
            "Version: 9.9.9",
            "[Operating System]",
            "Windows 11 (10.0.26100)",
            "[DirectML]",
            "Status: available",
            "[ONNX Runtime]",
            "u2netp.onnx (4574861 bytes)",
            "ready — test",
            "[Default Printer]",
            "Name: Office Printer",
            "Driver: winspool",
            "Port: USB001",
            "[Printers (2)]",
            "* Office Printer",
            "  PDF Printer",
            "[DEVMODE - default printer]",
            "dmSize=220",
            "[Paper sizes / media - default printer]",
            "id=9",
            "[Printable area - default printer]",
            "HORZRES=5952",
            "[Notes]",
            "DirectML.dll is a load-time import",
        ] {
            assert!(
                report.contains(section),
                "missing report fragment: {section}\n{report}"
            );
        }
    }

    #[test]
    fn report_handles_no_printer_and_empty_data() {
        let report = format_report(&DiagnosticsData::default());
        assert!(report.contains("(no default printer configured)"));
        assert!(report.contains("(none reported)"));
        assert!(report.contains("[DirectML]"));
        assert!(report.contains("[ONNX Runtime]"));
        assert!(report.contains("(unavailable)"));
    }

    #[test]
    fn live_report_is_non_empty_and_has_sections() {
        let report = collect_print_diagnostics();
        assert!(!report.trim().is_empty());
        assert!(report.contains("Oxide Studio Publisher - Print & Runtime Diagnostics"));
        assert!(report.contains(env!("CARGO_PKG_VERSION")));
        assert!(report.contains("[DirectML]"));
        assert!(report.contains("[ONNX Runtime]"));
        assert!(report.contains("[Default Printer]"));
        assert!(report.contains("[Printers ("));
        assert!(report.contains("[DEVMODE - default printer]"));
        assert!(report.contains("[Paper sizes / media - default printer]"));
        assert!(report.contains("[Printable area - default printer]"));
        assert!(report.contains("[Notes]"));
        assert!(report.contains("DirectML.dll"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_report_reports_directml_and_printers() {
        let report = collect_print_diagnostics();
        assert!(report.contains("System32:"));
        assert!(report.contains("Loaded in current process:"));
        assert!(report.contains("Beside executable:"));
        assert!(report.contains("Windows"));
        assert!(report.contains("x86_64") || report.contains("aarch64"));
        // A machine may legitimately have no default printer; the report must still be complete.
        assert!(report.contains("Name:") || report.contains("no default printer"));
    }
}
