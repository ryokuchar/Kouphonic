//! GPL-3.0-only. Deterministic unregister results on the production retirement
//! owner, retaining the actual COM callback object without a replacement AddRef.
use super::*;
use std::sync::atomic::AtomicUsize;
use windows::core::Interface;

const UNREGISTER_FAILURE: i32 = 0x80004005u32 as i32;
struct Wake(AtomicU32);
impl t::Wake for Wake {
    fn wake(&self) -> t::Result<()> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}
impl s::Signal for Wake {
    fn wait(&self, _: u32) -> t::Result<bool> {
        panic!("Callback cannot wait")
    }
}
struct DropProbe(Arc<AtomicU32>);
impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}
struct Original {
    callback: IMMNotificationClient,
    _enumerator: DropProbe,
    _apartment: DropProbe,
    calls: Arc<AtomicU32>,
    passed: Arc<AtomicUsize>,
    result: Result<(), i32>,
}
impl NotificationRegistration for Original {
    fn unregister(&self) -> Result<(), i32> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.passed
            .store(self.callback.as_raw() as usize, Ordering::Release);
        self.result
    }
}

#[test]
fn failed_unregister_pins_original_callback_on_consuming_close_and_drop() {
    for explicit in [true, false] {
        let fault = AtomicI32::new(0);
        let calls = Arc::new(AtomicU32::new(0));
        let passed = Arc::new(AtomicUsize::new(0));
        let enum_drops = Arc::new(AtomicU32::new(0));
        let apartment_drops = Arc::new(AtomicU32::new(0));
        let wake = Arc::new(Wake(AtomicU32::new(0)));
        let flags = Arc::new(Flags {
            bits: AtomicU32::new(0),
            selected: "original 曲"
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            follows_default: true,
            wake: wake.clone(),
        });
        let weak_flags = Arc::downgrade(&flags);
        let weak_wake = Arc::downgrade(&wake);
        let callback: IMMNotificationClient = Callback { flags }.into();
        let raw = callback.as_raw();
        drop(wake);
        let mut owner = RetainedRegistration::new(
            Original {
                callback,
                _enumerator: DropProbe(enum_drops.clone()),
                _apartment: DropProbe(apartment_drops.clone()),
                calls: calls.clone(),
                passed: passed.clone(),
                result: Err(UNREGISTER_FAILURE),
            },
            &fault,
        );
        if explicit {
            // The consuming NativeDevice close uses this same close/combine,
            // followed by field Drop; a second attempt must keep its first error.
            assert_eq!(
                combine(
                    owner.close(),
                    Err(t::Error::Cleanup {
                        primary: None,
                        stop: Some(-41),
                        reset: Some(-42)
                    })
                ),
                Err(t::Error::Cleanup {
                    primary: Some(UNREGISTER_FAILURE),
                    stop: Some(-41),
                    reset: Some(-42)
                })
            );
            assert_eq!(owner.close(), Err(t::Error::Device(UNREGISTER_FAILURE)));
        }
        drop(owner);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert_eq!(passed.load(Ordering::Acquire), raw as usize);
        assert_eq!(
            notification_admission(&fault),
            Err(t::Error::Device(UNREGISTER_FAILURE))
        );
        assert_eq!(enum_drops.load(Ordering::Acquire), 0);
        assert_eq!(apartment_drops.load(Ordering::Acquire), 0);
        let retained = weak_flags
            .upgrade()
            .expect("Original callback must still own flags");
        // Borrow the original pointer exactly as a late native callback would.
        // No AddRef, replacement Callback, ownership recovery or successful
        // Windows unregister is fabricated. This owner intentionally stays pinned.
        unsafe {
            IMMNotificationClient::from_raw_borrowed(&raw)
                .unwrap()
                .OnDeviceRemoved(PCWSTR(retained.selected.as_ptr()))
                .unwrap();
        }
        assert_eq!(retained.bits.load(Ordering::Acquire), LOST);
        assert_eq!(weak_wake.upgrade().unwrap().0.load(Ordering::Acquire), 1);
    }
}

#[test]
fn successful_unregister_releases_original_once_including_drop_only() {
    for explicit in [true, false] {
        let fault = AtomicI32::new(0);
        let calls = Arc::new(AtomicU32::new(0));
        let drops = Arc::new(AtomicU32::new(0));
        let wake = Arc::new(Wake(AtomicU32::new(0)));
        let flags = Arc::new(Flags {
            bits: AtomicU32::new(0),
            selected: vec![0].into_boxed_slice(),
            follows_default: false,
            wake: wake.clone(),
        });
        let weak_flags = Arc::downgrade(&flags);
        let weak_wake = Arc::downgrade(&wake);
        let callback: IMMNotificationClient = Callback { flags }.into();
        drop(wake);
        let mut owner = RetainedRegistration::new(
            Original {
                callback,
                _enumerator: DropProbe(drops.clone()),
                _apartment: DropProbe(drops.clone()),
                calls: calls.clone(),
                passed: Arc::new(AtomicUsize::new(0)),
                result: Ok(()),
            },
            &fault,
        );
        if explicit {
            assert_eq!(owner.close(), Ok(()));
            assert_eq!(owner.close(), Ok(()));
        }
        drop(owner);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert_eq!(drops.load(Ordering::Acquire), 2);
        assert!(weak_flags.upgrade().is_none());
        assert!(weak_wake.upgrade().is_none());
        assert_eq!(notification_admission(&fault), Ok(()));
    }
}
