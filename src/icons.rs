//! Semantic icon names backed by the bundled Phosphor icon font.
//!
//! UI code should use these names instead of emoji or ad-hoc Unicode glyphs so the whole
//! application shares one stroke weight, baseline and visual language. The mapping is kept
//! in one place so the icon family can be swapped without touching every panel.

pub use egui_phosphor::regular as phosphor;

// --- Tools --------------------------------------------------------------------------------
pub const SELECT: &str = phosphor::CURSOR;
pub const HAND: &str = phosphor::HAND;
pub const EYEDROPPER: &str = phosphor::EYEDROPPER;
pub const TEXT: &str = phosphor::TEXT_T;
pub const IMAGE: &str = phosphor::IMAGE;
pub const TABLE: &str = phosphor::TABLE;
pub const RECTANGLE: &str = phosphor::RECTANGLE;
pub const ROUNDED_RECT: &str = phosphor::SQUARE;
pub const ELLIPSE: &str = phosphor::CIRCLE;
pub const TRIANGLE: &str = phosphor::TRIANGLE;
pub const DIAMOND: &str = phosphor::DIAMOND;
pub const STAR: &str = phosphor::STAR;
pub const HEXAGON: &str = phosphor::HEXAGON;
pub const OCTAGON: &str = phosphor::POLYGON;
pub const CALLOUT: &str = phosphor::CHAT_TEARDROP;
pub const HEART: &str = phosphor::HEART;
pub const CLOUD: &str = phosphor::CLOUD;
pub const LINE: &str = phosphor::LINE_SEGMENT;
pub const ARROW: &str = phosphor::ARROW_RIGHT;
pub const DIMENSION: &str = phosphor::ARROWS_LEFT_RIGHT;

// --- Selection, alignment and arrangement ------------------------------------------------
pub const GROUP: &str = phosphor::SELECTION_PLUS;
pub const UNGROUP: &str = phosphor::SELECTION;
pub const ALIGN_LEFT: &str = phosphor::ALIGN_LEFT;
pub const ALIGN_HCENTER: &str = phosphor::ALIGN_CENTER_HORIZONTAL;
pub const ALIGN_RIGHT: &str = phosphor::ALIGN_RIGHT;
pub const ALIGN_TOP: &str = phosphor::ALIGN_TOP;
pub const ALIGN_VCENTER: &str = phosphor::ALIGN_CENTER_VERTICAL;
pub const ALIGN_BOTTOM: &str = phosphor::ALIGN_BOTTOM;
pub const ROTATE_CCW: &str = phosphor::ARROW_COUNTER_CLOCKWISE;
pub const ROTATE_CW: &str = phosphor::ARROW_CLOCKWISE;
pub const ROTATE_180: &str = phosphor::ARROWS_CLOCKWISE;
pub const MARGINS: &str = phosphor::FRAME_CORNERS;
pub const OBJECTS: &str = phosphor::BOUNDING_BOX;
pub const LOCK: &str = phosphor::LOCK;
pub const UNLOCK: &str = phosphor::LOCK_OPEN;
pub const LINK: &str = phosphor::LINK;
pub const LINK_BREAK: &str = phosphor::LINK_BREAK;
pub const FLIP_H: &str = phosphor::ARROWS_LEFT_RIGHT;
pub const FLIP_V: &str = phosphor::ARROWS_DOWN_UP;
pub const FRONT: &str = phosphor::ARROW_UP;
pub const BACK: &str = phosphor::ARROW_DOWN;
pub const ARRANGE: &str = phosphor::LAYOUT;

// --- Commands and panels ------------------------------------------------------------------
pub const MORE: &str = phosphor::DOTS_THREE;
pub const CHEVRON_DOWN: &str = phosphor::CARET_DOWN;
pub const CHEVRON_RIGHT: &str = phosphor::CARET_RIGHT;
pub const ARROW_LEFT: &str = phosphor::ARROW_LEFT;
pub const ARROW_RIGHT: &str = phosphor::ARROW_RIGHT;
pub const PAUSE: &str = phosphor::PAUSE;
pub const CLOSE: &str = phosphor::X;
pub const PLUS: &str = phosphor::PLUS;
pub const MINUS: &str = phosphor::MINUS;
pub const CHECK: &str = phosphor::CHECK;
pub const WARNING: &str = phosphor::WARNING;
pub const INFO: &str = phosphor::INFO;
pub const SUCCESS: &str = phosphor::CHECK_CIRCLE;
pub const ERROR: &str = phosphor::X_CIRCLE;
pub const TRASH: &str = phosphor::TRASH;
pub const COPY: &str = phosphor::COPY;
pub const CROP: &str = phosphor::CROP;
pub const TRIM: &str = phosphor::SCISSORS;
pub const MAGIC: &str = phosphor::MAGIC_WAND;
pub const EXPORT: &str = phosphor::EXPORT;
pub const OPEN: &str = phosphor::FOLDER_OPEN;
pub const SAVE: &str = phosphor::FLOPPY_DISK;
pub const NEW: &str = phosphor::FILE_PLUS;
pub const PDF: &str = phosphor::FILE_PDF;
pub const DIAGNOSTICS: &str = phosphor::SHIELD_CHECK;
pub const SETTINGS: &str = phosphor::GEAR;
pub const SEARCH: &str = phosphor::MAGNIFYING_GLASS;
pub const PLAY: &str = phosphor::PLAY;
pub const STOP: &str = phosphor::STOP;
pub const PASTE: &str = phosphor::CLIPBOARD;
pub const RESET_ROTATION: &str = phosphor::CLOCK_COUNTER_CLOCKWISE;
pub const NATURAL_SIZE: &str = phosphor::ARROWS_OUT_SIMPLE;
pub const TRANSPARENT: &str = phosphor::SQUARE;
pub const HOURGLASS: &str = phosphor::HOURGLASS;

// --- Sidebar, menus and navigation --------------------------------------------------------
pub const PROPS: &str = phosphor::SLIDERS_HORIZONTAL;
pub const PAGES: &str = phosphor::FILES;
pub const LAYERS: &str = phosphor::STACK;
pub const PRINT: &str = phosphor::PRINTER;
pub const INSPECTOR: &str = phosphor::SIDEBAR_SIMPLE;
pub const LIGHT: &str = phosphor::SUN;
pub const DARK: &str = phosphor::MOON;
pub const PAGE: &str = phosphor::FILE;
pub const PAGE_SETUP: &str = phosphor::FILE;
pub const ADD_PAGE: &str = phosphor::FILE_PLUS;
pub const FIT_PAGE: &str = phosphor::ARROWS_OUT;
pub const SPREAD: &str = phosphor::BOOK_OPEN;
pub const RENAME: &str = phosphor::PENCIL_SIMPLE;
pub const CLOCK: &str = phosphor::CLOCK;
pub const CALENDAR: &str = phosphor::CALENDAR;
pub const CSV: &str = phosphor::FILE_CSV;
pub const IMAGE_FILE: &str = phosphor::FILE_IMAGE;
pub const FOLDER: &str = phosphor::FOLDER;

// --- Styling and text ---------------------------------------------------------------------
pub const PALETTE: &str = phosphor::PALETTE;
pub const FILL: &str = phosphor::PAINT_BUCKET;
pub const BORDER: &str = phosphor::BOUNDING_BOX;
pub const COLOR: &str = phosphor::DROP;
pub const SWATCHES: &str = phosphor::SWATCHES;
pub const FADERS: &str = phosphor::FADERS;
pub const TEXT_BOLD: &str = phosphor::TEXT_B;
pub const TEXT_ITALIC: &str = phosphor::TEXT_ITALIC;
pub const TEXT_UNDERLINE: &str = phosphor::TEXT_UNDERLINE;
pub const TEXT_STRIKETHROUGH: &str = phosphor::TEXT_STRIKETHROUGH;
pub const TEXT_LEFT: &str = phosphor::TEXT_ALIGN_LEFT;
pub const TEXT_CENTER: &str = phosphor::TEXT_ALIGN_CENTER;
pub const TEXT_RIGHT: &str = phosphor::TEXT_ALIGN_RIGHT;
pub const TEXT_JUSTIFY: &str = phosphor::TEXT_ALIGN_JUSTIFY;
pub const COLUMNS: &str = phosphor::TEXT_COLUMNS;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_icons_are_single_non_empty_glyphs() {
        let names = [
            SELECT,
            HAND,
            EYEDROPPER,
            TEXT,
            IMAGE,
            TABLE,
            RECTANGLE,
            ROUNDED_RECT,
            ELLIPSE,
            TRIANGLE,
            DIAMOND,
            STAR,
            HEXAGON,
            OCTAGON,
            CALLOUT,
            HEART,
            CLOUD,
            LINE,
            ARROW,
            DIMENSION,
            GROUP,
            UNGROUP,
            ALIGN_LEFT,
            ALIGN_HCENTER,
            ALIGN_RIGHT,
            ALIGN_TOP,
            ALIGN_VCENTER,
            ALIGN_BOTTOM,
            ROTATE_CCW,
            ROTATE_CW,
            ROTATE_180,
            MARGINS,
            OBJECTS,
            LOCK,
            UNLOCK,
            LINK,
            LINK_BREAK,
            FLIP_H,
            FLIP_V,
            FRONT,
            BACK,
            ARRANGE,
            MORE,
            CHEVRON_DOWN,
            CHEVRON_RIGHT,
            ARROW_LEFT,
            ARROW_RIGHT,
            CLOSE,
            PLUS,
            MINUS,
            CHECK,
            WARNING,
            INFO,
            SUCCESS,
            ERROR,
            TRASH,
            COPY,
            CROP,
            TRIM,
            MAGIC,
            EXPORT,
            OPEN,
            SAVE,
            NEW,
            PDF,
            DIAGNOSTICS,
            SETTINGS,
            SEARCH,
            PLAY,
            PAUSE,
            STOP,
            PASTE,
            RESET_ROTATION,
            NATURAL_SIZE,
            TRANSPARENT,
            HOURGLASS,
            PROPS,
            PAGES,
            LAYERS,
            PRINT,
            INSPECTOR,
            LIGHT,
            DARK,
            PAGE,
            PAGE_SETUP,
            ADD_PAGE,
            FIT_PAGE,
            SPREAD,
            RENAME,
            CLOCK,
            CALENDAR,
            CSV,
            IMAGE_FILE,
            FOLDER,
            PALETTE,
            FILL,
            BORDER,
            COLOR,
            SWATCHES,
            FADERS,
            TEXT_BOLD,
            TEXT_ITALIC,
            TEXT_UNDERLINE,
            TEXT_STRIKETHROUGH,
            TEXT_LEFT,
            TEXT_CENTER,
            TEXT_RIGHT,
            TEXT_JUSTIFY,
            COLUMNS,
        ];
        for icon in names {
            assert_eq!(
                icon.chars().count(),
                1,
                "icon must be one private-use glyph, got {icon:?}"
            );
            assert!(
                (0xE000..=0xF8FF).contains(&(icon.chars().next().unwrap() as u32)),
                "icon must be in the private-use area: {icon:?}"
            );
        }
    }
}
