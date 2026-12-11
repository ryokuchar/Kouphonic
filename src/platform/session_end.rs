//! UI-thread committed-session fence shared by the player and tray HWNDs.
//! WM_ENDSESSION must not return while the registered original-owner drain runs.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use raw_window_handle::{RawWindowHandle, WindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION},
    },
};

#[derive(Default)]
pub struct SessionEnd {
    handler: RefCell<Option<Box<dyn FnMut()>>>,
    running: Cell<bool>,
    completed: Cell<bool>,
}
impl SessionEnd {
    pub fn set_handler(&self, handler: impl FnMut() + 'static) {
        *self.handler.borrow_mut() = Some(Box::new(handler));
    }
    pub fn clear(&self) {
        self.handler.borrow_mut().take();
    }
    pub fn message(&self, message: u32, wparam: WPARAM) -> Option<LRESULT> {
        match message {
            // Before initialization has installed a real drain, refuse session
            // admission. A cancelled query never starts Application shutdown.
            WM_QUERYENDSESSION => Some(isize::from(
                !self.running.get() && self.handler.try_borrow().is_ok_and(|h| h.is_some()),
            )),
            WM_ENDSESSION => {
                if wparam != 0 && !self.completed.get() && !self.running.replace(true) {
                    if let Some(handler) = self.handler.borrow_mut().as_mut() {
                        handler();
                        self.completed.set(true);
                    }
                    self.running.set(false);
                }
                Some(0)
            }
            _ => None,
        }
    }
}
const HOOK: usize = 0x4b4f5554;
struct Record {
    hwnd: Cell<HWND>,
    owner: Rc<SessionEnd>,
}
pub struct SessionEndHook {
    record: Option<Box<Record>>,
}
impl SessionEndHook {
    pub fn install(window: WindowHandle<'_>, owner: Rc<SessionEnd>) -> Result<Self, &'static str> {
        let RawWindowHandle::Win32(window) = window.as_raw() else {
            return Err("Session window is unavailable.");
        };
        let hwnd = window.hwnd.get() as HWND;
        let mut record = Box::new(Record {
            hwnd: Cell::new(hwnd),
            owner,
        });
        if unsafe {
            SetWindowSubclass(
                hwnd,
                Some(procedure),
                HOOK,
                (&mut *record as *mut Record) as usize,
            )
        } == 0
        {
            return Err("Session shutdown hook could not be installed.");
        }
        Ok(Self {
            record: Some(record),
        })
    }
    pub fn detach(&mut self) -> Result<(), &'static str> {
        if let Some(record) = &self.record
            && !record.hwnd.get().is_null()
        {
            if unsafe { RemoveWindowSubclass(record.hwnd.get(), Some(procedure), HOOK) } == 0 {
                return Err("Session shutdown hook could not be removed.");
            }
            record.hwnd.set(std::ptr::null_mut());
        }
        Ok(())
    }
}
impl Drop for SessionEndHook {
    fn drop(&mut self) {
        if self.detach().is_err()
            && let Some(record) = self.record.take()
        {
            let _ = Box::leak(record);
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
    let record = unsafe { &*(data as *const Record) };
    if message == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(hwnd, Some(procedure), HOOK);
        }
        record.hwnd.set(std::ptr::null_mut());
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    }
    // The drain can reenter window dispatch and retire the subclass. Keep its
    // handler alive independently of the record and contain panics at Win32.
    let owner = Rc::clone(&record.owner);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        owner.message(message, wparam)
    }));
    match result {
        Ok(Some(value)) => value,
        Ok(None) => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn committed_end_waits_for_original_join_cancelled_end_does_nothing() {
        let owner = SessionEnd::default();
        assert_eq!(owner.message(WM_QUERYENDSESSION, 0), Some(0));
        let joined = Rc::new(Cell::new(false));
        let observed = joined.clone();
        let worker = std::thread::spawn(|| 42);
        let mut worker = Some(worker);
        owner.set_handler(move || {
            assert_eq!(worker.take().unwrap().join().unwrap(), 42);
            observed.set(true);
        });
        assert_eq!(owner.message(WM_QUERYENDSESSION, 0), Some(1));
        assert_eq!(owner.message(WM_ENDSESSION, 0), Some(0));
        assert!(!joined.get());
        assert_eq!(owner.message(WM_ENDSESSION, 1), Some(0));
        assert!(joined.get());
        assert_eq!(owner.message(WM_ENDSESSION, 1), Some(0));
        owner.clear();
        assert_eq!(owner.message(WM_QUERYENDSESSION, 0), Some(0));
    }
}
