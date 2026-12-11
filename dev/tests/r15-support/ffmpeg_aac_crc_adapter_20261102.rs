// SPDX-License-Identifier: GPL-3.0-only
// Actual R179 parser behind the serial adapter ABI. Test-only transport gate;
// this does not change release capability, host pins or ordinary provider.
use super::*;
use std::{mem::size_of, path::PathBuf};

struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    maximum_read: usize,
    chunk: usize,
    handle: u64,
    fail_at: Option<u64>,
    mode: u8,
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.calls += 1;
    m.maximum_read = m.maximum_read.max(cap as usize);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if m.fail_at.is_some_and(|offset| at >= offset) {
        if m.mode >= 2 {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 0xD660_1234;
        }
        return if m.mode == 2 { CANCELED } else { IO };
    }
    if at == m.bytes.len() as u64 {
        return EOF;
    }
    if at > m.bytes.len() as u64 {
        return IO;
    }
    let mut n = (cap as usize).min(m.chunk).min(m.bytes.len() - at as usize);
    if let Some(stop) = m.fail_at {
        n = n.min((stop - at) as usize);
    }
    if n == 0 {
        return IO;
    }
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            maximum_read: 0,
            chunk: 17,
            handle: 0,
            fail_at: None,
            mode: 0,
        }
    }
    fn open(&mut self) -> Owner {
        let s = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read_at),
            length: self.bytes.len() as u64,
        };
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&s, AUTO, &mut id) }, OK);
        self.handle = id;
        Owner(id)
    }
}
struct Owner(u64);
impl Drop for Owner {
    fn drop(&mut self) {
        assert_eq!(unsafe { crate::close(self.0) }, OK);
    }
}
fn workspace() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn matrix() -> Vec<Vec<String>> {
    let f = PathBuf::from(std::env::var_os("KOUPHONIC_D_CRC_CASES").unwrap());
    std::fs::read_to_string(f)
        .unwrap()
        .lines()
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}
fn bytes(path: &str) -> Vec<u8> {
    std::fs::read(workspace().join(path)).unwrap()
}
fn facts(id: u64) -> (StreamInfo, Spec) {
    let mut i = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut s = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { crate::stream_info(id, &mut i, &mut s) }, OK);
    (i, s)
}
fn cursor(id: u64) -> (u64, u64) {
    let s = crate::get(id).unwrap();
    let state = s.state.lock().unwrap();
    let d = state.decoder.as_ref().unwrap();
    (d.position, d.info.segment_revision)
}
fn origins() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let root = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!((1..path.len()).contains(&(n as usize)));
            let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..n as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(root.join(name)).unwrap()
            );
            println!("D66_ACTUAL_NODE {name} {}", actual.display());
        }
    }
}
fn spec_tuple(s: &Spec) -> (u32, u32, u32, u32, u32, u32, u64) {
    (
        s.size,
        s.sample_rate,
        s.channels,
        s.representation,
        s.valid_bits,
        s.reserved,
        s.speaker_mask,
    )
}
fn output(storage: &mut [u64], representation: u32, capacity: usize) -> Pcm {
    Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: representation,
        data: storage.as_mut_ptr().cast(),
        capacity_bytes: capacity as u64,
        frames: 77,
        representation: 99,
        start_frame: 88,
    }
}
fn read_suffix(
    id: u64,
    representation: u32,
    channels: usize,
    start: u64,
    frames: u64,
    native: &[u8],
    reference: &[u8],
) -> f64 {
    let width = if representation == F64 { 8 } else { 4 };
    let stride = channels * width;
    let capacity = 257 * stride;
    let mut storage = vec![0x5A5A_5A5A_5A5A_5A5Au64; capacity.div_ceil(8) + 8];
    let mut pos = start;
    let mut maximum = 0f64;
    loop {
        storage.fill(0x5A5A_5A5A_5A5A_5A5A);
        let mut p = output(&mut storage, representation, capacity);
        let mut s = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { crate::read(id, &mut p, &mut s) };
        assert_eq!(p.start_frame, pos);
        assert_eq!(s.representation, F32);
        assert_eq!(s.valid_bits, 32);
        if status == EOF {
            assert_eq!(p.frames, 0);
            assert_eq!(pos, frames);
            break;
        }
        assert_eq!(status, OK);
        assert!((1..=257).contains(&p.frames));
        assert_eq!(p.representation, representation);
        let used = p.frames as usize * stride;
        let b =
            unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), storage.len() * 8) };
        assert!(b[used..].iter().all(|x| *x == 0x5a));
        for k in 0..p.frames as usize * channels {
            let at = pos as usize * channels + k;
            let expected = f32::from_le_bytes(native[at * 4..at * 4 + 4].try_into().unwrap());
            let actual = if representation == F64 {
                let a = f64::from_le_bytes(b[k * 8..k * 8 + 8].try_into().unwrap());
                assert_eq!(a.to_bits(), f64::from(expected).to_bits());
                a
            } else {
                let a = f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap());
                assert_eq!(a.to_bits(), expected.to_bits());
                f64::from(a)
            };
            let independent = f64::from(i16::from_le_bytes(
                reference[at * 2..at * 2 + 2].try_into().unwrap(),
            )) / 32768.;
            maximum = maximum.max((actual - independent).abs());
        }
        pos += u64::from(p.frames);
        assert!(pos <= frames);
    }
    assert!(maximum <= 4e-5, "Independent unchanged budget: {maximum}");
    maximum
}

#[test]
fn d66_default_profile_stays_closed_and_candidate_scope_unwinds() {
    let rows = matrix();
    let data = bytes(&rows[0][1]);
    let check = || {
        let mut f = crate::adts::Framing::new(data.len() as u64);
        f.update(0, &data[..7])
    };
    assert_eq!(check().unwrap_err().kind, crate::adts::Kind::Unsupported);
    crate::adts::with_crc_candidate_for_test(|| assert!(check().is_ok()));
    assert_eq!(check().unwrap_err().kind, crate::adts::Kind::Unsupported);
    // The mechanism is not an exported runtime feature or product credential.
    println!("D66_GATE release_false=true candidate_test_scope_only=true");
}
#[test]
fn d66_actual_adapter_native_f32_f64_independent_full_count_trim_seek_eof() {
    origins();
    let rows = matrix();
    let mut legs = 0;
    let mut maximum = 0f64;
    crate::adts::with_crc_candidate_for_test(|| {
        for row in &rows {
            assert_eq!(row.len(), 6);
            let channels = row[4].parse::<usize>().unwrap();
            let frames = row[5].parse::<u64>().unwrap();
            let native = bytes(&row[2]);
            let reference = bytes(&row[3]);
            assert_eq!(native.len(), frames as usize * channels * 4);
            assert_eq!(reference.len(), frames as usize * channels * 2);
            for representation in [F32, F64] {
                let mut memory = Memory::new(bytes(&row[1]));
                let owner = memory.open();
                let id = owner.0;
                let (i, s) = facts(id);
                assert_eq!((i.container, i.codec), (ADTS, CODEC_AAC_LC));
                assert_eq!(i.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
                assert_eq!(i.total_frames, 0);
                assert_eq!(
                    (s.sample_rate, s.channels, s.speaker_mask),
                    (48000, channels as u32, if channels == 1 { 4 } else { 3 })
                );
                maximum = maximum.max(read_suffix(
                    id,
                    representation,
                    channels,
                    0,
                    frames,
                    &native,
                    &reference,
                ));
                legs += 1;
                let mut revision = 1;
                for target in [0, 1, 1023, 1024, frames - 1, frames] {
                    assert_eq!(
                        unsafe { crate::seek(id, target) },
                        OK,
                        "{} target{target}",
                        row[0]
                    );
                    revision += 1;
                    assert_eq!(cursor(id), (target, revision));
                    maximum = maximum.max(read_suffix(
                        id,
                        representation,
                        channels,
                        target,
                        frames,
                        &native,
                        &reference,
                    ));
                    legs += 1;
                    let calls = memory.calls;
                    let mut storage = [0x5a5a5a5a5a5a5a5au64; 32];
                    let mut p = output(&mut storage, representation, 128);
                    let mut s = Spec {
                        size: size_of::<Spec>() as u32,
                        ..Default::default()
                    };
                    assert_eq!(unsafe { crate::read(id, &mut p, &mut s) }, EOF);
                    assert_eq!(memory.calls, calls);
                }
                assert!(memory.maximum_read <= 32768);
                drop(owner);
                assert_eq!(unsafe { crate::cancel(id) }, INVALID);
            }
        }
    });
    assert_eq!(legs, rows.len() * 14);
    println!(
        "D66_PCM carriers={} native_F32_and_exact_F64_full_publicseek_suffix_EOF_legs={legs} independent_max={maximum} unchanged_tolerance4e-5=true trim_unknown=true original_ABI_closes={}",
        rows.len(),
        rows.len() * 2
    );
}

fn error_facts(id: u64) -> (u32, u64, i32, Vec<u8>) {
    let mut e = ErrorInfo {
        size: size_of::<ErrorInfo>() as u32,
        ..Default::default()
    };
    let mut text = [0u8; 1024];
    assert_eq!(
        unsafe { crate::last_error(id, &mut e, text.as_mut_ptr(), text.len() as u32) },
        OK
    );
    (
        e.status,
        e.source_cause,
        e.native_code,
        text[..e.required_text_bytes as usize].to_vec(),
    )
}
fn sticky(id: u64, m: &Memory, status: u32, expected_cursor: (u64, u64)) {
    let before = error_facts(id);
    let calls = m.calls;
    let mut v = [0x5A5A5A5A5A5A5A5Au64; 128];
    let mut p = output(&mut v, F64, 512);
    let mut s = Spec {
        size: size_of::<Spec>() as u32,
        sample_rate: 123,
        channels: 456,
        ..Default::default()
    };
    let old = spec_tuple(&s);
    assert_eq!(unsafe { crate::read(id, &mut p, &mut s) }, status);
    assert_eq!(unsafe { crate::drain(id, &mut p, &mut s) }, status);
    assert_eq!(unsafe { crate::seek(id, 0) }, status);
    assert_eq!(m.calls, calls);
    assert_eq!(cursor(id), expected_cursor);
    assert_eq!(error_facts(id), before);
    assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
    assert_eq!(spec_tuple(&s), old);
    assert!(v.iter().all(|x| *x == 0x5A5A5A5A5A5A5A5A));
}
#[test]
fn d66_crc_all_windows_late_failures_are_atomic_sticky_and_retire() {
    let path = PathBuf::from(std::env::var_os("KOUPHONIC_D_CRC_CASES").unwrap())
        .with_file_name("MUTATIONS.tsv");
    let text = std::fs::read_to_string(path).unwrap();
    let mut cases = 0;
    let mut later = 0;
    crate::adts::with_crc_candidate_for_test(|| {
        for row in text.lines() {
            let col: Vec<_> = row.split('\t').collect();
            let mut m = Memory::new(bytes(col[1]));
            let owner = m.open();
            let id = owner.0;
            facts(id);
            let expected = col[3].parse::<u64>().unwrap() * 1024;
            let mut prior = 0;
            loop {
                let mut storage = [0x5a5a5a5a5a5a5a5au64; 512];
                let mut p = output(&mut storage, F64, 2048);
                let mut s = Spec {
                    size: size_of::<Spec>() as u32,
                    sample_rate: 123,
                    ..Default::default()
                };
                let old = spec_tuple(&s);
                let old_cursor = cursor(id);
                let status = unsafe { crate::read(id, &mut p, &mut s) };
                if status == OK {
                    prior += u64::from(p.frames);
                    assert!(prior <= expected);
                    continue;
                }
                assert_eq!(status, INVALID, "{} prefix{prior}", col[0]);
                assert_eq!(prior, expected);
                assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
                assert_eq!(spec_tuple(&s), old);
                assert!(storage.iter().all(|x| *x == 0x5a5a5a5a5a5a5a5a));
                assert_eq!(error_facts(id).2, sys::AVERROR_INVALIDDATA);
                sticky(id, &m, status, old_cursor);
                break;
            }
            later += usize::from(prior > 0);
            cases += 1;
            drop(owner);
            assert_eq!(unsafe { crate::cancel(id) }, INVALID);
        }
    });
    assert_eq!(cases, 216);
    assert!(later > 0);
    println!(
        "D66_CRC_ATOMIC mutations={cases} with_nonempty_prior_PCM={later} unchanged_destination_frames_spec_cursor_revision=true sticky_native_cause=true no_later_callbacks=true original_ABI_close_once=true"
    );
}

#[test]
fn d66_actual_source_failure_cancel_and_seek_failure_preserve_publication() {
    let row = matrix().remove(0);
    let good = bytes(&row[1]);
    let mut count = 0;
    crate::adts::with_crc_candidate_for_test(|| {
        for mode in [1u8, 2, 3] {
            let mut m = Memory::new(good.clone());
            let owner = m.open();
            let id = owner.0;
            facts(id);
            let mut storage = [0x5a5a5a5a5a5a5a5au64; 512];
            let mut p = output(&mut storage, F64, 1024);
            let mut s = Spec {
                size: size_of::<Spec>() as u32,
                ..Default::default()
            };
            assert_eq!(unsafe { crate::read(id, &mut p, &mut s) }, OK);
            assert!(p.frames > 0);
            let stop = m.calls;
            // The next previously unacquired physical extent must execute the
            // fault callback; do not pre-poison the native owner.
            let session = crate::get(id).unwrap();
            let io_position = {
                let state = session.state.lock().unwrap();
                state.decoder.as_ref().unwrap().io.position
            };
            m.fail_at = Some(io_position);
            m.mode = mode;
            let status_expected = if mode == 2 { CANCELED } else { IO };
            let mut hit = false;
            for _ in 0..1000 {
                storage.fill(0x5a5a5a5a5a5a5a5a);
                let mut p = output(&mut storage, F64, 1024);
                let old = cursor(id);
                let mut spec = Spec {
                    size: size_of::<Spec>() as u32,
                    sample_rate: 123,
                    ..Default::default()
                };
                let before = spec_tuple(&spec);
                let status = unsafe { crate::read(id, &mut p, &mut spec) };
                if status == OK {
                    continue;
                }
                assert_eq!(status, status_expected);
                assert!(m.calls > stop);
                assert_eq!((p.frames, p.start_frame), (77, 88));
                assert!(storage.iter().all(|x| *x == 0x5a5a5a5a5a5a5a5a));
                assert_eq!(spec_tuple(&spec), before);
                assert_eq!(error_facts(id).1, 0xD660_1234);
                sticky(id, &m, status, old);
                hit = true;
                break;
            }
            assert!(hit);
            drop(owner);
            count += 1;
        }
        let mut m = Memory::new(good.clone());
        let owner = m.open();
        let id = owner.0;
        facts(id);
        let mut storage = [0u64; 512];
        let mut p = output(&mut storage, F64, 1024);
        let mut s = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(unsafe { crate::read(id, &mut p, &mut s) }, OK);
        let old = cursor(id);
        let mut at = 0;
        for _ in 0..3 {
            let n = ((usize::from(m.bytes[at + 3] & 3)) << 11)
                | (usize::from(m.bytes[at + 4]) << 3)
                | usize::from(m.bytes[at + 5] >> 5);
            at += n;
        }
        m.bytes[at + 7] ^= 1;
        assert_eq!(unsafe { crate::seek(id, 5000) }, INVALID);
        assert_eq!(cursor(id), old);
        sticky(id, &m, INVALID, old);
        drop(owner);
        count += 1;
    });
    assert_eq!(count, 4);
    println!(
        "D66_SOURCE actual_new_callback_faults=3 completed_IO_over_cancel=true seek_reconstruction_new_CRC_failure=1 unchanged_publication_and_sticky_original_cause=true"
    );
}
