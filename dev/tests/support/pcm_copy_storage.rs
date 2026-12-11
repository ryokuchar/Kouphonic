//! Whole-view copies preserve scalar bits and validate before writing.
use super::*;

#[test]
fn whole_view_copy_preserves_bits_for_both_storage_organizations() {
    fn check<T: Copy + Default + PartialEq + std::fmt::Debug>(input: &[T], layout: Layout) {
        let frames = input.len() / layout.channels();
        let planes: Vec<Vec<T>> = (0..layout.channels())
            .map(|channel| {
                input
                    .chunks_exact(layout.channels())
                    .map(|row| row[channel])
                    .collect()
            })
            .collect();
        let borrowed: Vec<&[T]> = planes.iter().map(Vec::as_slice).collect();
        for storage in [Samples::Interleaved(input), Samples::Planar(&borrowed)] {
            let view = PcmView::new(storage, frames, layout).unwrap();
            let mut out = vec![T::default(); input.len()];
            EVENTS.set(0);
            WATCH.set(true);
            let copied = view.copy_interleaved(&mut out);
            WATCH.set(false);
            copied.unwrap();
            assert_eq!(EVENTS.get(), 0);
            assert_eq!(out, input);
            let mut short = vec![input[0]; input.len() - 1];
            let before = short.clone();
            assert_eq!(view.copy_interleaved(&mut short), Err(Error::Capacity));
            assert_eq!(short, before);
        }
    }
    for mask in [4, 3, 0x63f, KNOWN_SPEAKER_MASK] {
        let layout = Layout::from_mask(mask).unwrap();
        let n = 17 * layout.channels();
        let integers: Vec<i32> = (0..n)
            .map(|i| (i as i32).wrapping_mul(-1_234_567))
            .collect();
        check(&integers, layout);
        let floats: Vec<f64> = (0..n)
            .map(|i| if i % 3 == 0 { -0.0 } else { i as f64 / 32768.0 })
            .collect();
        check(&floats, layout);
        check(
            &floats.iter().map(|x| *x as f32).collect::<Vec<_>>(),
            layout,
        );
        // Bitwise comparisons separately include NaN payloads, infinities and
        // subnormals; a copy must not apply packing/finite/zero policies.
        let bits: Vec<u32> = (0..n)
            .map(|i| [0x8000_0000, 0x7fc1_2345, 1, 0xff80_0000][i % 4])
            .collect();
        let data: Vec<f32> = bits.iter().map(|x| f32::from_bits(*x)).collect();
        let mut out = vec![0.0; n];
        PcmView::new(Samples::Interleaved(&data), 17, layout)
            .unwrap()
            .copy_interleaved(&mut out)
            .unwrap();
        assert_eq!(out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), bits);
        PcmView::new(Samples::Interleaved(&[] as &[i32]), 0, layout)
            .unwrap()
            .copy_interleaved(&mut [])
            .unwrap();
    }
}

#[test]
#[ignore = "Explicit synthetic whole-view copy timing; no decoder or device"]
fn measured_whole_view_copy() {
    for channels in [1, 2, 8, 18] {
        let layout = match channels {
            1 => Conventional::Mono.layout(),
            2 => Conventional::Stereo.layout(),
            8 => Layout::from_mask(0x63f).unwrap(),
            _ => Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
        };
        let data: Vec<i32> = (0..512 * channels)
            .map(|i| (i as i32).wrapping_mul(-1_234_567))
            .collect();
        let view = PcmView::new(Samples::Interleaved(&data), 512, layout).unwrap();
        let mut out = vec![0; data.len()];
        for _ in 0..256 {
            std::hint::black_box(view)
                .copy_interleaved(std::hint::black_box(&mut out))
                .unwrap();
        }
        for trial in 0..7 {
            let start = std::time::Instant::now();
            for _ in 0..32768 {
                std::hint::black_box(view)
                    .copy_interleaved(std::hint::black_box(&mut out))
                    .unwrap();
            }
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(out, data);
            println!(
                "WHOLE_COPY channels={channels} trial={trial} ns_per_block={:.3}",
                elapsed as f64 / 32768.0
            );
        }
    }
}
