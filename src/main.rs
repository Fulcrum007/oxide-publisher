//! OXIDE STUDIO PUBLISHER PRO // Desktop Publishing (DTP) & Prepress Production Suite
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
//! 4. Multi-Layer Prepress Architecture:
//!    - Built-in Layout, Master, Annotations, and Guides layers with Visibility, Lock, and Printable toggles
//! 5. Rich Graphic Styles & Fills:
//!    - Solid color, Two-color Linear Gradient, Drop Shadow effects
//!    - Solid, Dashed, Dotted strokes with custom line widths and colors
//! 6. DTP Alignment & Distribution Engine:
//!    - Align Left, Center H, Right, Top, Center V, Bottom; distribute selected objects
//!    - Picture and arrow flips; rotate 90 deg Clockwise / Counter-Clockwise
//! 7. Prepress Preflight & Imposition:
//!    - On-demand auditing for overset text, missing/low-DPI images, bleed boundary gaps, hairline strokes
//!    - N-Up Step & Repeat and sheet imposition with optional cut marks
//!    - PDF 1.7 export with crop/bleed marks and correct Media/Trim/Bleed boxes.
//!      Windows uses the GDI+ rasterizer (300/600 DPI JPEG pages); non-Windows uses a
//!      base-14 vector fallback with documented fidelity limits.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

// ============================================================================

mod units;
mod theme;
mod model;
mod pdf_export;
mod app;
mod win32_media;
mod ui_update;
mod ui_canvas;

pub use units::*;
pub use theme::*;
pub use model::*;
pub use pdf_export::*;
pub use app::*;
pub use win32_media::*;
use crate::ui_canvas::install_crash_telemetry_hook;

fn main() -> Result<(), eframe::Error> {
    install_crash_telemetry_hook();
    #[cfg(target_os = "windows")]
    ensure_gdiplus_started();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1380.0_f32, 880.0_f32])
            .with_min_inner_size([1040.0_f32, 660.0_f32])
            .with_title("Oxide Studio Publisher | Professional Desktop Publishing"),
        vsync: true,
        multisampling: 0, // 0 MSAA overhead: eliminates GPU fillrate choke on integrated graphics
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        ..Default::default()
    };

    eframe::run_native(
        "Oxide Studio Publisher",
        options,
        Box::new(|cc| Box::new(OxidePublisherApp::new(cc))),
    )
}
