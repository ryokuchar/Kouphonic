// GPL-3.0-only. Private source/demux boundary controls.
use super::*;
#[test]
fn retained_source_cause_wins_over_cancel_backend_and_eof() {
    let cancel = Cancellation::default();
    cancel.request();
    for result in [
        Ok(None::<()>),
        Err(Error::Backend(symphonia::core::errors::Error::DecodeError(
            "demux error",
        ))),
    ] {
        let meter = Arc::new(Mutex::new(Meter {
            fault: Some(Error::Io(io::Error::from_raw_os_error(5))),
            ..Meter::default()
        }));
        let error = complete(&meter, &cancel, result).unwrap_err();
        assert!(matches!(error, Error::Io(e) if e.raw_os_error() == Some(5)));
    }
    let meter = Arc::new(Mutex::new(Meter::default()));
    assert!(matches!(
        complete::<()>(
            &meter,
            &cancel,
            Err(Error::Backend(symphonia::core::errors::Error::DecodeError(
                "demux error"
            )))
        ),
        Err(Error::Backend(_))
    ));
    assert!(matches!(
        complete(&meter, &cancel, Ok(None::<()>)),
        Err(Error::Canceled)
    ));
}
#[test]
fn view_retains_first_fault_and_interruption_is_not_retried() {
    struct Failing {
        calls: Arc<std::sync::atomic::AtomicUsize>,
        interrupted: bool,
    }
    impl AdmittedSource for Failing {
        fn identity(&self) -> SourceIdentity {
            unreachable!()
        }
        fn byte_len(&self) -> u64 {
            8
        }
        fn read_exact_at(&mut self, _: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            dst[0] = 99;
            c.request();
            Err(if self.interrupted {
                io::ErrorKind::Interrupted.into()
            } else {
                io::Error::from_raw_os_error(5)
            })
        }
    }
    for interrupted in [false, true] {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let meter = Arc::new(Mutex::new(Meter {
            remaining: 100,
            ..Meter::default()
        }));
        let mut view = View {
            source: Box::new(Failing {
                calls: calls.clone(),
                interrupted,
            }),
            cancel: Cancellation::default(),
            header: vec![],
            audio_offset: 0,
            audio_len: 8,
            pos: 0,
            meter: meter.clone(),
        };
        assert!(view.read_exact(&mut [0; 8]).is_err());
        assert!(view.read_exact(&mut [0; 8]).is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(view.pos, 0);
        let error = complete(&meter, &view.cancel, Ok(())).unwrap_err();
        if interrupted {
            assert!(matches!(error, Error::Canceled));
        } else {
            assert!(matches!(error, Error::Io(e) if e.raw_os_error() == Some(5)));
        }
    }
}

#[test]
fn rf64_initial_virtual_seek_recovers_requested_cancellation() {
    struct Empty;
    impl AdmittedSource for Empty {
        fn identity(&self) -> SourceIdentity {
            unreachable!()
        }
        fn byte_len(&self) -> u64 {
            0
        }
        fn read_exact_at(&mut self, _: u64, _: &mut [u8], _: &Cancellation) -> io::Result<()> {
            panic!("virtual seek must not read")
        }
    }
    let cancel = Cancellation::default();
    cancel.request();
    let meter = Arc::new(Mutex::new(Meter::default()));
    let view = View {
        source: Box::new(Empty),
        cancel: cancel.clone(),
        header: vec![],
        audio_offset: 0,
        audio_len: 0,
        pos: 0,
        meter: meter.clone(),
    };
    let spec = StreamSpec {
        container: Container::Rf64,
        sample_rate: 48000,
        channel_mask: 3,
        channels: 2,
        native: NativeEncoding::F32,
        declared_frames: Some(0),
        trim: Trim::NoDelayOrPadding,
        time_base: Rational {
            numerator: 1,
            denominator: 48000,
        },
        stream_id: 0,
        revision: 1,
    };
    let result = crate::packets::pcm(view, &spec);
    assert!(matches!(
        complete(&meter, &cancel, result),
        Err(Error::Canceled)
    ));
}
