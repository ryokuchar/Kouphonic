// SPDX-License-Identifier: GPL-3.0-only
use super::{ACCOUNTING, Accounting, stop, vorbis_fixture, vorbis_fixture_pcm};
use std::{alloc::Layout, collections::BTreeMap, io};
use symphonia::core::io::{
    BitReaderLtr, BitReaderRtl, ReadBitsLtr, ReadBitsRtl,
    vlc::{BitOrder, CodebookBuilder, CodebookConstructionObserver, Entry32x32},
};
use symphonia_codec_vorbis::resource::{QuoteErrorKind, SetupBooks};

const CASES: &str = include_str!("fixtures/decoder-regressions/vorbis/cases.tsv");
const BOOKS: &str = include_str!("fixtures/decoder-regressions/vorbis/books.tsv");
const COUNT_BOUNDARIES: [usize; 5] = [63, 64, 65, 255, 256];

#[derive(Default)]
struct Observer {
    allowed: u64,
    work_allowed: u64,
    requests: u32,
    bytes: u64,
    work: u64,
}
impl CodebookConstructionObserver for Observer {
    fn reserve_table(&mut self, entries: usize, layout: Layout) -> io::Result<()> {
        assert_eq!(layout.size(), entries * 8);
        assert_eq!(layout.align(), 4);
        if layout.size() as u64 > self.allowed {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        self.requests += 1;
        self.bytes += layout.size() as u64;
        Ok(())
    }
    fn visit(&mut self, operations: u64) -> io::Result<()> {
        if operations > self.work_allowed - self.work {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        self.work += operations;
        Ok(())
    }
}
fn encode(codes: &[u32], lengths: &[u8], rtl: bool) -> Vec<u8> {
    let n = lengths.iter().map(|x| *x as usize).sum::<usize>();
    let mut out = vec![0; n.div_ceil(8)];
    let mut at = 0;
    for (&code, &len) in codes.iter().zip(lengths) {
        for shift in (0..len).rev() {
            let bit = (code >> shift) & 1;
            let offset = if rtl { at & 7 } else { 7 - (at & 7) };
            out[at / 8] |= (bit as u8) << offset;
            at += 1;
        }
    }
    out
}
#[test]
fn d59_fallible_vlc_exact_table_single_request_bits_match_legacy_and_original_values() {
    let mut cases = 0;
    for rtl in [false, true] {
        for dense in [false, true] {
            let (codes, lens) = if dense {
                ((0..65536).collect::<Vec<_>>(), vec![16; 65536])
            } else {
                (vec![0, 4, 5, 6, 7, 2, 6, 7], vec![2, 4, 4, 4, 4, 2, 3, 3])
            };
            let values = (0..codes.len() as u32)
                .map(|x| x ^ 0x5a5a)
                .collect::<Vec<_>>();
            let data = encode(&codes, &lens, rtl);
            let width = if dense { 8 } else { 4 };
            let requested = if dense { 65792 * 8 } else { 16 * 8 };
            let mut builder = CodebookBuilder::new(if rtl {
                BitOrder::Reverse
            } else {
                BitOrder::Verbatim
            });
            builder.bits_per_read(width);
            let old = builder.make::<Entry32x32>(&codes, &lens, &values).unwrap();
            let mut control = Observer {
                allowed: requested as u64,
                work_allowed: 1000000,
                ..Default::default()
            };
            ACCOUNTING.with(|s| s.set(Accounting::new(requested)));
            let new = builder
                .make_fallible::<Entry32x32>(&codes, &lens, &values, &mut control)
                .unwrap();
            assert_eq!((control.requests, control.bytes), (1, requested as u64));
            if rtl {
                let mut a = BitReaderRtl::new(&data);
                let mut b = BitReaderRtl::new(&data);
                for (&value, &len) in values.iter().zip(&lens) {
                    assert_eq!(a.read_codebook(&old).unwrap(), (value, u32::from(len)));
                    assert_eq!(b.read_codebook(&new).unwrap(), (value, u32::from(len)));
                }
            } else {
                let mut a = BitReaderLtr::new(&data);
                let mut b = BitReaderLtr::new(&data);
                for (&value, &len) in values.iter().zip(&lens) {
                    assert_eq!(a.read_codebook(&old).unwrap(), (value, u32::from(len)));
                    assert_eq!(b.read_codebook(&new).unwrap(), (value, u32::from(len)));
                }
            }
            drop(new);
            let actual = stop();
            assert_eq!(
                (actual.calls, actual.frees, actual.peak, actual.live),
                (1, 1, 1, 0)
            );
            cases += 1;
        }
    }
    println!(
        "D59_VLC cases={cases} original_values_and_legacy_both_bit_orders=true all65536dense_symbols=true actual_single_table_request_and_original_drop=true dense_requested526336_vs_legacy1048576_not_process_memory=true"
    );
}
#[test]
fn d59_vlc_refusal_precedes_request_and_partial_constructor_drop_is_measured() {
    let codes = vec![0, 1];
    let lens = vec![1, 1];
    let values = vec![31, 47];
    let builder = CodebookBuilder::new(BitOrder::Reverse);
    for (bytes, work, expected_calls) in [(127, 1000, 0), (128, 35, 1)] {
        let mut control = Observer {
            allowed: bytes,
            work_allowed: work,
            ..Default::default()
        };
        ACCOUNTING.with(|s| s.set(Accounting::new(128)));
        let err = builder
            .make_fallible::<Entry32x32>(&codes, &lens, &values, &mut control)
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::OutOfMemory);
        let actual = stop();
        assert_eq!(
            (actual.calls, actual.frees, actual.live),
            (expected_calls, expected_calls, 0)
        );
    }
    let mut controls = 0;
    for (codes, lens) in [
        (vec![0, 1, 1], vec![1, 1, 1]),
        (vec![0], vec![2]),
        (vec![0, 0], vec![1, 1]),
        (vec![0, 1], vec![0, 1]),
        (vec![0, 1], vec![33, 1]),
        (vec![0, 2], vec![1, 1]),
    ] {
        let values = vec![0; codes.len()];
        let mut observer = Observer {
            allowed: 1024,
            work_allowed: 1000,
            ..Default::default()
        };
        assert_eq!(
            builder
                .make_fallible::<Entry32x32>(&codes, &lens, &values, &mut observer)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::InvalidData
        );
        controls += 1;
    }
    println!(
        "D59_VLC_NEGATIVE malformed_trees_and_word_width_controls={controls} strict127byte_budget_before128byte_request=true later_work_refusal_frees_actual_original_table=true"
    );
}

#[test]
fn d59_borrowed_book_quote_matches_independent_49_carrier_book_counts_and_cumulative_peak() {
    let mut maps = BTreeMap::<String, Vec<Vec<u64>>>::new();
    for row in BOOKS.lines() {
        let mut cols = row.split('\t');
        let name = cols.next().unwrap();
        let values = cols.map(|x| x.parse::<u64>().unwrap()).collect::<Vec<_>>();
        maps.entry(name.to_owned()).or_default().push(values);
    }
    let mut ordinary = 0;
    let mut degenerate = 0;
    let mut malformed = 0;
    let mut later_truncated = 0;
    let mut books = 0;
    let mut limits = 0;
    for row in CASES.lines() {
        let cols = row.split('\t').collect::<Vec<_>>();
        let extra = vorbis_fixture(cols[2]);
        let setup = &extra[30..];
        if let Some(expected) = maps.get(cols[0]) {
            let mut cursor = SetupBooks::new(setup).unwrap();
            let mut prior = cursor.count() as u64 * 64;
            let mut peak = prior;
            let mut vq = 0;
            let mut index = 0;
            while let Some(q) = cursor.next_book(|| false).unwrap() {
                let e = &expected[index];
                assert_eq!(
                    [
                        q.dimensions as u64,
                        q.entries as u64,
                        q.used_codewords as u64,
                        q.codeword_slots as u64,
                        q.lookup_type as u64,
                        q.multiplicands,
                        q.vq_cells,
                        q.bits_per_block as u64,
                        q.vlc_blocks,
                        q.vlc_logical_entries,
                        q.legacy_vlc_capacity_entries
                    ],
                    e[1..],
                    "{} book{}",
                    cols[0],
                    index
                );
                let temp = (q.codeword_slots as u64) * 9;
                let vq_phase = q.vq_cells * 4 + q.multiplicands * 2 + (q.codeword_slots as u64) * 5;
                let vlc_phase = q.vq_cells * 4 + q.vlc_logical_entries * 8 + temp;
                assert_eq!(q.construction_peak_backing_bytes, vq_phase.max(vlc_phase));
                peak = peak.max(prior + q.construction_peak_backing_bytes);
                prior += q.retained_backing_bytes;
                vq += q.vq_bytes;
                index += 1;
                books += 1;
            }
            assert_eq!(index, expected.len());
            ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
            let result = SetupBooks::quote(setup, || false);
            let measured = stop();
            assert_eq!((measured.calls, measured.live), (0, 0));
            match result {
                Ok(q) => {
                    assert_eq!(
                        (q.retained_backing_bytes(), q.peak_backing_bytes()),
                        (prior, peak)
                    );
                    assert!(!q.complete_codec_constructor());
                    q.require_backing_budget(peak).unwrap();
                    let err = q.require_backing_budget(peak - 1).unwrap_err();
                    assert_eq!(
                        (err.kind, err.required, err.allowed),
                        (QuoteErrorKind::RequestedByteLimit, peak, Some(peak - 1))
                    );
                }
                Err(e) => {
                    assert_eq!(
                        (e.kind, e.required, e.allowed),
                        (QuoteErrorKind::VqByteLimit, vq, Some(1048576))
                    );
                    limits += 1;
                }
            }
            ordinary += 1;
        } else if cols[0] == "malformed-zero-dim" || cols[0] == "malformed-zero-entries" {
            let q = SetupBooks::quote(setup, || false).unwrap();
            assert!(!q.complete_codec_constructor());
            degenerate += 1;
        } else if cols[0] == "malformed-short-setup" {
            let quote = SetupBooks::quote(setup, || false).unwrap();
            assert!(!quote.complete_codec_constructor());
            assert!(quote.end_of_books_bit() < setup.len() as u64 * 8);
            let mut params = symphonia::core::codecs::audio::AudioCodecParameters::new();
            params.for_codec(symphonia::core::codecs::audio::well_known::CODEC_ID_VORBIS);
            params.extra_data = Some(extra.clone().into_boxed_slice());
            assert!(
                symphonia_codec_vorbis::VorbisDecoder::try_new(&params, &Default::default())
                    .is_err()
            );
            later_truncated += 1;
        } else {
            let error = SetupBooks::quote(setup, || false).unwrap_err();
            assert!(
                matches!(
                    error.kind,
                    QuoteErrorKind::InvalidHeader
                        | QuoteErrorKind::InvalidExtent
                        | QuoteErrorKind::InvalidOrderedRun
                        | QuoteErrorKind::InvalidTree
                        | QuoteErrorKind::InvalidLookup
                ),
                "{} {:?}",
                cols[0],
                error
            );
            malformed += 1;
        }
    }
    assert_eq!(
        (ordinary, degenerate, malformed, later_truncated),
        (49, 2, 4, 1)
    );
    println!(
        "D59_QUOTE independent_ordinary_carriers={ordinary} books={books} compatible_unreferenced_lookup0_edges={degenerate} malformed_book_prefixes={malformed} truncated_after_valid_books_still_rejected_by_full_codec={later_truncated} valid_VQ_resource_limits={limits} sum_prior_retained_plus_current_peak=true exact_budget_boundaries=true no_format_admission_or_complete_constructor_claim=true"
    );
}

#[test]
fn d59_actual_book_construction_quotes_requests_drop_budget_and_mid_constructor_cancel() {
    use symphonia_codec_vorbis::resource::{BookBudget, construct_books};
    let mut positive = 0;
    let mut resource = 0;
    let mut negatives = 0;
    for row in CASES.lines() {
        let cols = row.split('\t').collect::<Vec<_>>();
        if cols[1] == "malformed"
            && cols[0] != "malformed-zero-dim"
            && cols[0] != "malformed-zero-entries"
        {
            continue;
        }
        let extra = vorbis_fixture(cols[2]);
        let setup = &extra[30..];
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let result = construct_books(setup, BookBudget::DynamicExistingFences, || false);
        match result {
            Ok(books) => {
                let q = books.quote();
                let r = books.receipt();
                let held = ACCOUNTING.with(|s| s.get());
                assert_eq!(
                    held.bytes_live as u64,
                    q.retained_backing_bytes(),
                    "{}",
                    cols[0]
                );
                assert_eq!(
                    held.bytes_peak as u64,
                    q.peak_backing_bytes(),
                    "{}",
                    cols[0]
                );
                assert_eq!(
                    (
                        r.retained_backing_bytes,
                        r.peak_requested_backing_bytes,
                        r.allocation_requests
                    ),
                    (
                        held.bytes_live as u64,
                        held.bytes_peak as u64,
                        held.calls as u64
                    )
                );
                assert!(r.constructor_work_visits <= r.allowed_constructor_work_visits);
                drop(books);
                let actual = stop();
                assert_eq!(
                    (actual.calls, actual.frees, actual.live, actual.bytes_live),
                    (actual.calls, actual.calls, 0, 0)
                );
                positive += 1;
                ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
                let failure = construct_books(
                    setup,
                    BookBudget::RequestedBytes(q.peak_backing_bytes() - 1),
                    || false,
                )
                .err()
                .unwrap();
                let actual = stop();
                assert_eq!(actual.calls, 0);
                assert_eq!(
                    (failure.kind, failure.required, failure.allowed),
                    (
                        QuoteErrorKind::RequestedByteLimit,
                        q.peak_backing_bytes(),
                        Some(q.peak_backing_bytes() - 1)
                    )
                );
                negatives += 1;
            }
            Err(e) => {
                let actual = stop();
                assert_eq!(actual.calls, 0);
                assert_eq!(e.kind, QuoteErrorKind::VqByteLimit);
                resource += 1;
            }
        }
    }
    assert_eq!((positive, resource, negatives), (49, 2, 49));
    let extra = vorbis_fixture("setup/baseline.extra");
    let setup = &extra[30..];
    let quote = SetupBooks::quote(setup, || false).unwrap();
    ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
    let old = construct_books(setup, BookBudget::DynamicExistingFences, || false).unwrap();
    let candidate = construct_books(setup, BookBudget::DynamicExistingFences, || false).unwrap();
    let overlap = ACCOUNTING.with(|s| s.get());
    assert_eq!(
        overlap.bytes_peak as u64,
        quote.retained_backing_bytes() + quote.peak_backing_bytes()
    );
    drop(candidate);
    assert_eq!(
        ACCOUNTING.with(|s| s.get().bytes_live) as u64,
        quote.retained_backing_bytes()
    );
    drop(old);
    let actual = stop();
    assert_eq!(
        (actual.live, actual.bytes_live, actual.calls),
        (0, 0, actual.frees)
    );
    ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
    let failure = construct_books(setup, BookBudget::DynamicExistingFences, || {
        ACCOUNTING.with(|s| s.get().calls) > 50
    })
    .err()
    .unwrap();
    let actual = stop();
    assert_eq!(failure.kind, QuoteErrorKind::Canceled);
    assert!(actual.calls > 50);
    assert_eq!(
        (actual.live, actual.bytes_live, actual.calls),
        (0, 0, actual.frees)
    );
    println!(
        "D59_ACTUAL_CONSTRUCTOR original_sets={positive} valid_VQ_limits={resource} stricter_budget_before_allocation={negatives} actual_retained_and_peak_requests_exact=true original_old_plus_new_peak_and_actual_drop=true cancel_after50actual_allocations_no_leak=true full_codec_or_product_admission=false"
    );
}

#[test]
fn d59_same_vorbis_decoder_checked_books_preserve_independent_pcm_count_suffix_finalize() {
    use symphonia::core::{
        audio::{Audio, GenericAudioBufferRef},
        codecs::audio::AudioDecoder,
        formats::{FormatOptions, probe::Hint},
        io::{MediaSource, MediaSourceStream},
    };
    use symphonia_codec_vorbis::{
        VorbisDecoder,
        resource::{BookBudget, ConstructionError},
    };
    struct Input(std::io::Cursor<Vec<u8>>);
    impl std::io::Read for Input {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            std::io::Read::read(&mut self.0, out)
        }
    }
    impl std::io::Seek for Input {
        fn seek(&mut self, _: std::io::SeekFrom) -> io::Result<u64> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }
    impl MediaSource for Input {
        fn is_seekable(&self) -> bool {
            false
        }
        fn byte_len(&self) -> Option<u64> {
            Some(self.0.get_ref().len() as u64)
        }
    }
    let media = vorbis_fixture("baseline.ogg");
    let oracle = vorbis_fixture_pcm();
    let source = MediaSourceStream::new(
        Box::new(Input(std::io::Cursor::new(media))),
        Default::default(),
    );
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            source,
            FormatOptions::default(),
            Default::default(),
        )
        .unwrap();
    let params = format.tracks()[0]
        .codec_params
        .as_ref()
        .unwrap()
        .audio()
        .unwrap()
        .clone();
    let mut packets = Vec::new();
    while let Some(p) = format.next_packet().unwrap() {
        packets.push(p);
    }
    let retained = CASES.lines().map(|row| {
        let cols = row.split('\t').collect::<Vec<_>>();
        (cols[0].to_owned(), cols[1], vorbis_fixture(cols[2]))
    });
    let boundaries = COUNT_BOUNDARIES.into_iter().map(|count| {
        let name = format!("count-{count}");
        let extra = vorbis_fixture(&format!("{name}.extra"));
        assert_eq!(SetupBooks::new(&extra[30..]).unwrap().count() as usize, count);
        (name, "book-count-boundary", extra)
    });
    let mut carriers = 0;
    let mut legs = 0;
    let mut resource_limits = 0;
    let mut malformed = 0;
    let mut max_delta = 0f64;
    for (name, kind, extra) in retained.chain(boundaries) {
        let mut params = params.clone();
        params.extra_data = Some(extra.into_boxed_slice());
        let options = Default::default();
        match VorbisDecoder::try_new_with_codebook_budget(
            &params,
            &options,
            BookBudget::DynamicExistingFences,
            || false,
        ) {
            Ok((d, _)) => drop(d),
            Err(ConstructionError::Quote(e)) if e.kind == QuoteErrorKind::VqByteLimit => {
                resource_limits += 1;
                continue;
            }
            Err(e) => {
                assert_eq!(kind, "malformed", "{name} {e:?}");
                malformed += 1;
                continue;
            }
        }
        for target in [0usize, 0, 1, 16384, 32767, 32768] {
            let (mut decoder, receipt) = VorbisDecoder::try_new_with_codebook_budget(
                &params,
                &options,
                BookBudget::DynamicExistingFences,
                || false,
            )
            .unwrap();
            assert!(receipt.constructor_work_visits <= receipt.allowed_constructor_work_visits);
            let mut at = 0;
            let mut compared = 0;
            for packet in &packets {
                let buffer = decoder.decode(packet).unwrap();
                let GenericAudioBufferRef::F32(samples) = buffer else {
                    panic!()
                };
                assert_eq!(samples.frames() as u64, packet.dur.get());
                for (i, value) in samples.iter_interleaved().enumerate() {
                    let absolute = at * 2 + i;
                    assert!(absolute < oracle.len());
                    if absolute >= target * 2 {
                        let delta = (f64::from(value) - oracle[absolute]).abs();
                        max_delta = max_delta.max(delta);
                        assert!(
                            delta <= 4e-5,
                            "{} sample{} delta{}",
                            name,
                            absolute,
                            delta
                        );
                        compared += 1;
                    }
                }
                at += samples.frames();
            }
            assert_eq!((at, compared), (32768, oracle.len() - target * 2));
            assert_ne!(decoder.finalize().verify_ok, Some(false));
            legs += 1;
        }
        carriers += 1;
    }
    assert_eq!(
        (carriers, legs, resource_limits, malformed),
        (54, 324, 2, 5)
    );
    println!(
        "D59_SAME_CODEC actual_checked_constructor_carriers={carriers} independent_F32_suffix_count_packetEOF_finalize_legs={legs} valid_VQ_limits={resource_limits} malformed={malformed} max_independent_delta={max_delta} unchanged_tolerance4e-5=true source_lease_public_seek_and_full_constructor_reservation_still_separate=true"
    );
}

#[test]
fn d59_count_boundary_actual_core_native_f64_public_seek_eof_original_owner() {
    use crate::{
        AdmittedSource, Cancellation, Decoder, Output, Precision, Read, Segment, SourceIdentity,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Source {
        bytes: Vec<u8>,
        drops: Arc<AtomicUsize>,
    }
    impl Drop for Source {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl AdmittedSource for Source {
        fn identity(&self) -> SourceIdentity {
            SourceIdentity {
                object_key: b"original-count-source".to_vec(),
                size: self.bytes.len() as u64,
                modification_ns: 1,
            }
        }
        fn byte_len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_exact_at(
            &mut self,
            at: u64,
            out: &mut [u8],
            cancel: &Cancellation,
        ) -> io::Result<()> {
            cancel.check()?;
            let start = usize::try_from(at).map_err(|_| io::ErrorKind::InvalidInput)?;
            let end = start
                .checked_add(out.len())
                .ok_or(io::ErrorKind::InvalidInput)?;
            out.copy_from_slice(
                self.bytes
                    .get(start..end)
                    .ok_or(io::ErrorKind::UnexpectedEof)?,
            );
            Ok(())
        }
    }
    let oracle = vorbis_fixture_pcm();
    let mut cases = 0;
    let mut legs = 0;
    for count in COUNT_BOUNDARIES {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut d = Decoder::open(
            Box::new(Source {
                bytes: vorbis_fixture(&format!("count-{count}.ogg")),
                drops: drops.clone(),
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
        assert_eq!((d.spec().channels, d.spec().sample_rate), (2, 48000));
        for (index, target) in [0usize, 0, 1, 16384, 32767, 32768].into_iter().enumerate() {
            if index != 0 {
                let old = d.segment();
                d.seek(old, target as u64, old.decode_generation + 1)
                    .unwrap();
            }
            let mut at = target;
            let mut output = [0.; 514];
            loop {
                match d
                    .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
                    .unwrap()
                {
                    Read::Chunk(c) => {
                        assert_eq!(c.start_frame, at as u64);
                        for (i, value) in output[..c.frames * 2].iter().enumerate() {
                            assert!((value - oracle[at * 2 + i]).abs() <= 4e-5);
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
        cases += 1;
    }
    assert_eq!((cases, legs), (5, 30));
    println!(
        "D59_COUNT_CORE cases={cases} actual_F64_full_and_public_seek_suffix_EOF_legs={legs} exact_original_source_retirements=5 legal256_count_not_u8_zero=true no_optional_runtime_or_device=true"
    );
}
