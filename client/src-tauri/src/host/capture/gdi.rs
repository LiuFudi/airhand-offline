//! Reliable GDI capture fallback for virtual displays / drivers where DXGI Desktop
//! Duplication repeatedly returns DXGI_ERROR_ACCESS_LOST.
//!
//! This path is slower because the desktop pixels are copied through system memory,
//! but it keeps the session usable instead of showing a black picture while the
//! capture thread reopens Desktop Duplication hundreds of times per minute.

use std::ffi::c_void;
use std::slice;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSOR_SUPPRESSED, CURSORINFO, GetCursorInfo,
};

use airhand_proto::session::CursorVisibility;

use super::{CaptureUpdate, Capturer, FramePool};

pub struct GdiCapturer {
    desktop: RECT,
    width: u32,
    height: u32,
    screen: windows::Win32::Graphics::Gdi::HDC,
    mem: windows::Win32::Graphics::Gdi::HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
}

unsafe impl Send for GdiCapturer {}

impl GdiCapturer {
    pub fn open(index: u8) -> Result<Self> {
        crate::host::desktop::follow();
        let displays = super::dxgi::displays()?;
        let d = displays
            .get(index as usize)
            .ok_or_else(|| anyhow!("display {index} doesn't exist"))?;
        let desktop = RECT {
            left: d.x,
            top: d.y,
            right: d.x + d.width as i32,
            bottom: d.y + d.height as i32,
        };
        let (width, height) = (d.width, d.height);
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(anyhow!("unexpected display size {width}x{height}"));
        }

        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err(anyhow!("GetDC failed"));
            }
            let mem = CreateCompatibleDC(Some(screen));
            if mem.is_invalid() {
                let _ = ReleaseDC(None, screen);
                return Err(anyhow!("CreateCompatibleDC failed"));
            }
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative height: top-down rows, the layout expected by Frame.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                match CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(b) if !bits.is_null() => b,
                    _ => {
                        let _ = DeleteDC(mem);
                        let _ = ReleaseDC(None, screen);
                        return Err(anyhow!("CreateDIBSection failed"));
                    }
                };
            let old = SelectObject(mem, bitmap.into());
            if old.is_invalid() {
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(mem);
                let _ = ReleaseDC(None, screen);
                return Err(anyhow!("SelectObject failed"));
            }
            Ok(Self {
                desktop,
                width,
                height,
                screen,
                mem,
                bitmap,
                old,
                bits,
            })
        }
    }

    fn cursor(&self) -> (CursorVisibility, bool) {
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut ci) }.is_err()
            || ci.flags.0 & CURSOR_SHOWING.0 == 0
            || ci.flags.0 & CURSOR_SUPPRESSED.0 != 0
        {
            return (CursorVisibility::Hidden, true);
        }
        let here = (self.desktop.left..self.desktop.right).contains(&ci.ptScreenPos.x)
            && (self.desktop.top..self.desktop.bottom).contains(&ci.ptScreenPos.y);
        (CursorVisibility::Shown, here)
    }
}

impl Capturer for GdiCapturer {
    fn next(
        &mut self,
        _timeout: std::time::Duration,
        pool: &mut FramePool,
        draw: bool,
    ) -> Result<CaptureUpdate> {
        unsafe {
            BitBlt(
                self.mem,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.screen),
                self.desktop.left,
                self.desktop.top,
                SRCCOPY | CAPTUREBLT,
            )
            .context("BitBlt")?;
        }

        let mut frame = pool.checkout(self.width, self.height);
        let f = std::sync::Arc::get_mut(&mut frame).expect("unique frame");
        let count = self.width as usize * self.height as usize * 4;
        let src = unsafe { slice::from_raw_parts(self.bits.cast::<u8>(), count) };
        f.pixels_mut().copy_from_slice(src);
        f.captured = Instant::now();
        pool.keep(&frame);

        let (visibility, here) = self.cursor();
        let mut update = CaptureUpdate {
            frame: Some(frame.clone()),
            cursor_visibility: Some(visibility),
            cursor_here: Some(here),
            ..Default::default()
        };
        // CAPTUREBLT doesn't include the hardware cursor. Keep the local cursor
        // path working; game mode can still control the remote mouse, although
        // the fallback cannot provide the exact system cursor bitmap.
        if draw {
            update.drawn = Some(frame);
        }
        Ok(update)
    }
}

impl Drop for GdiCapturer {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem);
            let _ = ReleaseDC(None, self.screen);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test --lib gdi_fallback_captures_a_frame -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn gdi_fallback_captures_a_frame() {
        let displays = super::super::dxgi::displays().unwrap();
        assert!(!displays.is_empty(), "no desktop display");
        let mut cap = GdiCapturer::open(0).unwrap();
        let mut pool = FramePool::default();
        let update = cap
            .next(std::time::Duration::from_millis(100), &mut pool, false)
            .unwrap();
        let frame = update.frame.expect("no GDI frame");
        assert_eq!(
            (frame.width, frame.height),
            (displays[0].width, displays[0].height)
        );
        assert_eq!(
            frame.pixels().unwrap().len(),
            frame.width as usize * frame.height as usize * 4
        );
        println!("GDI captured {}x{}", frame.width, frame.height);
    }
}
