// GPL-3.0-only. CC0 authored PCM; independent math, no alternate decoder oracle.
use super::*;
use std::sync::{Mutex, atomic::AtomicU8};

fn rebuild(fmt: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    b.extend((fmt.len() as u32).to_le_bytes());
    b.extend(fmt);
    b.resize(b.len() + fmt.len() % 2, 0);
    b.extend(b"data");
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(payload);
    b.resize(b.len() + payload.len() % 2, 0);
    let length = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&length.to_le_bytes());
    b
}
fn classic(valid: u16, mask: u32, frames: usize, padding: bool, tail: usize) -> Vec<u8> {
    let stored = valid.div_ceil(8) * 8;
    let b = wave(Kind::Int(stored, valid), mask, frames, false);
    let mut fmt = b[20..36].to_vec();
    fmt[..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&valid.to_le_bytes());
    fmt.extend((0..tail).map(|n| (n * 73 + 19) as u8));
    let mut pcm =
        b[68..68 + frames * mask.count_ones() as usize * usize::from(stored / 8)].to_vec();
    if padding && stored > valid {
        let low = (1u8 << (stored - valid)) - 1;
        for word in pcm.chunks_mut(usize::from(stored / 8)) {
            word[0] |= low;
        }
    }
    rebuild(&fmt, &pcm)
}

#[test]
fn d35_classic_all_precisions_padding_native_direct_suffix_seek_eof() {
    let mut carriers = 0;
    let mut legs = 0;
    for valid in 1u16..=32 {
        let kind = Kind::Int(valid.div_ceil(8) * 8, valid);
        for mask in [4, 3] {
            for frames in [0, 37, 2501] {
                for padding in [false, true] {
                    let bytes = classic(valid, mask, frames, padding, 0);
                    let p = probe(input(&bytes, &Arc::default()), Cancellation::default()).unwrap();
                    assert_eq!(
                        p.stream.native,
                        NativeEncoding::Integer {
                            signed: valid > 8,
                            container_bits: (valid.div_ceil(8) * 8) as u8,
                            valid_bits: valid as u8
                        }
                    );
                    legs += exercise(&bytes, mask, kind, frames);
                    carriers += 1;
                }
            }
        }
    }
    assert_eq!(carriers, 384);
    println!(
        "D35_CLASSIC carriers={carriers} actual_native_adaptive_F64_suffix_EOF_legs={legs} valid1through32_unsigned_le8_signed_gt8=true padding_tolerance_once=true"
    );
}

#[test]
fn d35_excess_known_mask_bits_preserve_lowest_roles_without_permutation() {
    let mut count = 0;
    let mut legs = 0;
    for channels in 1..=18 {
        // Dense and sparse subsets from all standard18roles, with original
        // counts independently encoded in physical fmt and block stride.
        for original in [0x3ffffu32, 0x2aaaa, 0x15555, 0x29215, 0x804, 7] {
            if original.count_ones() < channels {
                continue;
            }
            let effective = (0..18)
                .filter(|r| original & (1 << r) != 0)
                .take(channels as usize)
                .fold(0, |mask, r| mask | (1 << r));
            for kind in [Kind::Int(32, 31), Kind::F32, Kind::F64] {
                let mut bytes = wave(kind, effective, 37, false);
                bytes[40..44].copy_from_slice(&original.to_le_bytes());
                legs += exercise(&bytes, effective, kind, 37);
                count += 1;
            }
        }
    }
    println!(
        "D35_MASK carriers={count} exact_ordered_native_precision_suffix_EOF_legs={legs} positions1through18=true no_dropped_stored_channels=true"
    );
}

#[derive(Default)]
struct Calls {
    reads: Mutex<Vec<(u64, usize)>>,
    mode: AtomicU8,
    drops: AtomicUsize,
}
struct Sparse {
    prefix: Vec<u8>,
    data_header: u64,
    pcm: Vec<u8>,
    length: u64,
    trace: Arc<Calls>,
}
impl Drop for Sparse {
    fn drop(&mut self) {
        self.trace.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Sparse {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"D35-sparse-fmt-same-owner".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        self.trace.reads.lock().unwrap().push((at, dst.len()));
        match self.trace.mode.load(Ordering::SeqCst) {
            1 => return Err(io::Error::from_raw_os_error(5)),
            2 => {
                cancel.request();
                return cancel.check();
            }
            3 => {
                cancel.request();
                return Err(io::Error::from_raw_os_error(5));
            }
            _ => {}
        }
        cancel.check()?;
        let header = [b"data".as_slice(), &(self.pcm.len() as u32).to_le_bytes()].concat();
        for (start, bytes) in [
            (0, self.prefix.as_slice()),
            (self.data_header, header.as_slice()),
            (self.data_header + 8, self.pcm.as_slice()),
        ] {
            if at >= start && at + dst.len() as u64 <= start + bytes.len() as u64 {
                dst.copy_from_slice(
                    &bytes[(at - start) as usize..(at - start) as usize + dst.len()],
                );
                return Ok(());
            }
        }
        panic!(
            "Unexpected opaque fmt tail/padding read at{at} bytes{}",
            dst.len()
        );
    }
}
fn sparse(
    extensible: bool,
    frames: usize,
    tail: u32,
    trace: &Arc<Calls>,
) -> Box<dyn AdmittedSource> {
    let canonical = wave(Kind::Int(32, 31), 3, frames, false);
    let known = if extensible { 40 } else { 16 };
    let mut prefix = canonical[..20 + known].to_vec();
    let size = known as u32 + tail;
    prefix[16..20].copy_from_slice(&size.to_le_bytes());
    if !extensible {
        prefix[20..22].copy_from_slice(&1u16.to_le_bytes());
        prefix[34..36].copy_from_slice(&31u16.to_le_bytes());
    }
    let header = 20 + u64::from(size) + u64::from(size & 1);
    let pcm = canonical[68..68 + frames * 8].to_vec();
    let length = header + 8 + pcm.len() as u64;
    prefix[4..8].copy_from_slice(&((length - 8) as u32).to_le_bytes());
    Box::new(Sparse {
        prefix,
        data_header: header,
        pcm,
        length,
        trace: trace.clone(),
    })
}

#[test]
fn d35_fmt_prefix_only_control_work_independent_of_physical_tail() {
    for extensible in [false, true] {
        for tail in [0, 1, 2, 4097, 1 << 30] {
            let trace = Arc::default();
            let p = probe(
                sparse(extensible, 37, tail, &trace),
                Cancellation::default(),
            )
            .unwrap();
            assert_eq!(p.stream.declared_frames, Some(37));
            assert_eq!(p.stream.channel_mask, 3);
            let reads = trace.reads.lock().unwrap();
            let expected = if extensible { 72 } else { 48 };
            assert_eq!(reads.iter().map(|(_, n)| *n).sum::<usize>(), expected);
            drop(reads);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
            let trace = Arc::default();
            let mut d = Decoder::open(
                sparse(extensible, 2501, tail, &trace),
                Cancellation::default(),
                segment(),
            )
            .unwrap();
            d.seek(d.segment(), 2500, 32).unwrap();
            let mut values = [-9876.5; 16];
            let got = d
                .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut values))
                .unwrap();
            assert!(matches!(
                got,
                Read::Chunk(PresentationChunk {
                    start_frame: 2500,
                    frames: 1,
                    ..
                })
            ));
            for (channel, &v) in values[..2].iter().enumerate() {
                check_value(Kind::Int(32, 31), 2500, channel as u32, v, false)
            }
            assert!(values[2..].iter().all(|v| *v == -9876.5));
            assert!(matches!(
                d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut values)),
                Ok(Read::End(_))
            ));
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
        }
    }
    println!(
        "D35_FMT sparse_physical_cases=10 probe_control_bytes_legacy48_extensible72=true tail_up_to_1GiB=true actual_suffix_EOF=10 no_tail_or_padding_read=true"
    );
}

#[test]
fn d35_fmt_shape_stride_unknown_roles_and_physical_extent_remain_checked() {
    let good = wave(Kind::Int(24, 20), 3, 37, false);
    let mut cases = Vec::new();
    for (offset, data) in [
        (36, 21u16.to_le_bytes().to_vec()),
        (36, 23u16.to_le_bytes().to_vec()),
        (40, 1u32.to_le_bytes().to_vec()),
        (40, 0x80000003u32.to_le_bytes().to_vec()),
        (32, 5u16.to_le_bytes().to_vec()),
        (28, 1u32.to_le_bytes().to_vec()),
        (46, vec![1]),
    ] {
        let mut b = good.clone();
        b[offset..offset + data.len()].copy_from_slice(&data);
        cases.push(b);
    }
    let mut b = good.clone();
    b[16..20].copy_from_slice(&41u32.to_le_bytes());
    cases.push(b);
    let mut b = classic(20, 3, 37, false, 0);
    b[32..34].copy_from_slice(&5u16.to_le_bytes());
    b[28..32].copy_from_slice(&(5 * 48000u32).to_le_bytes());
    cases.push(b);
    let mut b = good.clone();
    b.truncate(b.len() - 1);
    cases.push(b);
    for bytes in &cases {
        let trace = Arc::default();
        assert!(probe(input(bytes, &trace), Cancellation::default()).is_err());
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    for tail in [1, 2, 23, 4097] {
        let bytes = classic(20, 3, 37, true, tail);
        assert!(probe(input(&bytes, &Arc::default()), Cancellation::default()).is_ok());
    }
    println!(
        "D35_MALFORMED cases={} invalid_cb_stride_rate_GUID_unknown_or_missing_roles_extent=true PCM_cbSize_ignored_tail_cases=4",
        cases.len()
    );
}

#[test]
fn d35_extensible_declared_extension_and_opaque_extra_bytes_are_independent() {
    let kind = Kind::Int(24, 20);
    let original = wave(kind, 3, 37, false);
    let mut legs = 0;
    let mut carriers = 0;
    for extra in [0usize, 1, 2, 23, 4097, 65513] {
        for declares_all in [false, true] {
            let mut fmt = original[20..60].to_vec();
            let cb = if declares_all { 22 + extra } else { 22 };
            fmt[16..18].copy_from_slice(&(cb as u16).to_le_bytes());
            fmt.extend((0..extra).map(|i| (i * 73 + 19) as u8));
            let bytes = rebuild(&fmt, &original[68..68 + 37 * 6]);
            legs += exercise(&bytes, 3, kind, 37);
            carriers += 1;
        }
    }
    println!(
        "D35_EXTENSION carriers={carriers} exact_native_precision_suffix_EOF_legs={legs} cb22through65535_fits_physical=true ignored_bytes_beyond_declared_extension=true"
    );
}

#[test]
fn d35_new_late_source_causes_preserve_failed_call_and_original_owner() {
    for mode in 1..=3 {
        let trace = Arc::default();
        let mut d = Decoder::open(
            sparse(false, 32777, 4097, &trace),
            Cancellation::default(),
            segment(),
        )
        .unwrap();
        let mut values = [-9876.5; 514];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut values)),
            Ok(Read::Chunk(_))
        ));
        trace.mode.store(mode, Ordering::SeqCst);
        let calls = trace.reads.lock().unwrap().len();
        loop {
            let before = (d.position(), d.segment());
            values.fill(-9876.5);
            match d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut values)) {
                Ok(Read::Chunk(_)) => continue,
                Err(error) => {
                    if mode == 2 {
                        assert!(matches!(error, Error::Canceled))
                    } else {
                        assert!(
                            matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(5)),
                            "{error:?}"
                        )
                    }
                    assert_eq!((d.position(), d.segment()), before);
                    assert!(values.iter().all(|v| *v == -9876.5));
                    assert!(trace.reads.lock().unwrap().len() > calls);
                    let after = trace.reads.lock().unwrap().len();
                    assert!(
                        d.read_precision(
                            d.segment(),
                            Precision::ForceF64,
                            Output::F64(&mut values)
                        )
                        .is_err()
                    );
                    assert!(d.seek(d.segment(), 0, 999).is_err());
                    assert_eq!(trace.reads.lock().unwrap().len(), after);
                    break;
                }
                other => panic!("Invented success/end after forced source failure: {other:?}"),
            }
        }
        drop(d);
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
    println!(
        "D35_SOURCE actual_new_late_callbacks=3 valid_prefix=true IO5_cancel_IO5wins=true failed_destination_cursor_generation_unchanged=true terminal_no_callbacks_original_drop_once=true"
    );
}
