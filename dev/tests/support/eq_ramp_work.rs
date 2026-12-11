//! GPL-3.0-only. Bounded offline numerical work/allocation observations.
use super::*;
use kouphonic_processing::eq::*;
use std::{hint::black_box, num::NonZeroU32, time::Instant};

fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn request<T: pcm::Sample>(bands: &[BandSpec], db: f64) -> CompileRequest<'_> {
    let layout = pcm::Conventional::SevenOne.layout();
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: false,
        },
        gain: GainInput {
            requested_db: db,
            peak: PeakInput::Unknown,
        },
        rate: 48000,
        precision: T::PRECISION,
        matrix: MatrixBasis::from_matrix(
            &pcm::Matrix::<T>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
        basis: InputBasis {
            source: 1,
            header_policy: 2,
            matrix: 3,
            src: 4,
        },
        horizon: 4096,
    }
}

macro_rules! observe {
    ($name:ident,$t:ty,$check:ident,$process:ident,$hold:ident,$mix:ident,$apply:ident) => {
        fn $name() {
            const FRAMES:usize=4096;
            const REPEATS:usize=7;
            let bands:[BandSpec;32]=std::array::from_fn(|i|BandSpec {id:i as u64+1,frequency_hz:500.0+i as f64*500.0,gain_db:if i%2==0 {0.125}else {-0.125},q:1.0});
            let other=bands.map(|b|BandSpec {gain_db:b.gain_db*2.0,..b});
            let prepare_begin=Instant::now();
            let mut c=DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let a=c.compile(request::<$t>(&bands,-3.0),||false).unwrap();
            let at=c.compile(request::<$t>(&bands,-6.0),||false).unwrap();
            let b=c.compile(request::<$t>(&other,-6.0),||false).unwrap();
            let bt=c.compile(request::<$t>(&other,-9.0),||false).unwrap();
            let cold_ns=prepare_begin.elapsed().as_nanos();
            assert_eq!(a.section_count(),32);assert_eq!(b.section_count(),32);
            let ra=prepare_gain_ramp(&a,&a.gain_target(),&at.gain_target(),nz(FRAMES as u32)).unwrap();
            let rb=prepare_gain_ramp(&b,&b.gain_target(),&bt.gain_target(),nz(FRAMES as u32)).unwrap();
            let mix=prepare_mix(<$t as pcm::Sample>::PRECISION,nz(FRAMES as u32)).unwrap();
            let master=prepare_output_gain_ramp(<$t as pcm::Sample>::PRECISION,0.8,0.5,nz(FRAMES as u32)).unwrap();
            let input:Vec<$t>=(0..FRAMES*8).map(|i|(((i*37%251) as f64-125.0)*1e-15) as $t).collect();
            let mut oa=vec![0.0 as $t;FRAMES*8];let mut ob=oa.clone();let mut out=oa.clone();
            let mut sa=DspState::new(&a);let mut sb=DspState::new(&b);
            // First-use preparation/warmup is excluded from the ordered trials.
            sa.$process(&a,&ra,0,&input,&mut oa).unwrap();sb.$process(&b,&rb,0,&input,&mut ob).unwrap();
            $mix(&mix,0,8,&oa,&ob,&mut out).unwrap();$apply(&master,0,8,&mut out).unwrap();
            let mut times=[0_u128;REPEATS];
            for ns in &mut times {
                let begin=Instant::now();
                sa.$process(&a,&ra,0,black_box(&input),black_box(&mut oa)).unwrap();
                sb.$process(&b,&rb,0,black_box(&input),black_box(&mut ob)).unwrap();
                $mix(&mix,0,8,black_box(&oa),black_box(&ob),black_box(&mut out)).unwrap();
                $apply(&master,0,8,black_box(&mut out)).unwrap();
                *ns=begin.elapsed().as_nanos();black_box(&out);
            }
            // No assertions/formatting/owner creation or destruction in the
            // watched interval. This counts allocation/reallocation/deallocation.
            let mut refuse=DspState::new(&a);let bad=[<$t>::NAN;8];let mut rejected=[1.0 as $t;8];
            let mut extent_state=DspState::new(&a);let over=vec![0.01 as $t;(FRAMES+1)*8];let mut over_out=over.clone();
            let allocation_watch = AllocationWatch::begin();
            let checked=sa.$check(&a,&ra,0,&input);
            let pa=sa.$process(&a,&ra,0,&input,&mut oa);
            let pb=sb.$process(&b,&rb,0,&input,&mut ob);
            let h=sa.$hold(&a,&at.gain_target(),&input[..8],&mut oa[..8]);
            let m=$mix(&mix,0,8,&oa,&ob,&mut out);
            let o=$apply(&master,0,8,&mut out);
            let refusal=refuse.$process(&a,&ra,0,&bad,&mut rejected);
            let mix_refusal=$mix(&mix,0,8,&bad,&bad,&mut rejected);
            rejected[7]=<$t>::NAN;
            let output_refusal=$apply(&master,0,8,&mut rejected);
            let extent_refusal=extent_state.$process(&a,&ra,0,&over,&mut over_out);
            let mix_extent=$mix(&mix,0,8,&over,&over,&mut over_out);
            let output_extent=$apply(&master,0,8,&mut over_out);
            let events = allocation_watch.finish();
            checked.unwrap();pa.unwrap();pb.unwrap();h.unwrap();m.unwrap();o.unwrap();assert_eq!(events,0);
            assert!(refusal.is_err());assert!(mix_refusal.is_err());assert!(output_refusal.is_err());assert!(rejected.iter().all(|x|*x==0.0));
            assert_eq!(extent_refusal.unwrap_err(),DspError::Extent);assert_eq!(mix_extent.unwrap_err(),DspError::Extent);assert_eq!(output_extent.unwrap_err(),DspError::Extent);assert!(over_out.iter().all(|x|*x==0.0));
            assert_eq!(c.stats().builds,64);
            let before=c.stats().builds;
            let start=Instant::now();
            for i in 0..128 {black_box(prepare_gain_ramp(&a,&a.gain_target(),&at.gain_target(),nz(u32::MAX-i)).unwrap());}
            let scalar_prepare_ns=start.elapsed().as_nanos();assert_eq!(before,c.stats().builds);
            println!("WORK|{}|debug_assertions={}|frames={FRAMES}|channels=8|banks=2|bands_each=32|warmup=1|trials={times:?}|cold_four_descriptors_ns={cold_ns}|prepare_128_ns={scalar_prepare_ns}|heap_events={events}|certificates={}",std::mem::size_of::<$t>()*8,cfg!(debug_assertions),c.stats().builds);
        }
    }
}
observe!(
    observe_f32,
    f32,
    check_gain_ramp_f32,
    process_gain_ramp_f32,
    process_gain_target_f32,
    mix_f32,
    apply_output_gain_ramp_f32
);
observe!(
    observe_f64,
    f64,
    check_gain_ramp_f64,
    process_gain_ramp_f64,
    process_gain_target_f64,
    mix_f64,
    apply_output_gain_ramp_f64
);

#[test]
fn bounded_dual_bank_ramp_work_and_zero_heap_events() {
    observe_f32();
    observe_f64();
}

macro_rules! reanchor_allocations {
    ($name:ident,$t:ty,$check:ident,$process:ident,$apply:ident) => {
        fn $name() {
            let bands = [BandSpec {
                id: 1,
                frequency_hz: 1000.0,
                gain_db: 3.0,
                q: 1.0,
            }];
            let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let a = c.compile(request::<$t>(&bands, -3.0), || false).unwrap();
            let b = c.compile(request::<$t>(&bands, -6.0), || false).unwrap();
            let active = prepare_gain_ramp(&a, &a.gain_target(), &b.gain_target(), nz(17)).unwrap();
            let actual = active.target_at(7).unwrap();
            let template =
                prepare_gain_ramp(&b, &b.gain_target(), &a.gain_target(), nz(23)).unwrap();
            let master =
                prepare_output_gain_ramp(<$t as pcm::Sample>::PRECISION, 1.0, 0.0, nz(23)).unwrap();
            let volume = master.target_at(7).unwrap();
            let mut state = DspState::new(&a);
            let input = [0.01 as $t; 64];
            let mut out = [0.0 as $t; 64];
            let builds = c.stats().builds;
            let allocation_watch = AllocationWatch::begin();
            let mut reanchored = template.reanchor_from(&actual);
            let mut output = master.reanchor_from(volume);
            for _ in 0..128 {
                reanchored = black_box(&template).reanchor_from(black_box(&actual));
                output = black_box(&master).reanchor_from(black_box(volume));
            }
            let rejected = master.reanchor_from(f64::NAN);
            let checks = match &reanchored {
                Ok(plan) => state.$check(&a, plan, 0, &input),
                Err(e) => Err(*e),
            };
            let processed = match &reanchored {
                Ok(plan) => state.$process(&a, plan, 0, &input, &mut out),
                Err(e) => Err(*e),
            };
            let applied = match &output {
                Ok(plan) => $apply(plan, 0, 8, &mut out),
                Err(e) => Err(*e),
            };
            let events = allocation_watch.finish();
            reanchored.unwrap();
            output.unwrap();
            checks.unwrap();
            processed.unwrap();
            applied.unwrap();
            assert_eq!(rejected.unwrap_err(), DspError::Parameter);
            assert_eq!(events, 0);
            assert_eq!(c.stats().builds, builds);
            println!(
                "REANCHOR_HEAP|{}|events={events}|repetitions=128|certificates={builds}",
                std::mem::size_of::<$t>() * 8
            );
        }
    };
}
reanchor_allocations!(
    reanchor_alloc_f32,
    f32,
    check_gain_ramp_f32,
    process_gain_ramp_f32,
    apply_output_gain_ramp_f32
);
reanchor_allocations!(
    reanchor_alloc_f64,
    f64,
    check_gain_ramp_f64,
    process_gain_ramp_f64,
    apply_output_gain_ramp_f64
);
#[test]
fn bounded_reanchor_has_zero_heap_events() {
    reanchor_alloc_f32();
    reanchor_alloc_f64();
}

#[test]
fn held_master_mute_unity_and_scale_have_zero_heap_events() {
    macro_rules! observe_held {
        ($t:ty, $apply:ident) => {
            for gain in [0.0, 1.0, 0.875] {
                let plan = prepare_output_gain_ramp(
                    <$t as pcm::Sample>::PRECISION,
                    gain,
                    gain,
                    nz(240),
                ).unwrap();
                let mut out = [0.75 as $t; 480];
                let mut bad = out;
                bad[479] = <$t>::NAN;
                let allocation_watch = AllocationWatch::begin();
                let result = $apply(&plan, 0, 2, &mut out);
                let refusal = $apply(&plan, 0, 2, &mut bad);
                let events = allocation_watch.finish();
                let bounds = result.unwrap();
                assert_eq!(refusal.unwrap_err(), DspError::NonFiniteInput);
                assert_eq!(events, 0);
                assert_eq!(bounds.output, f64::from(0.75 as $t) * gain);
                assert!(out.iter().all(|x| *x == (0.75 * gain) as $t));
                assert!(bad.iter().all(|x| *x == 0.0));
                println!("HELD_MASTER_HEAP|precision={:?}|gain={gain}|events={events}", <$t as pcm::Sample>::PRECISION);
            }
        };
    }
    observe_held!(f32, apply_output_gain_ramp_f32);
    observe_held!(f64, apply_output_gain_ramp_f64);
}
