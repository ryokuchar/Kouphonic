//! One desktop SMTC session for the original player HWND, including tray use.
//! Native callbacks only enqueue bounded requests; the UI owns COM and transport.
#[path = "media_controls/thumbnail.rs"]
mod thumbnail;
pub use thumbnail::{Cover, CoverKey};
pub const COVER_EDGE: u32 = thumbnail::EDGE;

#[cfg(not(test))]
use crate::{metadata, query};
#[cfg(test)]
use kouphonic::{metadata, query};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
};
use windows::{
    Foundation::TypedEventHandler,
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton as NativeButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsDisplayUpdater,
    },
    Storage::Streams::RandomAccessStreamReference,
    Win32::{
        Foundation::HWND,
        System::WinRT::{
            ISystemMediaTransportControlsInterop, RO_INIT_SINGLETHREADED, RoInitialize,
            RoUninitialize,
        },
    },
};
use windows_core::HSTRING;

pub const REQUEST_CAPACITY: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Play,
    Pause,
    Previous,
    Next,
}
fn button(value: NativeButton) -> Option<Button> {
    match value {
        NativeButton::Play => Some(Button::Play),
        NativeButton::Pause => Some(Button::Pause),
        NativeButton::Previous => Some(Button::Previous),
        NativeButton::Next => Some(Button::Next),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub play: bool,
    pub pause: bool,
    pub navigate: bool,
    pub status: MediaPlaybackStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub track: query::TrackId,
    pub title: Arc<str>,
    pub artist: Arc<str>,
    pub cover: Option<CoverKey>,
}

#[derive(Default, PartialEq, Eq)]
enum Publication {
    #[default]
    Current,
    Pending,
    Retry,
    Failed,
}
impl Publication {
    fn attempt(
        &mut self,
        write: impl FnOnce() -> windows_core::Result<()>,
    ) -> windows_core::Result<()> {
        if !matches!(self, Self::Pending | Self::Retry) {
            return Ok(());
        }
        match write() {
            Ok(()) => *self = Self::Current,
            Err(_) if *self == Self::Pending => *self = Self::Retry,
            Err(error) => {
                *self = Self::Failed;
                return Err(error);
            }
        }
        Ok(())
    }
}

struct PendingCover {
    source: Cover,
    reference: Option<RandomAccessStreamReference>,
    publication: Publication,
}

#[derive(Default)]
struct MediaPublication {
    desired: Option<NowPlaying>,
    text: Publication,
    clear_cover: bool,
    cover: Option<PendingCover>,
}
impl MediaPublication {
    fn publish(
        &mut self,
        media: Option<NowPlaying>,
        cover: Option<Cover>,
        write_text: impl FnOnce(Option<&NowPlaying>, bool) -> windows_core::Result<()>,
        mut write_cover: impl FnMut(Option<&RandomAccessStreamReference>) -> windows_core::Result<()>,
    ) -> windows_core::Result<()> {
        if self.desired != media {
            if self.desired.as_ref().map(|m| (m.track, &m.cover))
                != media.as_ref().map(|m| (m.track, &m.cover))
            {
                self.cover = None;
                self.clear_cover = true;
            }
            self.desired = media;
            self.text = Publication::Pending;
        }
        if self.text != Publication::Failed
            && self.cover.is_none()
            && let Some(source) = cover
            && self.desired.as_ref().and_then(|m| m.cover.as_ref()) == Some(&source.key)
        {
            self.cover = Some(PendingCover {
                source,
                reference: None,
                publication: Publication::Pending,
            });
        }
        let text_pending = matches!(self.text, Publication::Pending | Publication::Retry);
        if let Err(error) = self
            .text
            .attempt(|| write_text(self.desired.as_ref(), self.clear_cover))
        {
            self.cover = None;
            return Err(error);
        }
        if self.text != Publication::Current {
            return Ok(());
        }
        if text_pending {
            self.clear_cover = false;
        }
        let Some(pending) = &mut self.cover else {
            return Ok(());
        };
        let result = pending.publication.attempt(|| {
            // The verified source remains pinned through both attempts. Reuse
            // the native stream if the first attempt reached its creation.
            if pending.reference.is_none() {
                pending.reference = Some(pending.source.stream_reference()?);
            }
            write_cover(pending.reference.as_ref())
        });
        if pending.publication != Publication::Retry {
            self.cover = None;
        }
        if let Err(error) = result {
            // A failed Update may have left an image staged in the updater.
            // Replace that draft before any later text can publish it.
            if let Err(reset) = write_cover(None) {
                self.clear_cover = true;
                return Err(windows_core::Error::new(
                    error.code(),
                    format!("{error}. Thumbnail reset also failed: {reset}"),
                ));
            }
            return Err(error);
        }
        Ok(())
    }
}

struct Requests {
    sender: SyncSender<Button>,
    active: AtomicBool,
    overflow: AtomicBool,
}
impl Requests {
    fn push(&self, value: Button) {
        if self.active.load(Ordering::Acquire)
            && let Err(TrySendError::Full(_)) = self.sender.try_send(value)
        {
            // Preserve FIFO requests already admitted; never wait or overwrite.
            self.overflow.store(true, Ordering::Release);
        }
    }
}

// Balanced on this UI thread, including every partial initialization failure.
struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    fn new() -> windows_core::Result<Self> {
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

pub struct Controls {
    controls: SystemMediaTransportControls,
    display: SystemMediaTransportControlsDisplayUpdater,
    token: Option<i64>,
    requests: Arc<Requests>,
    receiver: Receiver<Button>,
    published: Option<State>,
    media: MediaPublication,
    // Last field: release all WinRT interfaces before uninitializing the apartment.
    _apartment: Apartment,
}
impl Controls {
    /// None means Winit has not created the HWND yet; no COM work has begun.
    pub fn attach(window: &slint::Window) -> windows_core::Result<Option<Self>> {
        let persistent = window.window_handle();
        let Ok(handle) = persistent.window_handle() else {
            return Ok(None);
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Ok(None);
        };
        Self::attach_hwnd(HWND(handle.hwnd.get() as *mut _)).map(Some)
    }

    fn attach_hwnd(hwnd: HWND) -> windows_core::Result<Self> {
        let apartment = Apartment::new()?;
        let interop: ISystemMediaTransportControlsInterop =
            windows_core::factory::<SystemMediaTransportControls, _>()?;
        let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
        controls.SetIsEnabled(false)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;
        let display = controls.DisplayUpdater()?;
        display.SetType(MediaPlaybackType::Music)?;
        display.Update()?;
        let (sender, receiver) = sync_channel(REQUEST_CAPACITY);
        let requests = Arc::new(Requests {
            sender,
            active: AtomicBool::new(true),
            overflow: AtomicBool::new(false),
        });
        let callback = requests.clone();
        let token = controls.ButtonPressed(&TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Some(value) = button(args.Button()?)
            {
                callback.push(value);
            }
            Ok(())
        }))?;
        Ok(Self {
            controls,
            display,
            token: Some(token),
            requests,
            receiver,
            published: None,
            media: MediaPublication::default(),
            _apartment: apartment,
        })
    }

    /// Called only by the existing UI lifecycle poll, including while hidden.
    pub fn take_request(&self) -> Option<Button> {
        self.receiver.try_recv().ok()
    }
    pub fn take_overflow(&self) -> bool {
        self.requests.overflow.swap(false, Ordering::AcqRel)
    }
    pub fn publish(&mut self, state: State) -> windows_core::Result<()> {
        if self.published == Some(state) {
            return Ok(());
        }
        self.controls.SetIsPlayEnabled(state.play)?;
        self.controls.SetIsPauseEnabled(state.pause)?;
        self.controls.SetIsPreviousEnabled(state.navigate)?;
        self.controls.SetIsNextEnabled(state.navigate)?;
        self.controls.SetPlaybackStatus(state.status)?;
        self.controls
            .SetIsEnabled(state.play || state.pause || state.navigate)?;
        self.published = Some(state);
        Ok(())
    }
    pub fn publish_media(
        &mut self,
        media: Option<NowPlaying>,
        cover: Option<Cover>,
    ) -> windows_core::Result<()> {
        let display = &self.display;
        self.media.publish(
            media,
            cover,
            |media, clear_cover| {
                if clear_cover {
                    display.SetThumbnail(None::<&RandomAccessStreamReference>)?;
                }
                let properties = display.MusicProperties()?;
                let (title, artist) = media.map_or(("", ""), |m| (&m.title, &m.artist));
                properties.SetTitle(&HSTRING::from(title))?;
                properties.SetArtist(&HSTRING::from(artist))?;
                display.Update()
            },
            |reference| {
                display.SetThumbnail(reference)?;
                display.Update()
            },
        )
    }
    pub fn close(&mut self) -> Result<(), String> {
        self.media.cover = None;
        // An in-flight callback retains only this bounded queue, never UI/app.
        self.requests.active.store(false, Ordering::Release);
        let disabled = self.controls.SetIsEnabled(false);
        let removed = match self.token {
            Some(token) => self
                .controls
                .RemoveButtonPressed(token)
                .inspect(|_| self.token = None),
            None => Ok(()),
        };
        while self.receiver.try_recv().is_ok() {}
        cleanup_result(disabled, removed)
    }
}
fn cleanup_result(
    disabled: windows_core::Result<()>,
    removed: windows_core::Result<()>,
) -> Result<(), String> {
    match (disabled, removed) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(disable), Ok(())) => Err(format!("disable session: {disable}")),
        (Ok(()), Err(remove)) => Err(format!("remove button handler: {remove}")),
        (Err(disable), Err(remove)) => Err(format!(
            "disable session: {disable}; remove button handler: {remove}"
        )),
    }
}
impl Drop for Controls {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_retry_keeps_the_same_track_and_stops_after_two_attempts() {
        use windows::Win32::Foundation::E_FAIL;

        let mut publication = MediaPublication::default();
        let media = NowPlaying {
            track: query::TrackId::new(1).unwrap(),
            title: "曲名".into(),
            artist: "演奏者".into(),
            cover: None,
        };
        let mut writes = 0;
        let mut write = |value: Option<&NowPlaying>, clear: bool| {
            assert_eq!(value, Some(&media));
            assert!(clear);
            writes += 1;
            E_FAIL.ok()
        };
        for failure in [false, true, false] {
            let result =
                publication.publish(Some(media.clone()), None, &mut write, |_| unreachable!());
            assert_eq!(result.is_err(), failure);
        }
        assert_eq!(writes, 2);
        let mut publication = MediaPublication::default();
        publication
            .publish(
                Some(media.clone()),
                None,
                |_, _| E_FAIL.ok(),
                |_| unreachable!(),
            )
            .unwrap();
        publication
            .publish(
                Some(media),
                None,
                |value, clear| {
                    assert!(clear);
                    assert_eq!(value.unwrap().title.as_ref(), "曲名");
                    Ok(())
                },
                |_| unreachable!(),
            )
            .unwrap();
        assert!(publication.text == Publication::Current);
        assert!(!publication.clear_cover);
    }

    #[test]
    fn native_session_sets_and_clears_unicode_media_information() {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_OVERLAPPED,
        };

        std::thread::spawn(|| {
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    windows_core::w!("STATIC").as_ptr(),
                    null(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!hwnd.is_null(), "hidden top-level test window");
            {
                let mut controls = Controls::attach_hwnd(HWND(hwnd)).unwrap();
                let media = NowPlaying {
                    track: query::TrackId::new(1).unwrap(),
                    title: "曲名 ♫".into(),
                    artist: "演奏者".into(),
                    cover: None,
                };
                controls.publish_media(Some(media), None).unwrap();
                let properties = controls.display.MusicProperties().unwrap();
                assert_eq!(properties.Title().unwrap(), "曲名 ♫");
                assert_eq!(properties.Artist().unwrap(), "演奏者");
                let mut core = metadata::artwork::Core::new();
                let mut bmp = Vec::new();
                image::codecs::bmp::BmpEncoder::new(&mut bmp)
                    .encode(&[1, 2, 3, 255], 1, 1, image::ExtendedColorType::Rgba8)
                    .unwrap();
                let charge = Arc::new(core.reserve_bridge_metadata(bmp.len() * 2).unwrap());
                let reference = thumbnail::stream_reference(&bmp, charge).unwrap();
                controls.display.SetThumbnail(&reference).unwrap();
                controls.display.Update().unwrap();
                assert!(controls.display.Thumbnail().is_ok());
                controls.publish_media(None, None).unwrap();
                assert!(controls.display.Thumbnail().is_err());
                assert!(properties.Title().unwrap().is_empty());
                assert!(properties.Artist().unwrap().is_empty());
                assert!(!controls.controls.IsEnabled().unwrap());
                controls.close().unwrap();
            }
            assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn cleanup_preserves_disable_and_handler_removal_failures() {
        let failure =
            |text| windows_core::Error::new(windows_core::HRESULT(0x80004005u32 as i32), text);
        let error = cleanup_result(
            Err(failure("disable witness")),
            Err(failure("removal witness")),
        )
        .unwrap_err();
        assert!(error.contains("disable witness"));
        assert!(error.contains("removal witness"));
        assert!(cleanup_result(Ok(()), Ok(())).is_ok());
    }

    #[test]
    fn only_supported_native_buttons_are_admitted() {
        for (native, expected) in [
            (NativeButton::Play, Button::Play),
            (NativeButton::Pause, Button::Pause),
            (NativeButton::Previous, Button::Previous),
            (NativeButton::Next, Button::Next),
        ] {
            assert_eq!(button(native), Some(expected));
        }
        for native in [
            NativeButton::Stop,
            NativeButton::Record,
            NativeButton::FastForward,
            NativeButton::Rewind,
            NativeButton::ChannelUp,
            NativeButton::ChannelDown,
            NativeButton(-1),
            NativeButton(100),
        ] {
            assert_eq!(button(native), None);
        }
    }

    #[test]
    fn native_callback_queue_is_fifo_bounded_and_inert_after_close() {
        let (sender, receiver) = sync_channel(REQUEST_CAPACITY);
        let requests = Requests {
            sender,
            active: AtomicBool::new(true),
            overflow: AtomicBool::new(false),
        };
        for _ in 0..REQUEST_CAPACITY / 2 {
            requests.push(Button::Previous);
            requests.push(Button::Next);
        }
        requests.push(Button::Play);
        assert!(requests.overflow.swap(false, Ordering::AcqRel));
        for _ in 0..REQUEST_CAPACITY / 2 {
            assert_eq!(receiver.try_recv().unwrap(), Button::Previous);
            assert_eq!(receiver.try_recv().unwrap(), Button::Next);
        }
        assert!(receiver.try_recv().is_err());
        requests.active.store(false, Ordering::Release);
        requests.push(Button::Play);
        assert!(receiver.try_recv().is_err());
        assert!(!requests.overflow.load(Ordering::Acquire));
    }
}
