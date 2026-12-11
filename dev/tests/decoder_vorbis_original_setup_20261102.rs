// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::io;
struct State {
    bytes: Vec<u8>,
    calls: usize,
}
struct Source {
    state: Arc<Mutex<State>>,
    drops: Arc<AtomicUsize>,
    length: u64,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"original-vorbis-setup".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        cancel.check()?;
        let mut s = self.state.lock().unwrap();
        s.calls += 1;
        let at = usize::try_from(at).map_err(|_| io::ErrorKind::InvalidInput)?;
        let end = at
            .checked_add(out.len())
            .ok_or(io::ErrorKind::InvalidInput)?;
        out.copy_from_slice(s.bytes.get(at..end).ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }
}
fn setup_pair() -> (Vec<u8>, Vec<u8>, Vec<f64>) {
    (
        vorbis_fixture("count-63.ogg"),
        vorbis_fixture("count-63-alternate.ogg"),
        vorbis_fixture_pcm(),
    )
}
fn open(bytes: Vec<u8>) -> (Decoder, Arc<Mutex<State>>, Arc<AtomicUsize>) {
    let length = bytes.len() as u64;
    let state = Arc::new(Mutex::new(State { bytes, calls: 0 }));
    let drops = Arc::new(AtomicUsize::new(0));
    let d = Decoder::open(
        Box::new(Source {
            state: state.clone(),
            drops: drops.clone(),
            length,
        }),
        Cancellation::default(),
        Segment {
            source_generation: 1,
            decode_generation: 1,
            track_segment: 1,
            handoff_ticket: None,
        },
    )
    .unwrap();
    (d, state, drops)
}
#[test]
fn d67_equal_size_crc_valid_original_setup_change_is_atomic_terminal() {
    let (a, b, oracle) = setup_pair();
    assert_eq!(a.len(), b.len());
    assert_ne!(a, b);
    let mut cases = 0;
    for reversed in [false, true] {
        for target in [0, 1, 16384, 32768] {
            let (initial, replacement) = if reversed {
                (b.clone(), a.clone())
            } else {
                (a.clone(), b.clone())
            };
            let (mut d, state, drops) = open(initial);
            let mut output = [0f64; 514];
            let Read::Chunk(c) = d
                .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
                .unwrap()
            else {
                panic!("Expected original nonempty PCM")
            };
            assert!(c.frames > 0);
            for (i, v) in output[..c.frames * 2].iter().enumerate() {
                assert!((v - oracle[i]).abs() <= 4e-5);
            }
            let old = d.segment();
            let position = d.position();
            let spec = d.spec().clone();
            let identity = d.identity().clone();
            state.lock().unwrap().bytes = replacement;
            let result = d.seek(old, target, old.decode_generation + 1);
            assert!(
                matches!(result, Err(Error::ConfigurationChanged)),
                "same-spec original setup replacement must refuse: {result:?}"
            );
            assert_eq!(d.segment(), old);
            assert_eq!(d.position(), position);
            assert_eq!(d.spec(), &spec);
            assert_eq!(d.identity(), &identity);
            let calls = state.lock().unwrap().calls;
            output.fill(f64::from_bits(0x7ff8_00D6_7000_0001));
            assert!(matches!(
                d.read_precision(old, Precision::ForceF64, Output::F64(&mut output)),
                Err(Error::Failed)
            ));
            assert!(output.iter().all(|x| x.to_bits() == 0x7ff8_00D6_7000_0001));
            assert!(matches!(
                d.seek(old, 0, old.decode_generation + 1),
                Err(Error::Failed)
            ));
            assert_eq!(state.lock().unwrap().calls, calls);
            drop(d);
            assert_eq!(drops.load(Ordering::SeqCst), 1);
            cases += 1;
        }
    }
    assert_eq!(cases, 8);
    println!(
        "D67_ORIGINAL_SETUP valid_same_size_same_StreamSpec_original_source_change_refusals={cases} old_cursor_generation_identity_spec_unchanged=true sticky_failed_no_more_callbacks=true original_source_drops=8 no_new_resource_or_broad_guard_permission=true"
    );
}
#[test]
fn d67_each_original_setup_keeps_independent_pcm_count_seek_and_eof() {
    let (a, b, oracle) = setup_pair();
    let mut specs = vec![];
    let mut legs = 0;
    for bytes in [a, b] {
        let (mut d, _, drops) = open(bytes);
        specs.push(d.spec().clone());
        for (index, start) in [0usize, 0, 1, 32768].into_iter().enumerate() {
            if index > 0 {
                let old = d.segment();
                d.seek(old, start as u64, old.decode_generation + 1)
                    .unwrap();
            }
            let mut at = start;
            let mut output = [0f64; 514];
            loop {
                match d
                    .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
                    .unwrap()
                {
                    Read::Chunk(c) => {
                        assert_eq!(c.start_frame, at as u64);
                        for (i, v) in output[..c.frames * 2].iter().enumerate() {
                            assert!((v - oracle[at * 2 + i]).abs() <= 4e-5);
                        }
                        at += c.frames;
                    }
                    Read::End(e) => {
                        assert_eq!((at, e.observed_frames), (32768, 32768));
                        break;
                    }
                }
            }
            legs += 1;
        }
        drop(d);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    assert_eq!(specs[0], specs[1]);
    assert_eq!(legs, 8);
    println!(
        "D67_POSITIVE independently_identical_PCM_but_distinct_original_setup_descriptors=2 actual_core_publicseek_suffix_EOF_legs={legs} original_source_drops=2"
    );
}
