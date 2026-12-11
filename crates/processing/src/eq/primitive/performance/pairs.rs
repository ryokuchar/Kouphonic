//! Test-only paired f64 candidate, measured before production adoption.
use super::*;

fn scalar_reference_block<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    output: &mut [T],
) -> DspResult<()> {
    for i in 0..d.len {
        let coefficients = d.sections[i]
            .as_ref()
            .unwrap()
            .coefficients
            .values()
            .map(T::from_f64);
        let placed = d.scales[i];
        for ch in 0..d.matrix.channels {
            if d.matrix.active & (1 << ch) == 0 || d.matrix.eq & (1 << ch) == 0 {
                continue;
            }
            let mut history = states[i * MAX_CHANNELS + ch];
            for row in output.chunks_exact_mut(d.matrix.channels) {
                let mut x = row[ch];
                if i > 0 && placed != PlacedScale::UNITY {
                    x = scale(x, placed)?;
                }
                row[ch] = history.run_native(coefficients, x)?;
            }
            states[i * MAX_CHANNELS + ch] = history;
        }
    }
    Ok(())
}

fn fixture() -> CompiledDsp {
    let bands: [BandSpec; 32] = std::array::from_fn(|i| BandSpec {
        id: i as u64 + 1,
        frequency_hz: 18000.0 * (0.25 + 0.75 * i as f64 / 31.0),
        gain_db: -0.26,
        q: 2.0,
    });
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(request::<f64>(&bands, 384000, false, 0.0), || false)
        .unwrap()
}
#[test]
fn paired_candidate_exact_output_and_histories() {
    let d = fixture();
    let mut a = [History::<f64>::default(); MAX_BANDS * MAX_CHANNELS];
    let mut b = a;
    for window in 0..16 {
        let mut x: Vec<_> = (0..256 * 8)
            .map(|i| (((i + window * 7919) * 73 % 997) as f64 - 498.0) * 1e-6)
            .collect();
        let mut y = x.clone();
        scalar_reference_block(&d, &mut a, &mut x).unwrap();
        filter_block(&d, &mut b, &mut y).unwrap();
        assert_eq!(
            x.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            y.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        for (a, b) in a.iter().zip(&b) {
            assert_eq!(
                a.values().unwrap().map(f64::to_bits),
                b.values().unwrap().map(f64::to_bits)
            );
        }
    }
}
#[test]
fn all_channel_extents_and_mask_intersections_match_scalar() {
    let mut d = fixture();
    for channels in 1..=8 {
        d.matrix.channels = channels;
        let extent = (1u16 << channels) - 1;
        for mask in 0..=extent {
            for (active, eq) in [
                (extent as ChannelMask, mask as ChannelMask),
                (mask as ChannelMask, extent as ChannelMask),
            ] {
                d.matrix.active = active;
                d.matrix.eq = eq;
                let mut a = [History::<f64>::default(); MAX_BANDS * MAX_CHANNELS];
                let mut b = a;
                let mut x: Vec<_> = (0..13 * channels)
                    .map(|i| ((i * 73 % 997) as f64 - 498.0) * 1e-6)
                    .collect();
                let mut y = x.clone();
                scalar_reference_block(&d, &mut a, &mut x).unwrap();
                filter_block(&d, &mut b, &mut y).unwrap();
                assert_eq!(
                    x.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    y.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                );
                for (a, b) in a.iter().zip(&b) {
                    assert_eq!(
                        a.values().unwrap().map(f64::to_bits),
                        b.values().unwrap().map(f64::to_bits)
                    );
                }
            }
        }
    }
}
#[test]
#[ignore = "paired arithmetic candidate microprobe, explicitly selected Release"]
fn paired_candidate_cost() {
    assert!(!black_box(cfg!(debug_assertions)));
    let d = fixture();
    let input = vec![0.001; 256 * 8];
    let mut a = [History::<f64>::default(); MAX_BANDS * MAX_CHANNELS];
    let mut b = a;
    let mut oa = input.clone();
    let mut ob = input.clone();
    let scalar = measure(|| {
        oa.copy_from_slice(&input);
        scalar_reference_block(black_box(&d), black_box(&mut a), black_box(&mut oa)).unwrap();
        black_box(&oa);
    });
    let paired = measure(|| {
        ob.copy_from_slice(&input);
        filter_block(black_box(&d), black_box(&mut b), black_box(&mut ob)).unwrap();
        black_box(&ob);
    });
    println!(
        "PAIR_CANDIDATE|frames=256|channels=8|eq=247|bands=32|scalar={scalar:?}|paired={paired:?}"
    );
}
