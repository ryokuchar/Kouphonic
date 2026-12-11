//! Native geometry and error presentation stay here. No storage writes or OS policy changes.
use crate::settings::{ColorTheme, WindowGeometry};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::Window;
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::{HWND as NativeHwnd, LPARAM, LRESULT, WPARAM},
    UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            GetClientRect, GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, KillTimer,
            SPI_GETCLIENTAREAANIMATION, SW_SHOWMAXIMIZED, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer,
            SetWindowPos, ShowWindow, SystemParametersInfoW, WINDOWPLACEMENT,
        },
    },
};

/// Existing Win32 fallback, independent of Slint window/backend initialization.
/// One best-effort call only; failure retains the caller's stderr and exit code.
pub fn show_startup_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Kouphonic could not start"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// The publisher may opt into embedding a public GitHub repository URL.
pub fn project_repository_url() -> Option<&'static str> {
    let repository: Option<&std::ffi::CStr> = include!(concat!(env!("OUT_DIR"), "/public_repository.rs"));
    repository.and_then(|url| url.to_str().ok())
}

/// Delegate to the user's default HTTPS browser with the existing player HWND.
/// Success means the Windows shell accepted the request, not that the page loaded.
pub fn open_project_repository(window: &Window) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    let destination = project_repository_url().ok_or("This build has no GitHub repository link.")?;
    let hwnd = handle(window).ok_or("The player window is unavailable; GitHub could not be opened.")?;
    // Match the native picker: Shell extensions can require an STA, and every
    // successful initialization (including S_FALSE) needs its own balanced exit.
    struct BrowserApartment;
    impl Drop for BrowserApartment {
        fn drop(&mut self) { unsafe { CoUninitialize() }; }
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
        .ok().map_err(|error| format!("Could not initialize the GitHub browser handoff: {error}"))?;
    let _apartment = BrowserApartment;
    let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    let url: Vec<u16> = destination.encode_utf16().chain(Some(0)).collect();
    // The validated URL and fixed verb are NUL-terminated UTF-16.
    let result = unsafe {
        ShellExecuteW(hwnd, verb.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    } as usize;
    if result > 32 { Ok(()) }
    else { Err(format!("Could not open GitHub in your default browser (Windows shell result {result}).")) }
}

const SIZING_HOOK: usize = 0x4B4F5553; // KOUS, only on the owned player window.
struct SizingState {
    hwnd: Cell<HWND>,
    sizing: Cell<bool>,
    sampled: Cell<bool>,
    failed: Cell<bool>,
    callback: RefCell<Box<dyn FnMut(u32, u32, bool)>>,
}
/// UI-thread-only native sizing wakeup. Timer exists only inside the Windows
/// move/size loop, where Winit's outer event-loop timer dispatch is suspended.
pub struct SizingHook {
    state: Option<Box<SizingState>>,
}
impl SizingHook {
    pub fn install(
        window: &Window,
        callback: impl FnMut(u32, u32, bool) + 'static,
    ) -> Result<Self, &'static str> {
        let hwnd = handle(window).ok_or("Native sizing window is unavailable.")?;
        let mut state = Box::new(SizingState {
            hwnd: Cell::new(hwnd),
            sizing: Cell::new(false),
            sampled: Cell::new(false),
            failed: Cell::new(false),
            callback: RefCell::new(Box::new(callback)),
        });
        // Box address stays stable through hook lifetime; no cross-thread access.
        if !unsafe {
            SetWindowSubclass(
                NativeHwnd(hwnd),
                Some(sizing_proc),
                SIZING_HOOK,
                (&mut *state as *mut SizingState) as usize,
            )
        }
        .as_bool()
        {
            return Err("Native sizing hook could not be installed.");
        }
        Ok(Self { state: Some(state) })
    }
    pub fn failed(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.failed.get())
    }
    /// Detach while userdata remains alive. Drop retries a failed removal and
    /// conservatively retains the record rather than freeing live userdata.
    pub fn detach(&mut self) -> Result<(), &'static str> {
        if let Some(state) = &self.state {
            let hwnd = state.hwnd.get();
            if !hwnd.is_null() {
                state.sizing.set(false);
                unsafe {
                    KillTimer(hwnd, SIZING_HOOK);
                }
                if !unsafe {
                    RemoveWindowSubclass(NativeHwnd(hwnd), Some(sizing_proc), SIZING_HOOK)
                }
                .as_bool()
                {
                    return Err("Native sizing hook could not be removed.");
                }
                state.hwnd.set(std::ptr::null_mut());
            }
        }
        Ok(())
    }
}
impl Drop for SizingHook {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            let hwnd = state.hwnd.get();
            if !hwnd.is_null() {
                unsafe {
                    KillTimer(hwnd, SIZING_HOOK);
                }
                if !unsafe {
                    RemoveWindowSubclass(NativeHwnd(hwnd), Some(sizing_proc), SIZING_HOOK)
                }
                .as_bool()
                {
                    // Never free live callback userdata after a failed removal.
                    // One window-sized record is retained until process exit.
                    // Its callback holds only a weak UI reference, no workers.
                    let _ = Box::leak(state);
                }
            }
        }
    }
}
unsafe extern "system" fn sizing_proc(
    hwnd: NativeHwnd,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SetWindowSubclass retains this stable Box until explicit removal or the
    // nonclient-destroy message. All callbacks execute on the owning UI thread.
    let state = unsafe { &*(data as *const SizingState) };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match message {
            0x0231 => {
                // WM_ENTERSIZEMOVE
                state.sizing.set(true);
                state.sampled.set(false);
                if unsafe { SetTimer(hwnd.0, SIZING_HOOK, 16, None) } == 0 {
                    state.failed.set(true);
                }
            }
            0x0232 => {
                // WM_EXITSIZEMOVE
                state.sizing.set(false);
                unsafe {
                    KillTimer(hwnd.0, SIZING_HOOK);
                }
            }
            0x0082 => {
                // WM_NCDESTROY: no callback/timer survives the window.
                state.sizing.set(false);
                unsafe {
                    KillTimer(hwnd.0, SIZING_HOOK);
                    let _ = RemoveWindowSubclass(hwnd, Some(sizing_proc), SIZING_HOOK);
                }
                state.hwnd.set(std::ptr::null_mut());
            }
            _ => {}
        }
        if state.sizing.get() && message == 0x0113 && wparam.0 == SIZING_HOOK {
            let mut client = RECT::default();
            if unsafe { GetClientRect(hwnd.0, &mut client) } != 0 {
                let w = (client.right - client.left).max(0) as u32;
                let h = (client.bottom - client.top).max(0) as u32;
                if w > 0
                    && h > 0
                    && let Ok(mut callback) = state.callback.try_borrow_mut()
                {
                    callback(w, h, !state.sampled.replace(true));
                }
            } else {
                state.failed.set(true);
            }
        }
    }));
    if outcome.is_err() {
        state.failed.set(true);
        unsafe {
            KillTimer(hwnd.0, SIZING_HOOK);
        }
    }
    if message == 0x0113 && wparam.0 == SIZING_HOOK {
        LRESULT(0)
    } else {
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}
/// Read-only OS preference. Failure conservatively disables presentation motion.
pub fn animations_enabled() -> bool {
    let mut enabled: i32 = 0;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        ) != 0
            && enabled != 0
    }
}
pub fn is_minimized(window: &Window) -> bool {
    handle(window).is_some_and(|hwnd| unsafe { IsIconic(hwnd) != 0 })
}
pub fn clipboard_owner(window: &Window) -> usize {
    handle(window).map_or(0, |handle| handle as usize)
}
fn handle(window: &Window) -> Option<HWND> {
    let persistent = window.window_handle();
    let native = persistent.window_handle().ok()?;
    let RawWindowHandle::Win32(native) = native.as_raw() else {
        return None;
    };
    Some(native.hwnd.get() as HWND)
}

/// Restore a minimized owned window before a separate, observable foreground
/// request. No topmost state or global input policy is changed.
pub fn restore_minimized(window: &Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE;
    if let Some(hwnd) = handle(window) && unsafe { IsIconic(hwnd) } != 0 {
        unsafe { ShowWindow(hwnd, SW_RESTORE); }
    }
}

/// Repair only the owned window's normal bounds on an explicit Show request.
/// Hidden windows can outlive the monitor/work area they occupied. Maximized
/// bounds belong to Windows; resizing them would damage maximize/restore state.
pub fn recover_visible_bounds(window: &Window) -> Result<bool, &'static str> {
    recover_normal_bounds(handle(window).ok_or("The native restore window is unavailable.")?)
}

fn recover_normal_bounds(hwnd: HWND) -> Result<bool, &'static str> {
    unsafe {
        let mut changed = false;
        // Moving onto another monitor can synchronously change DPI and bounds.
        // Re-read the outcome, allowing one correction at the destination DPI.
        // Never turn a failed fit into an ongoing geometry/resize poll.
        for attempt in 0..=2 {
            if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
                return Ok(changed);
            }
            let mut outer = RECT::default();
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetWindowRect(hwnd, &mut outer) == 0
                || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0
            {
                return Err("Restored window work-area geometry could not be read.");
            }
            let repaired = visible_bounds(outer, info.rcWork)
                .ok_or("Restored window work-area geometry is invalid.")?;
            if same_bounds(outer, repaired) {
                return Ok(changed);
            }
            if attempt == 2 || SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                repaired.left,
                repaired.top,
                repaired.right - repaired.left,
                repaired.bottom - repaired.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
            {
                return Err("Restored window could not be fitted to the current work area.");
            }
            changed = true;
        }
        Err("Restored window could not be fitted to the current work area.")
    }
}

fn same_bounds(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

fn visible_bounds(outer: RECT, work: RECT) -> Option<RECT> {
    let width = outer.right.checked_sub(outer.left)?;
    let height = outer.bottom.checked_sub(outer.top)?;
    let work_width = work.right.checked_sub(work.left)?;
    let work_height = work.bottom.checked_sub(work.top)?;
    if width <= 0 || height <= 0 || work_width <= 0 || work_height <= 0 {
        return None;
    }
    let width = width.min(work_width);
    let height = height.min(work_height);
    let left = outer.left.clamp(work.left, work.right - width);
    let top = outer.top.clamp(work.top, work.bottom - height);
    Some(RECT { left, top, right: left + width, bottom: top + height })
}

/// Finite presentation with native interruption ownership. User/system moves,
/// resize, snap, DPI or system commands supersede the captured opening bounds.
pub struct OpeningEffect(super::opening::Effect);
impl OpeningEffect {
    pub fn prepare(window:&Window)->Result<Self,&'static str>{
        Ok(Self(super::opening::Effect::prepare(handle(window).ok_or("Opening window is unavailable.")?)?))
    }
    pub fn step(&mut self,progress:f32)->bool{self.0.step(progress)}
    pub fn finish(&mut self)->Result<(),&'static str>{self.0.finish()}
}
/// Install on the owned player HWND, independently of tray registration.
pub fn session_end_hook(
    window: &Window,
    owner: std::rc::Rc<super::session_end::SessionEnd>,
) -> Result<super::session_end::SessionEndHook, &'static str> {
    let persistent = window.window_handle();
    let handle = persistent.window_handle().map_err(|_| "Session window is unavailable.")?;
    super::session_end::SessionEndHook::install(handle, owner)
}

/// One explicit launch request, never a continuing promise of input ownership.
#[derive(Debug, serde::Serialize)]
pub struct ForegroundRequestOutcome {
    status: &'static str,
    target_pid: u32,
    target_hwnd: Option<usize>,
    request_attempted: bool,
    request_returned_nonzero: Option<bool>,
    foreground_hwnd: usize,
    foreground_pid: u32,
    exact_foreground_match: bool,
}
impl ForegroundRequestOutcome {
    fn needs_attention(&self) -> bool {
        self.request_attempted && !self.exact_foreground_match
    }
}

fn foreground_request_for_handle(
    target: Option<usize>,
    pid: u32,
    eligibility: impl FnOnce(usize) -> Result<(), &'static str>,
    mut observe: impl FnMut() -> (usize, u32),
    request: impl FnOnce(usize) -> bool,
) -> ForegroundRequestOutcome {
    let mut outcome = ForegroundRequestOutcome {
        status: "unavailable",
        target_pid: pid,
        target_hwnd: target,
        request_attempted: false,
        request_returned_nonzero: None,
        foreground_hwnd: 0,
        foreground_pid: 0,
        exact_foreground_match: false,
    };
    let Some(hwnd) = target else { return outcome };
    if let Err(reason) = eligibility(hwnd) {
        outcome.status = reason;
        return outcome;
    }
    let before = observe();
    if before == (hwnd, pid) {
        outcome.status = "already_foreground";
        outcome.foreground_hwnd = before.0;
        outcome.foreground_pid = before.1;
        outcome.exact_foreground_match = true;
        return outcome;
    }
    outcome.request_attempted = true;
    outcome.request_returned_nonzero = Some(request(hwnd));
    let after = observe();
    outcome.foreground_hwnd = after.0;
    outcome.foreground_pid = after.1;
    outcome.exact_foreground_match = after == (hwnd, pid);
    outcome.status = if outcome.exact_foreground_match {
        "foreground_observed"
    } else {
        "not_foreground"
    };
    outcome
}

/// UI-thread-only documented Win32 request. No keys, input attachment or retry.
pub fn request_foreground_once(window: &Window) -> ForegroundRequestOutcome {
    use windows_sys::Win32::{
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
            SetForegroundWindow,
        },
    };
    let pid = unsafe { GetCurrentProcessId() };
    let outcome = foreground_request_for_handle(
        handle(window).map(|hwnd| hwnd as usize),
        pid,
        |hwnd| {
            let hwnd = hwnd as HWND;
            if unsafe { IsWindow(hwnd) } == 0 {
                return Err("invalid_target");
            }
            let mut owner = 0;
            if unsafe { GetWindowThreadProcessId(hwnd, &mut owner) } == 0 || owner != pid {
                return Err("foreign_or_unavailable_owner");
            }
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                return Err("hidden_target");
            }
            if unsafe { IsIconic(hwnd) } != 0 {
                return Err("minimized_target");
            }
            Ok(())
        },
        || {
            let foreground = unsafe { GetForegroundWindow() };
            let mut owner = 0;
            if !foreground.is_null() {
                unsafe { GetWindowThreadProcessId(foreground, &mut owner) };
            }
            (foreground as usize, owner)
        },
        |hwnd| unsafe { SetForegroundWindow(hwnd as HWND) != 0 },
    );
    if outcome.needs_attention() && let Some(hwnd)=outcome.target_hwnd {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FlashWindowEx,FLASHWINFO,FLASHW_TRAY};
        let attention=FLASHWINFO {cbSize:std::mem::size_of::<FLASHWINFO>() as u32,hwnd:hwnd as HWND,dwFlags:FLASHW_TRAY,uCount:3,dwTimeout:0};
        unsafe {FlashWindowEx(&attention);}
    }
    outcome
}
pub fn capture(window: &Window) -> Option<WindowGeometry> {
    let hwnd = handle(window)?;
    unsafe {
        // Minimized geometry must never overwrite the last normal/maximized state.
        if IsIconic(hwnd) != 0 {
            return None;
        }
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut placement) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let r = placement.rcNormalPosition;
        Some(WindowGeometry {
            width: logical_extent((r.right - r.left).max(1) as u32, dpi),
            height: logical_extent((r.bottom - r.top).max(1) as u32, dpi),
            maximized: placement.showCmd == SW_SHOWMAXIMIZED as u32,
        })
    }
}
/// Convert the adopted outer minimum to Slint/Winit's client constraints.
/// Read the actual frame at this DPI; never add it to the outer minimum.
pub fn client_minimum(window: &Window) -> Option<(f32, f32)> {
    let hwnd = handle(window)?;
    unsafe {
        if IsIconic(hwnd) != 0 {
            return None;
        }
        let mut outer = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let frame_x = (outer.right - outer.left - client.right + client.left).max(0);
        let frame_y = (outer.bottom - outer.top - client.bottom + client.top).max(0);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return None;
        }
        let scale = window.scale_factor();
        // A small current work area takes precedence over the normal minimum.
        // Express the physical allowance using Slint's actual app scale.
        Some((
            (physical_extent(640, dpi).min(info.rcWork.right - info.rcWork.left) - frame_x).max(1)
                as f32
                / scale,
            (physical_extent(480, dpi).min(info.rcWork.bottom - info.rcWork.top) - frame_y).max(1)
                as f32
                / scale,
        ))
    }
}
/// Sample explicit-restore constraints at the native destination scale. Winit
/// updates its native DPI synchronously, but can buffer the corresponding Slint
/// scale event while our lifecycle callback runs. Respect its app-scale override
/// policy and publish that same scale now, before fitting/opening the window.
pub fn restore_client_minimum(window: &Window) -> Option<(f32, f32)> {
    use slint::winit_030::{WinitWindowAccessor, winit::dpi::PhysicalSize};
    let hwnd = handle(window)?;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        return None;
    }
    let previous_scale = window.scale_factor();
    if std::env::var("SLINT_SCALE_FACTOR").is_err() {
        let scale_factor = dpi as f32 / 96.;
        if scale_factor != previous_scale {
            window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor });
        }
    }
    let minimum = client_minimum(window)?;
    let scale = window.scale_factor();
    if scale != previous_scale {
        // The adapter caches logical constraints. When only scale changes its
        // equality fence can omit republishing Winit's stored physical minimum.
        // Refresh that physical minimum before the next bounded fit, too.
        let _ = window.with_winit_window(|owned| owned.set_min_inner_size(Some(PhysicalSize::new(
            (minimum.0 * scale).round() as u32,
            (minimum.1 * scale).round() as u32,
        ))));
    }
    Some(minimum)
}
pub fn restore(window: &Window, geometry: WindowGeometry) -> Result<(), &'static str> {
    let hwnd = handle(window).ok_or("The native window is unavailable for geometry restore.")?;
    unsafe {
        let mut outer = RECT::default();
        let mut client = RECT::default();
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowRect(hwnd, &mut outer) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || GetMonitorInfoW(monitor, &mut info) == 0
        {
            return Err("Window work-area geometry could not be read.");
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let work = info.rcWork;
        let width = bounded_extent(geometry.width, 640, dpi, work.right - work.left);
        let height = bounded_extent(geometry.height, 480, dpi, work.bottom - work.top);
        // The new window's current monitor selects the work area; center there.
        let x = centered_axis(work.left, work.right - work.left, width);
        let y = centered_axis(work.top, work.bottom - work.top, height);
        if SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) == 0
        {
            return Err("Saved window geometry could not be restored.");
        }
        if geometry.maximized {
            ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        }
    }
    Ok(())
}

fn centered_axis(origin: i32, work_extent: i32, window_extent: i32) -> i32 {
    origin + (work_extent - window_extent) / 2
}
fn physical_extent(logical: u32, dpi: u32) -> i32 {
    ((u64::from(logical) * u64::from(dpi.max(96)) + 48) / 96).min(i32::MAX as u64) as i32
}
fn logical_extent(physical: u32, dpi: u32) -> u32 {
    let dpi = u64::from(dpi.max(96));
    ((u64::from(physical) * 96 + dpi / 2) / dpi) as u32
}
fn bounded_extent(saved: u32, minimum: u32, dpi: u32, work: i32) -> i32 {
    let scale = |v: u32| physical_extent(v, dpi);
    let maximum = work.max(1);
    let minimum = (u64::from(minimum) * u64::from(dpi.max(96)))
        .div_ceil(96)
        .min(i32::MAX as u64) as i32;
    let minimum = minimum.min(maximum);
    // If the work area is smaller than the normal minimum, fitting the visible
    // window takes precedence. This changes only this window's restoration.
    scale(saved.min(8192)).clamp(minimum, maximum)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn restore_bounds_preserves_usable_geometry_and_repairs_disconnected_monitor() {
        let work = rect(-1920, 40, 0, 1080);
        let usable = rect(-1500, 180, -500, 880);
        assert!(same_bounds(visible_bounds(usable, work).unwrap(), usable));
        // The old monitor was right of the remaining negative-coordinate one.
        let detached = rect(2000, -300, 3000, 400);
        assert!(same_bounds(
            visible_bounds(detached, work).unwrap(),
            rect(-1000, 40, 0, 740),
        ));
        // Preserve dimensions and apply only the translation needed for access.
        assert!(same_bounds(
            visible_bounds(rect(-2100, 900, -1100, 1600), work).unwrap(),
            rect(-1920, 380, -920, 1080),
        ));
    }

    #[test]
    fn restore_bounds_fits_smaller_work_area_and_rejects_invalid_observations() {
        let work = rect(80, -640, 560, -320);
        assert!(same_bounds(
            visible_bounds(rect(50, 20, 1650, 1220), work).unwrap(), work,
        ));
        // Invalid native observations must not manufacture a replacement size.
        for invalid in [rect(0, 0, 0, 10), rect(0, 0, 10, -1), rect(i32::MIN, 0, i32::MAX, 10)] {
            assert!(visible_bounds(invalid, work).is_none());
            assert!(visible_bounds(work, invalid).is_none());
        }
    }

    #[test]
    fn hidden_native_restore_repairs_actual_bounds_once_and_preserves_style() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GWL_EXSTYLE, WS_POPUP,
        };
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let hwnd = unsafe {
            CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP,
                -30000, -30000, 12000, 10000, std::ptr::null_mut(),
                std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
        };
        assert!(!hwnd.is_null());
        struct Owned(HWND);
        impl Drop for Owned {
            fn drop(&mut self) { unsafe { DestroyWindow(self.0); } }
        }
        let _owned = Owned(hwnd);
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        assert_eq!(recover_normal_bounds(hwnd), Ok(true));
        let mut actual = RECT::default();
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            assert_ne!(GetWindowRect(hwnd, &mut actual), 0);
            assert_ne!(GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info), 0);
        }
        assert!(same_bounds(visible_bounds(actual, info.rcWork).unwrap(), actual));
        assert_eq!(recover_normal_bounds(hwnd), Ok(false));
        assert_eq!(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }, style);
        assert_eq!(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }, 0);
    }

    #[test]
    fn foreground_launch_invalid_foreign_hidden_or_minimized_target_never_requests() {
        let missing = foreground_request_for_handle(
            None,
            7,
            |_| panic!("Missing handle"),
            || panic!("Missing handle"),
            |_| panic!("Missing handle"),
        );
        assert_eq!(missing.status, "unavailable");
        assert!(!missing.request_attempted);
        assert!(!missing.needs_attention());
        for reason in [
            "invalid_target",
            "foreign_or_unavailable_owner",
            "hidden_target",
            "minimized_target",
        ] {
            let result = foreground_request_for_handle(
                Some(11),
                7,
                |_| Err(reason),
                || panic!("Ineligible target"),
                |_| panic!("Ineligible target"),
            );
            assert_eq!(result.status, reason);
            assert!(!result.request_attempted);
            assert!(!result.needs_attention());
        }
    }

    #[test]
    fn foreground_launch_already_foreground_requires_exact_hwnd_and_pid() {
        let result = foreground_request_for_handle(
            Some(11),
            7,
            |_| Ok(()),
            || (11, 7),
            |_| panic!("Already foreground"),
        );
        assert_eq!(result.status, "already_foreground");
        assert!(result.exact_foreground_match);
        assert_eq!(result.request_returned_nonzero, None);
        assert!(!result.needs_attention());
        for observed in [(12, 7), (11, 8)] {
            let calls = Cell::new(0);
            let result = foreground_request_for_handle(
                Some(11),
                7,
                |_| Ok(()),
                || observed,
                |hwnd| {
                    assert_eq!(hwnd, 11);
                    calls.set(calls.get() + 1);
                    false
                },
            );
            assert_eq!(calls.get(), 1);
            assert_eq!(result.status, "not_foreground");
            assert!(!result.exact_foreground_match);
        }
    }

    #[test]
    fn foreground_launch_return_value_and_observed_match_are_independent() {
        for returned in [false, true] {
            for matched in [false, true] {
                let observations = Cell::new(0);
                let calls = Cell::new(0);
                let result = foreground_request_for_handle(
                    Some(11),
                    7,
                    |_| Ok(()),
                    || {
                        observations.set(observations.get() + 1);
                        if observations.get() == 2 && matched {
                            (11, 7)
                        } else {
                            (12, 9)
                        }
                    },
                    |hwnd| {
                        assert_eq!(hwnd, 11);
                        calls.set(calls.get() + 1);
                        returned
                    },
                );
                assert_eq!(calls.get(), 1);
                assert_eq!(observations.get(), 2);
                assert!(result.request_attempted);
                assert_eq!(result.request_returned_nonzero, Some(returned));
                assert_eq!(result.exact_foreground_match, matched);
                assert_eq!(result.needs_attention(), !matched);
                assert_eq!(
                    result.status,
                    if matched {
                        "foreground_observed"
                    } else {
                        "not_foreground"
                    }
                );
            }
        }
    }

    #[test]
    fn foreground_launch_null_foreground_is_unresolved_not_success() {
        let result = foreground_request_for_handle(Some(11), 7, |_| Ok(()), || (0, 0), |_| false);
        assert_eq!(result.status, "not_foreground");
        assert_eq!(result.foreground_hwnd, 0);
        assert_eq!(result.foreground_pid, 0);
        assert!(!result.exact_foreground_match);
        assert_eq!(result.request_returned_nonzero, Some(false));
    }
    #[test]
    fn workspace_settings_hidden_center_handles_negative_monitor_offsets_and_tiny_areas() {
        assert_eq!(centered_axis(-1920, 1920, 1000), -1460);
        assert_eq!(centered_axis(40, 1080, 700), 230);
        assert_eq!(
            centered_axis(-480, 480, bounded_extent(1000, 640, 192, 480)),
            -480
        );
        assert_eq!(
            centered_axis(64, 320, bounded_extent(700, 480, 120, 320)),
            64
        );
    }
    #[test]
    fn parity_correction_fractional_dpi_geometry_is_stable_over_repeated_cycles() {
        for dpi in [96, 101, 110, 120, 125, 144, 168, 192] {
            for saved in [641, 657, 737, 1000, 1014, 1361, 8192] {
                let mut logical = saved;
                for _ in 0..100 {
                    let physical = physical_extent(logical, dpi) as u32;
                    logical = logical_extent(physical, dpi);
                    assert_eq!(logical, saved, "dpi={dpi} saved={saved}");
                }
            }
            for physical in [817, 921, 1266, 1267, 1268, 2560] {
                let first = logical_extent(physical, dpi);
                let canonical = physical_extent(first, dpi);
                assert!((i64::from(canonical) - i64::from(physical)).abs() <= 1);
                assert_eq!(logical_extent(canonical as u32, dpi), first);
            }
        }
        assert_eq!(logical_extent(1268, 120), 1014);
        assert_eq!(physical_extent(1014, 120), 1268);
    }
    #[test]
    fn parity_saved_outer_geometry_clamps_invalid_and_dpi_changed_extents() {
        assert_eq!(bounded_extent(1000, 640, 120, 1920), 1250);
        assert_eq!(bounded_extent(700, 480, 120, 1080), 875);
        assert_eq!(bounded_extent(0, 640, 120, 1920), 800);
        assert_eq!(bounded_extent(u32::MAX, 640, 120, 1280), 1280);
        assert_eq!(bounded_extent(1000, 640, 192, 480), 480);
        for dpi in [96, 120, 144, 192] {
            for value in [0, 1, 639, 1000, 8192, u32::MAX] {
                let actual = bounded_extent(value, 640, dpi, 1600);
                assert!(actual > 0 && actual <= 1600);
                assert!(actual >= ((640 * dpi / 96) as i32).min(1600));
            }
        }
    }
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
}
fn set_dwm_attribute(hwnd: HWND, attribute: u32, value: u32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            std::ptr::from_ref(&value).cast(),
            std::mem::size_of::<u32>() as u32,
        ) >= 0
    }
}

/// Apply the app's title-bar preference to its original HWND.
pub fn apply_title_bar_theme(window: &Window, theme: ColorTheme) {
    use slint::winit_030::{WinitWindowAccessor, winit::window::Theme};
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    const DWMWA_COLOR_DEFAULT: u32 = u32::MAX;
    const fn colorref(red: u8, green: u8, blue: u8) -> u32 {
        u32::from_le_bytes([red, green, blue, 0])
    }
    let Some(hwnd) = handle(window) else {
        return;
    };
    let (caption, text, fallback) = match theme {
        ColorTheme::System => (DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT, None),
        ColorTheme::Light => (colorref(233, 233, 235), colorref(22, 21, 25), Some(Theme::Light)),
        ColorTheme::Dark => (colorref(40, 39, 40), colorref(245, 245, 245), Some(Theme::Dark)),
    };
    let caption_applied = set_dwm_attribute(hwnd, DWMWA_CAPTION_COLOR, caption);
    let text_applied = set_dwm_attribute(hwnd, DWMWA_TEXT_COLOR, text);
    if !caption_applied || !text_applied {
        // Explicit caption colors require Windows 11. Keep the native theme
        // path on older systems and avoid leaving a partially applied pair.
        if caption_applied {
            set_dwm_attribute(hwnd, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT);
        }
        if text_applied {
            set_dwm_attribute(hwnd, DWMWA_TEXT_COLOR, DWMWA_COLOR_DEFAULT);
        }
        let _ = window.with_winit_window(|owned| owned.set_theme(fallback));
    }
}

// DWM cloaking is restricted to the newly created owned window.
pub struct StartupReveal {
    hwnd: HWND,
    cloaked: bool,
}
impl StartupReveal {
    pub fn prepare(window: &Window) -> Result<Self, &'static str> {
        let hwnd = handle(window).ok_or("Native startup window is not ready.")?;
        if !set_dwm_attribute(hwnd, 13, 1) {
            return Err("Startup window could not be prepared for reveal.");
        }
        Ok(Self {
            hwnd,
            cloaked: true,
        })
    }
    pub fn reveal(&mut self) -> Result<(), &'static str> {
        if self.cloaked {
            if !set_dwm_attribute(self.hwnd, 13, 0) {
                return Err("Startup window could not be revealed.");
            }
            self.cloaked = false;
        }
        Ok(())
    }
}
impl Drop for StartupReveal {
    fn drop(&mut self) {
        let _ = self.reveal();
    }
}
/// Set an explicit backend size before show so preferred-size mapping cannot
/// overwrite the restored outer size. Dispatch updates Slint without a sleep.
pub fn synchronize_client(window: &Window) {
    let Some(hwnd) = handle(window) else {
        return;
    };
    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) } != 0 {
        let size = slint::PhysicalSize::new(
            (client.right - client.left).max(1) as u32,
            (client.bottom - client.top).max(1) as u32,
        );
        window.set_size(size);
        window.dispatch_event(slint::platform::WindowEvent::Resized {
            size: size.to_logical(window.scale_factor()),
        });
    }
}
pub fn client_is_synchronized(window: &Window) -> bool {
    let Some(hwnd) = handle(window) else {
        return false;
    };
    let mut client = RECT::default();
    (unsafe { GetClientRect(hwnd, &mut client) != 0 })
        && window.size().width == (client.right - client.left).max(1) as u32
        && window.size().height == (client.bottom - client.top).max(1) as u32
}
pub fn center_normal(window: &Window) {
    let Some(hwnd) = handle(window) else {
        return;
    };
    unsafe {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut placement) == 0
            || placement.showCmd == SW_SHOWMAXIMIZED as u32
        {
            return;
        }
        let mut outer = RECT::default();
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowRect(hwnd, &mut outer) == 0
            || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0
        {
            return;
        }
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        let work = info.rcWork;
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
