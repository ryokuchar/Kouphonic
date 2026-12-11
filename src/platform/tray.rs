//! UI-thread Win32 tray owner. The hidden top-level HWND receives shell restart
//! broadcasts; callbacks enqueue fixed intents, never touch audio/storage owners.
use super::session_end::SessionEnd;
use std::{cell::Cell, io, marker::PhantomData, rc::Rc};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
            NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

const CALLBACK: u32 = WM_APP + 0x315;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1; // shellapi.h's NINF_KEY
const QUEUE_SIZE: usize = 16;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    Show = 1,
    PlayPause = 2,
    Previous = 3,
    Next = 4,
    Exit = 5,
    ShowKeyboard = 6,
}
fn selection_action(event: u32) -> Option<Action> {
    match event {
        NIN_KEYSELECT => Some(Action::ShowKeyboard),
        NIN_SELECT => Some(Action::Show),
        _ => None,
    }
}
#[derive(Clone, Copy, Default)]
pub struct MenuState {
    pub can_play: bool,
    pub stoppable: bool,
    pub blocked: bool,
    pub closing: bool,
    pub acknowledge_exit: bool,
}

struct State {
    hwnd: Cell<HWND>,
    icon: HICON,
    taskbar_created: u32,
    registered: Cell<bool>,
    failed: Cell<bool>,
    menu: Cell<MenuState>,
    actions: Cell<[u8; QUEUE_SIZE]>,
    head: Cell<usize>,
    len: Cell<usize>,
    exit_requested: Cell<bool>,
    show_requested: Cell<Option<Action>>,
    session: Rc<SessionEnd>,
}
impl State {
    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: CALLBACK,
            hIcon: self.icon,
            ..Default::default()
        };
        for (slot, unit) in data.szTip.iter_mut().zip("Kouphonic".encode_utf16()) {
            *slot = unit;
        }
        data
    }
    fn register(&self) -> bool {
        self.register_with(|message, data| unsafe { Shell_NotifyIconW(message, data) != 0 })
    }
    fn register_with(&self, mut notify: impl FnMut(u32, &NOTIFYICONDATAW) -> bool) -> bool {
        // NIM_ADD can accept a null callback HWND. Such an icon cannot restore
        // this application, so a destroyed tray owner must never permit hiding.
        if self.hwnd.get().is_null() {
            self.registered.set(false);
            self.failed.set(true);
            return false;
        }
        if self.registered.get() {
            return true;
        }
        let mut data = self.data();
        if !notify(NIM_ADD, &data) {
            self.failed.set(true);
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if !notify(NIM_SETVERSION, &data) {
            notify(NIM_DELETE, &data);
            self.failed.set(true);
            return false;
        }
        self.registered.set(true);
        true
    }
    fn enqueue(&self, action: Action) {
        // Exit supersedes pending transport. Keep one independent fixed slot so
        // queue pressure can never discard the user's explicit shutdown intent.
        if action == Action::Exit {
            self.exit_requested.set(true);
            return;
        }
        // Restoring access must not compete with transport bursts. Repeated
        // shell selection notifications represent one pending Show request.
        if matches!(action, Action::Show | Action::ShowKeyboard) {
            // Paired shell selection notifications must not erase an explicit
            // keyboard activation before the original UI poll consumes Show.
            if self.show_requested.get() != Some(Action::ShowKeyboard) {
                self.show_requested.set(Some(action));
            }
            return;
        }
        if self.len.get() == QUEUE_SIZE {
            self.failed.set(true);
            return;
        }
        let mut actions = self.actions.get();
        actions[(self.head.get() + self.len.get()) % QUEUE_SIZE] = action as u8;
        self.actions.set(actions);
        self.len.set(self.len.get() + 1);
    }
    fn take(&self) -> Option<Action> {
        if self.exit_requested.replace(false) {
            return Some(Action::Exit);
        }
        if let Some(action) = self.show_requested.take() {
            return Some(action);
        }
        if self.len.get() == 0 {
            return None;
        }
        let value = self.actions.get()[self.head.get()];
        self.head.set((self.head.get() + 1) % QUEUE_SIZE);
        self.len.set(self.len.get() - 1);
        match value {
            1 => Some(Action::Show),
            2 => Some(Action::PlayPause),
            3 => Some(Action::Previous),
            4 => Some(Action::Next),
            5 => Some(Action::Exit),
            _ => None,
        }
    }
}
pub struct Tray {
    state: Option<Box<State>>,
    _ui_thread: PhantomData<Rc<()>>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn create_icon(rgba: &[u8], width: u32, height: u32) -> io::Result<HICON> {
    if width == 0
        || height == 0
        || width > 256
        || height > 256
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err(io::Error::other("Invalid tray icon geometry."));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = std::ptr::null_mut();
    let bitmap = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut pixels,
            std::ptr::null_mut(),
            0,
        )
    };
    if bitmap.is_null() {
        return Err(io::Error::last_os_error());
    }
    if pixels.is_null() {
        unsafe {
            DeleteObject(bitmap);
        }
        return Err(io::Error::other("Tray bitmap storage is unavailable."));
    }
    let output = unsafe { std::slice::from_raw_parts_mut(pixels.cast::<u8>(), rgba.len()) };
    for (src, dst) in rgba.as_chunks::<4>().0.iter().zip(output.as_chunks_mut::<4>().0.iter_mut()) {
        // Slint's RGBA8 is straight alpha; Win32 alpha icons use premultiplied
        // BGRA. In particular transparent pixels must carry no color.
        let alpha = u16::from(src[3]);
        let premultiply = |value| ((u16::from(value) * alpha + 127) / 255) as u8;
        dst.copy_from_slice(&[
            premultiply(src[2]),
            premultiply(src[1]),
            premultiply(src[0]),
            src[3],
        ]);
    }
    // CreateBitmap requires word-aligned rows. Supply an explicit AND mask
    // rather than undefined storage, including for fully transparent images
    // and shell paths that use the mask instead of the alpha channel.
    let mask_stride = (width as usize).div_ceil(16) * 2;
    let mut mask_bits = vec![0u8; mask_stride * height as usize];
    for (y, row) in rgba.chunks_exact(width as usize * 4).enumerate() {
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] == 0 {
                mask_bits[y * mask_stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    let mask =
        unsafe { CreateBitmap(width as i32, height as i32, 1, 1, mask_bits.as_ptr().cast()) };
    if mask.is_null() {
        let error = io::Error::last_os_error();
        unsafe {
            DeleteObject(bitmap);
        }
        return Err(error);
    }
    let icon = unsafe {
        CreateIconIndirect(&ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: bitmap,
        })
    };
    let error = if icon.is_null() {
        Some(io::Error::last_os_error())
    } else {
        None
    };
    unsafe {
        DeleteObject(mask);
        DeleteObject(bitmap);
    }
    if let Some(error) = error {
        Err(error)
    } else {
        Ok(icon)
    }
}
impl Tray {
    pub fn new(rgba: &[u8], width: u32, height: u32, session: Rc<SessionEnd>) -> io::Result<Self> {
        let class = wide("KouphonicTrayOwnerV1");
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&wc) } == 0
            && io::Error::last_os_error().raw_os_error() != Some(1410)
        {
            return Err(io::Error::last_os_error());
        }
        let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        if taskbar_created == 0 {
            return Err(io::Error::last_os_error());
        }
        let icon = create_icon(rgba, width, height)?;
        let mut tray = Self {
            state: Some(Box::new(State {
                hwnd: Cell::new(std::ptr::null_mut()),
                icon,
                taskbar_created,
                registered: Cell::new(false),
                failed: Cell::new(false),
                menu: Cell::new(MenuState::default()),
                actions: Cell::new([0; QUEUE_SIZE]),
                head: Cell::new(0),
                len: Cell::new(0),
                exit_requested: Cell::new(false),
                show_requested: Cell::new(None),
                session,
            })),
            _ui_thread: PhantomData,
        };
        let state = tray.state.as_mut().unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                wide("Kouphonic tray owner").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                (&mut **state as *mut State).cast(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        state.hwnd.set(hwnd);
        // Shell failure is observable without discarding this owner, so a later
        // Explorer restart or an explicit hide request can retry safely.
        state.register();
        Ok(tray)
    }
    pub fn ensure_registered(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.register())
    }
    pub fn registered(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.registered.get())
    }
    pub fn set_menu(&self, menu: MenuState) {
        if let Some(state) = &self.state {
            state.menu.set(menu);
        }
    }
    pub fn take_action(&self) -> Option<Action> {
        self.state.as_ref().and_then(|s| s.take())
    }
    pub fn take_failure(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.failed.replace(false))
    }
    pub fn close(&mut self) -> io::Result<()> {
        if let Some(state) = &self.state {
            if state.registered.replace(false) {
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &state.data());
                }
            }
            if !state.hwnd.get().is_null() && unsafe { DestroyWindow(state.hwnd.get()) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if let Some(state) = self.state.take() {
            unsafe {
                DestroyIcon(state.icon);
            }
        }
        Ok(())
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        if self.close().is_err()
            && let Some(state) = self.state.take()
        {
            // Preserve live native userdata on a failed DestroyWindow. The
            // record contains no Application/component/worker references.
            let _ = Box::leak(state);
        }
    }
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
    }
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
    if pointer.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let state = unsafe { &*pointer };
    if message == WM_QUERYENDSESSION || message == WM_ENDSESSION {
        return std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.session.message(message, wparam).unwrap()
        }))
        .unwrap_or(0);
    }
    let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if message == WM_NCDESTROY {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            state.hwnd.set(std::ptr::null_mut());
            if state.registered.replace(false) {
                state.failed.set(true);
            }
        } else if message == WM_CLOSE {
            state.enqueue(Action::Exit);
            return true;
        } else if message == state.taskbar_created {
            state.registered.set(false);
            state.register();
            return true;
        } else if message == CALLBACK {
            let event = (lparam as u32) & 0xffff;
            if let Some(action) = selection_action(event) {
                state.enqueue(action);
            } else if event == WM_CONTEXTMENU {
                show_menu(hwnd, state, wparam);
            }
            return true;
        }
        false
    }));
    match handled {
        Ok(true) => 0,
        Ok(false) => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        Err(_) => {
            state.failed.set(true);
            0
        }
    }
}
struct PopupMenu(HMENU);
impl Drop for PopupMenu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}
fn create_menu(model: MenuState) -> io::Result<PopupMenu> {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return Err(io::Error::last_os_error());
    }
    // The guard covers partial construction and unwind, as well as normal
    // selection/cancellation after TrackPopupMenu's nested message loop.
    let menu = PopupMenu(menu);
    let transport = !model.closing;
    let items = [
        (1, "Show Kouphonic", true),
        (
            2,
            if model.stoppable { "Pause" } else { "Play" },
            transport && (model.stoppable || (model.can_play && !model.blocked)),
        ),
        (3, "Previous", transport && model.can_play),
        (4, "Next", transport && model.can_play),
        (
            5,
            if model.acknowledge_exit {
                "Acknowledge and exit"
            } else if model.closing {
                "Closing…"
            } else {
                "Exit Kouphonic"
            },
            !model.closing || model.acknowledge_exit,
        ),
    ];
    for (id, label, enabled) in items {
        if unsafe {
            AppendMenuW(
                menu.0,
                MF_STRING | if enabled { 0 } else { MF_GRAYED },
                id,
                wide(label).as_ptr(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(menu)
}
fn show_menu(hwnd: HWND, state: &State, coordinates: WPARAM) {
    let menu = match create_menu(state.menu.get()) {
        Ok(menu) => menu,
        Err(_) => {
            state.failed.set(true);
            return;
        }
    };
    let mut point = POINT {
        x: (coordinates as u16 as i16) as i32,
        y: ((coordinates >> 16) as u16 as i16) as i32,
    };
    if point.x == -1 && point.y == -1 {
        unsafe {
            GetCursorPos(&mut point);
        }
    }
    unsafe {
        SetForegroundWindow(hwnd);
    }
    let selected = unsafe {
        TrackPopupMenu(
            menu.0,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        )
    };
    unsafe {
        PostMessageW(hwnd, WM_NULL, 0, 0);
    }
    match selected {
        1 => state.enqueue(Action::Show),
        2 => state.enqueue(Action::PlayPause),
        3 => state.enqueue(Action::Previous),
        4 => state.enqueue(Action::Next),
        5 => state.enqueue(Action::Exit),
        _ => (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            hwnd: Cell::new(std::ptr::null_mut()),
            icon: std::ptr::null_mut(),
            taskbar_created: 0,
            registered: Cell::new(false),
            failed: Cell::new(false),
            menu: Cell::new(MenuState::default()),
            actions: Cell::new([0; QUEUE_SIZE]),
            head: Cell::new(0),
            len: Cell::new(0),
            exit_requested: Cell::new(false),
            show_requested: Cell::new(None),
            session: Rc::new(SessionEnd::default()),
        }
    }

    #[test]
    fn destroyed_callback_owner_cannot_register_or_authorize_hiding() {
        let state = state();
        for stale_registration in [false, true] {
            state.registered.set(stale_registration);
            state.failed.set(false);
            assert!(!state.register());
            assert!(!state.registered.get());
            assert!(state.failed.get());
        }
    }

    #[test]
    fn registration_reuses_icon_and_callback_owner_until_shell_restart() {
        let state = state();
        let hwnd = std::ptr::dangling_mut();
        state.hwnd.set(hwnd);
        let mut calls = Vec::new();
        let mut notify = |message, data: &NOTIFYICONDATAW| {
            assert_eq!(data.hWnd, hwnd);
            assert_eq!(data.hIcon, state.icon);
            assert_eq!(data.uID, 1);
            assert_eq!(data.uCallbackMessage, CALLBACK);
            if message == NIM_SETVERSION {
                assert_eq!(unsafe { data.Anonymous.uVersion }, NOTIFYICON_VERSION_4);
            }
            calls.push(message);
            true
        };
        assert!(state.register_with(&mut notify));
        // The same ensure_registered path used for repeated hides does no new
        // shell work while the callback owner remains registered.
        for _ in 0..128 {
            assert!(state.register_with(&mut notify));
        }
        // TaskbarCreated invalidates only registration; the original icon,
        // callback owner and queued user intent survive re-registration.
        state.enqueue(Action::ShowKeyboard);
        state.registered.set(false);
        assert!(state.register_with(&mut notify));
        assert_eq!(calls, [NIM_ADD, NIM_SETVERSION, NIM_ADD, NIM_SETVERSION]);
        assert_eq!(state.take(), Some(Action::ShowKeyboard));
        assert!(!state.failed.get());
    }

    #[test]
    fn registration_failures_preserve_owner_and_allow_explicit_retry() {
        for failed_message in [NIM_ADD, NIM_SETVERSION] {
            let state = state();
            state.hwnd.set(std::ptr::dangling_mut());
            let mut calls = Vec::new();
            assert!(!state.register_with(|message, _| {
                calls.push(message);
                message != failed_message
            }));
            assert_eq!(
                calls,
                if failed_message == NIM_ADD {
                    vec![NIM_ADD]
                } else {
                    vec![NIM_ADD, NIM_SETVERSION, NIM_DELETE]
                }
            );
            assert!(!state.registered.get());
            assert!(state.failed.replace(false));
            assert!(!state.hwnd.get().is_null());
            assert!(state.register_with(|_, _| true));
            assert!(state.registered.get());
            assert!(!state.failed.get());
        }
    }

    #[test]
    fn native_icon_preserves_premultiplied_pixels_and_transparency_mask() {
        use windows_sys::Win32::Graphics::Gdi::{GetBitmapBits, GetDC, GetDIBits, ReleaseDC};
        let icon = create_icon(
            &[
                200, 100, 50, 128, 255, 45, 30, 0, 80, 60, 40, 0, 60, 120, 240, 255,
            ],
            2,
            2,
        )
        .unwrap();
        let mut info = ICONINFO::default();
        assert_ne!(unsafe { GetIconInfo(icon, &mut info) }, 0);
        let dc = unsafe { GetDC(std::ptr::null_mut()) };
        assert!(!dc.is_null());
        let mut dib = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 2,
                biHeight: -2,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = [0u8; 16];
        let read = unsafe {
            GetDIBits(
                dc,
                info.hbmColor,
                0,
                2,
                pixels.as_mut_ptr().cast(),
                &mut dib,
                DIB_RGB_COLORS,
            )
        };
        let mut mask = [0u8; 4];
        let mask_read = unsafe { GetBitmapBits(info.hbmMask, 4, mask.as_mut_ptr().cast()) };
        unsafe {
            ReleaseDC(std::ptr::null_mut(), dc);
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            assert_ne!(DestroyIcon(icon), 0);
        }
        assert_eq!(read, 2);
        assert_eq!(
            pixels,
            [25, 50, 100, 128, 0, 0, 0, 0, 0, 0, 0, 0, 240, 120, 60, 255]
        );
        assert_eq!(mask_read, 4);
        assert_eq!(mask, [0x40, 0, 0x80, 0]);
    }

    #[test]
    fn native_popup_labels_admission_and_drop_follow_current_model() {
        let text = |menu, id| {
            let mut buffer = [0u16; 64];
            let len = unsafe {
                GetMenuStringW(
                    menu,
                    id,
                    buffer.as_mut_ptr(),
                    buffer.len() as i32,
                    MF_BYCOMMAND,
                )
            };
            String::from_utf16(&buffer[..len as usize]).unwrap()
        };
        for (model, play, enabled, exit, exit_enabled) in [
            (MenuState::default(), "Play", false, "Exit Kouphonic", true),
            (
                MenuState {
                    can_play: true,
                    ..Default::default()
                },
                "Play",
                true,
                "Exit Kouphonic",
                true,
            ),
            (
                MenuState {
                    can_play: true,
                    blocked: true,
                    ..Default::default()
                },
                "Play",
                false,
                "Exit Kouphonic",
                true,
            ),
            (
                MenuState {
                    stoppable: true,
                    blocked: true,
                    ..Default::default()
                },
                "Pause",
                true,
                "Exit Kouphonic",
                true,
            ),
            (
                MenuState {
                    closing: true,
                    can_play: true,
                    ..Default::default()
                },
                "Play",
                false,
                "Closing…",
                false,
            ),
            (
                MenuState {
                    closing: true,
                    acknowledge_exit: true,
                    ..Default::default()
                },
                "Play",
                false,
                "Acknowledge and exit",
                true,
            ),
        ] {
            let menu = create_menu(model).unwrap();
            assert_eq!(unsafe { GetMenuItemCount(menu.0) }, 5);
            assert_eq!(text(menu.0, 1), "Show Kouphonic");
            assert_eq!(text(menu.0, 2), play);
            assert_eq!(text(menu.0, 5), exit);
            for (id, allowed) in [
                (1, true),
                (2, enabled),
                (3, !model.closing && model.can_play),
                (4, !model.closing && model.can_play),
                (5, exit_enabled),
            ] {
                assert_eq!(
                    unsafe { GetMenuState(menu.0, id, MF_BYCOMMAND) } & MF_GRAYED == 0,
                    allowed
                );
            }
            let handle = menu.0;
            drop(menu);
            assert_eq!(unsafe { IsMenu(handle) }, 0);
        }
        let handle = Cell::new(std::ptr::null_mut());
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let menu = create_menu(MenuState::default()).unwrap();
                handle.set(menu.0);
                panic!("synthetic menu unwind");
            }))
            .is_err()
        );
        assert_eq!(unsafe { IsMenu(handle.get()) }, 0);
    }

    #[test]
    fn native_repeated_icon_and_menu_lifetimes_return_gui_handles_to_baseline() {
        // Counts belong to an isolated original process, not a shared harness
        // where unrelated parallel tests can create or release GUI resources.
        const CHILD: &str = "KOUPHONIC_TRAY_RESOURCE_CONTROL_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let test = format!(
                "{}::native_repeated_icon_and_menu_lifetimes_return_gui_handles_to_baseline",
                module_path!()
            );
            let test = test.split_once("::").unwrap().1;
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            print!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            assert!(
                output.status.success(),
                "original GUI control process failed: {}",
                output.status
            );
            return;
        }
        use windows_sys::Win32::System::Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
        };
        let counts = || unsafe {
            let process = GetCurrentProcess();
            (
                GetGuiResources(process, GR_GDIOBJECTS),
                GetGuiResources(process, GR_USEROBJECTS),
            )
        };
        let rgba = vec![255u8; 17 * 3 * 4];
        // Warm lazy Win32 setup before measuring this owned test process.
        unsafe {
            assert_ne!(DestroyIcon(create_icon(&rgba, 17, 3).unwrap()), 0);
        }
        drop(create_menu(MenuState::default()).unwrap());
        let before = counts();
        for _ in 0..256 {
            let icon = create_icon(&rgba, 17, 3).unwrap();
            let menu = create_menu(MenuState::default()).unwrap();
            drop(menu);
            unsafe {
                assert_ne!(DestroyIcon(icon), 0);
            }
        }
        let after = counts();
        println!(
            "process {}: 256 owned icon/menu cycles: GDI/USER handles before={before:?}, after={after:?}",
            std::process::id()
        );
        assert_eq!(after, before);
        for (width, height, bytes) in [(0, 1, 0), (257, 1, 1028), (1, 257, 1028), (2, 2, 15)] {
            assert!(create_icon(&vec![0; bytes], width, height).is_err());
        }
        assert_eq!(counts(), before);
    }

    #[test]
    fn exit_survives_full_queue_and_coalesces_without_overflow() {
        let state = state();
        for _ in 0..QUEUE_SIZE {
            state.enqueue(Action::Next);
        }
        state.enqueue(Action::Exit);
        state.enqueue(Action::Exit);
        assert!(!state.failed.get());
        assert_eq!(state.take(), Some(Action::Exit));
        // Existing UI admission rejects these transport intents after Exit has
        // entered Closing. No extra native callback or unbounded queue is used.
        for _ in 0..QUEUE_SIZE {
            assert_eq!(state.take(), Some(Action::Next));
        }
        assert_eq!(state.take(), None);
    }

    #[test]
    fn ordinary_actions_preserve_order_across_queue_wrap_and_report_overflow() {
        let state = state();
        for _ in 0..QUEUE_SIZE {
            state.enqueue(Action::Previous);
            assert_eq!(state.take(), Some(Action::Previous));
        }
        for action in [Action::Show, Action::PlayPause, Action::Next] {
            state.enqueue(action);
        }
        for action in [Action::Show, Action::PlayPause, Action::Next] {
            assert_eq!(state.take(), Some(action));
        }
        assert_eq!(state.take(), None);
        for _ in 0..QUEUE_SIZE {
            state.enqueue(Action::Previous);
        }
        state.enqueue(Action::Next);
        assert!(state.failed.get());
        assert_eq!(state.len.get(), QUEUE_SIZE);
    }

    #[test]
    fn show_survives_transport_pressure_and_coalesces_after_exit() {
        let state = state();
        for _ in 0..QUEUE_SIZE {
            state.enqueue(Action::Next);
        }
        for _ in 0..QUEUE_SIZE * 4 {
            state.enqueue(Action::Show);
        }
        state.enqueue(Action::Exit);
        assert!(!state.failed.get());
        assert_eq!(state.take(), Some(Action::Exit));
        assert_eq!(state.take(), Some(Action::Show));
        for _ in 0..QUEUE_SIZE {
            assert_eq!(state.take(), Some(Action::Next));
        }
        assert_eq!(state.take(), None);
        state.enqueue(Action::Show);
        assert_eq!(state.take(), Some(Action::Show));
        assert_eq!(state.take(), None);
    }

    #[test]
    fn shell_keyboard_selection_retains_provenance_through_coalesced_restore() {
        assert_eq!(selection_action(NIN_KEYSELECT), Some(Action::ShowKeyboard));
        assert_eq!(selection_action(NIN_SELECT), Some(Action::Show));
        assert_eq!(selection_action(WM_CONTEXTMENU), None);
        let state = state();
        for _ in 0..QUEUE_SIZE {
            state.enqueue(Action::Next);
        }
        for action in [
            Action::Show,
            Action::ShowKeyboard,
            Action::Show,
            Action::ShowKeyboard,
        ] {
            state.enqueue(action);
        }
        state.enqueue(Action::Exit);
        assert!(!state.failed.get());
        assert_eq!(state.take(), Some(Action::Exit));
        assert_eq!(state.take(), Some(Action::ShowKeyboard));
        for _ in 0..QUEUE_SIZE {
            assert_eq!(state.take(), Some(Action::Next));
        }
        assert_eq!(state.take(), None);
        state.enqueue(Action::Show);
        assert_eq!(
            state.take(),
            Some(Action::Show),
            "new pointer restore keeps its provenance"
        );
        assert_eq!(state.take(), None);
    }
}
