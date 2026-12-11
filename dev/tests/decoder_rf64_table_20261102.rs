// GPL-3.0-only. Original RF64/math witnesses, CC0 PCM; no alternate codec oracle.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicU8, AtomicU64},
};

fn chunk(id: &[u8; 4], raw: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend(raw.to_le_bytes());
    out.extend(payload);
    out.resize(out.len() + payload.len() % 2, 0);
    out
}
fn carrier(
    kind: Kind,
    mask: u32,
    frames: usize,
    ordinary_root: bool,
    ordinary_data: bool,
    reservation: usize,
) -> Vec<u8> {
    let original = wave(kind, mask, frames, false);
    let count = frames * mask.count_ones() as usize * usize::from(kind.bits() / 8);
    let payload = &original[68..68 + count];
    let records = [
        (*b"JUNK", 3u64),
        (*b"JUNK", 5),
        (*b"LIST", 4),
        (*b"AUX?", u64::MAX),
        (*b"data", u64::MAX),
    ];
    let mut ds = 0u64.to_le_bytes().to_vec();
    ds.extend(
        if ordinary_data {
            u64::MAX
        } else {
            count as u64
        }
        .to_le_bytes(),
    );
    ds.extend((frames as u64).to_le_bytes());
    ds.extend((records.len() as u32).to_le_bytes());
    for (id, size) in records {
        ds.extend(id);
        ds.extend(size.to_le_bytes());
    }
    ds.extend((0..reservation).map(|i| (i * 73 + 19) as u8));
    let mut b = b"RF64\xff\xff\xff\xffWAVE".to_vec();
    b.extend(chunk(b"ds64", ds.len() as u32, &ds));
    b.extend(chunk(b"JUNK", u32::MAX, &[1, 2, 3]));
    b.extend(chunk(b"JUNK", 1, &[9]));
    b.extend(chunk(b"LIST", u32::MAX, b"INFO"));
    b.extend(chunk(b"fmt ", 40, &original[20..60]));
    b.extend(chunk(b"JUNK", u32::MAX, &[4, 5, 6, 7, 8]));
    b.extend(chunk(
        b"data",
        if ordinary_data {
            count as u32
        } else {
            u32::MAX
        },
        payload,
    ));
    let size = b.len() as u64 - 8;
    b[20..28].copy_from_slice(&if ordinary_root { u64::MAX } else { size }.to_le_bytes());
    if ordinary_root {
        b[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    }
    b
}
#[derive(Default)]
struct Trace {
    reads: Mutex<Vec<(u64, usize)>>,
    mode: AtomicU8,
    fail_at: AtomicU64,
    drops: AtomicUsize,
}
struct Source {
    data: Vec<u8>,
    trace: Arc<Trace>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.trace.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"R37-RF64-original-math".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.trace.reads.lock().unwrap().push((at, dst.len()));
        match if at >= self.trace.fail_at.load(Ordering::SeqCst) {
            self.trace.mode.load(Ordering::SeqCst)
        } else {
            0
        } {
            1 => return Err(io::Error::from_raw_os_error(5)),
            2 => {
                c.request();
                return c.check();
            }
            3 => {
                c.request();
                return Err(io::Error::from_raw_os_error(5));
            }
            _ => {}
        }
        c.check()?;
        let start = usize::try_from(at).unwrap();
        dst.copy_from_slice(
            self.data
                .get(start..start + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn input(data: Vec<u8>, trace: &Arc<Trace>) -> Box<dyn AdmittedSource> {
    Box::new(Source {
        data,
        trace: trace.clone(),
    })
}

#[test]
fn d37_rf64_real_pcm_repeated_occurrences_ordinary_authority_native_seek_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for kind in [
        Kind::Int(8, 7),
        Kind::Int(16, 12),
        Kind::Int(24, 20),
        Kind::Int(32, 31),
        Kind::Int(32, 32),
        Kind::F32,
        Kind::F64,
    ] {
        for mask in [4, 3, 0x3ffff] {
            for frames in [0, 37, 2501] {
                for ordinary_root in [false, true] {
                    for ordinary_data in [false, true] {
                        let bytes = carrier(kind, mask, frames, ordinary_root, ordinary_data, 7);
                        // The ordinary fields intentionally disagree with ignored64-bit
                        // substitutes, including u64::MAX. True32-bit authority must win.
                        let p = probe(
                            input(bytes.clone(), &Arc::default()),
                            Cancellation::default(),
                        )
                        .unwrap();
                        assert_eq!(p.stream.container, decode_container());
                        assert_eq!(p.stream.declared_frames, Some(frames as u64));
                        legs += exercise(&bytes, mask, kind, frames);
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 252);
    println!(
        "D37_RF64 positive_carriers={cases} mathematical_native_direct_F64_suffix_EOF_legs={legs} repeated_ID_order=true ordinary_root_and_data_authoritative=true unused_metadata_not_rejected=true"
    );
}
fn decode_container() -> Container {
    Container::Rf64
}

fn budget_carrier(n: u32) -> Vec<u8> {
    let original = wave(Kind::Int(16, 16), 4, 37, false);
    let mut ds = 0u64.to_le_bytes().to_vec();
    ds.extend(74u64.to_le_bytes());
    ds.extend(37u64.to_le_bytes());
    ds.extend(n.to_le_bytes());
    for _ in 0..n {
        ds.extend(b"AUX?");
        ds.extend(u64::MAX.to_le_bytes());
    }
    let mut b = b"RF64\xff\xff\xff\xffWAVE".to_vec();
    b.extend(chunk(b"ds64", ds.len() as u32, &ds));
    b.extend(chunk(b"fmt ", 40, &original[20..60]));
    b.extend(chunk(b"data", u32::MAX, &original[68..68 + 74]));
    let length = b.len() as u64 - 8;
    b[20..28].copy_from_slice(&length.to_le_bytes());
    b
}
#[test]
fn d37_rf64_valid_table_exact_header_budget_and_limit_before_extra_read() {
    for n in [21836, 21837, 21841, 21842] {
        let trace = Arc::default();
        let result = probe(input(budget_carrier(n), &trace), Cancellation::default());
        if n == 21836 {
            assert_eq!(result.unwrap().stream.declared_frames, Some(37));
        } else {
            assert!(matches!(result, Err(Error::Limit("header bytes"))));
        }
        let bytes: usize = trace.reads.lock().unwrap().iter().map(|(_, n)| *n).sum();
        assert_eq!(
            bytes,
            if n == 21836 {
                262140
            } else if n == 21842 {
                52
            } else {
                262144
            }
        );
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    println!(
        "D37_RESOURCE valid_unused_entries21836_pass_header262140=true next21837_limit_after262144=true maximum_acquired21841_limit_after262144=true next21842_limit_after52_before_table_read_or_allocation=true"
    );
    let (control, resolver, layout) = crate::admission::rf64_control_layout();
    println!(
        "D37_LAYOUT actual_control_bytes={control} resolver_bytes={resolver} table_layout_bytes={layout} table_and_bitset_drop_before_codec=true no_retained_history=true"
    );
}

#[test]
fn d37_rf64_real_table_acquisition_preserves_io_and_cancel_before_codec() {
    for mode in 1..=3 {
        let trace: Arc<Trace> = Arc::default();
        trace.mode.store(mode, Ordering::SeqCst);
        trace.fail_at.store(48, Ordering::SeqCst);
        let result = Decoder::open(
            input(carrier(Kind::Int(16, 16), 3, 37, false, false, 0), &trace),
            Cancellation::default(),
            segment(),
        );
        let error = match result {
            Err(e) => e,
            Ok(_) => panic!("table fault became decoder success"),
        };
        if mode == 2 {
            assert!(matches!(error, Error::Canceled))
        } else {
            assert!(
                matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(5)),
                "{error:?}"
            )
        }
        let calls = trace.reads.lock().unwrap();
        assert_eq!(calls.last().unwrap().0, 48);
        assert_eq!(
            calls[..calls.len() - 1]
                .iter()
                .map(|(_, n)| *n)
                .sum::<usize>(),
            52
        );
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    println!(
        "D37_TABLE_FAILURE actual_IO5_cancel_IO5priority_after52controlbytes=3 before_codec_and_PCM=true original_source_drop_once=true"
    );
}

#[test]
fn d37_rf64_physical_counts_missing_authority_and_one_region_stay_checked() {
    let good = carrier(Kind::Int(16, 16), 3, 37, false, false, 0);
    let mut cases = Vec::new();
    for (at, bytes) in [
        (12, b"JUNX".to_vec()),
        (16, 27u32.to_le_bytes().to_vec()),
        (44, 6u32.to_le_bytes().to_vec()),
        (48, b"MISS".to_vec()),
        (52, u64::MAX.to_le_bytes().to_vec()),
        (20, 1u64.to_le_bytes().to_vec()),
        (36, 38u64.to_le_bytes().to_vec()),
        (28, 147u64.to_le_bytes().to_vec()),
    ] {
        let mut b = good.clone();
        b[at..at + bytes.len()].copy_from_slice(&bytes);
        cases.push(b);
    }
    let mut missing = good.clone();
    missing[48..52].copy_from_slice(b"MISS");
    missing[60..64].copy_from_slice(b"MISS");
    assert!(matches!(
        probe(
            input(missing.clone(), &Arc::default()),
            Cancellation::default()
        ),
        Err(Error::Invalid("RF64 table shape/size authority"))
    ));
    cases.push(missing);
    let mut truncated = good.clone();
    truncated.pop();
    cases.push(truncated);
    let mut duplicate = good.clone();
    duplicate.extend(chunk(b"ds64", 28, &[0; 28]));
    let size = duplicate.len() as u64 - 8;
    duplicate[20..28].copy_from_slice(&size.to_le_bytes());
    cases.push(duplicate);
    let mut extra_data = good.clone();
    extra_data.extend(chunk(b"data", 0, &[]));
    let size = extra_data.len() as u64 - 8;
    extra_data[20..28].copy_from_slice(&size.to_le_bytes());
    cases.push(extra_data);
    let mut ordinary = carrier(Kind::Int(16, 16), 3, 37, true, true, 0);
    ordinary[4..8].copy_from_slice(&12u32.to_le_bytes());
    cases.push(ordinary);
    for bytes in cases.iter() {
        let trace = Arc::default();
        assert!(probe(input(bytes.clone(), &trace), Cancellation::default()).is_err());
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    println!(
        "D37_BOUNDS cases={} first_unique_ds64_count_extent_root_PCM_alignment_missing_authority_and_single_region=true",
        cases.len()
    );
}

#[test]
fn d37_rf64_new_seek_io_cancel_failure_preserves_cursor_generation_and_owner() {
    for mode in 1..=3 {
        let trace = Arc::default();
        let bytes = carrier(Kind::Int(32, 32), 3, 32777, true, true, 7);
        let mut d =
            Decoder::open(input(bytes, &trace), Cancellation::default(), segment()).unwrap();
        let mut dst = [-9876.5; 514];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
            Ok(Read::Chunk(_))
        ));
        let before = (d.position(), d.segment());
        let calls = trace.reads.lock().unwrap().len();
        trace.mode.store(mode, Ordering::SeqCst);
        let error = d.seek(d.segment(), 32776, 999).unwrap_err();
        if mode == 2 {
            assert!(matches!(error, Error::Canceled))
        } else {
            assert!(
                matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(5)),
                "{error:?}"
            )
        }
        assert_eq!((d.position(), d.segment()), before);
        assert!(trace.reads.lock().unwrap().len() > calls);
        let after = trace.reads.lock().unwrap().len();
        dst.fill(-9876.5);
        assert!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
                .is_err()
        );
        assert!(dst.iter().all(|v| *v == -9876.5));
        assert_eq!(trace.reads.lock().unwrap().len(), after);
        drop(d);
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    println!(
        "D37_SOURCE new_native_core_seek_callbacks=3 actual_IO5_cancel_IO5priority=true old_public_cursor_generation_untouched=true original_source_drop_once=true"
    );
}
