// GPL-3.0-only. Exact accepted-write oracle; no device, provider or decoder.
use super::*;

#[derive(Default)]
struct DeviceOracle {
    frames: u64,
    ticks: u64,
    fail: bool,
    cancel_on_write: Option<Arc<Control>>,
}
impl Device for DeviceOracle {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.ticks, 48000))
    }
    fn write(&mut self, frames: usize, _: &[u8]) -> Result<()> {
        if self.fail {
            return Err(Error::WriteFailed);
        }
        self.frames += frames as u64;
        if let Some(control) = self.cancel_on_write.take() {
            control.request(2).unwrap();
        }
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn rig(frames: usize, terminal: bool) -> (Writer, Renderer, Arc<Control>) {
    let layout = pcm::Layout::from_mask(3).unwrap();
    let decision = super::super::output_policy::shared_decision(
        EndpointKey {
            id: "submission-control".into(),
            generation: 1,
        },
        super::super::output_policy::Source {
            rate: 48000,
            layout,
            native: pcm::NativeSample::F64,
        },
        Preferences::default(),
        Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            super::super::output_policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    let (mut writer, renderer, control) = transport(
        &decision,
        Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        128,
        256,
    )
    .unwrap();
    let identity = pcm::Identity {
        source: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: 1,
        ..Default::default()
    };
    if frames > 0 {
        let meta = pcm::BlockMeta {
            identity,
            layout,
            rate: 48000,
            frames,
            presentation: pcm::FrameSpan {
                start: 0,
                frames: frames as u64,
            },
            output_span: pcm::FrameSpan {
                start: 0,
                frames: frames as u64,
            },
            source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
            output_phase: pcm::Fraction::ZERO,
            active_channels: 3,
        };
        // Accounting-only fixture: preserve the original movable owners and
        // explicitly omit worker authentication. No general DSP permit exists.
        let mut offset = 0;
        while offset < frames {
            assert!(writer.take().unwrap());
            let count = (frames - offset).min(writer.limits.slot_frames);
            let slot = writer.held.as_mut().unwrap();
            slot.prepare_data(
                pcm::Representation::F64,
                writer.limits.slot_frames * layout.channels(),
            )
            .unwrap();
            let Data::F64(data) = &mut slot.data else {
                panic!("F64 fixture owner");
            };
            data[..count * layout.channels()].fill(0.25);
            let mut piece = meta;
            piece.frames = count;
            piece.output_span = pcm::FrameSpan {
                start: offset as u64,
                frames: count as u64,
            };
            piece.presentation = piece.output_span;
            slot.meta = Some(piece);
            slot.policy = pcm::PrecisionPolicy::Adaptive;
            slot.bypass = false;
            slot.incarnation = None;
            writer.flush(false).unwrap();
            offset += count;
        }
    }
    if terminal {
        writer
            .ends
            .push(End {
                identity,
                output_start: 0,
                output_end: frames as u64,
                source_end: frames as u64,
                terminal: true,
            })
            .unwrap();
    }
    (writer, renderer, control)
}
fn gain() -> pcm::Gain<f64> {
    pcm::Gain::new(0.0, false).unwrap()
}

#[test]
fn accepted_content_and_terminal_padding_are_disjoint_from_consumption() {
    let (_writer, mut render, control) = rig(173, true);
    let mut device = DeviceOracle::default();
    assert_eq!(render.service(&mut device, 256, gain()), Ok(173));
    let expected = Submissions {
        content: 173,
        silence: 83,
        starvation: 0,
        padding: 83,
    };
    assert_eq!(render.submissions(), expected);
    assert_eq!(device.frames, expected.content + expected.silence);
    assert_eq!(render.poll(&mut device).unwrap().source_frame, 0);
    device.ticks = 256;
    assert_eq!(render.poll(&mut device).unwrap().source_frame, 173);
    assert!(render.terminal_consumed());
    // Repeated clocks beyond the submitted end never manufacture silent frames.
    device.ticks = 512;
    for _ in 0..8 {
        render.poll(&mut device).unwrap();
    }
    control.request(2).unwrap();
    render.quiesce(&mut device).unwrap();
    assert_eq!(render.submissions(), expected);
    println!("P2 terminal content=173 silence=83 padding=83 starvation=0 consumed=173");
}

#[test]
fn accepted_starvation_is_counted_once_and_late_eof_cannot_reclassify_it() {
    let (mut writer, mut render, control) = rig(0, false);
    let mut device = DeviceOracle::default();
    render.service(&mut device, 128, gain()).unwrap();
    let expected = Submissions {
        content: 0,
        silence: 128,
        starvation: 128,
        padding: 0,
    };
    assert_eq!(render.submissions(), expected);
    for _ in 0..8 {
        render.poll(&mut device).unwrap();
    }
    writer
        .ends
        .push(End {
            identity: pcm::Identity {
                source: 1,
                session: 1,
                spec_revision: 1,
                output_epoch: 1,
                device_generation: 1,
                settings_revision: 1,
                segment: 1,
                ..Default::default()
            },
            output_start: 0,
            output_end: 0,
            source_end: 0,
            terminal: true,
        })
        .unwrap();
    device.ticks = 128;
    render.poll(&mut device).unwrap();
    assert_eq!(render.submissions(), expected);
    assert_eq!(render.timeline().cursor().source_frame, 0);
    control.request(2).unwrap();
    render.quiesce(&mut device).unwrap();
    assert_eq!(device.frames, 128);
    assert_eq!(render.submissions(), expected);
}

#[test]
fn failed_write_canceled_service_and_zero_pcm_eof_submit_nothing() {
    for action in 0..3 {
        let (_writer, mut render, control) = rig(if action == 2 { 0 } else { 173 }, action == 2);
        let mut device = DeviceOracle {
            fail: action == 0,
            ..Default::default()
        };
        if action == 0 {
            assert_eq!(
                render.service(&mut device, 256, gain()),
                Err(Error::WriteFailed)
            );
        } else if action == 1 {
            control.request(2).unwrap();
            assert_eq!(
                render.service(&mut device, 256, gain()),
                Err(Error::Canceled)
            );
        } else {
            assert!(render.poll(&mut device).unwrap().ended);
            assert!(render.terminal_consumed());
        }
        assert_eq!(device.frames, 0);
        assert_eq!(render.submissions(), Submissions::default());
        if control.requested() == 1 {
            control.request(2).unwrap();
        }
        render.quiesce(&mut device).unwrap();
        assert_eq!(render.submissions(), Submissions::default());
    }
}

#[test]
fn successful_write_racing_cancel_is_counted_and_cannot_be_replayed() {
    let (_writer, mut render, control) = rig(173, true);
    let mut device = DeviceOracle {
        cancel_on_write: Some(control.clone()),
        ..Default::default()
    };
    assert_eq!(render.service(&mut device, 256, gain()), Ok(173));
    let accepted = render.submissions();
    assert_eq!(
        accepted,
        Submissions {
            content: 173,
            silence: 83,
            padding: 83,
            starvation: 0
        }
    );
    render.quiesce(&mut device).unwrap();
    assert_eq!(control.acknowledged(), 2);
    assert_eq!(
        render.service(&mut device, 256, gain()),
        Err(Error::Canceled)
    );
    assert_eq!(device.frames, 256);
    assert_eq!(render.submissions(), accepted);
}

#[test]
fn full_terminal_content_and_clock_overrun_never_become_silence_submissions() {
    let (_writer, mut render, control) = rig(256, true);
    let mut device = DeviceOracle::default();
    assert_eq!(render.service(&mut device, 256, gain()), Ok(256));
    device.ticks = 512;
    assert_eq!(render.poll(&mut device).unwrap().source_frame, 256);
    assert!(render.terminal_consumed());
    control.request(2).unwrap();
    render.quiesce(&mut device).unwrap();
    assert_eq!(
        render.submissions(),
        Submissions {
            content: 256,
            ..Default::default()
        }
    );
}
