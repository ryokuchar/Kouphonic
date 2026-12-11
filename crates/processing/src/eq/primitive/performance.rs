//! Matched synthetic P-only attribution. No R/topology/native deadline inference.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};
use std::{hint::black_box, num::NonZeroU32, time::Instant};
mod pairs;

fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn request<T: Sample>(bands: &[BandSpec], rate: u32, slow: bool, db: f64) -> CompileRequest<'_> {
    let layout = Conventional::SevenOne.layout();
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: slow,
        },
        gain: GainInput {
            requested_db: db,
            peak: PeakInput::Unknown,
        },
        rate,
        precision: T::PRECISION,
        matrix: MatrixBasis::from_matrix(
            &Matrix::<T>::new(layout, layout, IncludeLfe::On).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
        basis: InputBasis {
            source: 1,
            header_policy: 0,
            matrix: 1,
            src: 1,
        },
        horizon: 256,
    }
}
fn measure(mut operation: impl FnMut()) -> [u128; 7] {
    for _ in 0..8 {
        operation();
    }
    std::array::from_fn(|_| {
        let start = Instant::now();
        for _ in 0..16 {
            operation();
        }
        start.elapsed().as_nanos() / 16
    })
}
#[inline(never)]
fn checked_chain<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    h: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    input: &[T],
) {
    for row in input.chunks_exact(d.matrix.channels) {
        for (ch, x) in row.iter().enumerate() {
            if d.matrix.eq & (1 << ch) != 0 {
                let mut x = *x;
                for i in 0..d.len {
                    x = h[i * MAX_CHANNELS + ch]
                        .run(d.sections[i].as_ref().unwrap().coefficients, x)
                        .unwrap();
                }
                black_box(x);
            }
        }
    }
}

macro_rules! probe {
    ($name:ident,$t:ty,$variant:ident,$static:ident,$hold:ident,$ramp:ident,$apply:ident,$mix:ident) => {
        fn $name(slow:bool) {
            let rate=384000;let bands:[BandSpec;32]=std::array::from_fn(|i|BandSpec {id:i as u64+1,frequency_hz:if slow {20.0+i as f64}else {18000.0*(0.25+0.75*i as f64/31.0)},gain_db:if slow {24.0}else {-0.26},q:if slow {20.0}else {2.0}});
            let mut c=DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();let d=c.compile(request::<$t>(&bands,rate,slow,0.0),||false).unwrap();let changed=c.compile(request::<$t>(&bands,rate,slow,-3.0),||false).unwrap();
            let input=vec![if slow {1e-100 as $t}else {0.001 as $t};256*8];let mut output=input.clone();let mut s=DspState::new(&d);
            let static_ns=measure(|| {black_box(s.$static(black_box(&d),black_box(&input),black_box(&mut output)).unwrap());});
            let (admission_ns,chain_ns)=match &s.histories {Histories::$variant(h)=>{let mut work=*h;(measure(|| {black_box(inspect(black_box(&d),black_box(&work),black_box(&input),input.len()).unwrap());}),measure(||checked_chain(black_box(&d),black_box(&mut work),black_box(&input))))},_=>unreachable!()};
            let target=d.gain_target();
            let verified=s.$hold(&d,&target,&input,&mut output).unwrap();
            assert!(verified.first_filter_input>0.0 && verified.section_output[..d.len].iter().all(|v|*v>0.0));
            assert!(output.iter().all(|x|x.to_f64().abs()<=verified.final_output));
            let hold_ns=measure(|| {black_box(s.$hold(black_box(&d),black_box(&target),black_box(&input),black_box(&mut output)).unwrap());});
            let ramp=prepare_gain_ramp(&d,&target,&changed.gain_target(),nz(256)).unwrap();let ramp_ns=measure(|| {black_box(s.$ramp(black_box(&d),black_box(&ramp),0,black_box(&input),black_box(&mut output)).unwrap());});
            let master=prepare_output_gain_ramp(<$t as Sample>::PRECISION,1.0,0.25,nz(256)).unwrap();let output_ns=measure(||{output.copy_from_slice(&input);black_box($apply(black_box(&master),0,8,black_box(&mut output)).unwrap());});
            let mix=prepare_mix(<$t as Sample>::PRECISION,nz(256)).unwrap();let mix_ns=measure(|| {black_box($mix(black_box(&mix),0,8,black_box(&input),black_box(&input),black_box(&mut output)).unwrap());});
            let placed=PlacedScale {mantissa:1.5,exponent:-2};let scale_ns=measure(|| {for x in &input {black_box(x.scale_exact(black_box(placed)).unwrap());}});
            println!("P_COST|width={}|slow={slow}|rate={rate}|frames=256|channels=8|eq_mask={}|bands=32|warmup=8|calls_per_trial=16|static={static_ns:?}|admission={admission_ns:?}|chain={chain_ns:?}|hold={hold_ns:?}|ramp={ramp_ns:?}|output={output_ns:?}|mix={mix_ns:?}|scale={scale_ns:?}",std::mem::size_of::<$t>()*8,d.eq_channels());
        }
    }
}
probe!(
    f32_cost,
    f32,
    F32,
    process_f32,
    process_gain_target_f32,
    process_gain_ramp_f32,
    apply_output_gain_ramp_f32,
    mix_f32
);
probe!(
    f64_cost,
    f64,
    F64,
    process_f64,
    process_gain_target_f64,
    process_gain_ramp_f64,
    apply_output_gain_ramp_f64,
    mix_f64
);
#[test]
#[ignore = "manually selected finite Release attribution, not a native deadline"]
fn targeted_runtime_cost() {
    assert!(!black_box(cfg!(debug_assertions)));
    f32_cost(false);
    f64_cost(false);
    f64_cost(true);
}
