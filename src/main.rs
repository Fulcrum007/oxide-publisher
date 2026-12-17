//! OXIDE STUDIO PUBLISHER PRO // Desktop Publishing for Offices, Schools & Small Businesses
//!
//! Inspired by Microsoft Publisher & LibreOffice Draw:
//! 1. Complete Drawing Tools & Vector Shapes:
//!    - Basic Shapes: Rectangle, Rounded Rect, Ellipse, Circle, Triangle, Right Triangle, Diamond, Star (5-Pt), Cross, Cylinder, Hexagon
//!    - Lines & Connectors: Straight Line, Directional Arrow, Double Arrow, Dimension Line (Live measurement), Orthogonal Connector
//!    - Content Frames: Multi-column Text Frame (with Inset padding & vertical alignment), Table Grid Frame, Picture Frame
//! 2. Professional Page Layout & Drafting Grid:
//!    - Dual drafting rulers with dynamic cursor tracking ticks
//!    - Interactive Ruler Drag-Out Guidelines (Click & drag from top or left ruler onto page)
//!    - Publisher Column Guides with Gutters and signature Pink Center Guides
//!    - Typographic Baseline Alignment Grid
//! 3. Master Pages & Multi-Page Documents:
//!    - Master Page design mode (headers, footers, watermarks, persistent background elements)
//!    - Multi-tab document workspace and live miniature page thumbnail sorter deck
//! 4. Multi-Layer Layout Architecture:
//!    - Built-in Layout, Master, Annotations, and Guides layers with Visibility, Lock, and Printable toggles
//! 5. Rich Graphic Styles & Fills:
//!    - Solid color, Two-color Linear Gradient, Drop Shadow effects
//!    - Solid, Dashed, Dotted strokes with custom line widths and colors
//! 6. DTP Alignment & Distribution Engine:
//!    - Align Left, Center H, Right, Top, Center V, Bottom; distribute selected objects
//!    - Picture and arrow flips; rotate 90 deg Clockwise / Counter-Clockwise
//! 7. Print Preflight & Imposition:
//!    - On-demand auditing for overset text, missing/low-DPI images, bleed boundary gaps, hairline strokes
//!    - N-Up Step & Repeat and sheet imposition with optional cut marks
//!    - PDF 1.7 export with crop/bleed marks and correct Media/Trim/Bleed boxes.
//!      Windows uses the GDI+ rasterizer (300/600 DPI JPEG pages); non-Windows uses a
//!      base-14 vector fallback with documented fidelity limits.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use oxide_studio_publisher::*;

// ============================================================================

fn main() -> Result<(), eframe::Error> {
    install_crash_telemetry_hook();
    #[cfg(target_os = "windows")]
    ensure_gdiplus_started();
    #[cfg(target_os = "windows")]
    set_above_normal_priority();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1380.0_f32, 880.0_f32])
        .with_min_inner_size([1040.0_f32, 660.0_f32])
        .with_title("Oxide Studio Publisher | Professional Desktop Publishing");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/oxide-icon.png"))
    {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        multisampling: 0, // 0 MSAA overhead: eliminates GPU fillrate choke on integrated graphics
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        ..Default::default()
    };

    eframe::run_native(
        "Oxide Studio Publisher",
        options,
        Box::new(|cc| {
            let mut app = OxidePublisherApp::new(cc);
            app.open_initial_project_from_args();
            Box::new(app)
        }),
    )
}

#[cfg(target_os = "windows")]
fn set_above_normal_priority() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetPriorityClass(handle: *mut std::ffi::c_void, priority_class: u32) -> i32;
    }
    const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
}
