use crate::Edge;
use crate::crossing_effect::{Aperture, CrossingEffect, reference_scale, select_display};
use std::{
    ffi::c_void,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP,
            HDC, HGDIOBJ, SelectObject,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HTTRANSPARENT,
                MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SPI_GETCLIENTAREAANIMATION,
                SW_SHOWNOACTIVATE, ShowWindow, SystemParametersInfoW, ULW_ALPHA,
                UpdateLayeredWindow, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::{BOOL, Error, Result, w},
};

use super::{cursor_pos, physical_monitors};

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn show(edge: Edge, fraction: Option<u16>, departing: bool, landed: Option<(i32, i32)>) {
    use std::sync::atomic::Ordering;
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = thread::Builder::new()
        .name("hopscot-crossing".into())
        .spawn(move || {
            if let Err(error) = animate(edge, fraction, departing, landed, generation) {
                log::debug!("could not display crossing effect: {error}");
            }
        });
}

fn animate(
    edge: Edge,
    fraction: Option<u16>,
    departing: bool,
    landed: Option<(i32, i32)>,
    generation: u64,
) -> Result<()> {
    use std::sync::atomic::Ordering;
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let monitors = physical_monitors()?;
    let Some((display, point)) =
        select_display(&monitors, edge, fraction, departing, landed, cursor_pos())
    else {
        return Ok(());
    };
    let module = unsafe { GetModuleHandleW(None)? };
    let name = w!("HopscotCrossingOverlay");
    static CLASS: OnceLock<bool> = OnceLock::new();
    if !*CLASS.get_or_init(|| unsafe {
        RegisterClassW(&WNDCLASSW {
            hInstance: module.into(),
            lpszClassName: name,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        }) != 0
    }) {
        return Err(Error::from_win32());
    }
    let hwnd = Window(unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            name,
            name,
            WS_POPUP,
            point.0,
            point.1,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        )?
    });
    let dpi = unsafe { GetDpiForWindow(hwnd.0) };
    let mut motion = BOOL(1);
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut motion as *mut BOOL).cast()),
            Default::default(),
        )
    };
    let Some(effect) = CrossingEffect::selected(Aperture {
        display,
        point,
        edge,
        departing,
        reduced_motion: !motion.as_bool(),
        dark: true,
        scale: reference_scale(display, dpi.max(96) as f32 / 96.0),
    }) else {
        return Ok(());
    };
    let (left, top, right, bottom) = effect.bounds();
    let size = SIZE {
        cx: right - left,
        cy: bottom - top,
    };
    if size.cx <= 0 || size.cy <= 0 {
        return Ok(());
    }
    let mut surface = Surface::new(size)?;
    let source = POINT::default();
    let target = POINT { x: left, y: top };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    let started = Instant::now();
    let mut shown = false;
    while generation == GENERATION.load(Ordering::Relaxed) {
        let seconds = started.elapsed().as_secs_f32();
        if seconds >= effect.duration() {
            break;
        }
        effect.paint(surface.pixels(), seconds);
        unsafe {
            UpdateLayeredWindow(
                hwnd.0,
                None,
                Some(&target),
                Some(&size),
                Some(surface.dc),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            if !shown {
                let _ = ShowWindow(hwnd.0, SW_SHOWNOACTIVATE);
                shown = true;
            }
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        let frame = (started.elapsed().as_secs_f64() * 60.0).floor() as u64 + 1;
        thread::sleep(
            (started + Duration::from_secs_f64(frame as f64 / 60.0))
                .saturating_duration_since(Instant::now()),
        );
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut c_void,
    len: usize,
}

impl Surface {
    fn new(size: SIZE) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(Error::from_win32());
            }
            let mut surface = Self {
                dc,
                bitmap: HBITMAP::default(),
                previous: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                len: size.cx as usize * size.cy as usize,
            };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.cx,
                    biHeight: -size.cy,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            surface.bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut surface.bits, None, 0)?;
            surface.previous = SelectObject(dc, surface.bitmap.into());
            if surface.previous.is_invalid() || surface.bits.is_null() {
                return Err(Error::from_win32());
            }
            std::ptr::write_bytes(surface.bits.cast::<u32>(), 0, surface.len);
            Ok(surface)
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // The 32-bit top-down DIB has exactly one u32 per pixel and owns this buffer.
        unsafe { std::slice::from_raw_parts_mut(self.bits.cast(), self.len) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}
