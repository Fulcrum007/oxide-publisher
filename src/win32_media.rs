use crate::*;
use image::ImageDecoder as _;

// IMAGE DECODING & OS INTEGRATION HELPERS
// ============================================================================

#[cfg(target_os = "windows")]
#[link(name = "user32")]
extern "system" {
    pub(crate) fn OpenClipboard(hWndNewOwner: *mut std::ffi::c_void) -> i32;
    pub(crate) fn CloseClipboard() -> i32;
    pub(crate) fn EmptyClipboard() -> i32;
    pub(crate) fn SetClipboardData(
        uFormat: u32,
        hMem: *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    pub(crate) fn GetClipboardData(uFormat: u32) -> *mut std::ffi::c_void;
    pub(crate) fn IsClipboardFormatAvailable(format: u32) -> i32;
    pub(crate) fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    pub(crate) fn GetClipboardSequenceNumber() -> u32;
    pub(crate) fn GetAsyncKeyState(vKey: i32) -> i16;
    pub(crate) fn GetActiveWindow() -> *mut std::ffi::c_void;
    pub(crate) fn GetForegroundWindow() -> *mut std::ffi::c_void;
    pub(crate) fn GetFocus() -> *mut std::ffi::c_void;
    pub(crate) fn GetDlgItem(hDlg: *mut std::ffi::c_void, nIDDlgItem: i32)
        -> *mut std::ffi::c_void;
    pub(crate) fn SetDlgItemInt(
        hDlg: *mut std::ffi::c_void,
        nIDDlgItem: i32,
        uValue: u32,
        bSigned: i32,
    ) -> i32;
    pub(crate) fn MessageBoxW(
        hWnd: *mut std::ffi::c_void,
        lpText: *const u16,
        lpCaption: *const u16,
        uType: u32,
    ) -> i32;
}

// Clipboard format ids and resource limits shared by the image/clipboard helpers.
const CF_TEXT: u32 = 1;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

const GMEM_MOVEABLE: u32 = 0x0002;
const IDYES: i32 = 6;

/// Hard limits for decoded images. They protect the manual BMP/DIB/SVG/WIC/GDI+ paths from
/// unbounded allocations triggered by untrusted files or clipboard contents.
pub(crate) const MAX_IMAGE_EDGE: usize = 16_384;
pub(crate) const MAX_IMAGE_PIXELS: usize = 100_000_000;
pub(crate) const MAX_IMAGE_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_CLIPBOARD_DIB_BYTES: usize = 256 * 1024 * 1024;
const MAX_CLIPBOARD_TEXT_BYTES: usize = 64 * 1024 * 1024;
const MAX_SOURCE_METADATA_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SVG_EDGE: u32 = 4096;
const MAX_SVG_PIXELS: u64 = 20_000_000;

/// Returns true when the given pixel dimensions are non-zero and within the application limits.
pub(crate) fn image_dims_within_limits(w: usize, h: usize) -> bool {
    w > 0
        && h > 0
        && w <= MAX_IMAGE_EDGE
        && h <= MAX_IMAGE_EDGE
        && w.checked_mul(h).is_some_and(|p| p <= MAX_IMAGE_PIXELS)
}

#[cfg(target_os = "windows")]
fn to_wide_nul(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Returns the HWND of the active/foreground window so common dialogs can be owned by the app
/// window. Returns 0 when no window is active.
pub fn active_window_hwnd() -> usize {
    #[cfg(target_os = "windows")]
    unsafe {
        let mut hwnd = GetActiveWindow();
        if hwnd.is_null() {
            hwnd = GetForegroundWindow();
        }
        hwnd as usize
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

/// Opens a file or folder with its default shell handler without passing through `cmd.exe`.
/// Returns true when the shell reports that the application was launched.
pub fn open_path_in_default_app(path: &str) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        let op = to_wide_nul("open");
        let file = to_wide_nul(path);
        let hwnd = active_window_hwnd() as *mut std::ffi::c_void;
        // ShellExecuteW returns a value > 32 on success.
        let ret = ShellExecuteW(
            hwnd,
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
        (ret as isize) > 32
    }
    #[cfg(not(target_os = "windows"))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener).arg(path).spawn().is_ok()
    }
}

/// Reads Unicode (or ANSI fallback) text from the Windows clipboard. Returns None when the
/// clipboard is unavailable, holds no text, or the text is empty. Used by Edit > Paste so text
/// paste also works when egui-winit does not emit a Paste event.
pub fn read_windows_clipboard_text() -> Option<String> {
    #[cfg(target_os = "windows")]
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| -> Option<String> {
            if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
                let h = GetClipboardData(CF_UNICODETEXT);
                if h.is_null() {
                    return None;
                }
                let sz = GlobalSize(h);
                if !(2..=MAX_CLIPBOARD_TEXT_BYTES).contains(&sz) {
                    return None;
                }
                let ptr = GlobalLock(h) as *const u16;
                if ptr.is_null() {
                    return None;
                }
                let units = sz / 2;
                let mut len = 0usize;
                while len < units {
                    let c = std::ptr::read_unaligned(ptr.add(len));
                    if c == 0 {
                        break;
                    }
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                GlobalUnlock(h);
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            } else if IsClipboardFormatAvailable(CF_TEXT) != 0 {
                let h = GetClipboardData(CF_TEXT);
                if h.is_null() {
                    return None;
                }
                let sz = GlobalSize(h);
                if !(1..=MAX_CLIPBOARD_TEXT_BYTES).contains(&sz) {
                    return None;
                }
                let ptr = GlobalLock(h) as *const u8;
                if ptr.is_null() {
                    return None;
                }
                let mut len = 0usize;
                while len < sz {
                    if std::ptr::read_unaligned(ptr.add(len)) == 0 {
                        break;
                    }
                    len += 1;
                }
                let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
                GlobalUnlock(h);
                if bytes.is_empty() {
                    return None;
                }
                // Convert using the system ANSI code page (CP_ACP == 0).
                let needed = MultiByteToWideChar(
                    0,
                    0,
                    bytes.as_ptr(),
                    bytes.len() as i32,
                    std::ptr::null_mut(),
                    0,
                );
                if needed <= 0 {
                    return Some(String::from_utf8_lossy(&bytes).to_string());
                }
                let mut wide = vec![0u16; needed as usize];
                let written = MultiByteToWideChar(
                    0,
                    0,
                    bytes.as_ptr(),
                    bytes.len() as i32,
                    wide.as_mut_ptr(),
                    wide.len() as i32,
                );
                if written <= 0 {
                    return Some(String::from_utf8_lossy(&bytes).to_string());
                }
                wide.truncate(written as usize);
                let text = String::from_utf16_lossy(&wide);
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            } else {
                None
            }
        })();
        CloseClipboard();
        result
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
pub fn get_windows_clipboard_seq() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(target_os = "windows")]
pub fn is_windows_ctrl_v_down() -> bool {
    unsafe {
        let ctrl = (GetAsyncKeyState(0x11 /* VK_CONTROL */) as u16 & 0x8000) != 0;
        let v = (GetAsyncKeyState(0x56 /* 'V' */) as u16 & 0x8000) != 0;
        ctrl && v
    }
}

#[cfg(target_os = "windows")]
pub fn windows_clipboard_has_text() -> bool {
    unsafe {
        IsClipboardFormatAvailable(13 /* CF_UNICODETEXT */) != 0
            || IsClipboardFormatAvailable(1 /* CF_TEXT */) != 0
    }
}

#[cfg(target_os = "windows")]
#[link(name = "shell32")]
extern "system" {
    pub(crate) fn DragQueryFileW(
        hDrop: *mut std::ffi::c_void,
        iFile: u32,
        lpszFile: *mut u16,
        cch: u32,
    ) -> u32;
    pub(crate) fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case)]
pub struct DOCINFOW {
    pub cbSize: i32,
    pub lpszDocName: *const u16,
    pub lpszOutput: *const u16,
    pub lpszDatatype: *const u16,
    pub fwType: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case)]
pub struct PRINTDLGW {
    pub lStructSize: u32,
    pub hwndOwner: *mut std::ffi::c_void,
    pub hDevMode: *mut std::ffi::c_void,
    pub hDevNames: *mut std::ffi::c_void,
    pub hDC: *mut std::ffi::c_void,
    pub Flags: u32,
    pub nFromPage: u16,
    pub nToPage: u16,
    pub nMinPage: u16,
    pub nMaxPage: u16,
    pub nCopies: u16,
    pub hInstance: *mut std::ffi::c_void,
    pub lCustData: usize,
    pub lpfnPrintHook: usize,
    pub lpfnSetupHook: usize,
    pub lpPrintTemplateName: *const u16,
    pub lpSetupTemplateName: *const u16,
    pub hPrintTemplate: *mut std::ffi::c_void,
    pub hSetupTemplate: *mut std::ffi::c_void,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case, non_camel_case_types)]
pub struct PRINTPAGERANGE {
    pub nFromPage: u32,
    pub nToPage: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case, non_camel_case_types)]
pub struct PRINTDLGEXW {
    pub lStructSize: u32,
    pub hwndOwner: *mut std::ffi::c_void,
    pub hDevMode: *mut std::ffi::c_void,
    pub hDevNames: *mut std::ffi::c_void,
    pub hDC: *mut std::ffi::c_void,
    pub Flags: u32,
    pub Flags2: u32,
    pub ExclusionFlags: u32,
    pub nPageRanges: u32,
    pub nMaxPageRanges: u32,
    pub lpPageRanges: *mut PRINTPAGERANGE,
    pub nMinPage: u32,
    pub nMaxPage: u32,
    pub nCopies: u32,
    pub hInstance: *mut std::ffi::c_void,
    pub lpPrintTemplateName: *const u16,
    pub lpCallback: *mut std::ffi::c_void,
    pub nPropertyPages: u32,
    pub lphPropertyPages: *mut *mut std::ffi::c_void,
    pub nStartPage: u32,
    pub dwResultAction: u32,
}

/// Minimal `IPrintDialogCallback` + `IObjectWithSite` implementation used by the Print
/// property sheet. The stack-scoped callback keeps the app's copies when a driver preset or
/// printer switch writes a different value into the native Copies field.
#[cfg(target_os = "windows")]
#[repr(C)]
pub(crate) struct PrintDialogCallback {
    object_vtbl: *const ObjectWithSiteVtbl,
    callback_vtbl: *const PrintDialogCallbackVtbl,
    copies: u32,
    suppress_copy_reset: std::sync::atomic::AtomicBool,
    user_edited_copies: std::sync::atomic::AtomicBool,
    site: std::cell::Cell<*mut std::ffi::c_void>,
}

#[cfg(target_os = "windows")]
impl PrintDialogCallback {
    pub(crate) fn new(copies: u32) -> Self {
        Self {
            object_vtbl: &OBJECT_WITH_SITE_VTBL,
            callback_vtbl: &PRINT_DIALOG_CALLBACK_VTBL,
            copies,
            suppress_copy_reset: std::sync::atomic::AtomicBool::new(false),
            user_edited_copies: std::sync::atomic::AtomicBool::new(false),
            site: std::cell::Cell::new(std::ptr::null_mut()),
        }
    }

    pub(crate) fn as_unknown(&mut self) -> *mut std::ffi::c_void {
        self as *mut Self as *mut std::ffi::c_void
    }

    pub(crate) fn copies_were_user_edited(&self) -> bool {
        self.user_edited_copies
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[cfg(target_os = "windows")]
const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

#[cfg(target_os = "windows")]
const IID_IPRINTDIALOGCALLBACK: Guid = Guid {
    data1: 0x5852_A2C3,
    data2: 0x6530,
    data3: 0x11D1,
    data4: [0xB6, 0xA3, 0x00, 0x00, 0xF8, 0x75, 0x7B, 0xF9],
};

#[cfg(target_os = "windows")]
const IID_IOBJECTWITHSITE: Guid = Guid {
    data1: 0xFC48_01A3,
    data2: 0x2BA9,
    data3: 0x11CF,
    data4: [0xA2, 0x29, 0x00, 0xAA, 0x00, 0x3D, 0x73, 0x52],
};

#[cfg(target_os = "windows")]
const S_OK: i32 = 0;
#[cfg(target_os = "windows")]
const S_FALSE: i32 = 1;
#[cfg(target_os = "windows")]
const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;

#[cfg(target_os = "windows")]
#[repr(C)]
struct PrintDialogCallbackVtbl {
    query_interface: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const Guid,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    init_done: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32,
    selection_change: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32,
    handle_message: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
        u32,
        usize,
        isize,
        *mut isize,
    ) -> i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct ObjectWithSiteVtbl {
    query_interface: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const Guid,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    set_site: unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> i32,
    get_site: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const Guid,
        *mut *mut std::ffi::c_void,
    ) -> i32,
}

#[cfg(target_os = "windows")]
unsafe fn print_dialog_callback_object(
    callback_interface: *mut std::ffi::c_void,
) -> *mut PrintDialogCallback {
    (callback_interface as *mut u8).sub(std::mem::size_of::<*const ObjectWithSiteVtbl>())
        as *mut PrintDialogCallback
}

#[cfg(target_os = "windows")]
unsafe fn print_dialog_callback_interface(
    object: *mut PrintDialogCallback,
) -> *mut std::ffi::c_void {
    (&mut (*object).callback_vtbl as *mut *const PrintDialogCallbackVtbl) as *mut std::ffi::c_void
}

#[cfg(target_os = "windows")]
unsafe fn print_dialog_callback_query_object(
    object: *mut PrintDialogCallback,
    riid: *const Guid,
    ppv: *mut *mut std::ffi::c_void,
) -> i32 {
    if riid.is_null() || ppv.is_null() {
        return E_NOINTERFACE;
    }
    let requested = std::ptr::read_unaligned(riid);
    if requested == IID_IUNKNOWN || requested == IID_IOBJECTWITHSITE {
        *ppv = object as *mut std::ffi::c_void;
        S_OK
    } else if requested == IID_IPRINTDIALOGCALLBACK {
        *ppv = print_dialog_callback_interface(object);
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_query_interface(
    this: *mut std::ffi::c_void,
    riid: *const Guid,
    ppv: *mut *mut std::ffi::c_void,
) -> i32 {
    print_dialog_callback_query_object(print_dialog_callback_object(this), riid, ppv)
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_object_query_interface(
    this: *mut std::ffi::c_void,
    riid: *const Guid,
    ppv: *mut *mut std::ffi::c_void,
) -> i32 {
    print_dialog_callback_query_object(this as *mut PrintDialogCallback, riid, ppv)
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_add_ref(_this: *mut std::ffi::c_void) -> u32 {
    1
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_release(_this: *mut std::ffi::c_void) -> u32 {
    1
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_object_set_site(
    this: *mut std::ffi::c_void,
    site: *mut std::ffi::c_void,
) -> i32 {
    (*(this as *mut PrintDialogCallback)).site.set(site);
    S_OK
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_object_get_site(
    this: *mut std::ffi::c_void,
    _riid: *const Guid,
    ppv: *mut *mut std::ffi::c_void,
) -> i32 {
    if ppv.is_null() {
        return E_NOINTERFACE;
    }
    let site = (*(this as *mut PrintDialogCallback)).site.get();
    if site.is_null() {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    } else {
        *ppv = site;
        S_OK
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_init_done(_this: *mut std::ffi::c_void) -> i32 {
    S_FALSE
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_selection_change(
    _this: *mut std::ffi::c_void,
) -> i32 {
    // Keep the application's Copies/Collate/Print Range values instead of resetting them to
    // the newly selected driver's defaults.
    S_OK
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn print_dialog_callback_handle_message(
    this: *mut std::ffi::c_void,
    h_dlg: *mut std::ffi::c_void,
    msg: u32,
    w_param: usize,
    _l_param: isize,
    _result: *mut isize,
) -> i32 {
    // The native Print property sheet's lower General page sends EN_CHANGE when its
    // Copies edit changes. A driver preset or the printer Properties dialog can write
    // the preset's copy count into that edit. Restore the app's count only when the
    // edit does not own focus, so deliberate typing in the Copies field still works.
    const WM_COMMAND: u32 = 0x0111;
    const EN_CHANGE: u32 = 0x0300;
    const IDC_COPIES_EDIT: i32 = 0x0482; // edt3 in the COMMDLG print template
    if msg == WM_COMMAND && !this.is_null() && !h_dlg.is_null() {
        let id = (w_param & 0xFFFF) as i32;
        let notification = ((w_param >> 16) & 0xFFFF) as u32;
        if id == IDC_COPIES_EDIT && notification == EN_CHANGE {
            let callback = &*print_dialog_callback_object(this);
            if callback.copies > 1
                && !callback
                    .suppress_copy_reset
                    .load(std::sync::atomic::Ordering::SeqCst)
            {
                let edit = GetDlgItem(h_dlg, IDC_COPIES_EDIT);
                // Spinner focus (0x270F in the standard Print template) also counts as
                // deliberate user interaction with the Copies field.
                let spinner = GetDlgItem(h_dlg, 0x270F);
                let focus = GetFocus();
                if focus == edit || focus == spinner {
                    callback
                        .user_edited_copies
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                } else if !edit.is_null() {
                    callback
                        .suppress_copy_reset
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    SetDlgItemInt(h_dlg, IDC_COPIES_EDIT, callback.copies, 0);
                    callback
                        .suppress_copy_reset
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
    }
    S_FALSE
}

#[cfg(target_os = "windows")]
static PRINT_DIALOG_CALLBACK_VTBL: PrintDialogCallbackVtbl = PrintDialogCallbackVtbl {
    query_interface: print_dialog_callback_query_interface,
    add_ref: print_dialog_callback_add_ref,
    release: print_dialog_callback_release,
    init_done: print_dialog_callback_init_done,
    selection_change: print_dialog_callback_selection_change,
    handle_message: print_dialog_callback_handle_message,
};

#[cfg(target_os = "windows")]
static OBJECT_WITH_SITE_VTBL: ObjectWithSiteVtbl = ObjectWithSiteVtbl {
    query_interface: print_dialog_object_query_interface,
    add_ref: print_dialog_callback_add_ref,
    release: print_dialog_callback_release,
    set_site: print_dialog_object_set_site,
    get_site: print_dialog_object_get_site,
};

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

#[cfg(target_os = "windows")]
#[link(name = "gdi32")]
#[allow(non_snake_case)]
extern "system" {
    pub(crate) fn StartDocW(hdc: *mut std::ffi::c_void, lpdi: *const DOCINFOW) -> i32;
    pub(crate) fn EndDoc(hdc: *mut std::ffi::c_void) -> i32;
    pub(crate) fn StartPage(hdc: *mut std::ffi::c_void) -> i32;
    pub(crate) fn EndPage(hdc: *mut std::ffi::c_void) -> i32;
    pub(crate) fn DeleteDC(hdc: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GetDeviceCaps(hdc: *mut std::ffi::c_void, nIndex: i32) -> i32;
    pub(crate) fn ResetDCW(
        hdc: *mut std::ffi::c_void,
        lpdm: *const std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    pub(crate) fn StretchDIBits(
        hdc: *mut std::ffi::c_void,
        xDest: i32,
        yDest: i32,
        DestWidth: i32,
        DestHeight: i32,
        xSrc: i32,
        ySrc: i32,
        SrcWidth: i32,
        SrcHeight: i32,
        lpBits: *const std::ffi::c_void,
        lpbmi: *const BITMAPINFO,
        iUsage: u32,
        rop: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
extern "system" {
    pub(crate) fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut std::ffi::c_void;
    pub(crate) fn GlobalLock(hMem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    pub(crate) fn GlobalUnlock(hMem: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GlobalFree(hMem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    pub(crate) fn GlobalSize(hMem: *mut std::ffi::c_void) -> usize;
    pub(crate) fn MultiByteToWideChar(
        CodePage: u32,
        dwFlags: u32,
        lpMultiByteStr: *const u8,
        cbMultiByte: i32,
        lpWideCharStr: *mut u16,
        cchWideChar: i32,
    ) -> i32;
}

/// Allocates a lockable HGLOBAL and copies `bytes` into it. Returns None on failure.
#[cfg(target_os = "windows")]
unsafe fn alloc_global_bytes(bytes: &[u8]) -> Option<*mut std::ffi::c_void> {
    let h_mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
    if h_mem.is_null() {
        return None;
    }
    let ptr = GlobalLock(h_mem) as *mut u8;
    if ptr.is_null() {
        GlobalFree(h_mem);
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    GlobalUnlock(h_mem);
    Some(h_mem)
}

/// Places one clipboard format. On failure the HGLOBAL is freed; on success the system owns it.
#[cfg(target_os = "windows")]
unsafe fn set_clipboard_memory(format: u32, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let h_mem = match alloc_global_bytes(bytes) {
        Some(h) => h,
        None => return false,
    };
    let ok = !SetClipboardData(format, h_mem).is_null();
    if !ok {
        GlobalFree(h_mem);
    }
    ok
}

#[cfg(target_os = "windows")]
fn encode_png_bytes(w: usize, h: usize, rgba: &[u8]) -> Option<Vec<u8>> {
    if !image_dims_within_limits(w, h) || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba.to_vec())?;
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// Builds a CF_DIB (BITMAPINFOHEADER, BI_RGB) or CF_DIBV5 (BITMAPV5HEADER, BI_BITFIELDS with
/// alpha mask) payload from straight-alpha RGBA pixels.
fn build_clipboard_dib(w: usize, h: usize, rgba: &[u8], v5: bool) -> Option<Vec<u8>> {
    if !image_dims_within_limits(w, h) {
        return None;
    }
    let pixels = w.checked_mul(h)?.checked_mul(4)?;
    if rgba.len() != pixels {
        return None;
    }
    let header_size: usize = if v5 { 124 } else { 40 };
    let total = header_size.checked_add(pixels)?;
    if total > MAX_CLIPBOARD_DIB_BYTES {
        return None;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(total).ok()?;
    out.resize(total, 0u8);

    let put_u32 = |buf: &mut [u8], off: usize, v: u32| {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    let put_i32 = |buf: &mut [u8], off: usize, v: i32| {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    let put_u16 = |buf: &mut [u8], off: usize, v: u16| {
        buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
    };

    put_u32(&mut out, 0, header_size as u32);
    put_i32(&mut out, 4, w as i32);
    put_i32(&mut out, 8, h as i32);
    put_u16(&mut out, 12, 1);
    put_u16(&mut out, 14, 32);
    put_u32(
        &mut out,
        16,
        if v5 {
            3 /* BI_BITFIELDS */
        } else {
            0
        },
    );
    put_u32(&mut out, 20, pixels as u32);
    put_i32(&mut out, 24, 3780);
    put_i32(&mut out, 28, 3780);
    put_u32(&mut out, 32, 0);
    put_u32(&mut out, 36, 0);
    if v5 {
        put_u32(&mut out, 40, 0x00FF_0000); // red mask
        put_u32(&mut out, 44, 0x0000_FF00); // green mask
        put_u32(&mut out, 48, 0x0000_00FF); // blue mask
        put_u32(&mut out, 52, 0xFF00_0000); // alpha mask
        put_u32(&mut out, 56, 0x7352_4742); // LCS_sRGB ('sRGB')
                                            // Endpoints/gamma/intent/profile are zero.
    }

    // Bottom-up BGRA pixels.
    let mut dst = header_size;
    for y in 0..h {
        let src_y = h - 1 - y;
        let row_start = src_y * w * 4;
        for x in 0..w {
            let px = row_start + x * 4;
            out[dst] = rgba[px + 2];
            out[dst + 1] = rgba[px + 1];
            out[dst + 2] = rgba[px];
            out[dst + 3] = rgba[px + 3];
            dst += 4;
        }
    }
    Some(out)
}

#[cfg(target_os = "windows")]
fn copy_rgba_to_windows_clipboard(w: usize, h: usize, rgba: &[u8]) -> bool {
    if !image_dims_within_limits(w, h) {
        return false;
    }
    if rgba.len() != w.saturating_mul(h).saturating_mul(4) {
        return false;
    }
    let Some(dib) = build_clipboard_dib(w, h, rgba, false) else {
        return false;
    };
    let dibv5 = build_clipboard_dib(w, h, rgba, true);
    let png = if w.saturating_mul(h) <= 25_000_000 {
        encode_png_bytes(w, h, rgba)
    } else {
        None
    };
    let png_fmt_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    let png_fmt = unsafe { RegisterClipboardFormatW(png_fmt_name.as_ptr()) };

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return false;
        }
        let mut any_ok = false;
        // Publish all available formats while the clipboard is open; the system takes ownership
        // of each successfully-set HGLOBAL.
        if set_clipboard_memory(CF_DIB, &dib) {
            any_ok = true;
        }
        if let Some(v5) = dibv5.as_deref() {
            if set_clipboard_memory(CF_DIBV5, v5) {
                any_ok = true;
            }
        }
        if let Some(png_bytes) = png.as_deref() {
            if png_fmt != 0 && set_clipboard_memory(png_fmt, png_bytes) {
                any_ok = true;
            }
        }
        CloseClipboard();
        any_ok
    }
}

#[cfg(target_os = "windows")]
pub fn copy_image_to_windows_clipboard(path: &str) -> bool {
    // load_image_bytes returns None for missing/undecodable images (no placeholder copies).
    let Some((w, h, rgba)) = load_image_bytes(path) else {
        return false;
    };
    copy_rgba_to_windows_clipboard(w, h, &rgba)
}

/// Apply a picture frame's displayed crop/flip and color mode to the source pixels. The returned
/// image is what "Copy" should publish: the source aperture after color treatment and flips, not
/// the raw file.
pub(crate) fn displayed_image_rgba(
    path: &str,
    color_mode: ImageColorMode,
    adjustments: &ImageAdjustments,
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h, mut rgba) = load_image_bytes(path)?;
    crate::image_edit::apply_image_adjustments_to_pixels(&mut rgba, w, h, adjustments);
    apply_color_mode_to_pixels(&mut rgba, color_mode);
    crop_and_flip_rgba(w, h, &rgba, crop, flip_h, flip_v)
}

fn crop_and_flip_rgba(
    w: usize,
    h: usize,
    rgba: &[u8],
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> Option<(usize, usize, Vec<u8>)> {
    if !image_dims_within_limits(w, h) || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let (left, right, top, bottom) = crate::ui_canvas::effective_crop_fractions(crop);
    let x0 = ((w as f32 * left).floor() as usize).min(w.saturating_sub(1));
    let x1 = ((w as f32 * (1.0_f32 - right)).ceil() as usize).clamp(x0 + 1, w);
    let y0 = ((h as f32 * top).floor() as usize).min(h.saturating_sub(1));
    let y1 = ((h as f32 * (1.0_f32 - bottom)).ceil() as usize).clamp(y0 + 1, h);
    let out_w = x1 - x0;
    let out_h = y1 - y0;
    if out_w == 0 || out_h == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(out_w.saturating_mul(out_h).saturating_mul(4));
    for y in 0..out_h {
        let sy = if flip_v { y1 - 1 - y } else { y0 + y };
        for x in 0..out_w {
            let sx = if flip_h { x1 - 1 - x } else { x0 + x };
            let i = (sy * w + sx) * 4;
            out.extend_from_slice(&rgba[i..i + 4]);
        }
    }
    Some((out_w, out_h, out))
}

#[cfg(target_os = "windows")]
pub fn copy_displayed_image_to_windows_clipboard(
    path: &str,
    color_mode: ImageColorMode,
    adjustments: &ImageAdjustments,
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> bool {
    let Some((w, h, rgba)) =
        displayed_image_rgba(path, color_mode, adjustments, crop, flip_h, flip_v)
    else {
        return false;
    };
    copy_rgba_to_windows_clipboard(w, h, &rgba)
}

/// Parses a CF_DIB / CF_DIBV5 payload (40/108/124-byte header + pixel data) into RGBA.
/// Rejects malformed or oversized headers before allocating. Returns None when the payload
/// cannot be represented as an opaque/straight-alpha RGBA image.
fn parse_dib_to_rgba(raw: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    if raw.len() < 40 {
        return None;
    }
    let le_u16 = |off: usize| u16::from_le_bytes([raw[off], raw[off + 1]]);
    let le_u32 =
        |off: usize| u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
    let le_i32 =
        |off: usize| i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);

    let bi_size = le_u32(0) as usize;
    let w_raw = le_i32(4);
    let h_raw = le_i32(8);
    let planes = le_u16(12);
    let bpp = le_u16(14) as usize;
    let comp = le_u32(16);

    if bi_size < 40 || bi_size > raw.len() || planes != 1 {
        return None;
    }
    if w_raw <= 0 || h_raw == 0 || h_raw == i32::MIN {
        return None;
    }
    if bpp != 24 && bpp != 32 {
        return None;
    }
    if comp != 0 && comp != 3 {
        return None;
    }

    let w = w_raw as usize;
    let (h, top_down) = if h_raw < 0 {
        (h_raw.checked_neg()? as usize, true)
    } else {
        (h_raw as usize, false)
    };
    if !image_dims_within_limits(w, h) {
        return None;
    }

    // Bit masks: for a 40-byte BITMAPINFOHEADER + BI_BITFIELDS they follow the header.
    // V4/V5 headers carry masks inside the header itself.
    let extra_masks = if comp == 3 && bi_size == 40 {
        12usize
    } else {
        0
    };
    if comp == 3 && bi_size != 40 && bi_size < 52 {
        return None;
    }
    let pixel_offset = bi_size.checked_add(extra_masks)?;
    if pixel_offset < 40 || pixel_offset > raw.len() {
        return None;
    }

    let row_stride = if bpp == 32 {
        w.checked_mul(4)?
    } else {
        w.checked_mul(24)?.div_ceil(32).checked_mul(4)?
    };
    let required = h.checked_mul(row_stride)?;
    let end = pixel_offset.checked_add(required)?;
    if end > raw.len() {
        return None;
    }

    let pixel_count = w.checked_mul(h)?.checked_mul(4)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(pixel_count).ok()?;
    rgba.resize(pixel_count, 255u8);
    let mut any_nonzero_alpha = false;

    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y };
        let row_start = pixel_offset + src_y * row_stride;
        for x in 0..w {
            let dst_i = (y * w + x) * 4;
            if bpp == 24 {
                let px = row_start + x * 3;
                rgba[dst_i] = raw[px + 2];
                rgba[dst_i + 1] = raw[px + 1];
                rgba[dst_i + 2] = raw[px];
                rgba[dst_i + 3] = 255;
            } else {
                let px = row_start + x * 4;
                let a = raw[px + 3];
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                rgba[dst_i] = raw[px + 2];
                rgba[dst_i + 1] = raw[px + 1];
                rgba[dst_i + 2] = raw[px];
                rgba[dst_i + 3] = a;
            }
        }
    }
    // Some apps emit 32-bit DIBs with alpha=0 for all opaque pixels.
    if bpp == 32 && !any_nonzero_alpha {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
    Some((w, h, rgba))
}

/// Builds a unique asset path in `dir` without creating the directory. The timestamp/counter pair
/// avoids collisions for names generated in the same millisecond.
fn unique_asset_path_in_dir(dir: &std::path::Path, prefix: &str, ext: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ASSET_SEQ_IN_DIR: AtomicU64 = AtomicU64::new(0);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ASSET_SEQ_IN_DIR.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{}_{}_{}.{}", prefix, ts, seq, ext))
}

/// Saves RGBA pixels as a uniquely-named PNG in the supplied managed image directory. Used by
/// clipboard paste so a saved project receives raster clipboard images directly in `<stem>_assets`.
#[cfg(target_os = "windows")]
fn save_clipboard_rgba_png_in(
    dir: &std::path::Path,
    w: usize,
    h: usize,
    rgba: Vec<u8>,
) -> Option<String> {
    use std::io::Write;
    if !image_dims_within_limits(w, h) {
        return None;
    }
    let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    let mut png_bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut png_bytes),
        image::ImageFormat::Png,
    )
    .ok()?;
    std::fs::create_dir_all(dir).ok()?;
    for _ in 0..100 {
        let dest = unique_asset_path_in_dir(dir, "clip", "png");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(mut file) => {
                if file.write_all(&png_bytes).is_err() {
                    let _ = std::fs::remove_file(&dest);
                    return None;
                }
                if file.flush().is_err() {
                    let _ = std::fs::remove_file(&dest);
                    return None;
                }
                return Some(dest.to_string_lossy().to_string());
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Builds a unique per-process asset path (`<prefix>_<millis>_<counter>.<ext>`) to avoid
/// same-millisecond filename collisions.
pub(crate) fn unique_asset_path(dir_name: &str, prefix: &str, ext: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ASSET_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = app_data_path(dir_name);
    let _ = std::fs::create_dir_all(&dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ASSET_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{}_{}_{}.{}", prefix, ts, seq, ext))
}

/// Reads raw bytes of a clipboard format while the clipboard is open. Copies into a Vec and
/// unlocks before returning; caps size to avoid clipboard memory bombs.
#[cfg(target_os = "windows")]
fn clipboard_get_bytes(format: u32, max_bytes: usize) -> Option<Vec<u8>> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| -> Option<Vec<u8>> {
            if IsClipboardFormatAvailable(format) == 0 {
                return None;
            }
            let h_mem = GetClipboardData(format);
            if h_mem.is_null() {
                return None;
            }
            let sz = GlobalSize(h_mem);
            if sz == 0 || sz > max_bytes {
                return None;
            }
            let ptr = GlobalLock(h_mem) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let out = std::slice::from_raw_parts(ptr, sz).to_vec();
            GlobalUnlock(h_mem);
            Some(out)
        })();
        CloseClipboard();
        result
    }
}

/// Reads the first CF_HDROP path, if any, validating that it is an existing supported image file.
#[cfg(target_os = "windows")]
fn clipboard_get_hdrop_image_path() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| -> Option<String> {
            if IsClipboardFormatAvailable(CF_HDROP) == 0 {
                return None;
            }
            let h_drop = GetClipboardData(CF_HDROP);
            if h_drop.is_null() {
                return None;
            }
            let count = DragQueryFileW(h_drop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            if count == 0 {
                return None;
            }
            // CF_HDROP is a file list; find the first entry that is an existing supported image so
            // a non-image file at the front of the list does not hide a later image.
            for index in 0..count.min(256) {
                let len = DragQueryFileW(h_drop, index, std::ptr::null_mut(), 0) as usize;
                if len == 0 || len >= 4096 {
                    continue;
                }
                let mut buf = vec![0u16; len + 1];
                let written =
                    DragQueryFileW(h_drop, index, buf.as_mut_ptr(), (len + 1) as u32) as usize;
                if written == 0 {
                    continue;
                }
                let path_str = String::from_utf16_lossy(&buf[..written.min(len)]);
                let p = std::path::Path::new(&path_str);
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    ext.as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "bmp"
                        | "gif"
                        | "tiff"
                        | "tif"
                        | "webp"
                        | "svg"
                        | "ico"
                        | "heic"
                        | "heif"
                ) {
                    return Some(path_str);
                }
            }
            None
        })();
        CloseClipboard();
        result
    }
}

/// Where a clipboard image came from. Raster formats were saved by this call into the requested
/// managed directory; CF_HDROP returns the external file path, which the caller must copy into the
/// managed folder.
#[cfg(target_os = "windows")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardImageSource {
    Raster(String),
    File(String),
}

#[cfg(target_os = "windows")]
impl ClipboardImageSource {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::Raster(path) | Self::File(path) => path,
        }
    }
}

/// Reads an image from the Windows clipboard (PNG, CF_HDROP, CF_DIBV5, or CF_DIB)
/// from browsers (Chrome/Edge/Firefox/Gemini/ChatGPT) and desktop apps (Word, Inkscape, GIMP, LibreOffice).
/// Raster clipboard data is saved directly into `managed_dir`; CF_HDROP paths are returned as
/// external files so the caller can copy them through the normal managed-import path.
/// Clipboard formats that fail to decode are skipped so later formats can still succeed. A raster
/// image that decodes but cannot be written to `managed_dir` is reported as an error rather than
/// silently falling back to an older internal paste.
#[cfg(target_os = "windows")]
pub(crate) fn paste_image_from_windows_clipboard_into(
    managed_dir: &std::path::Path,
) -> Result<Option<ClipboardImageSource>, String> {
    let mut raster_save_failed = false;
    // 1. Registered "PNG" format (preserves alpha from browsers, Inkscape, GIMP, Word, LibreOffice)
    let png_fmt_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    let png_fmt = unsafe { RegisterClipboardFormatW(png_fmt_name.as_ptr()) };
    if png_fmt != 0 {
        if let Some(bytes) = clipboard_get_bytes(png_fmt, MAX_IMAGE_FILE_BYTES as usize) {
            if let Some((w, h, rgba)) = decode_image_with_orientation(&bytes) {
                if let Some(path) = save_clipboard_rgba_png_in(managed_dir, w, h, rgba) {
                    return Ok(Some(ClipboardImageSource::Raster(path)));
                }
                raster_save_failed = true;
            }
        }
    }

    // 2. CF_HDROP (15): copied image file from Windows Explorer
    if let Some(path) = clipboard_get_hdrop_image_path() {
        return Ok(Some(ClipboardImageSource::File(path)));
    }

    // 3. CF_DIBV5 (17) then CF_DIB (8): universal Windows bitmap clipboard.
    for fmt in [CF_DIBV5, CF_DIB] {
        if let Some(raw) = clipboard_get_bytes(fmt, MAX_CLIPBOARD_DIB_BYTES) {
            if let Some((w, h, rgba)) = parse_dib_to_rgba(&raw) {
                if let Some(path) = save_clipboard_rgba_png_in(managed_dir, w, h, rgba) {
                    return Ok(Some(ClipboardImageSource::Raster(path)));
                }
                raster_save_failed = true;
            }
        }
    }
    if raster_save_failed {
        Err("Clipboard image could not be saved into the managed image folder".to_string())
    } else {
        Ok(None)
    }
}

/// Existing path-returning entry point retained for callers that still write raster clipboard
/// images to the legacy app-data `clipboard_assets` folder.
#[cfg(target_os = "windows")]
pub fn paste_image_from_windows_clipboard() -> Option<String> {
    let dir = app_data_path("clipboard_assets");
    paste_image_from_windows_clipboard_into(&dir)
        .ok()
        .flatten()
        .map(|source| source.path().to_string())
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case, clippy::upper_case_acronyms)]
pub(crate) struct OPENFILENAMEW {
    pub(crate) lStructSize: u32,
    pub(crate) hwndOwner: usize,
    pub(crate) hInstance: usize,
    pub(crate) lpstrFilter: *const u16,
    pub(crate) lpstrCustomFilter: *mut u16,
    pub(crate) nMaxCustFilter: u32,
    pub(crate) nFilterIndex: u32,
    pub(crate) lpstrFile: *mut u16,
    pub(crate) nMaxFile: u32,
    pub(crate) lpstrFileTitle: *mut u16,
    pub(crate) nMaxFileTitle: u32,
    pub(crate) lpstrInitialDir: *const u16,
    pub(crate) lpstrTitle: *const u16,
    pub(crate) Flags: u32,
    pub(crate) nFileOffset: u16,
    pub(crate) nFileExtension: u16,
    pub(crate) lpstrDefExt: *const u16,
    pub(crate) lCustData: usize,
    pub(crate) lpfnHook: usize,
    pub(crate) lpTemplateName: *const u16,
    pub(crate) pvReserved: usize,
    pub(crate) dwReserved: u32,
    pub(crate) FlagsEx: u32,
}

#[cfg(target_os = "windows")]
#[link(name = "comdlg32")]
#[allow(non_snake_case, non_camel_case_types)]
extern "system" {
    pub(crate) fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
    pub(crate) fn GetSaveFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
    pub(crate) fn PrintDlgW(lppd: *mut PRINTDLGW) -> i32;
    pub(crate) fn PrintDlgExW(lppd: *mut PRINTDLGEXW) -> i32;
    pub(crate) fn CommDlgExtendedError() -> u32;
}

#[cfg(target_os = "windows")]
const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
#[cfg(target_os = "windows")]
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
#[cfg(target_os = "windows")]
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
#[cfg(target_os = "windows")]
const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
#[cfg(target_os = "windows")]
const OFN_EXPLORER: u32 = 0x0008_0000;
#[cfg(target_os = "windows")]
const OFN_OPEN_FLAGS: u32 = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
#[cfg(target_os = "windows")]
const OFN_SAVE_FLAGS: u32 =
    OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
#[cfg(target_os = "windows")]
const DIALOG_FILE_BUF_LEN: usize = 4096;

/// Reports a non-cancel common-dialog error (CommDlgExtendedError != 0). Cancels return 0.
#[cfg(target_os = "windows")]
fn report_commdlg_error() {
    unsafe {
        let code = CommDlgExtendedError();
        if code == 0 {
            return;
        }
        let text = to_wide_nul(&format!(
            "The Windows file dialog could not be completed (error code 0x{:04X}).",
            code
        ));
        let caption = to_wide_nul("Oxide Studio Publisher");
        MessageBoxW(
            active_window_hwnd() as *mut std::ffi::c_void,
            text.as_ptr(),
            caption.as_ptr(),
            0x30, // MB_ICONWARNING
        );
    }
}

/// Asks the user to confirm overwriting an existing file. Used after post-dialog extension
/// normalization, because the dialog's own OFN_OVERWRITEPROMPT only checked the un-normalized path.
#[cfg(target_os = "windows")]
fn confirm_overwrite(path: &str) -> bool {
    if !std::path::Path::new(path).exists() {
        return true;
    }
    unsafe {
        let text = to_wide_nul(&format!(
            "The file already exists:\n{}\n\nDo you want to overwrite it?",
            path
        ));
        let caption = to_wide_nul("Confirm Overwrite");
        let result = MessageBoxW(
            active_window_hwnd() as *mut std::ffi::c_void,
            text.as_ptr(),
            caption.as_ptr(),
            0x0000_0004 | 0x0000_0030 | 0x0000_0100, // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2
        );
        result == IDYES
    }
}

/// Copies an initial file name into a zeroed UTF-16 dialog buffer, always leaving a NUL terminator.
#[cfg(target_os = "windows")]
fn fill_dialog_default_name(file_buf: &mut [u16], name: &str) {
    use std::os::windows::ffi::OsStrExt;
    if file_buf.is_empty() {
        return;
    }
    let max = file_buf.len() - 1;
    let mut n = 0usize;
    for w in std::ffi::OsStr::new(name).encode_wide() {
        if n >= max {
            break;
        }
        file_buf[n] = w;
        n += 1;
    }
    file_buf[n] = 0;
}

/// Normalizes a save-dialog result to end in `target_ext` without appending after the dialog's
/// overwrite check. Existing targets whose path changed are confirmed with the user.
#[cfg(target_os = "windows")]
fn finalize_normalized_save_path(dialog_path: &str, normalized: String) -> Option<String> {
    if normalized != dialog_path && !confirm_overwrite(&normalized) {
        return None;
    }
    Some(normalized)
}

/// Ensures a PDF save path ends in `.pdf`; `.oxpub` is replaced rather than appended to.
#[cfg(target_os = "windows")]
fn ensure_pdf_extension(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        path.to_string()
    } else if lower.ends_with(".oxpub") {
        format!("{}.pdf", &path[..path.len() - ".oxpub".len()])
    } else {
        format!("{}.pdf", path.trim_end_matches('.'))
    }
}

/// Aligns a proof-image save path with the selected filter (1 = PNG, 2 = JPEG).
#[cfg(target_os = "windows")]
fn ensure_proof_extension(path: &str, filter_index: u32) -> String {
    let want_jpeg = filter_index == 2;
    let cur = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let matches = matches!(
        (want_jpeg, cur.as_deref()),
        (true, Some("jpg" | "jpeg")) | (false, Some("png"))
    );
    if matches {
        return path.to_string();
    }
    match cur {
        None => format!(
            "{}.{}",
            path.trim_end_matches('.'),
            if want_jpeg { "jpg" } else { "png" }
        ),
        Some(_) => {
            let mut p = std::path::PathBuf::from(path);
            p.set_extension(if want_jpeg { "jpg" } else { "png" });
            p.to_string_lossy().to_string()
        }
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case, clippy::upper_case_acronyms)]
pub(crate) struct DEVNAMES {
    pub wDriverOffset: u16,
    pub wDeviceOffset: u16,
    pub wOutputOffset: u16,
    pub wDefault: u16,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct WIN_POINT {
    pub x: i32,
    pub y: i32,
}

#[cfg(target_os = "windows")]
#[link(name = "winspool")]
#[allow(non_snake_case)]
extern "system" {
    pub(crate) fn DeviceCapabilitiesW(
        pDevice: *const u16,
        pPort: *const u16,
        fwCapability: u16,
        pOutput: *mut std::ffi::c_void,
        pDevMode: *const std::ffi::c_void,
    ) -> u32;
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrinterPaperLookup {
    Matched(i16),
    NotInDriverTable,
    QueryFailed,
}

/// Picks the driver paper ID whose short/long dimensions (in tenths of a millimetre) best match
/// the target within ±2.5 mm. Pure helper so the matching logic is unit-testable without a printer.
#[cfg(target_os = "windows")]
fn select_paper_id(
    paper_ids: &[u16],
    paper_sizes: &[WIN_POINT],
    target_short_mm10: i32,
    target_long_mm10: i32,
) -> Option<i16> {
    let usable = paper_ids.len().min(paper_sizes.len());
    let mut best_id: Option<i16> = None;
    let mut best_err = i32::MAX;
    for i in 0..usable {
        let s = paper_sizes[i].x.min(paper_sizes[i].y);
        let l = paper_sizes[i].x.max(paper_sizes[i].y);
        let err_s = (s - target_short_mm10).abs();
        let err_l = (l - target_long_mm10).abs();
        // Allow +/-2.5 mm (25 tenths of a mm) for 215.9x330.2 vs 216x330 vs 215x330 rounding.
        if err_s <= 25 && err_l <= 25 {
            let total_err = err_s + err_l;
            if total_err < best_err {
                best_err = total_err;
                best_id = Some(paper_ids[i] as i16);
            }
        }
    }
    best_id
}

/// Queries the target Windows printer driver via DeviceCapabilitiesW (DC_PAPERS + DC_PAPERSIZE)
/// to find the exact driver-specific paper ID matching the requested sheet dimensions (in 0.1 mm).
/// Fixes 8.5" x 13" (Folio / Long Bond) on Epson, Canon, and Brother drivers that use custom form IDs.
///
/// # Safety
/// `h_dev_names` must be a valid HGLOBAL handle returned by `PrintDlgW` (a DEVNAMES block) that
/// remains alive for the duration of this call. The function bounds-checks the block against
/// `GlobalSize` before reading offsets/strings.
#[cfg(target_os = "windows")]
pub unsafe fn find_printer_paper_id_for_size(
    h_dev_names: *mut std::ffi::c_void,
    target_short_mm10: i32,
    target_long_mm10: i32,
) -> PrinterPaperLookup {
    const MAX_PAPERS: usize = 1024;
    // A little slack lets us detect small count races between the sizing and filling calls.
    const PAPER_SLACK: usize = 32;

    if h_dev_names.is_null() {
        return PrinterPaperLookup::QueryFailed;
    }
    let block_size = GlobalSize(h_dev_names);
    if block_size < std::mem::size_of::<DEVNAMES>() {
        return PrinterPaperLookup::QueryFailed;
    }
    let base = GlobalLock(h_dev_names) as *const u8;
    if base.is_null() {
        return PrinterPaperLookup::QueryFailed;
    }

    let result = (|| -> PrinterPaperLookup {
        // DEVNAMES is WORD-aligned inside the HGLOBAL; use unaligned reads to be explicit.
        let dn: DEVNAMES = std::ptr::read_unaligned(base as *const DEVNAMES);
        // DEVNAMES string offsets are in UTF-16 code units (characters), not bytes:
        // the 8-byte DEVNAMES header is 4 characters, so the first string offset is 4.
        const DEVNAMES_CHARS: usize = std::mem::size_of::<DEVNAMES>() / 2;
        let dev_off = dn.wDeviceOffset as usize;
        let port_off = dn.wOutputOffset as usize;
        if dev_off < DEVNAMES_CHARS
            || port_off < DEVNAMES_CHARS
            || dev_off.saturating_mul(2) >= block_size
            || port_off.saturating_mul(2) >= block_size
        {
            return PrinterPaperLookup::QueryFailed;
        }

        // Reads a NUL-terminated UTF-16 string at character offset `off_chars`, refusing to run
        // past the HGLOBAL block.
        let read_cstr = |off_chars: usize| -> Option<Vec<u16>> {
            let start = off_chars.checked_mul(2)?;
            if start >= block_size {
                return None;
            }
            let mut out: Vec<u16> = Vec::new();
            let mut pos = start;
            while pos + 2 <= block_size {
                let ch = std::ptr::read_unaligned(base.add(pos) as *const u16);
                if ch == 0 {
                    return Some(out);
                }
                if out.len() >= 4096 {
                    return None;
                }
                out.push(ch);
                pos += 2;
            }
            None // no NUL terminator inside the block
        };

        let mut device = match read_cstr(dev_off) {
            Some(v) if !v.is_empty() => v,
            _ => return PrinterPaperLookup::QueryFailed,
        };
        let mut port = match read_cstr(port_off) {
            Some(v) => v,
            None => return PrinterPaperLookup::QueryFailed,
        };
        device.push(0);
        port.push(0);

        let n_papers = DeviceCapabilitiesW(
            device.as_ptr(),
            port.as_ptr(),
            2, // DC_PAPERS
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        let n_sizes = DeviceCapabilitiesW(
            device.as_ptr(),
            port.as_ptr(),
            3, // DC_PAPERSIZE
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if n_papers == 0
            || n_papers == u32::MAX
            || n_papers != n_sizes
            || n_papers as usize > MAX_PAPERS
        {
            return PrinterPaperLookup::QueryFailed;
        }
        let count = n_papers as usize;
        let alloc_count = count.saturating_add(PAPER_SLACK);

        let mut paper_ids: Vec<u16> = Vec::new();
        let mut paper_sizes: Vec<WIN_POINT> = Vec::new();
        if paper_ids.try_reserve_exact(alloc_count).is_err()
            || paper_sizes.try_reserve_exact(alloc_count).is_err()
        {
            return PrinterPaperLookup::QueryFailed;
        }
        paper_ids.resize(alloc_count, 0u16);
        paper_sizes.resize(alloc_count, WIN_POINT { x: 0, y: 0 });

        let r1 = DeviceCapabilitiesW(
            device.as_ptr(),
            port.as_ptr(),
            2,
            paper_ids.as_mut_ptr() as *mut std::ffi::c_void,
            std::ptr::null(),
        );
        let r2 = DeviceCapabilitiesW(
            device.as_ptr(),
            port.as_ptr(),
            3,
            paper_sizes.as_mut_ptr() as *mut std::ffi::c_void,
            std::ptr::null(),
        );
        if r1 == u32::MAX
            || r2 == u32::MAX
            || r1 as usize > alloc_count
            || r2 as usize > alloc_count
        {
            return PrinterPaperLookup::QueryFailed;
        }
        let usable = count.min(r1 as usize).min(r2 as usize);
        match select_paper_id(
            &paper_ids[..usable],
            &paper_sizes[..usable],
            target_short_mm10,
            target_long_mm10,
        ) {
            Some(id) => PrinterPaperLookup::Matched(id),
            None => PrinterPaperLookup::NotInDriverTable,
        }
    })();

    GlobalUnlock(h_dev_names);
    result
}

pub fn open_project_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title: Vec<u16> = std::ffi::OsStr::new("Open Oxide Publisher Project")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let filter: Vec<u16> =
            "Oxide Publisher Project (*.oxpub)\0*.oxpub\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        let res = unsafe { GetOpenFileNameW(&mut ofn) };
        if res != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Pick a Word `.docx` file to import as a new editable tab.
pub fn open_docx_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title: Vec<u16> = std::ffi::OsStr::new("Import Word Document (.docx)")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let filter: Vec<u16> = "Word Document (*.docx)\0*.docx\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn save_image_proof_dialog(default_name: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        fill_dialog_default_name(&mut file_buf, default_name);
        let title = to_wide_nul("Export 300 DPI Client Proof (PNG / JPG)");
        let filter: Vec<u16> =
            "PNG Image (*.png)\0*.png\0JPEG Image (*.jpg;*.jpeg)\0*.jpg;*.jpeg\0\0"
                .encode_utf16()
                .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        // No fixed defext: the final extension is aligned with the selected filter below.
        ofn.Flags = OFN_SAVE_FLAGS;

        if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() {
                let normalized = ensure_proof_extension(&path, ofn.nFilterIndex);
                return finalize_normalized_save_path(&path, normalized);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(default_name.to_string())
    }
}

pub fn open_csv_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title = to_wide_nul("Load CSV File");
        let filter: Vec<u16> = "CSV Files (*.csv)\0*.csv\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn open_lut_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title = to_wide_nul("Load Cube LUT");
        let filter: Vec<u16> = "Cube LUT (*.cube)\0*.cube\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn open_icc_profile_file_dialog(title_text: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title = to_wide_nul(title_text);
        let filter: Vec<u16> = "ICC Profiles (*.icc;*.icm)\0*.icc;*.icm\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn open_icc_file_dialog() -> Option<String> {
    open_icc_profile_file_dialog("Load RGB ICC Profile")
}

pub fn open_soft_proof_icc_file_dialog() -> Option<String> {
    open_icc_profile_file_dialog("Load Soft Proof ICC Profile")
}

pub fn save_pdf_file_dialog(default_name: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let raw_name = default_name
            .trim_end_matches(".oxpub")
            .trim_end_matches(".pdf");
        let def_clean = format!("{}.pdf", raw_name);
        fill_dialog_default_name(&mut file_buf, &def_clean);

        let title = to_wide_nul("Export PDF Document");
        let filter: Vec<u16> = "PDF Documents (*.pdf)\0*.pdf\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let def_ext = to_wide_nul("pdf");

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_SAVE_FLAGS;

        let res = unsafe { GetSaveFileNameW(&mut ofn) };
        if res != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() {
                let normalized = ensure_pdf_extension(&path);
                return finalize_normalized_save_path(&path, normalized);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        let raw_name = default_name
            .trim_end_matches(".oxpub")
            .trim_end_matches(".pdf");
        Some(format!("{}.pdf", raw_name))
    }
}

pub fn save_project_file_dialog(default_name: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let def_clean = if default_name.to_ascii_lowercase().ends_with(".oxpub") {
            default_name.to_string()
        } else {
            format!("{}.oxpub", default_name)
        };
        fill_dialog_default_name(&mut file_buf, &def_clean);

        let title = to_wide_nul("Save Oxide Publisher Project");
        let filter: Vec<u16> =
            "Oxide Publisher Project (*.oxpub)\0*.oxpub\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
        let def_ext = to_wide_nul("oxpub");

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_SAVE_FLAGS;

        let res = unsafe { GetSaveFileNameW(&mut ofn) };
        if res != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(format!("{}.oxpub", default_name))
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
pub(crate) struct GdiplusStartupInput {
    pub(crate) gdiplus_version: u32,
    pub(crate) debug_event_callback: usize,
    pub(crate) suppress_background_thread: i32,
    pub(crate) suppress_external_codecs: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
pub(crate) struct GDIRect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
pub(crate) struct BitmapData {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stride: i32,
    pub(crate) pixel_format: i32,
    pub(crate) scan0: *mut u8,
    pub(crate) reserved: usize,
}

#[cfg(target_os = "windows")]
#[link(name = "gdiplus")]
#[allow(dead_code)]
extern "system" {
    pub(crate) fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdiplusShutdown(token: usize);
    pub(crate) fn GdipCreateBitmapFromFile(
        filename: *const u16,
        bitmap: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipGetImageWidth(image: *mut std::ffi::c_void, width: *mut u32) -> i32;
    pub(crate) fn GdipGetImageHeight(image: *mut std::ffi::c_void, height: *mut u32) -> i32;
    pub(crate) fn GdipBitmapLockBits(
        bitmap: *mut std::ffi::c_void,
        rect: *const GDIRect,
        flags: u32,
        format: i32,
        lockedBitmapData: *mut BitmapData,
    ) -> i32;
    pub(crate) fn GdipBitmapUnlockBits(
        bitmap: *mut std::ffi::c_void,
        lockedBitmapData: *mut BitmapData,
    ) -> i32;
    pub(crate) fn GdipDisposeImage(image: *mut std::ffi::c_void) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipSaveGraphics(graphics: *mut std::ffi::c_void, state: *mut u32) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipRestoreGraphics(graphics: *mut std::ffi::c_void, state: u32) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipSetInterpolationMode(
        graphics: *mut std::ffi::c_void,
        interpolationMode: i32,
    ) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipCreateLineBrushFromRect(
        rect: *const GDIRectF,
        color1: u32,
        color2: u32,
        mode: i32,
        wrapMode: i32,
        lineGradient: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipCreateLineBrushFromRectWithAngle(
        rect: *const GDIRectF,
        color1: u32,
        color2: u32,
        angle: f32,
        isAngleScalable: i32,
        wrapMode: i32,
        lineGradient: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipSetClipPath(
        graphics: *mut std::ffi::c_void,
        path: *mut std::ffi::c_void,
        combineMode: i32,
    ) -> i32;
    pub(crate) fn GdipSetClipRect(
        graphics: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        combineMode: i32,
    ) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipResetClip(graphics: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipCreateBitmapFromScan0(
        width: i32,
        height: i32,
        stride: i32,
        format: i32,
        scan0: *mut u8,
        bitmap: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipGetImageGraphicsContext(
        image: *mut std::ffi::c_void,
        graphics: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipGraphicsClear(graphics: *mut std::ffi::c_void, color: u32) -> i32;
    pub(crate) fn GdipSetSmoothingMode(graphics: *mut std::ffi::c_void, mode: i32) -> i32;
    pub(crate) fn GdipSetTextRenderingHint(graphics: *mut std::ffi::c_void, mode: i32) -> i32;
    pub(crate) fn GdipCreateSolidFill(color: u32, brush: *mut *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipCreatePen1(
        color: u32,
        width: f32,
        unit: i32,
        pen: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipSetPenLineJoin(pen: *mut std::ffi::c_void, join: i32) -> i32;
    pub(crate) fn GdipSetPenDashStyle(pen: *mut std::ffi::c_void, dashStyle: i32) -> i32;
    pub(crate) fn GdipSetPenDashArray(
        pen: *mut std::ffi::c_void,
        dashArray: *const f32,
        count: i32,
    ) -> i32;
    pub(crate) fn GdipSetPenDashCap197819(pen: *mut std::ffi::c_void, dashCap: i32) -> i32;
    pub(crate) fn GdipFillRectangle(
        graphics: *mut std::ffi::c_void,
        brush: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    pub(crate) fn GdipDrawRectangle(
        graphics: *mut std::ffi::c_void,
        pen: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    pub(crate) fn GdipFillEllipse(
        graphics: *mut std::ffi::c_void,
        brush: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    pub(crate) fn GdipDrawEllipse(
        graphics: *mut std::ffi::c_void,
        pen: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    pub(crate) fn GdipCreatePath(brushMode: i32, path: *mut *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipAddPathArc(
        path: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        startAngle: f32,
        sweepAngle: f32,
    ) -> i32;
    pub(crate) fn GdipAddPathLine(
        path: *mut std::ffi::c_void,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    ) -> i32;
    pub(crate) fn GdipClosePathFigure(path: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipFillPath(
        graphics: *mut std::ffi::c_void,
        brush: *mut std::ffi::c_void,
        path: *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipDrawPath(
        graphics: *mut std::ffi::c_void,
        pen: *mut std::ffi::c_void,
        path: *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipDeletePath(path: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipDeleteBrush(brush: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipDeletePen(pen: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipDeleteGraphics(graphics: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipCreateFontFamilyFromName(
        name: *const u16,
        fontCollection: *mut std::ffi::c_void,
        fontFamily: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipDeleteFontFamily(fontFamily: *mut std::ffi::c_void) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipCreateFont(
        fontFamily: *mut std::ffi::c_void,
        emSize: f32,
        style: i32,
        unit: i32,
        font: *mut *mut std::ffi::c_void,
    ) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipDeleteFont(font: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipCreateStringFormat(
        formatFlags: i32,
        language: u16,
        format: *mut *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipDeleteStringFormat(format: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipSetStringFormatAlign(format: *mut std::ffi::c_void, align: i32) -> i32;
    pub(crate) fn GdipSetStringFormatLineAlign(format: *mut std::ffi::c_void, align: i32) -> i32;
    pub(crate) fn GdipAddPathString(
        path: *mut std::ffi::c_void,
        string: *const u16,
        length: i32,
        family: *mut std::ffi::c_void,
        style: i32,
        emSize: f32,
        layoutRect: *const GDIRectF,
        format: *mut std::ffi::c_void,
    ) -> i32;
    pub(crate) fn GdipTranslateWorldTransform(
        graphics: *mut std::ffi::c_void,
        dx: f32,
        dy: f32,
        order: i32,
    ) -> i32;
    pub(crate) fn GdipRotateWorldTransform(
        graphics: *mut std::ffi::c_void,
        angle: f32,
        order: i32,
    ) -> i32;
    #[allow(dead_code)]
    pub(crate) fn GdipResetWorldTransform(graphics: *mut std::ffi::c_void) -> i32;
    pub(crate) fn GdipDrawImageRect(
        graphics: *mut std::ffi::c_void,
        image: *mut std::ffi::c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[repr(C)]
pub(crate) struct GDIRectF {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

pub fn open_image_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title = to_wide_nul("Select Image (PSD, PDF, Camera RAW, PNG, JPG, ...)");
        // Double-null terminated filter string.
        let raw_pattern = crate::import_formats::raw_filter_pattern();
        let all_pattern = format!(
            "*.png;*.jpg;*.jpeg;*.webp;*.svg;*.heic;*.heif;*.bmp;*.tif;*.tiff;*.gif;*.ico;*.pdf;*.psd;{}",
            raw_pattern
        );
        let filter_text = format!(
            "All Supported Images ({all})\0{all}\0PDF Documents (*.pdf)\0*.pdf\0Photoshop Images (*.psd)\0*.psd\0Camera RAW ({raw})\0{raw}\0WebP Images (*.webp)\0*.webp\0SVG Vector Graphics (*.svg)\0*.svg\0HEIC/HEIF Photos (*.heic;*.heif)\0*.heic;*.heif\0PNG & JPEG (*.png;*.jpg;*.jpeg)\0*.png;*.jpg;*.jpeg\0TIFF Images (*.tif;*.tiff)\0*.tif;*.tiff\0All Files (*.*)\0*.*\0\0",
            all = all_pattern,
            raw = raw_pattern,
        );
        let filter: Vec<u16> = filter_text.encode_utf16().collect();

        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;

        let res = unsafe { GetOpenFileNameW(&mut ofn) };
        if res != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn open_pdf_file_dialog() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut file_buf = vec![0u16; DIALOG_FILE_BUF_LEN];
        let title = to_wide_nul("Import PDF Pages");
        let filter: Vec<u16> = "PDF Documents (*.pdf)\0*.pdf\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = active_window_hwnd();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OPEN_FLAGS;
        let res = unsafe { GetOpenFileNameW(&mut ofn) };
        if res != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path = String::from_utf16_lossy(&file_buf[..len]);
            if !path.is_empty() && std::path::Path::new(&path).exists() {
                return Some(path);
            }
        } else {
            report_commdlg_error();
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Zero-dependency BMP fallback (24/32bpp BI_RGB only). Validates the file header, DIB header
/// size, pixel offset, full pixel-data extent, and dimension limits before allocating.
pub fn parse_bmp_bytes(data: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    if data.len() < 54 || &data[0..2] != b"BM" {
        return None;
    }
    let offset = u32::from_le_bytes(data[10..14].try_into().ok()?) as usize;
    let dib_size = u32::from_le_bytes(data[14..18].try_into().ok()?) as usize;
    // Only BITMAPINFOHEADER (40) and later headers share the field layout used below.
    if dib_size < 40 || 14usize.checked_add(dib_size)? > data.len() {
        return None;
    }
    if offset < 14usize.checked_add(dib_size)? || offset > data.len() {
        return None;
    }
    let w_raw = i32::from_le_bytes(data[18..22].try_into().ok()?);
    let h_raw = i32::from_le_bytes(data[22..26].try_into().ok()?);
    let planes = u16::from_le_bytes(data[26..28].try_into().ok()?);
    let bpp = u16::from_le_bytes(data[28..30].try_into().ok()?) as usize;
    let comp = u32::from_le_bytes(data[30..34].try_into().ok()?);
    if w_raw <= 0 || h_raw == 0 || h_raw == i32::MIN || planes != 1 {
        return None;
    }
    if (bpp != 24 && bpp != 32) || comp != 0 {
        return None;
    }
    let w = w_raw as usize;
    let (h, top_down) = if h_raw < 0 {
        (h_raw.checked_neg()? as usize, true)
    } else {
        (h_raw as usize, false)
    };
    if !image_dims_within_limits(w, h) {
        return None;
    }

    let row_bytes = if bpp == 32 {
        w.checked_mul(4)?
    } else {
        w.checked_mul(24)?.div_ceil(32).checked_mul(4)?
    };
    let required = h.checked_mul(row_bytes)?;
    let end = offset.checked_add(required)?;
    if end > data.len() {
        return None;
    }
    let pixel_count = w.checked_mul(h)?.checked_mul(4)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(pixel_count).ok()?;
    rgba.resize(pixel_count, 255u8);

    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y };
        let row_start = offset + src_y * row_bytes;
        for x in 0..w {
            let dst_idx = (y * w + x) * 4;
            if bpp == 24 {
                let px = row_start + x * 3;
                rgba[dst_idx] = data[px + 2];
                rgba[dst_idx + 1] = data[px + 1];
                rgba[dst_idx + 2] = data[px];
                rgba[dst_idx + 3] = 255;
            } else {
                let px = row_start + x * 4;
                rgba[dst_idx] = data[px + 2];
                rgba[dst_idx + 1] = data[px + 1];
                rgba[dst_idx + 2] = data[px];
                rgba[dst_idx + 3] = data[px + 3];
            }
        }
    }
    Some((w, h, rgba))
}

pub fn downsample_rgba_if_needed(
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    max_dim: usize,
) -> (usize, usize, Vec<u8>) {
    if w <= max_dim && h <= max_dim {
        return (w, h, rgba);
    }
    let scale = (max_dim as f32 / w as f32).min(max_dim as f32 / h as f32);
    let new_w = ((w as f32 * scale).round() as usize).max(1);
    let new_h = ((h as f32 * scale).round() as usize).max(1);
    let mut new_rgba = vec![0u8; new_w * new_h * 4];

    for ny in 0..new_h {
        let sy = ((ny as f32 / scale).floor() as usize).min(h - 1);
        for nx in 0..new_w {
            let sx = ((nx as f32 / scale).floor() as usize).min(w - 1);
            let src_idx = (sy * w + sx) * 4;
            let dst_idx = (ny * new_w + nx) * 4;
            new_rgba[dst_idx..dst_idx + 4].copy_from_slice(&rgba[src_idx..src_idx + 4]);
        }
    }
    (new_w, new_h, new_rgba)
}

pub fn apply_color_mode_to_pixels(rgba: &mut [u8], mode: ImageColorMode) {
    match mode {
        ImageColorMode::Original => {}
        ImageColorMode::Grayscale => {
            for chunk in rgba.as_chunks_mut::<4>().0 {
                let r = chunk[0] as u32;
                let g = chunk[1] as u32;
                let b = chunk[2] as u32;
                let lum = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
                chunk[0] = lum;
                chunk[1] = lum;
                chunk[2] = lum;
            }
        }
        ImageColorMode::BlackAndWhite => {
            for chunk in rgba.as_chunks_mut::<4>().0 {
                let r = chunk[0] as u32;
                let g = chunk[1] as u32;
                let b = chunk[2] as u32;
                let lum = (r * 77 + g * 150 + b * 29) >> 8;
                let bw = if lum >= 128 { 255 } else { 0 };
                chunk[0] = bw;
                chunk[1] = bw;
                chunk[2] = bw;
            }
        }
        ImageColorMode::WashoutWatermark => {
            for chunk in rgba.as_chunks_mut::<4>().0 {
                chunk[0] = (((chunk[0] as u32 * 77) >> 8) + 178).min(255) as u8;
                chunk[1] = (((chunk[1] as u32 * 77) >> 8) + 178).min(255) as u8;
                chunk[2] = (((chunk[2] as u32 * 77) >> 8) + 178).min(255) as u8;
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod wic {
    use std::ffi::c_void;

    pub const CLSID_WIC_IMAGING_FACTORY: [u8; 16] = [
        0xe8, 0x06, 0x7d, 0x31, 0x24, 0x5f, 0x3d, 0x43, 0xbd, 0xf7, 0x79, 0xce, 0x68, 0xd8, 0xab,
        0xc2,
    ];
    // IID_IWICImagingFactory = {EC5EC8A9-C395-4314-9C77-54D7A935FF70} (wincodec.h)
    pub const IID_IWIC_IMAGING_FACTORY: [u8; 16] = [
        0xa9, 0xc8, 0x5e, 0xec, 0x95, 0xc3, 0x14, 0x43, 0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff,
        0x70,
    ];
    // GUID_WICPixelFormat32bppRGBA = {F5C7AD2D-6A8D-43DD-A7A8-A29935261AE9} (wincodec.h)
    pub const GUID_WIC_PIXEL_FORMAT_32BPP_RGBA: [u8; 16] = [
        0x2d, 0xad, 0xc7, 0xf5, 0x8d, 0x6a, 0xdd, 0x43, 0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a,
        0xe9,
    ];

    #[repr(C)]
    pub struct IUnknownReleaseOnly {
        pub query_interface: usize,
        pub add_ref: usize,
        pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    pub struct IWICImagingFactoryVtbl {
        pub query_interface: usize,
        pub add_ref: usize,
        pub release: unsafe extern "system" fn(*mut c_void) -> u32,
        pub create_decoder_from_filename: unsafe extern "system" fn(
            *mut c_void,
            *const u16,
            *const c_void,
            u32,
            u32,
            *mut *mut c_void,
        ) -> i32,
        pub create_decoder_from_stream: usize,
        pub create_decoder_from_file_handle: usize,
        pub create_component_info: usize,
        pub create_decoder: usize,
        pub create_encoder: usize,
        pub create_palette: usize,
        pub create_format_converter:
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    pub struct IWICBitmapDecoderVtbl {
        pub query_interface: usize,
        pub add_ref: usize,
        pub release: unsafe extern "system" fn(*mut c_void) -> u32,
        pub query_capability: usize,
        pub initialize: usize,
        pub get_container_format: usize,
        pub get_decoder_info: usize,
        pub copy_palette: usize,
        pub get_metadata_query_reader: usize,
        pub get_preview: usize,
        pub get_color_contexts: usize,
        pub get_thumbnail: usize,
        pub get_frame_count: usize,
        pub get_frame: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    pub struct IWICFormatConverterVtbl {
        pub query_interface: usize,
        pub add_ref: usize,
        pub release: unsafe extern "system" fn(*mut c_void) -> u32,
        pub get_size: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32,
        pub get_pixel_format: usize,
        pub get_resolution: usize,
        pub copy_palette: usize,
        pub copy_pixels:
            unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> i32,
        pub initialize: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const u8,
            u32,
            *const c_void,
            f64,
            u32,
        ) -> i32,
    }

    /// Releases any COM interface pointer (Release is at vtable index 2 for all of them).
    pub unsafe fn release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        let vtbl = *(obj as *mut *mut IUnknownReleaseOnly);
        let _ = ((*vtbl).release)(obj);
    }

    #[link(name = "ole32")]
    extern "system" {
        pub fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: u32) -> i32;
        pub fn CoUninitialize();
        pub fn CoCreateInstance(
            rclsid: *const u8,
            pUnkOuter: *mut c_void,
            dwClsContext: u32,
            riid: *const u8,
            ppv: *mut *mut c_void,
        ) -> i32;
    }
}

/// Shared system font database for SVG `<text>` rendering. Loaded once on first SVG use.
fn svg_fontdb() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static SVG_FONTDB: std::sync::OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> =
        std::sync::OnceLock::new();
    SVG_FONTDB
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            std::sync::Arc::new(db)
        })
        .clone()
}

/// SVG renderer with explicit base directory. Local/UNC file hrefs are rejected: the usvg
/// resolver only permits `data:` URIs, preventing untrusted SVGs from reading local files.
fn render_svg_to_rgba_with_base(
    data: &[u8],
    base_dir: Option<&std::path::Path>,
) -> Option<(usize, usize, Vec<u8>)> {
    let opt = resvg::usvg::Options {
        resources_dir: base_dir.map(|p| p.to_path_buf()),
        fontdb: svg_fontdb(),
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: resvg::usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_href: &str, _opts: &resvg::usvg::Options| {
                None::<resvg::usvg::ImageKind>
            }),
        },
        ..Default::default()
    };

    let rtree = resvg::usvg::Tree::from_data(data, &opt).ok()?;
    let size = rtree.size();
    if !size.width().is_finite()
        || !size.height().is_finite()
        || size.width() <= 0.0
        || size.height() <= 0.0
    {
        return None;
    }
    let sz = size.to_int_size();
    let base_w = sz.width().max(1);
    let base_h = sz.height().max(1);

    // Always downscale oversized SVGs (2048px target max edge); upscale small ones by at most 4x.
    let max_edge = base_w.max(base_h) as f32;
    let target_scale = (2048.0_f32 / max_edge).min(4.0);
    let target_w =
        (((base_w as f32) * target_scale).round().max(1.0) as u32).clamp(1, MAX_SVG_EDGE);
    let target_h =
        (((base_h as f32) * target_scale).round().max(1.0) as u32).clamp(1, MAX_SVG_EDGE);
    if target_w as u64 * target_h as u64 > MAX_SVG_PIXELS {
        return None;
    }

    // Map the SVG's intrinsic size exactly onto the target pixmap (also handles clamping).
    let sx = target_w as f32 / base_w as f32;
    let sy = target_h as f32 / base_h as f32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h)?;
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&rtree, transform, &mut pixmap.as_mut());

    // Convert tiny-skia premultiplied RGBA into egui's unmultiplied RGBA.
    let mut rgba = pixmap.take();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let a = pixel[3] as u32;
        if a > 0 && a < 255 {
            pixel[0] = ((pixel[0] as u32 * 255) / a).min(255) as u8;
            pixel[1] = ((pixel[1] as u32 * 255) / a).min(255) as u8;
            pixel[2] = ((pixel[2] as u32 * 255) / a).min(255) as u8;
        }
    }
    Some((target_w as usize, target_h as usize, rgba))
}

/// High-Performance Vector SVG Rasterizer via resvg (Pure Rust). Output is capped at 4096px
/// edge/20MP (default ≤2048px); `data:` URIs are allowed, local/UNC hrefs are not.
pub fn render_svg_to_rgba(data: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    render_svg_to_rgba_with_base(data, None)
}

/// Native Windows Imaging Component (WIC) Hardware Decoder (HEIC, HEIF, RAW, System Codecs)
#[cfg(target_os = "windows")]
pub fn decode_windows_wic(path: &str) -> Option<(usize, usize, Vec<u8>)> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().collect();
    wide.push(0);

    unsafe {
        // CoInitializeEx returns S_OK/S_FALSE when this call owns an initialization that must be
        // paired with CoUninitialize. RPC_E_CHANGED_MODE means COM is already initialized on this
        // thread (e.g. as STA by the shell) and must not be uninitialized here.
        let co_hr = wic::CoInitializeEx(std::ptr::null_mut(), 0);
        let needs_uninit = co_hr == 0 || co_hr == 1;
        let result = (|| -> Option<(usize, usize, Vec<u8>)> {
            let mut factory_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if wic::CoCreateInstance(
                wic::CLSID_WIC_IMAGING_FACTORY.as_ptr(),
                std::ptr::null_mut(),
                1,
                wic::IID_IWIC_IMAGING_FACTORY.as_ptr(),
                &mut factory_ptr,
            ) != 0
                || factory_ptr.is_null()
            {
                return None;
            }

            let factory_vtbl = *(factory_ptr as *mut *mut wic::IWICImagingFactoryVtbl);
            let mut decoder_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = ((*factory_vtbl).create_decoder_from_filename)(
                factory_ptr,
                wide.as_ptr(),
                std::ptr::null(),
                0x8000_0000, // GENERIC_READ
                0,           // WICDecodeMetadataCacheOnDemand
                &mut decoder_ptr,
            );
            if hr != 0 || decoder_ptr.is_null() {
                wic::release(factory_ptr);
                return None;
            }

            let decoder_vtbl = *(decoder_ptr as *mut *mut wic::IWICBitmapDecoderVtbl);
            let mut frame_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if ((*decoder_vtbl).get_frame)(decoder_ptr, 0, &mut frame_ptr) != 0
                || frame_ptr.is_null()
            {
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }

            let mut converter_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if ((*factory_vtbl).create_format_converter)(factory_ptr, &mut converter_ptr) != 0
                || converter_ptr.is_null()
            {
                wic::release(frame_ptr);
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }

            let converter_vtbl = *(converter_ptr as *mut *mut wic::IWICFormatConverterVtbl);
            let hr = ((*converter_vtbl).initialize)(
                converter_ptr,
                frame_ptr,
                wic::GUID_WIC_PIXEL_FORMAT_32BPP_RGBA.as_ptr(),
                0,
                std::ptr::null(),
                0.0,
                0,
            );
            if hr != 0 {
                wic::release(converter_ptr);
                wic::release(frame_ptr);
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }

            let mut width: u32 = 0;
            let mut height: u32 = 0;
            if ((*converter_vtbl).get_size)(converter_ptr, &mut width, &mut height) != 0
                || width == 0
                || height == 0
            {
                wic::release(converter_ptr);
                wic::release(frame_ptr);
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }

            let w = width as usize;
            let h = height as usize;
            if !image_dims_within_limits(w, h) {
                wic::release(converter_ptr);
                wic::release(frame_ptr);
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }
            // Check for u32 truncation before calling CopyPixels.
            let stride = match u32::try_from(w.checked_mul(4)?) {
                Ok(v) => v,
                Err(_) => {
                    wic::release(converter_ptr);
                    wic::release(frame_ptr);
                    wic::release(decoder_ptr);
                    wic::release(factory_ptr);
                    return None;
                }
            };
            let total_bytes = match u32::try_from(w.checked_mul(h)?.checked_mul(4)?) {
                Ok(v) => v,
                Err(_) => {
                    wic::release(converter_ptr);
                    wic::release(frame_ptr);
                    wic::release(decoder_ptr);
                    wic::release(factory_ptr);
                    return None;
                }
            };
            let mut rgba: Vec<u8> = Vec::new();
            if rgba.try_reserve_exact(total_bytes as usize).is_err() {
                wic::release(converter_ptr);
                wic::release(frame_ptr);
                wic::release(decoder_ptr);
                wic::release(factory_ptr);
                return None;
            }
            rgba.resize(total_bytes as usize, 0u8);

            let hr = ((*converter_vtbl).copy_pixels)(
                converter_ptr,
                std::ptr::null(),
                stride,
                total_bytes,
                rgba.as_mut_ptr(),
            );

            wic::release(converter_ptr);
            wic::release(frame_ptr);
            wic::release(decoder_ptr);
            wic::release(factory_ptr);

            if hr == 0 {
                Some((w, h, rgba))
            } else {
                None
            }
        })();
        if needs_uninit {
            wic::CoUninitialize();
        }
        result
    }
}

/// High-Performance Win32 GDI+ Fallback Decoder
#[cfg(target_os = "windows")]
pub fn decode_windows_gdiplus(path: &str) -> Option<(usize, usize, Vec<u8>)> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().collect();
    wide.push(0);

    if !ensure_gdiplus_started() {
        return None;
    }
    unsafe {
        let mut bitmap: *mut std::ffi::c_void = std::ptr::null_mut();
        if GdipCreateBitmapFromFile(wide.as_ptr(), &mut bitmap) == 0 && !bitmap.is_null() {
            let mut w: u32 = 0;
            let mut h: u32 = 0;
            GdipGetImageWidth(bitmap, &mut w);
            GdipGetImageHeight(bitmap, &mut h);

            if w > 0 && h > 0 {
                let width = w as usize;
                let height = h as usize;
                if !image_dims_within_limits(width, height) {
                    GdipDisposeImage(bitmap);
                    return None;
                }
                let rect = GDIRect {
                    x: 0,
                    y: 0,
                    width: w as i32,
                    height: h as i32,
                };

                let mut bdata = BitmapData {
                    width: 0,
                    height: 0,
                    stride: 0,
                    pixel_format: 0,
                    scan0: std::ptr::null_mut(),
                    reserved: 0,
                };

                let pixel_format_32bpp_argb = 0x0026200A;
                if GdipBitmapLockBits(bitmap, &rect, 1, pixel_format_32bpp_argb, &mut bdata) == 0
                    && !bdata.scan0.is_null()
                {
                    let stride = bdata.stride as isize;
                    // Reject nonsensical negative/too-small strides before pointer arithmetic.
                    if stride < 0 || (stride as usize) < width.saturating_mul(4) {
                        GdipBitmapUnlockBits(bitmap, &mut bdata);
                        GdipDisposeImage(bitmap);
                        return None;
                    }
                    let pixel_count = width.checked_mul(height)?.checked_mul(4)?;
                    let mut rgba: Vec<u8> = Vec::new();
                    if rgba.try_reserve_exact(pixel_count).is_err() {
                        GdipBitmapUnlockBits(bitmap, &mut bdata);
                        GdipDisposeImage(bitmap);
                        return None;
                    }

                    for y in 0..height {
                        let row_ptr = bdata.scan0.offset((y as isize) * stride);
                        for x in 0..width {
                            let px_ptr = row_ptr.add(x * 4);
                            let b = *px_ptr;
                            let g = *px_ptr.add(1);
                            let r = *px_ptr.add(2);
                            let a = *px_ptr.add(3);
                            rgba.push(r);
                            rgba.push(g);
                            rgba.push(b);
                            rgba.push(a);
                        }
                    }

                    GdipBitmapUnlockBits(bitmap, &mut bdata);
                    GdipDisposeImage(bitmap);
                    return Some((width, height, rgba));
                }
            }
            GdipDisposeImage(bitmap);
        }
    }
    None
}

pub fn calculate_effective_dpi(
    orig_w: usize,
    orig_h: usize,
    frame_w: f32,
    frame_h: f32,
    crop: &ImageCrop,
) -> u32 {
    let crop_l = crop.left.clamp(0.0, 0.90);
    let crop_r = crop.right.clamp(0.0, 0.90);
    let crop_t = crop.top.clamp(0.0, 0.90);
    let crop_b = crop.bottom.clamp(0.0, 0.90);
    let cropped_w = (orig_w as f32 * (1.0 - crop_l - crop_r).max(0.05)).max(1.0);
    let cropped_h = (orig_h as f32 * (1.0 - crop_t - crop_b).max(0.05)).max(1.0);
    let in_w = (frame_w / POINTS_PER_INCH).max(0.01);
    let in_h = (frame_h / POINTS_PER_INCH).max(0.01);
    let dpi_x = cropped_w / in_w;
    let dpi_y = cropped_h / in_h;
    (dpi_x.min(dpi_y).round() as u32).max(1)
}

/// Returns true when an EXIF orientation rotates the image by 90/270 degrees, which swaps the
/// reported width and height.
fn orientation_swaps_axes(o: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation;
    matches!(
        o,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Decodes an in-memory image with the `image` crate, applies EXIF orientation (JPEG/TIFF/WebP),
/// and enforces dimension/allocation limits. Returns straight-alpha RGBA.
fn decode_image_with_orientation(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    if bytes.is_empty() {
        return None;
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (dw, dh) = decoder.dimensions();
    if !image_dims_within_limits(dw as usize, dh as usize) {
        return None;
    }
    // Mirror ImageReader::decode's allocation guard (max_alloc = 512 MiB by default).
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes()).ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let (w, h) = (w as usize, h as usize);
    if !image_dims_within_limits(w, h) {
        return None;
    }
    Some((w, h, rgba.into_raw()))
}

/// Fast dimension probe for image files. Reads only headers/EXIF for raster formats; falls back
/// to a full decode for formats the `image` crate cannot probe (SVG, HEIC/HEIF, ICO, ...).
/// Applies EXIF orientation so the returned dimensions match `load_image_bytes`.
pub fn probe_image_dimensions(path: &str) -> Option<(usize, usize)> {
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_FILE_BYTES {
        return None;
    }

    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if crate::import_formats::is_psd_path(p) {
        return crate::import_formats::probe_psd_dimensions(p);
    }
    if crate::import_formats::is_pdf_path(p) {
        return crate::import_formats::probe_pdf_dimensions(p);
    }
    if crate::import_formats::is_raw_path(p) {
        return crate::import_formats::probe_raw_dimensions(p);
    }
    if ext != "svg" {
        if let Ok(reader) = image::ImageReader::open(p) {
            if let Ok(reader) = reader.with_guessed_format() {
                if let Ok(mut decoder) = reader.into_decoder() {
                    let (w, h) = decoder.dimensions();
                    let orientation = decoder
                        .orientation()
                        .unwrap_or(image::metadata::Orientation::NoTransforms);
                    let (w, h) = if orientation_swaps_axes(orientation) {
                        (h as usize, w as usize)
                    } else {
                        (w as usize, h as usize)
                    };
                    if image_dims_within_limits(w, h) {
                        return Some((w, h));
                    }
                    return None;
                }
            }
        }
    }
    load_image_bytes(path).map(|(w, h, _)| (w, h))
}

/// Reads source resolution metadata from a PNG (`pHYs`), JPEG (`JFIF` APP0 or EXIF APP1) or
/// TIFF (XResolution/YResolution/ResolutionUnit). Returns one scalar DPI for both axes (the
/// smaller valid axis when both are present); values outside 10..=2400 DPI are ignored. `None`
/// means no usable metadata and callers should use the 96-DPI fallback. Only the first 4 MiB of
/// the source is scanned, which covers normal metadata while bounding import work.
pub(crate) fn source_image_dpi(path: &str) -> Option<f32> {
    let p = std::path::Path::new(path);
    if crate::import_formats::is_pdf_path(p) {
        return Some(crate::import_formats::PDF_IMPORT_DPI);
    }
    if crate::import_formats::is_psd_path(p) || crate::import_formats::is_raw_path(p) {
        return Some(crate::import_formats::OTHER_IMPORT_DPI);
    }
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_SOURCE_METADATA_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    source_dpi_from_bytes(&bytes)
}

fn source_dpi_axis(value: f32) -> Option<f32> {
    (value.is_finite() && (10.0_f32..=2400.0_f32).contains(&value)).then_some(value)
}

fn source_dpi_scalar(x: Option<f32>, y: Option<f32>) -> Option<f32> {
    match (x.and_then(source_dpi_axis), y.and_then(source_dpi_axis)) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn source_dpi_from_bytes(bytes: &[u8]) -> Option<f32> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_source_dpi(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg_source_dpi(bytes)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        tiff_source_dpi(bytes)
    } else {
        None
    }
}

fn png_source_dpi(bytes: &[u8]) -> Option<f32> {
    let mut cursor = 8usize;
    while cursor.checked_add(8)? <= bytes.len() {
        let length = png_u32_be(bytes, cursor)? as usize;
        let chunk_type = bytes.get(cursor + 4..cursor + 8)?;
        let data_start = cursor.checked_add(8)?;
        if chunk_type == b"pHYs" {
            if length < 9 || data_start.checked_add(9)? > bytes.len() {
                return None;
            }
            let x = png_u32_be(bytes, data_start)? as f32 * 0.0254_f32;
            let y = png_u32_be(bytes, data_start + 4)? as f32 * 0.0254_f32;
            if bytes[data_start + 8] != 1 {
                return None;
            }
            return source_dpi_scalar(Some(x), Some(y));
        }
        if chunk_type == b"IDAT" || chunk_type == b"IEND" {
            break;
        }
        let next = data_start.checked_add(length)?.checked_add(4)?;
        if next > bytes.len() {
            break;
        }
        cursor = next;
    }
    None
}

fn png_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let raw: [u8; 4] = bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(raw))
}

fn jpeg_source_dpi(bytes: &[u8]) -> Option<f32> {
    if bytes.len() < 2 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut cursor = 2usize;
    let mut jfif = None;
    let mut exif = None;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] != 0xFF {
            cursor += 1;
            continue;
        }
        while cursor < bytes.len() && bytes[cursor] == 0xFF {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        let marker = bytes[cursor];
        cursor += 1;
        match marker {
            0xD8 => continue,
            0x01 | 0xD0..=0xD7 => continue,
            0xD9 | 0xDA => break,
            _ => {}
        }
        let Some(length_bytes) = bytes.get(cursor..cursor.checked_add(2)?) else {
            break;
        };
        let segment_length = u16::from_be_bytes([length_bytes[0], length_bytes[1]]) as usize;
        if segment_length < 2 {
            break;
        }
        let Some(segment_end) = cursor.checked_add(segment_length) else {
            break;
        };
        if segment_end > bytes.len() {
            break;
        }
        let payload = &bytes[cursor + 2..segment_end];
        if marker == 0xE0 && jfif.is_none() {
            jfif = jfif_source_dpi(payload);
        } else if marker == 0xE1 && exif.is_none() {
            exif = exif_source_dpi(payload);
        }
        cursor = segment_end;
    }
    exif.or(jfif)
}

fn jfif_source_dpi(payload: &[u8]) -> Option<f32> {
    if payload.len() < 14 || !payload.starts_with(b"JFIF\0") {
        return None;
    }
    let factor = match payload[7] {
        1 => 1.0_f32,
        2 => 2.54_f32,
        _ => return None,
    };
    let x = u16::from_be_bytes([payload[8], payload[9]]) as f32 * factor;
    let y = u16::from_be_bytes([payload[10], payload[11]]) as f32 * factor;
    source_dpi_scalar(Some(x), Some(y))
}

fn exif_source_dpi(payload: &[u8]) -> Option<f32> {
    let tiff = payload.strip_prefix(b"Exif\0\0")?;
    tiff_source_dpi(tiff)
}

fn tiff_source_dpi(bytes: &[u8]) -> Option<f32> {
    if bytes.len() < 8 {
        return None;
    }
    let little = match &bytes[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    if tiff_u16(bytes, 2, little)? != 42 {
        return None;
    }
    let ifd = tiff_u32(bytes, 4, little)? as usize;
    let count = tiff_u16(bytes, ifd, little)? as usize;
    let entry_base = ifd.checked_add(2)?;
    let mut x = None;
    let mut y = None;
    let mut unit = None;
    for index in 0..count.min(4096) {
        let Some(entry) = entry_base.checked_add(index.checked_mul(12)?) else {
            break;
        };
        let Some(tag) = tiff_u16(bytes, entry, little) else {
            break;
        };
        let Some(value_type) = tiff_u16(bytes, entry + 2, little) else {
            break;
        };
        let Some(value_count) = tiff_u32(bytes, entry + 4, little) else {
            break;
        };
        if value_count != 1 {
            continue;
        }
        let value_field = entry + 8;
        match tag {
            282 | 283 => {
                let value = match value_type {
                    5 => {
                        let Some(offset) = tiff_u32(bytes, value_field, little) else {
                            continue;
                        };
                        let Some(numerator) = tiff_u32(bytes, offset as usize, little) else {
                            continue;
                        };
                        let Some(denominator) = tiff_u32(bytes, offset as usize + 4, little) else {
                            continue;
                        };
                        if denominator == 0 {
                            continue;
                        }
                        numerator as f32 / denominator as f32
                    }
                    4 => {
                        let Some(value) = tiff_u32(bytes, value_field, little) else {
                            continue;
                        };
                        value as f32
                    }
                    _ => continue,
                };
                if tag == 282 {
                    x = Some(value);
                } else {
                    y = Some(value);
                }
            }
            296 => {
                unit = match value_type {
                    3 => tiff_u16(bytes, value_field, little).map(u32::from),
                    4 => tiff_u32(bytes, value_field, little),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    let factor = match unit.unwrap_or(2) {
        2 => 1.0_f32,
        3 => 2.54_f32,
        _ => return None,
    };
    source_dpi_scalar(x.map(|value| value * factor), y.map(|value| value * factor))
}

fn tiff_u16(bytes: &[u8], offset: usize, little: bool) -> Option<u16> {
    let raw: [u8; 2] = bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?;
    Some(if little {
        u16::from_le_bytes(raw)
    } else {
        u16::from_be_bytes(raw)
    })
}

fn tiff_u32(bytes: &[u8], offset: usize, little: bool) -> Option<u32> {
    let raw: [u8; 4] = bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(if little {
        u32::from_le_bytes(raw)
    } else {
        u32::from_be_bytes(raw)
    })
}

/// Universal Multi-Format Image Loader: SVG, WebP, HEIC/HEIF, PNG, JPEG, TIFF, BMP, GIF.
/// Returns None on any decode failure (no placeholder fallback). EXIF orientation is applied for
/// formats decoded by the `image` crate (JPEG/TIFF/WebP); WIC/GDI+ fallbacks return pixels as-is.
pub fn load_image_bytes(path: &str) -> Option<(usize, usize, Vec<u8>)> {
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_FILE_BYTES {
        return None;
    }

    let file_bytes = std::fs::read(p).ok()?;
    if file_bytes.is_empty() {
        return None;
    }

    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. Vector SVG rendering via resvg (data: hrefs only; local/UNC files blocked).
    if ext == "svg" || file_bytes.starts_with(b"<svg") || file_bytes.starts_with(b"<?xml") {
        if let Some(res) = render_svg_to_rgba_with_base(&file_bytes, p.parent()) {
            if image_dims_within_limits(res.0, res.1) {
                return Some(res);
            }
        }
    }

    // 2. Flattened PSD, PDF, and bundled camera RAW import.
    if crate::import_formats::is_pdf_path(p) {
        return crate::import_formats::load_pdf_rgba(file_bytes)
            .filter(|res| image_dims_within_limits(res.0, res.1));
    }
    if crate::import_formats::is_psd_path(p) {
        if let Some(res) = crate::import_formats::load_psd_rgba(&file_bytes) {
            if image_dims_within_limits(res.0, res.1) {
                return Some(res);
            }
        }
    }
    if crate::import_formats::is_raw_path(p) {
        if let Some(res) = crate::import_formats::load_raw_rgba(&file_bytes) {
            if image_dims_within_limits(res.0, res.1) {
                return Some(res);
            }
        }
    }

    // 3. Raster decoding via the `image` crate (WebP, PNG, JPEG, TIFF, BMP, GIF), with EXIF
    //    orientation and allocation/dimension limits.
    if let Some(res) = decode_image_with_orientation(&file_bytes) {
        return Some(res);
    }

    // 4. Native Windows WIC decoding (HEIC, HEIF, RAW, and installed system codecs).
    #[cfg(target_os = "windows")]
    {
        if let Some(res) = decode_windows_wic(path) {
            if image_dims_within_limits(res.0, res.1) {
                return Some(res);
            }
        }
    }

    // 5. Windows GDI+ fallback (JPEG, PNG, BMP, GIF, TIFF, ICO, ...).
    #[cfg(target_os = "windows")]
    {
        if let Some(res) = decode_windows_gdiplus(path) {
            if image_dims_within_limits(res.0, res.1) {
                return Some(res);
            }
        }
    }

    // 6. Direct zero-dependency BMP fallback (validated 24/32bpp BI_RGB only).
    if let Some(res) = parse_bmp_bytes(&file_bytes) {
        if image_dims_within_limits(res.0, res.1) {
            return Some(res);
        }
    }

    None
}

// ============================================================================
// AI ONNX PORTRAIT MATTING (ID PHOTO BACKGROUND REMOVER — ONNX Runtime via `ort`)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdBackdrop {
    Transparent,
    White,
    Blue,
    Red,
}

impl IdBackdrop {
    pub fn label(self) -> &'static str {
        match self {
            Self::Transparent => "Transparent",
            Self::White => "Pure White",
            Self::Blue => "Studio Blue",
            Self::Red => "ID Red",
        }
    }

    pub fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::Transparent => None,
            Self::White => Some([255, 255, 255]),
            Self::Blue => Some([29, 95, 167]),
            Self::Red => Some([200, 30, 43]),
        }
    }
}

const EMBEDDED_U2NETP_ONNX: &[u8] = include_bytes!("../models/u2netp.onnx");

/// Shared ORT environment + u2netp session. The first caller (UI action, background job, or
/// diagnostics) initializes it; failures are cached so repeated attempts do not re-download or
/// re-parse the model.
static ORT_SESSION: std::sync::OnceLock<Result<std::sync::Mutex<ort::session::Session>, String>> =
    std::sync::OnceLock::new();

fn ort_session_mutex() -> Result<&'static std::sync::Mutex<ort::session::Session>, String> {
    let cell = ORT_SESSION.get_or_init(|| {
        let env = ort::init()
            .build()
            .map_err(|e| format!("ORT env error: {}", e))?;
        let sess = ort::session::Session::builder(&env)
            .map_err(|e| format!("ORT builder error: {}", e))?
            .commit_from_memory(EMBEDDED_U2NETP_ONNX)
            .map_err(|e| format!("ORT model load error: {}", e))?;
        Ok(std::sync::Mutex::new(sess))
    });
    cell.as_ref().map_err(|e| e.clone())
}

/// Size of the embedded u2netp.onnx model in bytes.
pub fn onnx_model_bytes() -> usize {
    EMBEDDED_U2NETP_ONNX.len()
}

/// Reports ONNX Runtime status without running inference. The first call initializes the ORT
/// environment and loads the embedded model (shared with background removal); if another job is
/// using the session, reports it as busy instead of blocking.
pub fn onnx_runtime_status() -> String {
    let already_initialized = ORT_SESSION.get().is_some();
    match ort_session_mutex() {
        Ok(mutex) => {
            let lock_state = match mutex.try_lock() {
                Ok(_) => "session available",
                Err(std::sync::TryLockError::WouldBlock) => "session busy (in use by another job)",
                Err(std::sync::TryLockError::Poisoned(_)) => "session lock poisoned",
            };
            format!(
                "ready - ONNX Runtime CPU session loaded (embedded u2netp.onnx, {} bytes; {}; {})",
                EMBEDDED_U2NETP_ONNX.len(),
                if already_initialized {
                    "already initialized"
                } else {
                    "initialized by diagnostics"
                },
                lock_state
            )
        }
        Err(e) => format!("unavailable - {}", e),
    }
}

/// Removes the background of `image_path` with the embedded u2netp model. `cancel` is polled
/// before/after heavy stages and periodically during input preparation and compositing; when set,
/// the function returns `Err("Cancelled")` and removes any partial output. Safe to call from a
/// background worker thread (the ORT session is serialized behind a mutex).
pub fn remove_background_onnx_with_cancel(
    image_path: &str,
    backdrop: IdBackdrop,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<String, String> {
    use ort::value::Tensor;
    use std::sync::atomic::Ordering;

    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let log_err = |stage: &str, msg: String| -> String {
        let full = format!("{}: {}", stage, msg);
        let _ = std::fs::write(app_data_path("oxide_bg_error.log"), &full);
        full
    };

    let (orig_w, orig_h, rgba) = load_image_bytes(image_path)
        .ok_or_else(|| format!("Could not load image: {}", image_path))?;
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let src_img = image::RgbaImage::from_raw(orig_w as u32, orig_h as u32, rgba)
        .ok_or_else(|| "Invalid RGBA image buffer".to_string())?;

    const NET_SZ: usize = 320;
    let resized = image::imageops::resize(
        &src_img,
        NET_SZ as u32,
        NET_SZ as u32,
        image::imageops::FilterType::Triangle,
    );
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let session_mutex = ort_session_mutex().map_err(|e| log_err("ORT session init", e))?;
    if cancelled() {
        return Err("Cancelled".to_string());
    }
    let mut session = session_mutex
        .lock()
        .map_err(|e| log_err("ORT session lock error", e.to_string()))?;

    let mean = [0.485_f32, 0.456_f32, 0.406_f32];
    let std_dev = [0.229_f32, 0.224_f32, 0.225_f32];
    let mut input_data = vec![0.0_f32; 3 * NET_SZ * NET_SZ];
    for c in 0..3 {
        let c_off = c * NET_SZ * NET_SZ;
        for y in 0..NET_SZ {
            if y % 32 == 0 && cancelled() {
                return Err("Cancelled".to_string());
            }
            let row_off = c_off + y * NET_SZ;
            for x in 0..NET_SZ {
                let px = resized.get_pixel(x as u32, y as u32);
                input_data[row_off + x] = ((px[c] as f32 / 255.0_f32) - mean[c]) / std_dev[c];
            }
        }
    }

    let input_tensor = Tensor::from_array(([1usize, 3, NET_SZ, NET_SZ], input_data))
        .map_err(|e| log_err("ORT tensor error", e.to_string()))?;

    if cancelled() {
        return Err("Cancelled".to_string());
    }
    // ORT's synchronous run is not interruptible; cancellation is checked before and after it.
    let outputs = session
        .run(ort::inputs![input_tensor])
        .map_err(|e| log_err("ORT inference error", e.to_string()))?;
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let (_shape, matte_slice) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| log_err("ORT output decode error", e.to_string()))?;

    if matte_slice.len() < NET_SZ * NET_SZ {
        return Err("Unexpected ONNX matte output dimensions".to_string());
    }

    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &v in &matte_slice[..NET_SZ * NET_SZ] {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    let denom = (max_v - min_v).max(1e-6_f32);

    let mut small_mask = image::GrayImage::new(NET_SZ as u32, NET_SZ as u32);
    for (i, &v) in matte_slice[..NET_SZ * NET_SZ].iter().enumerate() {
        if i % 4096 == 0 && cancelled() {
            return Err("Cancelled".to_string());
        }
        let norm = ((v - min_v) / denom).clamp(0.0_f32, 1.0_f32);
        let sharpened = ((norm - 0.08_f32) / 0.84_f32).clamp(0.0_f32, 1.0_f32);
        let x = (i % NET_SZ) as u32;
        let y = (i / NET_SZ) as u32;
        small_mask.put_pixel(x, y, image::Luma([(sharpened * 255.0_f32).round() as u8]));
    }
    // Release the ORT outputs/session before the potentially long full-resolution composite so
    // diagnostics (try_lock) or a later job are not blocked behind this one.
    drop(outputs);
    drop(session);
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let full_mask = image::imageops::resize(
        &small_mask,
        orig_w as u32,
        orig_h as u32,
        image::imageops::FilterType::Triangle,
    );
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let mut out_img = image::RgbaImage::new(orig_w as u32, orig_h as u32);
    let bg_rgb = backdrop.rgb();
    for y in 0..orig_h as u32 {
        if y % 64 == 0 && cancelled() {
            return Err("Cancelled".to_string());
        }
        for x in 0..orig_w as u32 {
            let fg = src_img.get_pixel(x, y);
            let a = (full_mask.get_pixel(x, y)[0] as f32 / 255.0_f32) * (fg[3] as f32 / 255.0_f32);
            if let Some(bg) = bg_rgb {
                let r = (fg[0] as f32 * a + bg[0] as f32 * (1.0_f32 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = (fg[1] as f32 * a + bg[1] as f32 * (1.0_f32 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = (fg[2] as f32 * a + bg[2] as f32 * (1.0_f32 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out_img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
            } else {
                out_img.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        fg[0],
                        fg[1],
                        fg[2],
                        (a * 255.0_f32).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    if cancelled() {
        return Err("Cancelled".to_string());
    }

    let dest = unique_asset_path("processed_assets", "id_matte", "png");
    if let Err(e) = out_img.save(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err(format!("Failed to save processed PNG: {}", e));
    }
    if cancelled() {
        let _ = std::fs::remove_file(&dest);
        return Err("Cancelled".to_string());
    }
    let dest_str = dest.to_string_lossy().to_string();

    // Re-probe the saved PNG so callers can rely on its dimensions before replacing an element.
    let probe_result = probe_image_dimensions(&dest_str);
    if cancelled() {
        let _ = std::fs::remove_file(&dest);
        return Err("Cancelled".to_string());
    }
    match probe_result {
        Some((pw, ph)) if pw == orig_w && ph == orig_h => Ok(dest_str),
        Some((pw, ph)) => {
            let _ = std::fs::remove_file(&dest);
            Err(format!(
                "Saved background-removal output has unexpected dimensions {}x{} (expected {}x{})",
                pw, ph, orig_w, orig_h
            ))
        }
        None => {
            let _ = std::fs::remove_file(&dest);
            Err("Saved background-removal output could not be re-probed".to_string())
        }
    }
}

/// Synchronous/no-cancel wrapper kept for existing callers.
pub fn remove_background_onnx(image_path: &str, backdrop: IdBackdrop) -> Result<String, String> {
    static NEVER_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    remove_background_onnx_with_cancel(image_path, backdrop, &NEVER_CANCEL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn print_dialog_callback_keeps_copies_across_printer_changes() {
        let mut callback = PrintDialogCallback::new(3);
        assert_eq!(callback.copies, 3);
        assert!(!callback.copies_were_user_edited());
        let unknown = callback.as_unknown();
        let object_vtbl = unsafe { &*callback.object_vtbl };
        let callback_vtbl = unsafe { &*callback.callback_vtbl };
        let mut out = std::ptr::null_mut();
        let hr =
            unsafe { (object_vtbl.query_interface)(unknown, &IID_IPRINTDIALOGCALLBACK, &mut out) };
        assert_eq!(hr, S_OK);
        assert!(!out.is_null());
        assert_ne!(out, unknown);
        assert_eq!(unsafe { (callback_vtbl.selection_change)(out) }, S_OK);
        assert_eq!(unsafe { (callback_vtbl.init_done)(out) }, S_FALSE);
        assert_eq!(unsafe { (object_vtbl.add_ref)(unknown) }, 1);
        assert_eq!(unsafe { (object_vtbl.release)(unknown) }, 1);
        let mut site = std::ptr::null_mut();
        let hr = unsafe { (object_vtbl.query_interface)(unknown, &IID_IOBJECTWITHSITE, &mut site) };
        assert_eq!(hr, S_OK);
        assert_eq!(site, unknown);

        let unknown_iid = Guid {
            data1: 0x1234_5678,
            data2: 0x9ABC,
            data3: 0xDEF0,
            data4: [1, 2, 3, 4, 5, 6, 7, 8],
        };
        let mut rejected = std::ptr::null_mut();
        let hr = unsafe { (object_vtbl.query_interface)(unknown, &unknown_iid, &mut rejected) };
        assert_eq!(hr, E_NOINTERFACE);
        assert!(rejected.is_null());
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let unique = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "oxide_test_{}_{}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            unique,
            name
        ))
    }

    /// Builds a minimal 24/32bpp BI_RGB BMP file.
    fn make_bmp(w: u32, h_raw: i32, bpp: u16, pixels: &[u8]) -> Vec<u8> {
        let row_bytes = if bpp == 32 {
            (w as usize) * 4
        } else {
            ((w as usize) * 24).div_ceil(32) * 4
        };
        let rows = h_raw.unsigned_abs() as usize;
        let offset = 54usize;
        let pixel_bytes = rows
            .checked_mul(row_bytes)
            .expect("test BMP dimensions overflow");
        let size = offset
            .checked_add(pixel_bytes)
            .expect("test BMP size overflow");
        assert!(
            size <= 64 * 1024 * 1024,
            "test BMP fixture would allocate {} bytes; use make_bmp_header for oversized headers",
            size
        );
        let mut v = vec![0u8; size];
        v[0..2].copy_from_slice(b"BM");
        v[2..6].copy_from_slice(&(size as u32).to_le_bytes());
        v[10..14].copy_from_slice(&(offset as u32).to_le_bytes());
        v[14..18].copy_from_slice(&40u32.to_le_bytes());
        v[18..22].copy_from_slice(&(w as i32).to_le_bytes());
        v[22..26].copy_from_slice(&h_raw.to_le_bytes());
        v[26..28].copy_from_slice(&1u16.to_le_bytes());
        v[28..30].copy_from_slice(&bpp.to_le_bytes());
        v[30..34].copy_from_slice(&0u32.to_le_bytes());
        v[34..38].copy_from_slice(&((rows * row_bytes) as u32).to_le_bytes());
        let n = pixels.len().min(rows * row_bytes);
        v[offset..offset + n].copy_from_slice(&pixels[..n]);
        v
    }

    /// Header-only BMP fixture for tests that declare absurd dimensions. This intentionally does
    /// not allocate the declared pixel payload; on a 16 GiB CI runner a full fixture for
    /// `h == i32::MIN` would request 17,179,869,238 bytes.
    fn make_bmp_header(w: u32, h_raw: i32, bpp: u16) -> Vec<u8> {
        let row_bytes = if bpp == 32 {
            (w as usize) * 4
        } else {
            ((w as usize) * 24).div_ceil(32) * 4
        };
        let rows = h_raw.unsigned_abs() as usize;
        let pixel_bytes = rows.saturating_mul(row_bytes);
        let size = 54usize.saturating_add(pixel_bytes);
        let mut v = vec![0u8; 54];
        v[0..2].copy_from_slice(b"BM");
        v[2..6].copy_from_slice(&(size as u32).to_le_bytes());
        v[10..14].copy_from_slice(&(54u32).to_le_bytes());
        v[14..18].copy_from_slice(&40u32.to_le_bytes());
        v[18..22].copy_from_slice(&(w as i32).to_le_bytes());
        v[22..26].copy_from_slice(&h_raw.to_le_bytes());
        v[26..28].copy_from_slice(&1u16.to_le_bytes());
        v[28..30].copy_from_slice(&bpp.to_le_bytes());
        v[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());
        v
    }

    fn make_dib(w: u32, h_raw: i32, bpp: u16, comp: u32, pixels: &[u8]) -> Vec<u8> {
        let row_bytes = if bpp == 32 {
            (w as usize) * 4
        } else {
            ((w as usize) * 24).div_ceil(32) * 4
        };
        let rows = h_raw.unsigned_abs() as usize;
        let pixel_bytes = rows
            .checked_mul(row_bytes)
            .expect("test DIB dimensions overflow");
        assert!(
            pixel_bytes <= 64 * 1024 * 1024,
            "test DIB fixture would allocate {} bytes; use make_dib_header for oversized headers",
            pixel_bytes
        );
        let mut v = vec![0u8; 40 + pixel_bytes];
        v[0..4].copy_from_slice(&40u32.to_le_bytes());
        v[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        v[8..12].copy_from_slice(&h_raw.to_le_bytes());
        v[12..14].copy_from_slice(&1u16.to_le_bytes());
        v[14..16].copy_from_slice(&bpp.to_le_bytes());
        v[16..20].copy_from_slice(&comp.to_le_bytes());
        v[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());
        let n = pixels.len().min(pixel_bytes);
        v[40..40 + n].copy_from_slice(&pixels[..n]);
        v
    }

    /// Header-only DIB fixture for oversized dimensions; see `make_bmp_header`.
    fn make_dib_header(w: u32, h_raw: i32, bpp: u16, comp: u32) -> Vec<u8> {
        let row_bytes = if bpp == 32 {
            (w as usize) * 4
        } else {
            ((w as usize) * 24).div_ceil(32) * 4
        };
        let rows = h_raw.unsigned_abs() as usize;
        let pixel_bytes = rows.saturating_mul(row_bytes);
        let mut v = vec![0u8; 40];
        v[0..4].copy_from_slice(&40u32.to_le_bytes());
        v[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        v[8..12].copy_from_slice(&h_raw.to_le_bytes());
        v[12..14].copy_from_slice(&1u16.to_le_bytes());
        v[14..16].copy_from_slice(&bpp.to_le_bytes());
        v[16..20].copy_from_slice(&comp.to_le_bytes());
        v[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());
        v
    }

    #[test]
    fn parse_bmp_valid_24bpp_top_down_result() {
        // Bottom-up rows: [blue, white], [red, green] (BGR order in file).
        let pixels = [
            255, 0, 0, 255, 255, 255, 0, 0, // bottom row + padding
            0, 0, 255, 0, 255, 0, 0, 0, // top row + padding
        ];
        let bmp = make_bmp(2, 2, 24, &pixels);
        let (w, h, rgba) = parse_bmp_bytes(&bmp).expect("valid BMP");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]); // top-left red
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]); // top-right green
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]); // bottom-left blue
        assert_eq!(&rgba[12..16], &[255, 255, 255, 255]); // bottom-right white
    }

    #[test]
    fn parse_bmp_rejects_malformed_and_oversized_headers() {
        // Huge declared dimensions with only a 54-byte file: must fail without allocating.
        let huge = make_bmp_header(100_000, 100_000, 24);
        assert!(parse_bmp_bytes(&huge).is_none());

        let min_h = make_bmp_header(2, i32::MIN, 24);
        assert!(parse_bmp_bytes(&min_h).is_none());

        // Truncated pixel data (header intact, pixel rows cut off).
        let mut truncated = make_bmp(2, 2, 24, &[0u8; 16]);
        truncated.truncate(54 + 8);
        assert!(parse_bmp_bytes(&truncated).is_none());

        // Pixel offset pointing inside the header.
        let mut bad_offset = make_bmp(2, 2, 24, &[0u8; 16]);
        bad_offset[10..14].copy_from_slice(&10u32.to_le_bytes());
        assert!(parse_bmp_bytes(&bad_offset).is_none());

        // Bad DIB header size.
        let mut bad_dib = make_bmp(2, 2, 24, &[0u8; 16]);
        bad_dib[14..18].copy_from_slice(&12u32.to_le_bytes());
        assert!(parse_bmp_bytes(&bad_dib).is_none());

        // Non-BMP / too small input.
        assert!(parse_bmp_bytes(b"not a bmp").is_none());
    }

    #[test]
    fn parse_bmp_rejects_over_limit_dimensions() {
        // 16385px edge exceeds MAX_IMAGE_EDGE.
        let edge = make_bmp(16385, 1, 24, &[]);
        assert!(parse_bmp_bytes(&edge).is_none());
    }

    fn dib_test_pixels_32() -> Vec<u8> {
        // Bottom row: blue, white; top row: red, green. BGRA.
        vec![
            255, 0, 0, 255, 255, 255, 255, 255, // bottom row
            0, 0, 255, 255, 0, 255, 0, 255, // top row
        ]
    }

    #[test]
    fn parse_dib_valid_32bpp() {
        let raw = make_dib(2, 2, 32, 0, &dib_test_pixels_32());
        let (w, h, rgba) = parse_dib_to_rgba(&raw).expect("valid DIB");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn parse_dib_rejects_malformed_and_oversized_headers() {
        let huge = make_dib_header(100_000, 100_000, 32, 0);
        assert!(parse_dib_to_rgba(&huge).is_none());

        let min_h = make_dib_header(2, i32::MIN, 32, 0);
        assert!(parse_dib_to_rgba(&min_h).is_none());

        let mut truncated = make_dib(2, 2, 32, 0, &dib_test_pixels_32());
        truncated.truncate(40 + 8);
        assert!(parse_dib_to_rgba(&truncated).is_none());

        let mut bad_planes = make_dib(2, 2, 32, 0, &dib_test_pixels_32());
        bad_planes[12..14].copy_from_slice(&2u16.to_le_bytes());
        assert!(parse_dib_to_rgba(&bad_planes).is_none());

        let mut bad_bpp = make_dib(2, 2, 32, 0, &dib_test_pixels_32());
        bad_bpp[14..16].copy_from_slice(&8u16.to_le_bytes());
        assert!(parse_dib_to_rgba(&bad_bpp).is_none());
    }

    #[test]
    fn clipboard_dib_build_roundtrip_v5_and_v1() {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 255, 255, 255, 255,
        ];
        for v5 in [false, true] {
            let dib = build_clipboard_dib(2, 2, &rgba, v5).expect("build DIB");
            let (w, h, parsed) = parse_dib_to_rgba(&dib).expect("parse built DIB");
            assert_eq!((w, h), (2, 2));
            if v5 {
                assert_eq!(parsed, rgba);
            } else {
                // BI_RGB DIB roundtrip keeps RGB; alpha=0 entries become opaque via the heuristic.
                assert_eq!(&parsed[0..3], &rgba[0..3]);
                assert_eq!(&parsed[8..11], &rgba[8..11]);
            }
        }
        // Oversized dimension rejected before allocation.
        assert!(build_clipboard_dib(100_000, 100_000, &[0u8; 16], false).is_none());
    }

    #[test]
    fn image_limits_are_enforced() {
        assert!(image_dims_within_limits(1, 1));
        assert!(image_dims_within_limits(MAX_IMAGE_EDGE, 1));
        assert!(!image_dims_within_limits(MAX_IMAGE_EDGE + 1, 1));
        assert!(!image_dims_within_limits(0, 10));
        assert!(!image_dims_within_limits(20_000, 20_000));
    }

    #[test]
    fn svg_render_caps_huge_dimensions() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"><rect width="100%" height="100%" fill="#ff0000"/></svg>"##;
        let (w, h, rgba) = render_svg_to_rgba(svg).expect("svg rendered");
        assert!(
            w <= MAX_SVG_EDGE as usize && h <= MAX_SVG_EDGE as usize,
            "dims {w}x{h}"
        );
        assert!(
            w <= 2048 && h <= 2048,
            "default target should be capped at 2048, got {w}x{h}"
        );
        assert!(rgba.len() == w * h * 4);
        assert_eq!(&rgba[0..3], &[255, 0, 0]);
    }

    #[test]
    fn svg_local_file_href_is_not_loaded() {
        let png_path = temp_path("href.png");
        let magenta = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 255, 255]));
        magenta.save(&png_path).expect("save test png");
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="#00ff00"/><image href="{}" width="20" height="20"/></svg>"##,
            png_path.to_string_lossy()
        );
        let (w, h, rgba) = render_svg_to_rgba(svg.as_bytes()).expect("svg rendered");
        // Small SVGs are upscaled up to 4x (20 -> 80), so dimensions are not the intrinsic size.
        assert_eq!((w, h), (80, 80));
        // If the local file were loaded it would cover the green background with magenta.
        let center = ((h / 2) * w + (w / 2)) * 4;
        assert_eq!(&rgba[center..center + 4], &[0, 255, 0, 255]);
        let _ = std::fs::remove_file(&png_path);
    }

    #[test]
    fn load_image_bytes_does_not_return_placeholder() {
        let bad = temp_path("bad.png");
        std::fs::write(&bad, b"this is definitely not an image").expect("write bad file");
        assert!(load_image_bytes(&bad.to_string_lossy()).is_none());
        assert!(probe_image_dimensions(&bad.to_string_lossy()).is_none());
        let _ = std::fs::remove_file(&bad);
        assert!(load_image_bytes(&temp_path("missing.png").to_string_lossy()).is_none());
    }

    #[test]
    fn probe_image_dimensions_reads_bmp_header() {
        let path = temp_path("probe.bmp");
        let bmp = make_bmp(2, 2, 24, &[0u8; 16]);
        std::fs::write(&path, &bmp).expect("write bmp");
        assert_eq!(
            probe_image_dimensions(&path.to_string_lossy()),
            Some((2, 2))
        );
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn wic_guid_constants_match_sdk() {
        // IID_IWICImagingFactory {EC5EC8A9-C395-4314-9C77-54D7A935FF70}
        assert_eq!(
            wic::IID_IWIC_IMAGING_FACTORY,
            [
                0xa9, 0xc8, 0x5e, 0xec, 0x95, 0xc3, 0x14, 0x43, 0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35,
                0xff, 0x70
            ]
        );
        // GUID_WICPixelFormat32bppRGBA {F5C7AD2D-6A8D-43DD-A7A8-A29935261AE9}
        assert_eq!(
            wic::GUID_WIC_PIXEL_FORMAT_32BPP_RGBA,
            [
                0x2d, 0xad, 0xc7, 0xf5, 0x8d, 0x6a, 0xdd, 0x43, 0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26,
                0x1a, 0xe9
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn select_paper_id_matches_closest_driver_size() {
        let ids = [1u16, 14, 9, 8];
        let sizes = [
            WIN_POINT { x: 2159, y: 2794 }, // Letter
            WIN_POINT { x: 2159, y: 3302 }, // 8.5 x 13
            WIN_POINT { x: 2100, y: 2970 }, // A4
            WIN_POINT { x: 2970, y: 4200 }, // A3
        ];
        assert_eq!(select_paper_id(&ids, &sizes, 2159, 3302), Some(14));
        assert_eq!(select_paper_id(&ids, &sizes, 2100, 2970), Some(9));
        assert_eq!(select_paper_id(&ids, &sizes, 2160, 3300), Some(14)); // within tolerance
        assert_eq!(select_paper_id(&ids, &sizes, 1000, 1000), None);
        assert_eq!(select_paper_id(&[], &sizes, 2100, 2970), None);
        assert_eq!(select_paper_id(&ids, &[], 2100, 2970), None);
    }

    /// Uses the default printer's real PrintDlg DEVNAMES block (skips when no printer exists) to
    /// exercise the DEVNAMES character-offset parsing and DeviceCapabilities path.
    #[cfg(target_os = "windows")]
    #[test]
    fn printer_paper_lookup_handles_real_devnames() {
        unsafe {
            let mut pd: PRINTDLGW = std::mem::zeroed();
            pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
            pd.Flags = 0x0000_0400; // PD_RETURNDEFAULT
            if PrintDlgW(&mut pd) == 0 {
                if !pd.hDevMode.is_null() {
                    GlobalFree(pd.hDevMode);
                }
                if !pd.hDevNames.is_null() {
                    GlobalFree(pd.hDevNames);
                }
                return;
            }
            let has_devnames = !pd.hDevNames.is_null();
            if has_devnames {
                let lookup = find_printer_paper_id_for_size(pd.hDevNames, 2159, 3302);
                assert!(
                    matches!(
                        lookup,
                        PrinterPaperLookup::Matched(_) | PrinterPaperLookup::NotInDriverTable
                    ),
                    "default printer DEVNAMES should be readable; got {:?}",
                    lookup
                );
                if let PrinterPaperLookup::Matched(id) = lookup {
                    assert!(id > 0);
                }
            }
            if !pd.hDevMode.is_null() {
                GlobalFree(pd.hDevMode);
            }
            if !pd.hDevNames.is_null() {
                GlobalFree(pd.hDevNames);
            }
        }
    }

    #[test]
    fn onnx_model_is_embedded_and_status_is_reported() {
        assert!(
            onnx_model_bytes() > 4_000_000,
            "embedded u2netp.onnx is missing/too small"
        );
        assert_eq!(onnx_model_bytes(), EMBEDDED_U2NETP_ONNX.len());
        let status = onnx_runtime_status();
        assert!(
            status.starts_with("ready") || status.starts_with("unavailable"),
            "status: {status}"
        );
        assert!(status.contains("u2netp.onnx") || status.contains("unavailable"));
    }

    #[test]
    fn onnx_cancel_before_start_returns_cancelled() {
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let err = remove_background_onnx_with_cancel(
            "this-file-does-not-exist.png",
            IdBackdrop::Transparent,
            &cancel,
        )
        .expect_err("must be cancelled before loading");
        assert_eq!(err, "Cancelled");
    }

    /// End-to-end ONNX matte on a tiny synthetic BMP; skipped when ORT cannot initialize.
    #[test]
    fn onnx_matte_output_is_validated_and_reprobeable() {
        let status = onnx_runtime_status();
        if !status.starts_with("ready") {
            eprintln!("skipping ONNX end-to-end test: {status}");
            return;
        }
        let input = temp_path("onnx_input.bmp");
        let row_bytes = 48usize;
        let bmp = make_bmp(16, 16, 24, &vec![160u8; 16 * row_bytes]);
        std::fs::write(&input, &bmp).expect("write input bmp");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let result = remove_background_onnx_with_cancel(
            &input.to_string_lossy(),
            IdBackdrop::White,
            &cancel,
        );
        let _ = std::fs::remove_file(&input);
        let out_path = result.expect("background removal should succeed");
        assert_eq!(probe_image_dimensions(&out_path), Some((16, 16)));
        let (w, h, rgba) = load_image_bytes(&out_path).expect("output should load");
        assert_eq!((w, h), (16, 16));
        assert_eq!(rgba.len(), 16 * 16 * 4);
        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn displayed_image_rgba_applies_crop_flip_and_color_mode() {
        let path = temp_path("displayed.png");
        let img = image::RgbaImage::from_fn(4, 2, |x, y| {
            image::Rgba(match (x, y) {
                (0, 0) => [255, 0, 0, 255],     // red
                (1, 0) => [0, 255, 0, 255],     // green
                (2, 0) => [0, 0, 255, 255],     // blue
                (3, 0) => [255, 255, 255, 255], // white
                (0, 1) => [0, 0, 0, 255],       // black
                (1, 1) => [255, 255, 0, 255],   // yellow
                (2, 1) => [0, 255, 255, 255],   // cyan
                _ => [255, 0, 255, 255],        // magenta
            })
        });
        img.save(&path).expect("save displayed source");
        let crop = ImageCrop {
            left: 0.25,
            right: 0.25,
            ..ImageCrop::default()
        };
        let (w, h, rgba) = displayed_image_rgba(
            &path.to_string_lossy(),
            ImageColorMode::Original,
            &ImageAdjustments::default(),
            &crop,
            true,
            false,
        )
        .expect("displayed RGBA");
        assert_eq!((w, h), (2, 2));
        // Visible columns are green/blue (top) and yellow/cyan (bottom); horizontal flip reverses
        // each row to blue/green and cyan/yellow.
        assert_eq!(&rgba[0..4], &[0, 0, 255, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 255, 255, 255]);
        assert_eq!(&rgba[12..16], &[255, 255, 0, 255]);

        let (_, _, flipped) = displayed_image_rgba(
            &path.to_string_lossy(),
            ImageColorMode::Original,
            &ImageAdjustments::default(),
            &crop,
            true,
            true,
        )
        .expect("flipped RGBA");
        assert_eq!(
            &flipped[0..4],
            &[0, 255, 255, 255],
            "vertical flip starts with bottom row"
        );
        assert_eq!(&flipped[8..12], &[0, 0, 255, 255]);

        let (_, _, gray) = displayed_image_rgba(
            &path.to_string_lossy(),
            ImageColorMode::Grayscale,
            &ImageAdjustments::default(),
            &ImageCrop::default(),
            false,
            false,
        )
        .expect("grayscale RGBA");
        // Red (255, 0, 0) -> (255*77) >> 8 = 76.
        assert_eq!(&gray[0..4], &[76, 76, 76, 255]);

        let (_, _, adjusted) = displayed_image_rgba(
            &path.to_string_lossy(),
            ImageColorMode::Original,
            &ImageAdjustments {
                saturation: 0.0_f32,
                ..ImageAdjustments::default()
            },
            &ImageCrop::default(),
            false,
            false,
        )
        .expect("adjusted RGBA");
        // Desaturated red (0.2126 * 255 = 54.213 -> 54).
        assert_eq!(&adjusted[0..4], &[54, 54, 54, 255]);
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn clipboard_raster_png_saves_inside_requested_managed_directory() {
        let dir = temp_path("managed_clipboard_dir");
        std::fs::create_dir_all(&dir).expect("create clipboard target dir");
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let path = save_clipboard_rgba_png_in(&dir, 2, 2, rgba).expect("save clipboard raster PNG");
        let saved = std::path::Path::new(&path);
        assert_eq!(saved.parent(), Some(dir.as_path()));
        assert_eq!(probe_image_dimensions(&path), Some((2, 2)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn push_u16_endian(bytes: &mut Vec<u8>, value: u16, big: bool) {
        bytes.extend_from_slice(&if big {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        });
    }

    fn push_u32_endian(bytes: &mut Vec<u8>, value: u32, big: bool) {
        bytes.extend_from_slice(&if big {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        });
    }

    /// Builds a minimal TIFF header/IFD carrying optional orientation plus X/Y resolution and
    /// resolution-unit tags. Rational offsets are relative to the start of the TIFF bytes.
    fn tiff_test_bytes(
        x: (u32, u32),
        y: (u32, u32),
        unit: Option<u16>,
        orientation: Option<u16>,
        big_endian: bool,
    ) -> Vec<u8> {
        let mut tags = vec![282u16, 283u16];
        if unit.is_some() {
            tags.push(296);
        }
        if orientation.is_some() {
            tags.push(274);
        }
        tags.sort_unstable();
        let ifd_offset = 8usize;
        let rational_start = ifd_offset + 2 + tags.len() * 12 + 4;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(if big_endian { b"MM" } else { b"II" });
        push_u16_endian(&mut bytes, 42, big_endian);
        push_u32_endian(&mut bytes, ifd_offset as u32, big_endian);
        push_u16_endian(&mut bytes, tags.len() as u16, big_endian);
        for tag in tags {
            push_u16_endian(&mut bytes, tag, big_endian);
            match tag {
                274 => {
                    push_u16_endian(&mut bytes, 3, big_endian);
                    push_u32_endian(&mut bytes, 1, big_endian);
                    // TIFF stores a single SHORT inline in the first two bytes of the four-byte
                    // value/offset field (left-justified); the remaining two bytes are padding.
                    push_u16_endian(
                        &mut bytes,
                        orientation.expect("orientation tag"),
                        big_endian,
                    );
                    push_u16_endian(&mut bytes, 0, big_endian);
                }
                282 => {
                    push_u16_endian(&mut bytes, 5, big_endian);
                    push_u32_endian(&mut bytes, 1, big_endian);
                    push_u32_endian(&mut bytes, rational_start as u32, big_endian);
                }
                283 => {
                    push_u16_endian(&mut bytes, 5, big_endian);
                    push_u32_endian(&mut bytes, 1, big_endian);
                    push_u32_endian(&mut bytes, (rational_start + 8) as u32, big_endian);
                }
                296 => {
                    push_u16_endian(&mut bytes, 3, big_endian);
                    push_u32_endian(&mut bytes, 1, big_endian);
                    push_u16_endian(&mut bytes, unit.expect("unit tag"), big_endian);
                    push_u16_endian(&mut bytes, 0, big_endian);
                }
                _ => {}
            }
        }
        push_u32_endian(&mut bytes, 0, big_endian);
        push_u32_endian(&mut bytes, x.0, big_endian);
        push_u32_endian(&mut bytes, x.1, big_endian);
        push_u32_endian(&mut bytes, y.0, big_endian);
        push_u32_endian(&mut bytes, y.1, big_endian);
        bytes
    }

    fn png_test_with_phys(x_ppm: u32, y_ppm: u32, unit: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(&9u32.to_be_bytes());
        bytes.extend_from_slice(b"pHYs");
        bytes.extend_from_slice(&x_ppm.to_be_bytes());
        bytes.extend_from_slice(&y_ppm.to_be_bytes());
        bytes.push(unit);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes
    }

    fn jfif_test_payload(units: u8, x: u16, y: u16) -> Vec<u8> {
        let mut payload = b"JFIF\0".to_vec();
        payload.extend_from_slice(&[1, 1, units]);
        payload.extend_from_slice(&x.to_be_bytes());
        payload.extend_from_slice(&y.to_be_bytes());
        payload.extend_from_slice(&[0, 0]);
        payload
    }

    fn jpeg_test_with_segments(segments: Vec<(u8, Vec<u8>)>) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8];
        for (marker, payload) in segments {
            bytes.push(0xFF);
            bytes.push(marker);
            bytes.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            bytes.extend_from_slice(&payload);
        }
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        bytes
    }

    #[test]
    fn png_phys_source_dpi_uses_meter_units_and_scalar_min() {
        let dpi =
            source_dpi_from_bytes(&png_test_with_phys(11811, 11811, 1)).expect("pHYs 300 DPI");
        assert!((dpi - 299.9994_f32).abs() < 0.01_f32);

        let mixed = source_dpi_from_bytes(&png_test_with_phys(11811, 7874, 1)).expect("mixed pHYs");
        assert!(
            (mixed - 199.9996_f32).abs() < 0.01_f32,
            "scalar chooses the smaller valid axis"
        );

        assert!(source_dpi_from_bytes(&png_test_with_phys(11811, 11811, 0)).is_none());
        assert!(source_dpi_from_bytes(&png_test_with_phys(1, 1, 1)).is_none());
        assert!(source_dpi_from_bytes(&png_test_with_phys(500_000, 500_000, 1)).is_none());
    }

    #[test]
    fn jpeg_jfif_and_exif_source_dpi_headers_are_parsed() {
        let jfif = jpeg_test_with_segments(vec![(0xE0, jfif_test_payload(1, 300, 300))]);
        let dpi = source_dpi_from_bytes(&jfif).expect("JFIF inches");
        assert!((dpi - 300.0_f32).abs() < 0.01_f32);

        let cm = jpeg_test_with_segments(vec![(0xE0, jfif_test_payload(2, 118, 118))]);
        let dpi = source_dpi_from_bytes(&cm).expect("JFIF centimeters");
        assert!((dpi - 299.72_f32).abs() < 0.01_f32);

        assert!(source_dpi_from_bytes(&jpeg_test_with_segments(vec![(
            0xE0,
            jfif_test_payload(0, 1, 1)
        )]))
        .is_none());

        let tiff = tiff_test_bytes((300, 1), (300, 1), Some(2), None, false);
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&tiff);
        let exif_only = jpeg_test_with_segments(vec![(0xE1, exif)]);
        let dpi = source_dpi_from_bytes(&exif_only).expect("EXIF resolution");
        assert!((dpi - 300.0_f32).abs() < 0.01_f32);

        let mut with_both = vec![(0xE0, jfif_test_payload(0, 1, 1))];
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&tiff_test_bytes((300, 1), (300, 1), Some(2), None, false));
        with_both.push((0xE1, exif));
        let dpi = source_dpi_from_bytes(&jpeg_test_with_segments(with_both))
            .expect("EXIF preferred when JFIF has no units");
        assert!((dpi - 300.0_f32).abs() < 0.01_f32);
    }

    #[test]
    fn tiff_source_dpi_parses_inches_centimeters_and_both_byte_orders() {
        let little = tiff_test_bytes((300, 1), (300, 1), Some(2), None, false);
        let dpi = source_dpi_from_bytes(&little).expect("little-endian TIFF");
        assert!((dpi - 300.0_f32).abs() < 0.01_f32);

        let big = tiff_test_bytes((118, 1), (118, 1), Some(3), None, true);
        let dpi = source_dpi_from_bytes(&big).expect("big-endian TIFF");
        assert!((dpi - 299.72_f32).abs() < 0.01_f32);

        assert!(
            source_dpi_from_bytes(&tiff_test_bytes((5, 1), (5, 1), Some(2), None, false)).is_none()
        );
        assert!(
            source_dpi_from_bytes(&tiff_test_bytes((300, 1), (300, 1), Some(1), None, false))
                .is_none()
        );
    }

    #[test]
    fn exif_orientation_still_swaps_probed_dimensions_and_file_dpi_is_read() {
        use image::ImageEncoder as _;
        let tiff = tiff_test_bytes((300, 1), (300, 1), Some(2), Some(6), false);
        let img = image::RgbImage::from_fn(4, 2, |x, y| {
            image::Rgb([(x * 50) as u8, (y * 100) as u8, 180])
        });
        let mut jpeg = Vec::new();
        {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
            encoder.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(300));
            encoder
                .set_exif_metadata(tiff)
                .expect("attach EXIF metadata");
            encoder.encode_image(&img).expect("encode JPEG");
        }
        let path = temp_path("exif_orientation.jpg");
        std::fs::write(&path, &jpeg).expect("write EXIF JPEG");
        let raw = probe_image_dimensions(&path.to_string_lossy()).expect("probe dimensions");
        assert_eq!(raw, (2, 4), "EXIF orientation 6 must swap the probed axes");
        let (w, h, _) = load_image_bytes(&path.to_string_lossy()).expect("decode EXIF JPEG");
        assert_eq!(
            (w, h),
            (2, 4),
            "decoded dimensions must stay orientation-aware"
        );
        let dpi = source_image_dpi(&path.to_string_lossy()).expect("file DPI from EXIF");
        assert!((dpi - 300.0_f32).abs() < 0.01_f32);
        let _ = std::fs::remove_file(&path);
    }
}
