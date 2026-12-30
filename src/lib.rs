//! Oxide Studio Publisher library.
//!
//! The application logic lives in this library crate so integration tests and
//! headless diagnostics can exercise it without launching a window. The binary
//! entry point (`src/main.rs`) is intentionally thin.

pub mod app;
pub mod asset_manager;
pub mod builtin_templates;
pub mod charts;
pub mod connectors;
pub mod curved_text;
pub mod docx_import;
pub mod find_replace;
pub mod icons;
pub mod image_edit;
pub mod import_formats;
pub mod imposition;
pub mod jobs;
pub mod library;
pub mod lut;
pub mod model;
pub mod multi_edit;
pub mod pdf_export;
pub mod print_diag;
pub mod project_file;
pub mod publication;
pub mod rich_text;
pub mod sample_page;
pub mod shape_clip;
pub mod spellcheck;
pub mod style_gallery;
pub mod symbols;
pub mod table_csv;
pub mod table_ops;
pub mod text_case;
pub mod text_layout;
pub mod text_story;
pub mod theme;
pub mod ui_canvas;
pub mod ui_kit;
pub mod ui_update;
pub mod ui_workflow;
pub mod units;
pub mod updater;
pub mod vector_path;
pub mod vector_warp;
pub mod win32_media;

pub use app::*;
pub use jobs::*;
pub use model::*;
pub use multi_edit::*;
pub use pdf_export::*;
pub use print_diag::*;
pub use sample_page::*;
pub use theme::*;
pub use ui_canvas::install_crash_telemetry_hook;
pub use units::*;
pub use win32_media::*;
