// SPDX-License-Identifier: GPL-3.0-only
// Actual Callback + original overlapped FileSource; no native/profile admission.
use super::*;
use std::io::Write;
struct Fixture(std::path::PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn fixture(
    tag: Option<(u8, u32)>,
    different: bool,
) -> (Fixture, Box<Callback>, adts_envelope::Observation) {
    let original = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
    let mut audio = original.to_vec();
    audio.resize(11, 0);
    // Toggle the ADTS private bit, preserving parsed rate/channels/frame size.
    if different {
        audio[2] ^= 2;
    }
    let mut data = Vec::new();
    let envelope = tag.map(|(version, body)| {
        let mut header = [b'I', b'D', b'3', version, 0, 0, 0, 0, 0, 0];
        for i in 0..4 {
            header[9 - i] = ((body >> (i * 7)) & 127) as u8;
        }
        data.extend(header);
        data.resize(10 + body as usize, 0);
        match decode::source_envelope::parse_header(&header, data.len() as u64 + audio.len() as u64)
            .unwrap()
        {
            decode::source_envelope::Acquisition::Verified(envelope) => envelope,
            decode::source_envelope::Acquisition::FooterRequired(_) => {
                panic!("This header-only conflict fixture declared no footer")
            }
        }
    });
    data.extend(audio);
    let expected = match envelope {
        Some(tag) => adts_envelope::Observation::id3(tag, &original),
        None => adts_envelope::Observation::raw(&original, data.len() as u64),
    }
    .unwrap();
    callback_for(data, expected)
}
fn callback_for(
    data: Vec<u8>,
    expected: adts_envelope::Observation,
) -> (Fixture, Box<Callback>, adts_envelope::Observation) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::current_exe().unwrap();
    let path = root.parent().unwrap().join(format!(
        "d12-callback-{}-{}.aac",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    output.write_all(&data).unwrap();
    output.sync_all().unwrap();
    drop(output);
    let observation = import_source::identify(&path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let callback = Box::new(Callback {
        source: io::FileSource::new(file, observation, None).unwrap(),
        cancel: decode::Cancellation::default(),
        origin: Default::default(),
        adts_capture: Some(adts_envelope::Capture::new(expected)),
        pce_capture: None,
        fault: None,
        resources: None, // Callback-only guard fixture; no lazy native owner.
    });
    (Fixture(path), callback, expected)
}
fn call(callback: &mut Callback, at: u64, n: usize) -> (u32, u32, Vec<u8>) {
    let mut data = vec![0xa5; n];
    let mut actual = 77;
    let mut cause = 99;
    let status = unsafe {
        read_at(
            (callback as *mut Callback).cast(),
            at,
            data.as_mut_ptr(),
            n as u32,
            &mut actual,
            &mut cause,
        )
    };
    assert_eq!(cause, 0);
    (status, actual, data)
}
#[test]
fn d12_callback_new_conflict_from_real_read_precedes_success_and_stays_sticky() {
    for tag in [None, Some((2, 0)), Some((3, 513)), Some((4, 1))] {
        let (_fixture, mut callback, expected) = fixture(tag, true);
        assert!(callback.fault.is_none());
        let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
        if tag.is_some() {
            assert_eq!(call(&mut callback, 0, 7).0, abi::OK);
            assert_eq!(call(&mut callback, 7, 3).0, abi::OK);
        }
        let at = expected.view().audio_start();
        let (status, actual, _) = call(&mut callback, at, 7);
        assert_eq!((status, actual), (abi::INVALID, 0));
        let fault = callback.fault.clone().unwrap();
        assert_eq!(
            (fault.fault, fault.diagnostic.cause),
            (
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged
            )
        );
        let reads = D09_ORIGINAL_READS.with(std::cell::Cell::get);
        assert_eq!(reads - before, if tag.is_some() { 3 } else { 1 });
        let (status, actual, data) = call(&mut callback, at, 7);
        assert_eq!((status, actual), (abi::INVALID, 0));
        assert_eq!(data, vec![0xa5; 7]);
        assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), reads);
        assert_eq!(callback.fault.unwrap().diagnostic, fault.diagnostic);
    }
    println!(
        "D12_ACTUAL_CALLBACK new_real_read_conflicts=4 prior_fault_none=true callback_success_exposes_no_conflicting_bytes=true no_after_failure_original_reads=true"
    );
}
#[test]
fn d12_callback_complete_raw_id3_and_incomplete_success_rejection_are_distinct() {
    for tag in [None, Some((3, 513))] {
        let (_fixture, mut callback, expected) = fixture(tag, false);
        if tag.is_some() {
            assert_eq!(call(&mut callback, 0, 7).0, abi::OK);
            assert_eq!(call(&mut callback, 7, 3).0, abi::OK);
        }
        assert_eq!(
            call(&mut callback, expected.view().audio_start(), 7).0,
            abi::OK
        );
        assert_eq!(
            callback.adts_capture.as_mut().unwrap().finish().unwrap(),
            expected
        );
        assert!(callback.check().is_ok());
    }
    let (_fixture, mut callback, _) = fixture(None, false);
    assert_eq!(call(&mut callback, 0, 6).0, abi::OK);
    let error = callback
        .adts_capture
        .as_mut()
        .unwrap()
        .finish()
        .unwrap_err();
    assert!(matches!(
        error,
        decode::source_envelope::Error::IncompleteObservation { .. }
    ));
    callback.reject(adts_envelope::error(error));
    let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
    assert_eq!(call(&mut callback, 6, 1), (abi::INVALID, 0, vec![0xa5]));
    assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before);
}

fn footer_fixture(
    body: u32,
    revision: u8,
    changed_footer_byte: Option<usize>,
) -> (Fixture, Box<Callback>, adts_envelope::Observation) {
    let mut header = [b'I', b'D', b'3', 4, revision, 0x10, 0, 0, 0, 0];
    for i in 0..4 {
        header[9 - i] = ((body >> (i * 7)) & 127) as u8;
    }
    let decode::source_envelope::Acquisition::FooterRequired(pending) =
        decode::source_envelope::parse_header(&header, u64::from(body) + 31).unwrap()
    else {
        panic!("Expected an original pending footer")
    };
    let mut footer = header;
    footer[..3].copy_from_slice(b"3DI");
    let envelope = decode::source_envelope::verify_footer(pending, &footer).unwrap();
    let audio = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
    let expected = adts_envelope::Observation::id3(envelope, &audio).unwrap();
    // Expected is the earlier authenticated observation. The real source read
    // supplies the conflicting byte; no physical file is mutated while leased.
    if let Some(at) = changed_footer_byte {
        footer[at] ^= 1;
    }
    let mut bytes = header.to_vec();
    bytes.resize(10 + body as usize, 0);
    bytes.extend(footer);
    bytes.extend(audio);
    bytes.resize(bytes.len() + 4, 0);
    callback_for(bytes, expected)
}
#[test]
fn d39_callback_footer_complete_out_of_order_and_opaque_body_stays_bounded() {
    let mut cases = 0;
    for body in [0, 513, 65550] {
        for revision in [0, 73, 254] {
            let (fixture, mut callback, expected) = footer_fixture(body, revision, None);
            let audio = expected.view().audio_start();
            let footer = audio - 10;
            let mut offsets = (0..10)
                .chain(footer..footer + 10)
                .chain(audio..audio + 7)
                .collect::<Vec<_>>();
            offsets.reverse();
            let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
            for at in offsets {
                assert_eq!(call(&mut callback, at, 1).0, abi::OK);
            }
            assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get) - before, 27);
            assert_eq!(
                callback.adts_capture.as_mut().unwrap().finish().unwrap(),
                expected
            );
            if body > 0 {
                assert_eq!(call(&mut callback, 10 + u64::from(body) / 2, 1).0, abi::OK);
            }
            assert_eq!(call(&mut callback, footer, 10).0, abi::OK);
            assert_eq!(
                callback.adts_capture.as_mut().unwrap().finish().unwrap(),
                expected
            );
            assert!(callback.check().is_ok());
            drop(callback);
            drop(fixture);
            cases += 1;
        }
    }
    println!(
        "D39_ACTUAL_CALLBACK complete_out_of_order={cases} original_required_bytes27=true opaque_body_not_captured=true original_FileSource_retired=true"
    );
}
#[test]
fn d39_callback_footer_each_real_conflict_precedes_success_and_remains_sticky() {
    let mut cases = 0;
    for body in [0, 513, 65550] {
        for changed in 0..10 {
            let (fixture, mut callback, expected) = footer_fixture(body, 73, Some(changed));
            assert!(callback.fault.is_none());
            let at = expected.view().audio_start() - 10 + changed as u64;
            let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
            assert_eq!(call(&mut callback, at, 1).0, abi::INVALID);
            assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
            let original = callback.fault.clone().unwrap();
            assert_eq!(
                (original.fault, original.diagnostic.cause),
                (
                    transport::SourceFault::SourceChanged,
                    Cause::ConfigurationChanged
                )
            );
            assert_eq!(call(&mut callback, at, 1), (abi::INVALID, 0, vec![0xa5]));
            assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
            assert_eq!(
                callback.fault.as_ref().unwrap().diagnostic,
                original.diagnostic
            );
            drop(callback);
            drop(fixture);
            cases += 1;
        }
    }
    println!(
        "D39_ACTUAL_CALLBACK new_real_footer_conflicts={cases} no_conflicting_callback_success=true sticky_no_later_original_reads=true original_FileSource_retired=true"
    );
}
#[test]
fn d39_callback_footer_missing_any_footer_byte_never_completes_old_17byte_capture() {
    let mut cases = 0;
    for body in [0, 513, 65550] {
        for missing in 0..10 {
            let (fixture, mut callback, expected) = footer_fixture(body, 254, None);
            let audio = expected.view().audio_start();
            let footer = audio - 10;
            assert_eq!(call(&mut callback, 0, 10).0, abi::OK);
            assert_eq!(call(&mut callback, audio, 7).0, abi::OK);
            for byte in 0..10 {
                if byte != missing {
                    assert_eq!(call(&mut callback, footer + byte, 1).0, abi::OK);
                }
            }
            let fault = callback
                .adts_capture
                .as_mut()
                .unwrap()
                .finish()
                .unwrap_err();
            assert!(matches!(
                fault,
                decode::source_envelope::Error::IncompleteObservation {
                    required: 0x7ffffff,
                    ..
                }
            ));
            callback.reject(adts_envelope::error(fault));
            let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
            assert_eq!(
                call(&mut callback, footer + missing, 1),
                (abi::INVALID, 0, vec![0xa5])
            );
            assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before);
            drop(callback);
            drop(fixture);
            cases += 1;
        }
    }
    println!(
        "D39_ACTUAL_CALLBACK incomplete26_of27={cases} header10_plus_audio7_not_sufficient=true no_after_failure_original_reads=true original_FileSource_retired=true"
    );
}
