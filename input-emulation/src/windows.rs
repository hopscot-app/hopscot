use super::error::{EmulationError, WindowsEmulationCreationError};
use input_event::{
    BTN_BACK, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Event, HOPSCOT_INJECTED_EXTRA_INFO,
    KeyboardEvent, PointerEvent, scancode,
};

use async_trait::async_trait;
use std::collections::HashSet;
use std::io;
use std::ops::BitOrAssign;
use std::time::{Duration, Instant};
use tokio::task::AbortHandle;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, EnumDisplayMonitors, HDC, HMONITOR, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT_0, KEYEVENTF_EXTENDEDKEY, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetPhysicalCursorPos,
    GetSystemMetrics, LWA_ALPHA, RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes,
    SetPhysicalCursorPos, ShowWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, XBUTTON1, XBUTTON2,
};
use windows::core::PCWSTR;

use super::{Edge, Emulation, EmulationHandle};
use input_event::screen_edge::{Monitor, fraction_at_exposed_edge, landing_point};

const DEFAULT_REPEAT_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_REPEAT_INTERVAL: Duration = Duration::from_millis(32);
const UIPI_LOG_COOLDOWN: Duration = Duration::from_secs(2);

pub(crate) struct WindowsEmulation {
    repeat_task: Option<AbortHandle>,
    rem_x: f64,
    rem_y: f64,
    pressed_buttons: HashSet<u32>,
    last_refusal_log: Option<Instant>,
    last_cursor: Option<(i32, i32)>,
}

impl WindowsEmulation {
    pub(crate) fn new() -> Result<Self, WindowsEmulationCreationError> {
        Ok(Self {
            repeat_task: None,
            rem_x: 0.0,
            rem_y: 0.0,
            pressed_buttons: HashSet::new(),
            last_refusal_log: None,
            last_cursor: None,
        })
    }

    fn consume_subpixel(&mut self, dx: f64, dy: f64) -> (i32, i32) {
        self.rem_x += dx;
        self.rem_y += dy;
        let ix = self.rem_x.trunc() as i32;
        let iy = self.rem_y.trunc() as i32;
        self.rem_x -= ix as f64;
        self.rem_y -= iy as f64;
        (ix, iy)
    }

    fn handle_send_result(&mut self, res: Result<(), EmulationError>) -> bool {
        if let Err(e) = res {
            self.kill_repeat_task();
            self.rem_x = 0.0;
            self.rem_y = 0.0;
            let should_log = self
                .last_refusal_log
                .is_none_or(|t| t.elapsed() >= UIPI_LOG_COOLDOWN);
            if should_log {
                self.last_refusal_log = Some(Instant::now());
                log::warn!(
                    "{e}; keeping emulation active for automatic recovery on normal windows (use elevated mode to control admin windows)"
                );
            }
            return true;
        }
        false
    }

    fn release_pressed_buttons(&mut self) {
        for button in self.pressed_buttons.drain().collect::<Vec<_>>() {
            let _ = mouse_button(button, 0);
        }
    }
}

#[async_trait]
impl Emulation for WindowsEmulation {
    async fn enter_at(&mut self, edge: Edge, fraction: u16) -> Result<(), EmulationError> {
        let monitors = physical_monitors().map_err(|error| io::Error::other(error.to_string()))?;
        let point = landing_point(&monitors, edge, fraction)
            .ok_or_else(|| io::Error::other("Windows reported no usable monitors"))?;
        unsafe { SetPhysicalCursorPos(point.0, point.1) }
            .map_err(|error| io::Error::other(error.to_string()))?;
        log::debug!("cursor landed at {point:?} on {edge:?} (fraction {fraction})");
        self.rem_x = 0.0;
        self.rem_y = 0.0;
        self.last_cursor = Some(point);
        Ok(())
    }

    async fn consume(&mut self, event: Event, _: EmulationHandle) -> Result<(), EmulationError> {
        if let Event::Pointer(PointerEvent::Motion { time: _, dx, dy }) = event {
            let (ix, iy) = self.consume_subpixel(dx, dy);
            if ix != 0 || iy != 0 {
                let before = cursor_pos();
                let res = rel_mouse(ix, iy);
                if self.handle_send_result(res) {
                    return Err(EmulationError::InputRefused { dx, dy });
                }
                let after = cursor_pos();
                let (bdx, bdy) =
                    blocked_motion_delta(ix, iy, dx, dy, self.last_cursor, before, after);
                self.last_cursor = after.or(before);
                if bdx != 0.0 || bdy != 0.0 {
                    return Err(EmulationError::InputRefused { dx: bdx, dy: bdy });
                }
            }
            return Ok(());
        }
        let res = match event {
            Event::Pointer(pointer_event) => match pointer_event {
                PointerEvent::Motion { .. } => unreachable!(),
                PointerEvent::Button {
                    time: _,
                    button,
                    state,
                } => {
                    match state {
                        0 => {
                            self.pressed_buttons.remove(&button);
                        }
                        1 => {
                            self.pressed_buttons.insert(button);
                        }
                        _ => {}
                    }
                    mouse_button(button, state)
                }
                PointerEvent::Axis {
                    time: _,
                    axis,
                    value,
                } => scroll(axis, value as i32),
                PointerEvent::AxisDiscrete120 { axis, value } => scroll(axis, value),
            },
            Event::Keyboard(keyboard_event) => match keyboard_event {
                KeyboardEvent::Key {
                    time: _,
                    key,
                    state,
                } => {
                    match state {
                        // released
                        0 => self.kill_repeat_task(),
                        // pressed
                        1 => self.spawn_repeat_task(key).await,
                        _ => {}
                    }
                    key_event(key, state)
                }
                KeyboardEvent::Modifiers { .. } => Ok(()),
            },
        };
        self.handle_send_result(res);
        Ok(())
    }

    async fn create(&mut self, _handle: EmulationHandle) {}

    async fn destroy(&mut self, _handle: EmulationHandle) {
        self.kill_repeat_task();
        self.release_pressed_buttons();
        self.rem_x = 0.0;
        self.rem_y = 0.0;
        self.last_cursor = None;
    }

    async fn terminate(&mut self) {
        self.kill_repeat_task();
        self.release_pressed_buttons();
        self.rem_x = 0.0;
        self.rem_y = 0.0;
        self.last_cursor = None;
    }
}

fn physical_monitors() -> windows::core::Result<Vec<Monitor>> {
    unsafe extern "system" fn collect(
        _: HMONITOR,
        _: HDC,
        rect: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        // EnumDisplayMonitors calls synchronously with a monitor rectangle and our Vec pointer.
        let rect = unsafe { &*rect };
        let monitors = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        if rect.left < rect.right && rect.top < rect.bottom {
            monitors.push(Monitor {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
        true.into()
    }

    let mut monitors = Vec::new();
    unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if previous.0.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        let result = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&mut monitors as *mut Vec<Monitor>) as isize),
        )
        .ok();
        SetThreadDpiAwarenessContext(previous);
        result?;
    }
    Ok(monitors)
}

pub fn position_at_edge(edge: Edge) -> Option<u16> {
    fraction_at_exposed_edge(&physical_monitors().ok()?, edge, cursor_pos()?)
}

fn edge_coordinate(origin: i32, extent: i32, fraction: u16) -> i32 {
    let clearance = if extent > 20 { 10 } else { 0 };
    let lo = origin + clearance;
    let hi = origin + extent - 1 - clearance;
    let point = origin + ((extent - 1) as f64 * fraction as f64 / u16::MAX as f64).round() as i32;
    point.clamp(lo, hi)
}

pub fn flash_edge(edge: Edge, fraction: Option<u16>) {
    std::thread::spawn(move || {
        if let Err(error) = show_edge_flash(edge, fraction.unwrap_or(u16::MAX / 2)) {
            log::debug!("could not show Windows edge flash: {error}");
        }
    });
}

fn show_edge_flash(edge: Edge, fraction: u16) -> windows::core::Result<()> {
    static CLASS_NAME: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    static REGISTERED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let class_name = CLASS_NAME.get_or_init(|| "HopscotCrossingOverlay\0".encode_utf16().collect());
    let module = unsafe { GetModuleHandleW(None)? };
    let registered = REGISTERED.get_or_init(|| {
        let brush = unsafe { CreateSolidBrush(COLORREF(0x00e65f31)) };
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module.into(),
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: brush,
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
        };
        unsafe { RegisterClassW(&class) != 0 }
    });
    if !registered {
        return Err(windows::core::Error::from_win32());
    }

    let x0 = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let y0 = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if width <= 0 || height <= 0 {
        return Ok(());
    }
    let bar = 8;
    let length = 180.min(width.min(height));
    let x = (edge_coordinate(x0, width, fraction) - length / 2).clamp(x0, x0 + width - length);
    let y = (edge_coordinate(y0, height, fraction) - length / 2).clamp(y0, y0 + height - length);
    let (x, y, w, h) = match edge {
        Edge::Left => (x0, y, bar, length),
        Edge::Right => (x0 + width - bar, y, bar, length),
        Edge::Top => (x, y0, length, bar),
        Edge::Bottom => (x, y0 + height - bar, length, bar),
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(module.into()),
            None,
        )?
    };
    unsafe {
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 190, LWA_ALPHA)?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
    }
    let started = Instant::now();
    let duration = Duration::from_millis(210);
    while started.elapsed() < duration {
        let progress = (started.elapsed().as_secs_f64() / duration.as_secs_f64()).min(1.0);
        let alpha = (190.0 * (1.0 - progress).powi(3)) as u8;
        if unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) }.is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    unsafe { DestroyWindow(hwnd)? };
    Ok(())
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl WindowsEmulation {
    async fn spawn_repeat_task(&mut self, key: u32) {
        // there can only be one repeating key and it's
        // always the last to be pressed
        self.kill_repeat_task();
        let repeat_task = tokio::task::spawn_local(async move {
            tokio::time::sleep(DEFAULT_REPEAT_DELAY).await;
            loop {
                if let Err(e) = key_event(key, 1) {
                    // This task cannot hand the error to the emulation task, so log it
                    // and stop repeating. The key-up for this key is still sent as usual.
                    log::warn!("stopping key repeat for key {key}: {e}");
                    break;
                }
                tokio::time::sleep(DEFAULT_REPEAT_INTERVAL).await;
            }
        });
        self.repeat_task = Some(repeat_task.abort_handle());
    }
    fn kill_repeat_task(&mut self) {
        if let Some(task) = self.repeat_task.take() {
            task.abort();
        }
    }
}

/// Submits one input event, returning an error if the operating system refuses it.
///
/// `SendInput` returns zero when the event was not inserted into the input stream,
/// either because UIPI blocked it (for example while a window with a higher integrity
/// level has focus) or because another thread blocked input. Windows does not say
/// which. Looping until the call succeeds would block the single-threaded runtime for
/// as long as the refusal lasts, so the failure is reported to the caller instead.
fn cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    if unsafe { GetPhysicalCursorPos(&mut pt) }.is_ok() {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

fn blocked_motion_delta(
    ix: i32,
    iy: i32,
    dx: f64,
    dy: f64,
    prev_cursor: Option<(i32, i32)>,
    before: Option<(i32, i32)>,
    after: Option<(i32, i32)>,
) -> (f64, f64) {
    let (Some((bx, by)), Some((ax, ay))) = (before, after) else {
        return (dx, dy);
    };
    let (px, py) = prev_cursor.unwrap_or((bx, by));
    let blocked_x = ix != 0 && ax == bx && ax == px;
    let blocked_y = iy != 0 && ay == by && ay == py;
    (
        if blocked_x { dx } else { 0.0 },
        if blocked_y { dy } else { 0.0 },
    )
}

fn send_input(input: INPUT) -> Result<(), EmulationError> {
    // SAFETY: `input` is a fully initialized `INPUT` and `cbSize` is the size of one
    // `INPUT`, as required by `SendInput`.
    if unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) } == 0 {
        return Err(io::Error::other(
            "SendInput refused the event (blocked by UIPI or another thread)",
        )
        .into());
    }
    Ok(())
}

fn send_mouse_input(mi: MOUSEINPUT) -> Result<(), EmulationError> {
    send_input(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    })
}

fn send_keyboard_input(ki: KEYBDINPUT) -> Result<(), EmulationError> {
    send_input(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    })
}
fn rel_mouse(dx: i32, dy: i32) -> Result<(), EmulationError> {
    let mi = MOUSEINPUT {
        dx,
        dy,
        mouseData: 0,
        dwFlags: MOUSEEVENTF_MOVE,
        time: 0,
        dwExtraInfo: HOPSCOT_INJECTED_EXTRA_INFO,
    };
    send_mouse_input(mi)
}

fn mouse_button(button: u32, state: u32) -> Result<(), EmulationError> {
    let dw_flags = match state {
        0 => match button {
            BTN_LEFT => MOUSEEVENTF_LEFTUP,
            BTN_RIGHT => MOUSEEVENTF_RIGHTUP,
            BTN_MIDDLE => MOUSEEVENTF_MIDDLEUP,
            BTN_BACK => MOUSEEVENTF_XUP,
            BTN_FORWARD => MOUSEEVENTF_XUP,
            _ => return Ok(()),
        },
        1 => match button {
            BTN_LEFT => MOUSEEVENTF_LEFTDOWN,
            BTN_RIGHT => MOUSEEVENTF_RIGHTDOWN,
            BTN_MIDDLE => MOUSEEVENTF_MIDDLEDOWN,
            BTN_BACK => MOUSEEVENTF_XDOWN,
            BTN_FORWARD => MOUSEEVENTF_XDOWN,
            _ => return Ok(()),
        },
        _ => return Ok(()),
    };
    let mouse_data = match button {
        BTN_BACK => XBUTTON1 as u32,
        BTN_FORWARD => XBUTTON2 as u32,
        _ => 0,
    };
    let mi = MOUSEINPUT {
        dx: 0,
        dy: 0, // no movement
        mouseData: mouse_data,
        dwFlags: dw_flags,
        time: 0,
        dwExtraInfo: HOPSCOT_INJECTED_EXTRA_INFO,
    };
    send_mouse_input(mi)
}

fn scroll(axis: u8, value: i32) -> Result<(), EmulationError> {
    // WHEEL is positive up but HWHEEL positive right, like lan-mouse's horizontal axis
    let (event_type, value) = match axis {
        0 => (MOUSEEVENTF_WHEEL, value.saturating_neg()),
        1 => (MOUSEEVENTF_HWHEEL, value),
        _ => return Ok(()),
    };
    let mi = MOUSEINPUT {
        dx: 0,
        dy: 0,
        mouseData: value as u32,
        dwFlags: event_type,
        time: 0,
        dwExtraInfo: HOPSCOT_INJECTED_EXTRA_INFO,
    };
    send_mouse_input(mi)
}

fn key_event(key: u32, state: u8) -> Result<(), EmulationError> {
    let scancode = match linux_keycode_to_windows_scancode(key) {
        Some(code) => code,
        None => return Ok(()),
    };
    let extended = scancode > 0xff;
    let scancode = scancode & 0xff;
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags.bitor_assign(KEYEVENTF_EXTENDEDKEY);
    }
    if state == 0 {
        flags.bitor_assign(KEYEVENTF_KEYUP);
    }
    let ki = KEYBDINPUT {
        wVk: Default::default(),
        wScan: scancode,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: HOPSCOT_INJECTED_EXTRA_INFO,
    };
    send_keyboard_input(ki)
}

fn linux_keycode_to_windows_scancode(linux_keycode: u32) -> Option<u16> {
    let linux_scancode = match scancode::Linux::try_from(linux_keycode) {
        Ok(s) => s,
        Err(_) => {
            log::warn!("unknown keycode: {linux_keycode}");
            return None;
        }
    };
    log::trace!("linux code: {linux_scancode:?}");
    let windows_scancode = match scancode::Windows::try_from(linux_scancode) {
        Ok(s) => s,
        Err(_) => {
            log::warn!("failed to translate linux code into windows scancode: {linux_scancode:?}");
            return None;
        }
    };
    log::trace!("windows code: {windows_scancode:?}");
    Some(windows_scancode as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subpixel_deltas_accumulate_without_dropping_fractional_motion() {
        let mut emu = WindowsEmulation::new().unwrap();
        assert_eq!(emu.consume_subpixel(0.4, -0.4), (0, 0));
        assert_eq!(emu.consume_subpixel(0.4, -0.4), (0, 0));
        assert_eq!(emu.consume_subpixel(0.4, -0.4), (1, -1));
        // Residual should now be ~0.2, -0.2
        assert_eq!(emu.consume_subpixel(0.4, -0.4), (0, 0));
        assert_eq!(emu.consume_subpixel(0.4, -0.4), (1, -1));
    }

    #[test]
    fn blocked_motion_detects_silent_uipi_freeze_without_lag_false_positives() {
        // Normal cursor motion where cursor displaced between before and after
        assert_eq!(
            blocked_motion_delta(
                10,
                0,
                10.0,
                0.0,
                Some((500, 500)),
                Some((500, 500)),
                Some((510, 500))
            ),
            (0.0, 0.0)
        );
        // Deferred displacement seen at next packet's `before` vs `prev_cursor`
        assert_eq!(
            blocked_motion_delta(
                10,
                0,
                10.0,
                0.0,
                Some((500, 500)),
                Some((510, 500)),
                Some((510, 500))
            ),
            (0.0, 0.0)
        );
        // Cursor completely frozen across consecutive packets (e.g. UIPI-blocked or edge-clamped without hook)
        assert_eq!(
            blocked_motion_delta(
                12,
                2,
                12.0,
                2.0,
                Some((500, 500)),
                Some((500, 500)),
                Some((500, 500))
            ),
            (12.0, 2.0)
        );
        // An unavailable cursor position (e.g. UAC Secure Desktop) counts as blocked.
        assert_eq!(
            blocked_motion_delta(12, 0, 12.0, 0.0, Some((500, 500)), None, None),
            (12.0, 0.0)
        );
    }
}
