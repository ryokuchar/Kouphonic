//! Finite owned-window opening. User/system geometry always supersedes it.
use std::{cell::Cell, marker::PhantomData, rc::Rc};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const HOOK: usize = 0x4b4f5555;
struct State {
    hwnd: Cell<HWND>,
    bounds: RECT,
    style: isize,
    writing: Cell<bool>,
    interrupted: Cell<bool>,
}
impl State {
    fn restore_style(&self) -> bool {
        let hwnd = self.hwnd.get();
        if hwnd.is_null() {
            return true;
        }
        if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } == self.style {
            return true;
        }
        let writing = self.writing.replace(true);
        let alpha = unsafe { SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, self.style);
        }
        let success = alpha != 0 && unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } == self.style;
        self.writing.set(writing);
        success
    }
    fn interrupt(&self) {
        self.interrupted.set(true);
        // Never restore old bounds here or on later Drop. WM_WINDOWPOSCHANGING
        // may be delivering a new move/resize/snap rectangle right now.
        self.restore_style();
    }
}
pub struct Effect {
    state: Option<Box<State>>,
    _ui: PhantomData<Rc<()>>,
}
impl Effect {
    pub fn prepare(hwnd: HWND) -> Result<Self, &'static str> {
        let mut bounds = RECT::default();
        if hwnd.is_null() || unsafe { GetWindowRect(hwnd, &mut bounds) } == 0 {
            return Err("Opening window bounds are unavailable.");
        }
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        if style & WS_EX_LAYERED as isize != 0 {
            return Err("Opening cannot replace an existing layered style.");
        }
        let mut effect = Self {
            state: Some(Box::new(State {
                hwnd: Cell::new(hwnd),
                bounds,
                style,
                writing: Cell::new(false),
                interrupted: Cell::new(false),
            })),
            _ui: PhantomData,
        };
        let state = effect.state.as_mut().unwrap();
        if unsafe {
            SetWindowSubclass(
                hwnd,
                Some(procedure),
                HOOK,
                (&mut **state as *mut State) as usize,
            )
        } == 0
        {
            effect.state.take();
            return Err("Opening interruption hook is unavailable.");
        }
        state.writing.set(true);
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
        }
        state.writing.set(false);
        if !effect.step(0.) {
            let _ = effect.finish();
            return Err("Opening could not be prepared.");
        }
        Ok(effect)
    }
    pub fn step(&mut self, progress: f32) -> bool {
        let Some(state) = self.state.as_ref() else {
            return false;
        };
        if state.interrupted.get() || state.hwnd.get().is_null() {
            return false;
        }
        let p = progress.clamp(0., 1.);
        let scale = 0.94 + 0.06 * p;
        let w = state.bounds.right - state.bounds.left;
        let h = state.bounds.bottom - state.bounds.top;
        let width = (w as f32 * scale).round() as i32;
        let height = (h as f32 * scale).round() as i32;
        state.writing.set(true);
        let success = unsafe {
            SetLayeredWindowAttributes(state.hwnd.get(), 0, (255. * p).round() as u8, LWA_ALPHA)
                != 0
                && !state.interrupted.get()
                && SetWindowPos(
                    state.hwnd.get(),
                    std::ptr::null_mut(),
                    state.bounds.left + (w - width) / 2,
                    state.bounds.top + (h - height) / 2,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                ) != 0
        };
        state.writing.set(false);
        success && !state.interrupted.get()
    }
    pub fn finish(&mut self) -> Result<(), &'static str> {
        let Some(state) = self.state.as_ref() else {
            return Ok(());
        };
        let hwnd = state.hwnd.get();
        let mut success = state.restore_style();
        if !hwnd.is_null() && !state.interrupted.get() {
            state.writing.set(true);
            success &= unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    state.bounds.left,
                    state.bounds.top,
                    state.bounds.right - state.bounds.left,
                    state.bounds.bottom - state.bounds.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            } != 0;
            state.writing.set(false);
        }
        if !hwnd.is_null() && unsafe { RemoveWindowSubclass(hwnd, Some(procedure), HOOK) } == 0 {
            return Err("Opening interruption hook could not be removed.");
        }
        self.state.take();
        if success {
            Ok(())
        } else {
            Err("Opening did not restore window presentation.")
        }
    }
}
impl Drop for Effect {
    fn drop(&mut self) {
        if self.finish().is_err()
            && let Some(state) = self.state.take()
        {
            let _ = Box::leak(state);
        }
    }
}
unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let state = unsafe { &*(data as *const State) };
    match message {
        WM_ENTERSIZEMOVE | WM_DPICHANGED => state.interrupt(),
        WM_SYSCOMMAND
            if matches!(
                (wparam as u32) & 0xfff0,
                SC_MOVE | SC_SIZE | SC_MAXIMIZE | SC_MINIMIZE | SC_RESTORE
            ) =>
        {
            state.interrupt()
        }
        WM_WINDOWPOSCHANGING if !state.writing.get() && lparam != 0 => {
            let position = unsafe { &*(lparam as *const WINDOWPOS) };
            if position.flags & (SWP_NOMOVE | SWP_NOSIZE) != (SWP_NOMOVE | SWP_NOSIZE) {
                state.interrupt();
            }
        }
        WM_NCDESTROY => {
            state.hwnd.set(std::ptr::null_mut());
            unsafe {
                RemoveWindowSubclass(hwnd, Some(procedure), HOOK);
            }
        }
        _ => (),
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> HWND {
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                20,
                30,
                600,
                400,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }
    #[test]
    fn external_move_resize_and_snap_supersede_opening_including_drop() {
        for command in [WM_ENTERSIZEMOVE, WM_WINDOWPOSCHANGING] {
            let hwnd = fixture();
            let mut opening = Effect::prepare(hwnd).unwrap();
            assert!(opening.step(0.3));
            if command == WM_ENTERSIZEMOVE {
                unsafe {
                    SendMessageW(hwnd, command, 0, 0);
                }
            }
            assert_ne!(
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        111,
                        222,
                        777,
                        555,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                },
                0
            );
            assert!(!opening.step(0.7));
            drop(opening);
            let mut rect = RECT::default();
            unsafe {
                GetWindowRect(hwnd, &mut rect);
            }
            assert_eq!(
                (
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top
                ),
                (111, 222, 777, 555)
            );
            assert_eq!(
                unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_LAYERED as isize,
                0
            );
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }
    #[test]
    fn uninterrupted_opening_restores_original_geometry_and_style() {
        let hwnd = fixture();
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let mut opening = Effect::prepare(hwnd).unwrap();
        assert_ne!(
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            },
            0
        );
        assert!(opening.step(0.5));
        opening.finish().unwrap();
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut rect);
        }
        assert_eq!(
            (
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top
            ),
            (20, 30, 600, 400)
        );
        assert_eq!(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }, style);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
