//! Exact PCM and allocator controls through the original worker and renderer.
use super::*;

#[test]
fn integer_depth_handoffs_reuse_the_eight_original_payloads() {
    for (before, after) in [(16, 24), (24, 32), (32, 16)] {
        let native = |bits| {
            pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap(),
            )
        };
        let a = segment(1, 577, native(before), 48000, tuple(pcm::Encoding::Pcm32));
        let b = segment(2, 2048, native(after), 48000, tuple(pcm::Encoding::Pcm32));
        let (mut worker, mut renderer, control, time, log, _) = setup(&a, 192);
        worker.next(b.clone()).unwrap();
        PCM_REQUESTS.set(0);
        PCM_REQUEST_BYTES.set(128 * 2 * std::mem::size_of::<i32>());
        let mut progress = fill(&mut worker, &time);
        let mut device = Fake {
            bytes: Vec::with_capacity((577 + 2048) * 8),
            ..Default::default()
        };
        let mut total = 0;
        while total < 577 + 2048 {
            let frames = (577 + 2048 - total).min(192);
            EVENTS.set(0);
            WATCH.set(true);
            let submitted = renderer.service(&mut device, frames, unity());
            WATCH.set(false);
            assert_eq!(submitted, Ok(frames));
            assert_eq!(
                EVENTS.get(),
                0,
                "Render cannot allocate or destroy payloads"
            );
            total += frames;
            device.ticks = total as u64;
            renderer.poll(&mut device).unwrap();
            progress.extend(fill(&mut worker, &time));
        }
        PCM_REQUEST_BYTES.set(0);
        let requests = PCM_REQUESTS.get();
        let expected: Vec<u8> = [(1, 577, before), (2, 2048, after)]
            .into_iter()
            .flat_map(|(id, frames, bits)| {
                (0..frames).flat_map(move |frame| {
                    (0..2).flat_map(move |channel| {
                        let extra = if bits == 32 { (frame % 11) as i32 } else { 0 };
                        ((value(id, frame, channel) * 2147483648.0) as i32 + extra).to_le_bytes()
                    })
                })
            })
            .collect();
        assert_eq!(
            device.bytes, expected,
            "Depth metadata must follow the new PCM"
        );
        assert!(progress.contains(&Progress::CommittedNext(b.identity)));
        assert_eq!(renderer.timeline().cursor().identity, Some(b.identity));
        assert_eq!(renderer.timeline().cursor().source_frame, 2048);
        assert!(renderer.timeline().cursor().ended);
        assert_eq!(renderer.underruns, 0);
        control.request(2).unwrap();
        renderer.quiesce(&mut device).unwrap();
        worker.retire().unwrap();
        let events = log.lock().unwrap();
        for id in [1, 2] {
            assert_eq!(
                events.iter().filter(|s| **s == format!("drop{id}")).count(),
                1
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|s| **s == format!("unpin{id}"))
                    .count(),
                1
            );
        }
        // B's actual eight-slot publication pool is constructed after the
        // watch starts and has the same 1,024-byte geometry. A's pool already
        // existed before the watch. The remaining eight requests belong to
        // the one movable transport pool, regardless of depth changes.
        println!(
            "INTEGER_REUSE before={before} after={after} sized_requests={requests} successor_publication_requests=8"
        );
        assert_eq!(
            requests,
            8 + 8,
            "Valid-bit changes must reuse original i32 storage"
        );
    }
}
