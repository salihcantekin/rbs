//! The system cursor's shape on Windows (ADR-0247 decision 7). Cold path: called only
//! by the cursor track's writer thread, never by the Raw Input handler.
//!
//! `GetCursorInfo` gives the current `HCURSOR` (the shape's key) and whether it is
//! shown; the image is read only when the writer meets a key it has not seen:
//! `GetIconInfo` for the bitmaps and hot spot, `GetDIBits` for their pixels, and
//! [`cursor_model`](crate::cursor_model) for the RGBA. An animated cursor gives the
//! frame `GetIconInfo` returns. The accessibility pointer size is already in the
//! bitmap; `scale` is the system DPI over 96.

use rbs_input::CursorShape;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, RGBQUAD, ReleaseDC,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HICON, ICONINFO, LoadCursorW,
};
use windows::core::PCWSTR;

use crate::cursor_model::{self, Pixels};

/// The current cursor handle and whether it is shown, or `None` when the call fails
/// (secure desktop, no cursor).
fn info() -> Option<(isize, bool)> {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid CURSORINFO with `cbSize` set, as the call requires.
    unsafe { GetCursorInfo(&mut info) }.ok()?;
    Some((
        info.hCursor.0 as isize,
        info.flags.0 & CURSOR_SHOWING.0 != 0,
    ))
}

/// The current shape's key: the cursor handle, `None` when there is none.
pub(crate) fn key() -> Option<u64> {
    info().and_then(|(handle, _)| (handle != 0).then_some(handle as u64))
}

/// Whether the OS hides the cursor now (`CURSOR_SHOWING` clear).
pub(crate) fn hidden() -> Option<bool> {
    info().map(|(_, shown)| !shown)
}

/// Deletes the bitmaps `GetIconInfo` created, on every path out.
struct Bitmaps(ICONINFO);

impl Drop for Bitmaps {
    fn drop(&mut self) {
        for bitmap in [self.0.hbmColor, self.0.hbmMask] {
            if !bitmap.is_invalid() {
                // SAFETY: GetIconInfo created this bitmap for the caller, who owns it.
                let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            }
        }
    }
}

/// The screen DC, released on every path out.
struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: the DC came from GetDC(None) on this thread and is released once.
        let _ = unsafe { ReleaseDC(None, self.0) };
    }
}

/// A BITMAPINFO with room for a 1-bit bitmap's two colour entries.
#[repr(C)]
struct MonoInfo {
    header: BITMAPINFOHEADER,
    colours: [RGBQUAD; 2],
}

fn header(width: i32, height: i32, bits: u16) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // Negative: rows top down.
        biHeight: -height,
        biPlanes: 1,
        biBitCount: bits,
        biCompression: BI_RGB.0,
        ..Default::default()
    }
}

fn size_of(bitmap: HBITMAP) -> Option<(i32, i32)> {
    let mut bm = BITMAP::default();
    // SAFETY: `bm` is a BITMAP and the size passed is its size; the handle is a bitmap
    // GetIconInfo returned and is alive until `Bitmaps` drops.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(std::ptr::from_mut(&mut bm).cast()),
        )
    };
    (got != 0 && bm.bmWidth > 0 && bm.bmHeight > 0).then_some((bm.bmWidth, bm.bmHeight))
}

fn read_bits(dc: HDC, bitmap: HBITMAP, width: i32, height: i32, bits: u16) -> Option<Vec<u8>> {
    let stride = if bits == 1 {
        cursor_model::mono_stride(width as u32)
    } else {
        width as usize * 4
    };
    let mut out = vec![0u8; stride * height as usize];
    let mut info = MonoInfo {
        header: header(width, height, bits),
        colours: [RGBQUAD::default(); 2],
    };
    // SAFETY: `out` holds `height` rows of the DIB stride for `bits`, and `info` is a
    // BITMAPINFOHEADER followed by room for the two colours a 1-bit DIB writes; the
    // bitmap is not selected into any DC.
    let rows = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(out.as_mut_ptr().cast()),
            std::ptr::from_mut(&mut info).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
        )
    };
    (rows == height).then_some(out)
}

/// The standard cursor name for `handle`, when it is one of the shared system cursors.
fn standard_name(handle: isize) -> Option<&'static str> {
    cursor_model::STANDARD.iter().find_map(|&(id, name)| {
        // SAFETY: a MAKEINTRESOURCE id with no module loads a shared system cursor,
        // which must not be destroyed; nothing here frees it.
        let system = unsafe { LoadCursorW(None, PCWSTR(id as usize as *const u16)) }.ok()?;
        (system.0 as isize == handle).then_some(name)
    })
}

/// The current cursor's image, or `None` when there is none or a call fails.
pub(crate) fn shape() -> Option<CursorShape> {
    let (handle, _) = info()?;
    if handle == 0 {
        return None;
    }
    let mut icon = ICONINFO::default();
    // SAFETY: `handle` is the live HCURSOR GetCursorInfo returned; an HCURSOR is an
    // HICON. The bitmaps it creates are deleted by `Bitmaps`.
    unsafe { GetIconInfo(HICON(handle as *mut _), &mut icon) }.ok()?;
    let bitmaps = Bitmaps(icon);
    // SAFETY: GetDC(None) is the screen DC; `ScreenDc` releases it.
    let dc = ScreenDc(unsafe { GetDC(None) });
    let (width, height, Pixels { rgba, invert }) = if bitmaps.0.hbmColor.is_invalid() {
        let (w, h2) = size_of(bitmaps.0.hbmMask)?;
        let mask = read_bits(dc.0, bitmaps.0.hbmMask, w, h2, 1)?;
        let h = h2 / 2;
        (w, h, cursor_model::from_mono(&mask, w as u32, h as u32)?)
    } else {
        let (w, h) = size_of(bitmaps.0.hbmColor)?;
        let colour = read_bits(dc.0, bitmaps.0.hbmColor, w, h, 32)?;
        let mask = if bitmaps.0.hbmMask.is_invalid() {
            Vec::new()
        } else {
            read_bits(dc.0, bitmaps.0.hbmMask, w, h, 1).unwrap_or_default()
        };
        (
            w,
            h,
            cursor_model::from_colour(&colour, &mask, w as u32, h as u32)?,
        )
    };
    // SAFETY: no arguments; reads the system DPI.
    let dpi = unsafe { GetDpiForSystem() };
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    Some(CursorShape {
        key: handle as u64,
        size_pt: [width as f32 / scale, height as f32 / scale],
        hot_pt: [
            bitmaps.0.xHotspot as f32 / scale,
            bitmaps.0.yHotspot as f32 / scale,
        ],
        scale,
        width: width as u32,
        height: height as u32,
        rgba,
        name: standard_name(handle),
        invert,
    })
}
