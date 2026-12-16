//! The live state on the main window's taskbar button (ADR-0056 decision 7, addition
//! of 2026-12-16), the Dock badge's counterpart: the window's own icons (`WM_SETICON`,
//! large and small) become the RBS icon with the badge text, drawn in Segoe UI
//! Semibold by GDI, on a red pill at the top right, or a pause sign on a yellow disc
//! while the recording is paused ([`rbs_shell::tray::badge_pixels`]). Windows' overlay icon
//! (`ITaskbarList3::SetOverlayIcon`) is not used: Windows always puts it at the bottom
//! right, and the owner asked for the top right with the Dock's words.
//!
//! The base picture is the executable's icon (resource 1, embedded by `rbs-app`'s build
//! script) at the size the system asks for the window's DPI. Nothing is made before a
//! state with something to show arrives (P13); the window's own icons from before are
//! kept and put back when the state is empty again. A window icon stays across hide
//! and show, so nothing has to be put back when Explorer makes the button again.
//! The icons are drawn for the window's DPI when the state changes; after a move to a
//! display with another scale Windows scales them until the next change.
//!
//! The icons from before are winit's (Slint sets the window icon once). Should the
//! toolkit set the icon again, winit destroys those and the window stops showing
//! RBS's badge: each call checks that the window still shows the badge icons and
//! otherwise forgets them without putting anything back.

use std::cell::RefCell;
use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_SEMIBOLD, GdiFlush, GetDC, GetDIBits,
    GetTextExtentPoint32W, HBITMAP, HDC, HFONT, OUT_TT_PRECIS, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetIconInfo, HICON, ICON_BIG, ICON_SMALL, ICONINFO,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_GETICON,
    WM_SETICON,
};

use rbs_shell::tray::{
    Badge, BadgeLook, LiveState, TextMask, badge, badge_font_px, badge_pixels, pause_mask,
};

/// The executable's icon resource (`winresource`'s default application icon id).
const APP_ICON_ID: usize = 1;

/// An icon this module made; dropping it destroys it.
struct Icon(HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: the icon was made here, and the window no longer uses it (it was
        // replaced before this drop).
        unsafe { DestroyIcon(self.0) };
    }
}

/// The badge on one window.
struct Shown {
    hwnd: HWND,
    state: LiveState,
    /// The window's large and small icons before the first badge, put back after.
    before: (isize, isize),
    /// The large and small icons the window shows now, held so they live while it does.
    _icons: (Icon, Icon),
}

thread_local! {
    /// The window with a badge, if any.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Shows `state` on `hwnd`'s icons, or gives the window its own icons back when the
/// state has nothing to show. `hwnd` is a window of the calling thread.
pub fn set(hwnd: HWND, state: LiveState) -> Result<(), String> {
    SHOWN.with(|s| {
        let mut shown = s.try_borrow_mut().map_err(|_| "badge busy".to_owned())?;
        // Another window (the main window was made again): forget the old one's.
        if shown.as_ref().is_some_and(|s| s.hwnd != hwnd) {
            *shown = None;
        }
        // The toolkit set the window icon again: its icons from before are gone, and
        // the window no longer shows ours.
        if shown.as_ref().is_some_and(|s| !still_shown(hwnd, s)) {
            *shown = None;
        }
        if shown.as_ref().is_some_and(|s| s.state == state) {
            return Ok(());
        }
        if badge(state).is_none() {
            if let Some(old) = shown.take() {
                set_icons(hwnd, old.before);
                // `old._icons` drops here, after the window let go of them.
            }
            return Ok(());
        }
        // SAFETY: a plain read of a live window of this thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let big = badge_icon(state, metric(SM_CXICON, dpi))?;
        let small = badge_icon(state, metric(SM_CXSMICON, dpi))?;
        let before = match shown.as_ref() {
            Some(s) => s.before,
            None => (get_icon(hwnd, ICON_BIG), get_icon(hwnd, ICON_SMALL)),
        };
        set_icons(hwnd, (big.0 as isize, small.0 as isize));
        // The previous badge icons drop here, after the window let go of them.
        *shown = Some(Shown {
            hwnd,
            state,
            before,
            _icons: (big, small),
        });
        Ok(())
    })
}

/// Whether `hwnd` still shows the badge icons of `s`.
fn still_shown(hwnd: HWND, s: &Shown) -> bool {
    get_icon(hwnd, ICON_BIG) == s._icons.0.0 as isize
        && get_icon(hwnd, ICON_SMALL) == s._icons.1.0 as isize
}

/// A system icon size for `dpi`, kept to what the drawing handles.
fn metric(index: i32, dpi: u32) -> u32 {
    // SAFETY: a plain read of a system metric.
    let px = unsafe { GetSystemMetricsForDpi(index, dpi) };
    px.clamp(16, 256) as u32
}

fn get_icon(hwnd: HWND, kind: u32) -> isize {
    // SAFETY: `hwnd` is a live window of this thread; WM_GETICON only reads.
    unsafe { SendMessageW(hwnd, WM_GETICON, kind as usize, 0) }
}

fn set_icons(hwnd: HWND, (big, small): (isize, isize)) {
    // SAFETY: `hwnd` is a live window of this thread; each icon is null (the class
    // icon then) or alive: a badge icon `Shown` keeps until it is replaced, or the
    // window's icon from before, which winit keeps while the toolkit has not set the
    // icon again (`still_shown` checked that just before a restore).
    unsafe {
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small);
    }
}

/// The RBS icon at `size` with `state`'s badge.
fn badge_icon(state: LiveState, size: u32) -> Result<Icon, String> {
    let kind = badge(state).ok_or("no badge for this state")?;
    let base = app_icon_pixels(size).ok_or("the RBS icon could not be read")?;
    let mark = match kind {
        Badge::Text(text) => {
            text_mask(text, badge_font_px(size)).ok_or("the badge text could not be drawn")?
        }
        Badge::Paused => pause_mask(size),
    };
    let px = badge_pixels(&base, size, &mark, BadgeLook::of(kind))
        .ok_or("the badge could not be drawn")?;
    make_icon(&px, size).ok_or_else(|| "the badge icon could not be made".to_owned())
}

/// The font of Windows' own interface.
const FONT: &str = "Segoe UI";

/// `text` drawn white on black in Segoe UI Semibold, `em` pixels, with greyscale
/// smoothing (not ClearType: the picture is scaled and shown on any background), as
/// coverage cropped to its ink.
fn text_mask(text: &str, em: u32) -> Option<TextMask> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = FONT.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a memory DC and a font made here, selected only into that DC and freed
    // below on every path; `face` is NUL-terminated and outlives the call.
    let (dc, font) = unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let font = CreateFontW(
            -(em as i32),
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            u32::from(OUT_TT_PRECIS),
            u32::from(CLIP_DEFAULT_PRECIS),
            u32::from(ANTIALIASED_QUALITY),
            u32::from(DEFAULT_PITCH),
            face.as_ptr(),
        );
        if font.is_null() {
            DeleteDC(dc);
            return None;
        }
        (dc, font)
    };
    let mask = draw_text(dc, font, &wide);
    // SAFETY: the font is deselected with the DC's deletion; both made above, not used
    // after.
    unsafe {
        DeleteDC(dc);
        DeleteObject(font);
    }
    mask
}

/// Draws `text` with `font` into a fresh DIB selected into `dc` and reads its ink.
fn draw_text(dc: HDC, font: HFONT, text: &[u16]) -> Option<TextMask> {
    let mut extent = SIZE { cx: 0, cy: 0 };
    // SAFETY: `dc` and `font` are live; `text` and `extent` outlive the calls.
    unsafe {
        SelectObject(dc, font);
        if GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut extent) == 0 {
            return None;
        }
    }
    // A margin for overhangs past the advance width.
    let margin = 2 + extent.cy / 4;
    let (w, h) = (
        (extent.cx + 2 * margin).clamp(1, 1024),
        (extent.cy + 2 * margin).clamp(1, 1024),
    );
    let info = dib_info_wh(w, h);
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: as in `make_icon`; the section is zeroed (black) by the system.
    let bitmap = unsafe {
        CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if bitmap.is_null() || bits.is_null() {
        if !bitmap.is_null() {
            // SAFETY: made above, not used after.
            unsafe { DeleteObject(bitmap) };
        }
        return None;
    }
    // SAFETY: `dc` is live and owns no other bitmap of ours; drawing stays inside the
    // section; the text outlives the call. The bitmap is deselected before deletion.
    let pixels = unsafe {
        let old = SelectObject(dc, bitmap);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00ff_ffff);
        TextOutW(dc, margin, margin, text.as_ptr(), text.len() as i32);
        GdiFlush();
        let px = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize).to_vec();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        px
    };
    // Coverage is the green channel (greyscale smoothing writes equal channels).
    let (w, h) = (w as usize, h as usize);
    let cov: Vec<u8> = pixels.chunks_exact(4).map(|p| p[1]).collect();
    let rows: Vec<usize> = (0..h)
        .filter(|y| cov[y * w..(y + 1) * w].iter().any(|c| *c > 0))
        .collect();
    let cols: Vec<usize> = (0..w)
        .filter(|x| (0..h).any(|y| cov[y * w + x] > 0))
        .collect();
    let (Some(&top), Some(&bottom), Some(&left), Some(&right)) =
        (rows.first(), rows.last(), cols.first(), cols.last())
    else {
        return Some(TextMask {
            width: 0,
            height: 0,
            coverage: Vec::new(),
        });
    };
    let (mw, mh) = (right - left + 1, bottom - top + 1);
    let mut coverage = Vec::with_capacity(mw * mh);
    for y in top..=bottom {
        coverage.extend_from_slice(&cov[y * w + left..=y * w + right]);
    }
    Some(TextMask {
        width: mw as u32,
        height: mh as u32,
        coverage,
    })
}

/// A 32-bit top-down DIB header for `w` x `h` pixels.
fn dib_info_wh(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative: rows top to bottom.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// A 32-bit top-down DIB header for `size` x `size` pixels.
fn dib_info(size: u32) -> BITMAPINFO {
    dib_info_wh(size as i32, size as i32)
}

/// The executable's icon at `size` as RGBA pixels, straight alpha.
fn app_icon_pixels(size: u32) -> Option<Vec<u8>> {
    let n = size as i32;
    // SAFETY: the module handle of this executable; resource 1 by its integer id
    // (MAKEINTRESOURCE); the icon it returns is owned here and destroyed below.
    let icon = unsafe {
        LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            APP_ICON_ID as *const u16,
            IMAGE_ICON,
            n,
            n,
            LR_DEFAULTCOLOR,
        )
    };
    if icon.is_null() {
        return None;
    }
    let icon = Icon(icon);
    let mut ii = ICONINFO::default();
    // SAFETY: `icon` is live; `ii` receives two bitmaps owned here, deleted below.
    if unsafe { GetIconInfo(icon.0, &mut ii) } == 0 {
        return None;
    }
    let px = bitmap_pixels(ii.hbmColor, size);
    // SAFETY: GetIconInfo's copies, not used after.
    unsafe {
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask);
        }
    }
    px
}

/// `bitmap`'s pixels as `size` x `size` RGBA, or `None` without a colour bitmap or
/// alpha (an icon without alpha is not RBS's).
fn bitmap_pixels(bitmap: HBITMAP, size: u32) -> Option<Vec<u8>> {
    if bitmap.is_null() {
        return None;
    }
    let mut info = dib_info(size);
    let mut px = vec![0u8; (size * size * 4) as usize];
    // SAFETY: a screen DC, released below; `px` holds size * size 32-bit pixels as
    // `info` describes, and both outlive the call.
    let rows = unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            size,
            px.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
        rows
    };
    if rows != size as i32 {
        return None;
    }
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    px.chunks_exact(4).any(|p| p[3] != 0).then_some(px)
}

/// An icon from `size` x `size` straight-alpha RGBA pixels.
fn make_icon(px: &[u8], size: u32) -> Option<Icon> {
    if px.len() != (size * size * 4) as usize {
        return None;
    }
    let n = size as i32;
    let info = dib_info(size);
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: `info` describes a 32-bit top-down DIB and outlives the call; `bits`
    // receives the section's pixel memory, owned by the returned bitmap.
    let color = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if color.is_null() || bits.is_null() {
        if !color.is_null() {
            // SAFETY: made above, not used after.
            unsafe { DeleteObject(color) };
        }
        return None;
    }
    // SAFETY: the section holds exactly size * size 32-bit pixels at `bits`, alive
    // until `color` is deleted below, and nothing else refers to it yet.
    let dst = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), px.len()) };
    for (d, s) in dst.chunks_exact_mut(4).zip(px.chunks_exact(4)) {
        // BGRA, straight alpha, as 32-bit icons store it.
        d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
    }
    // The monochrome mask: rows padded to 16 bits, all zero (the alpha decides).
    let stride = size.div_ceil(16) as usize * 2;
    let mask_bits = vec![0u8; stride * size as usize];
    // SAFETY: `mask_bits` holds the whole 1-bit bitmap and outlives the call.
    let mask = unsafe { CreateBitmap(n, n, 1, 1, mask_bits.as_ptr().cast()) };
    let icon = if mask.is_null() {
        std::ptr::null_mut()
    } else {
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        // SAFETY: both bitmaps are live; the icon copies them.
        unsafe { CreateIconIndirect(&ii) }
    };
    // SAFETY: the bitmaps were made above and are not used after; the icon has its
    // own copies.
    unsafe {
        DeleteObject(color);
        if !mask.is_null() {
            DeleteObject(mask);
        }
    }
    (!icon.is_null()).then_some(Icon(icon))
}
