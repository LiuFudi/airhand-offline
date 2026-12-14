//! Windows Graphics Capture fallback for virtual displays whose Desktop
//! Duplication path returns black or unexpectedly low-rate frames.
//!
//! WGC goes through the system compositor instead of `IDXGIOutputDuplication`.
//! That makes it the preferred fallback for third-party VDD drivers before the
//! much slower GDI BitBlt path. The capture callback copies the compositor's
//! BGRA frame into a latest-frame slot; the regular capture thread still owns
//! pacing, cursor reporting and encoder integration.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::session::CursorVisibility;
use anyhow::{Result, anyhow, bail};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSOR_SUPPRESSED, CURSORINFO, GetCursorInfo,
};
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame as WgcFrame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

use super::{CaptureUpdate, Capturer, FramePool};

type Shared = Arc<(Mutex<SharedState>, Condvar)>;

#[derive(Default)]
struct SharedState {
    seq: u64,
    frame: Option<Arc<PackedFrame>>,
    error: Option<String>,
    closed: bool,
}

struct PackedFrame {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    captured: Instant,
}

struct WgcHandler {
    shared: Shared,
}

impl GraphicsCaptureApiHandler for WgcHandler {
    type Flags = Shared;
    type Error = String;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { shared: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut WgcFrame<'_>,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let width = frame.width();
        let height = frame.height();
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(format!("unexpected WGC frame size {width}x{height}"));
        }

        let buffer = frame
            .buffer()
            .map_err(|e| format!("WGC frame buffer: {e}"))?;
        let mut packed = Vec::new();
        let pixels = buffer.as_nopadding_buffer(&mut packed);
        if pixels.len() < expected {
            return Err(format!(
                "WGC frame buffer is too small: {} < {expected}",
                pixels.len()
            ));
        }
        let frame = Arc::new(PackedFrame {
            pixels: pixels[..expected].to_vec(),
            width,
            height,
            captured: Instant::now(),
        });

        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.seq += 1;
        state.frame = Some(frame);
        state.error = None;
        cv.notify_all();
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.closed = true;
        cv.notify_all();
        Ok(())
    }
}

pub struct WgcCapturer {
    shared: Shared,
    control: Option<CaptureControl<WgcHandler, String>>,
    desktop: RECT,
    last_seq: u64,
}

impl WgcCapturer {
    pub fn open(index: u8) -> Result<Self> {
        crate::host::desktop::follow();
        let displays = super::dxgi::displays()?;
        let display = displays
            .get(index as usize)
            .ok_or_else(|| anyhow!("display {index} doesn't exist"))?;
        let monitor = Monitor::enumerate()?
            .into_iter()
            .find(|m| monitor_matches(m, &display.name))
            .ok_or_else(|| anyhow!("WGC monitor {} wasn't found", display.name))?;
        let shared: Shared = Arc::new((Mutex::new(SharedState::default()), Condvar::new()));
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared.clone(),
        );
        let control = WgcHandler::start_free_threaded(settings)
            .map_err(|e| anyhow!("starting Windows Graphics Capture: {e}"))?;
        let d = display.clone();
        Ok(Self {
            shared,
            control: Some(control),
            desktop: RECT {
                left: d.x,
                top: d.y,
                right: d.x + d.width as i32,
                bottom: d.y + d.height as i32,
            },
            last_seq: 0,
        })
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

fn monitor_matches(monitor: &Monitor, display: &str) -> bool {
    monitor
        .device_name()
        .map(|name| {
            name.trim_start_matches(r"\\.\")
                .eq_ignore_ascii_case(display)
        })
        .unwrap_or(false)
}

impl Capturer for WgcCapturer {
    fn next(
        &mut self,
        timeout: Duration,
        pool: &mut FramePool,
        draw: bool,
    ) -> Result<CaptureUpdate> {
        let deadline = Instant::now() + timeout;
        let frame = {
            let (lock, cv) = &*self.shared;
            let mut state = lock.lock().unwrap();
            loop {
                if state.seq > self.last_seq {
                    self.last_seq = state.seq;
                    if let Some(frame) = state.frame.clone() {
                        break frame;
                    }
                }
                if let Some(error) = state.error.take() {
                    bail!("Windows Graphics Capture failed: {error}");
                }
                if state.closed {
                    bail!("Windows Graphics Capture closed the monitor session");
                }
                if self
                    .control
                    .as_ref()
                    .is_some_and(|control| control.is_finished())
                {
                    bail!("Windows Graphics Capture worker stopped");
                }
                let now = Instant::now();
                if now >= deadline {
                    return Ok(CaptureUpdate::default());
                }
                let (next, _) = cv.wait_timeout(state, deadline - now).unwrap();
                state = next;
            }
        };

        let expected = frame.width as usize * frame.height as usize * 4;
        if frame.pixels.len() < expected {
            bail!("Windows Graphics Capture returned a short frame");
        }
        let mut out = pool.checkout(frame.width, frame.height);
        let f = Arc::get_mut(&mut out).expect("unique frame");
        f.pixels_mut().copy_from_slice(&frame.pixels[..expected]);
        f.captured = frame.captured;
        pool.keep(&out);

        let (visibility, here) = self.cursor();
        let mut update = CaptureUpdate {
            frame: Some(out.clone()),
            cursor_visibility: Some(visibility),
            cursor_here: Some(here),
            ..Default::default()
        };
        // WGC excludes the hardware cursor. Until a richer system-cursor reader
        // is attached, game mode still uses the existing cursor state channel;
        // normal desktop mode shows the DOM cursor overlay on the controller.
        if draw {
            update.drawn = Some(out);
        }
        Ok(update)
    }
}

impl Drop for WgcCapturer {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_matching_is_independent_of_the_win32_prefix() {
        let display = "DISPLAY12";
        assert_eq!(r"\\.\DISPLAY12".trim_start_matches(r"\\.\"), display);
        assert!(
            !r"\\.\DISPLAY1"
                .trim_start_matches(r"\\.\")
                .eq_ignore_ascii_case(display)
        );
    }

    /// `cargo test --lib wgc::tests::captures_a_frame -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn captures_a_frame() {
        let displays = super::super::dxgi::displays().unwrap();
        assert!(!displays.is_empty(), "no display");
        let mut cap = WgcCapturer::open(0).unwrap();
        let mut pool = FramePool::default();
        let update = cap.next(Duration::from_secs(3), &mut pool, false).unwrap();
        let frame = update.frame.expect("WGC didn't deliver a frame");
        assert_eq!(
            (frame.width, frame.height),
            (displays[0].width, displays[0].height)
        );
        assert_eq!(
            frame.pixels().unwrap().len(),
            frame.width as usize * frame.height as usize * 4
        );
        println!("WGC captured {}x{}", frame.width, frame.height);
    }
}
