//! Oxide Studio Publisher library.
//!
//! The application logic lives in this library crate so integration tests and
//! headless diagnostics can exercise it without launching a window. The binary
//! entry point (`src/main.rs`) is intentionally thin.

pub mod units;
pub mod theme;
pub mod model;
pub mod multi_edit;
pub mod text_layout;
pub mod imposition;
pub mod pdf_export;
pub mod jobs;
pub mod print_diag;
pub mod app;
pub mod win32_media;
pub mod ui_update;
pub mod ui_workflow;
pub mod ui_canvas;

pub use units::*;
pub use theme::*;
pub use model::*;
pub use multi_edit::*;
pub use pdf_export::*;
pub use jobs::*;
pub use print_diag::*;
pub use app::*;
pub use win32_media::*;
pub use ui_canvas::install_crash_telemetry_hook;
