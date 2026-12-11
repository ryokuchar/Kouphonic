use super::*;
use crate::{metadata::technical::*, test_support::Sandbox};
use std::{num::NonZeroU64, path::Path};

pub(crate) fn facts(source: &IdentifiedSource, container: Container) -> Facts {
    let (backend, codec) = match container {
        Container::Flac => (Backend::OptionalFfmpeg, Codec::Flac),
        Container::Wave | Container::Rf64 | Container::Aiff => (Backend::Symphonia, Codec::Pcm),
        Container::Mp3 => (Backend::Symphonia, Codec::Mp3),
        Container::Vorbis => (Backend::Symphonia, Codec::Vorbis),
        Container::Opus => (Backend::OptionalFfmpeg, Codec::Opus),
        Container::Mp4 => (Backend::OptionalFfmpeg, Codec::Alac),
        Container::WavPack => (Backend::OptionalFfmpeg, Codec::WavPack),
        _ => panic!("fixture container"),
    };
    Facts {
        format_revision: FORMAT_REVISION,
        object_key: source.path_key.clone(),
        file_bytes: source.size,
        modified_ns: source.mtime_ns,
        stream: Stream {
            backend,
            container,
            codec,
            profile: 1,
            stream_id: 7,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48000,
            channel_mask: 3,
            native: crate::metadata::technical::Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: TotalKind::Exact,
            total_frames: Some(16),
            trim: Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    }
}
fn read(path: &Path, container: Container) -> LoudnessSnapshot {
    let source = crate::import_source::identify(path).unwrap();
    match read_source(&source, &facts(&source, container), &AtomicBool::new(false)) {
        DomainRead::Complete(s) => s,
        other => panic!("{other:?}"),
    }
}
fn comment(items: &[&str]) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend((items.len() as u32).to_le_bytes());
    for v in items {
        b.extend((v.len() as u32).to_le_bytes());
        b.extend(v.as_bytes());
    }
    b
}
pub(crate) fn flac(path: &Path, items: &[&str]) {
    let mut b = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((48000u64 << 44) | (1 << 41) | (15 << 36) | 16).to_be_bytes());
    b.extend(stream);
    let c = comment(items);
    b.push(132);
    b.extend(&(c.len() as u32).to_be_bytes()[1..]);
    b.extend(c);
    std::fs::write(path, b).unwrap();
}
fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}
pub(crate) fn id3(version: u8, encoding: u8, values: &[(&str, &str)]) -> Vec<u8> {
    let mut frames = Vec::new();
    for (key, value) in values {
        let mut payload = vec![encoding];
        if encoding == 1 {
            payload.extend([255, 254]);
            for c in key.encode_utf16() {
                payload.extend(c.to_le_bytes());
            }
            payload.extend([0, 0]);
            payload.extend([255, 254]);
            for c in value.encode_utf16() {
                payload.extend(c.to_le_bytes());
            }
        } else if encoding == 2 {
            for c in key.encode_utf16() {
                payload.extend(c.to_be_bytes());
            }
            payload.extend([0, 0]);
            for c in value.encode_utf16() {
                payload.extend(c.to_be_bytes());
            }
        } else {
            payload.extend(key.as_bytes());
            payload.push(0);
            payload.extend(value.as_bytes());
        }
        frames.extend(b"TXXX");
        frames.extend(if version == 4 {
            sync(payload.len())
        } else {
            (payload.len() as u32).to_be_bytes()
        });
        frames.extend([0, 0]);
        frames.extend(payload);
    }
    let mut b = vec![b'I', b'D', b'3', version, 0, 0];
    b.extend(sync(frames.len()));
    b.extend(frames);
    b
}
fn chunk(id: &[u8; 4], data: &[u8], big: bool) -> Vec<u8> {
    let mut b = id.to_vec();
    b.extend(if big {
        (data.len() as u32).to_be_bytes()
    } else {
        (data.len() as u32).to_le_bytes()
    });
    b.extend(data);
    if data.len() % 2 != 0 {
        b.push(0);
    }
    b
}
fn riff(tag: &[u8], aiff: bool) -> Vec<u8> {
    let mut body = if aiff {
        b"AIFF".to_vec()
    } else {
        b"WAVE".to_vec()
    };
    body.extend(chunk(b"ID3 ", tag, aiff));
    body.extend(chunk(if aiff { b"SSND" } else { b"data" }, &[0; 32], aiff));
    let mut b = if aiff {
        b"FORM".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    b.extend(if aiff {
        (body.len() as u32).to_be_bytes()
    } else {
        (body.len() as u32).to_le_bytes()
    });
    b.extend(body);
    b
}
fn rf64(tag: &[u8]) -> Vec<u8> {
    let mut ds = vec![0; 8];
    ds.extend(32u64.to_le_bytes());
    ds.extend(16u64.to_le_bytes());
    ds.extend(0u32.to_le_bytes());
    let mut b = b"RF64\xff\xff\xff\xffWAVE".to_vec();
    b.extend(chunk(b"ds64", &ds, false));
    b.extend(chunk(b"id3 ", tag, false));
    b.extend(b"data\xff\xff\xff\xff");
    b.extend([0; 32]);
    let n = b.len() as u64 - 8;
    b[20..28].copy_from_slice(&n.to_le_bytes());
    b
}
fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut b = ((data.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(data);
    b
}
fn freeform(namespace: &str, name: &str, values: &[&str], kind: u32) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend(namespace.as_bytes());
    let mut body = atom(b"mean", &b);
    let mut b = vec![0; 4];
    b.extend(name.as_bytes());
    body.extend(atom(b"name", &b));
    for value in values {
        let mut b = kind.to_be_bytes().to_vec();
        b.extend([0; 4]);
        b.extend(value.as_bytes());
        body.extend(atom(b"data", &b));
    }
    atom(b"----", &body)
}
fn mp4(items: &[Vec<u8>]) -> Vec<u8> {
    let mut ilst = Vec::new();
    for i in items {
        ilst.extend(i);
    }
    let mut meta = vec![0; 4];
    meta.extend(atom(b"ilst", &ilst));
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0M4A ");
    b.extend(atom(b"mdat", &[0; 32]));
    b.extend(atom(b"moov", &atom(b"udta", &atom(b"meta", &meta))));
    b
}
fn ape(items: &[(&str, &str, u32)], header: bool, id3v1: bool) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, v, f) in items {
        body.extend((v.len() as u32).to_le_bytes());
        body.extend(f.to_le_bytes());
        body.extend(k.as_bytes());
        body.push(0);
        body.extend(v.as_bytes());
    }
    let footer = |head: bool| {
        let mut b = b"APETAGEX".to_vec();
        b.extend(2000u32.to_le_bytes());
        b.extend(((body.len() + 32) as u32).to_le_bytes());
        b.extend((items.len() as u32).to_le_bytes());
        b.extend(
            ((if header { 0x80000000u32 } else { 0 }) | if head { 0x20000000 } else { 0 })
                .to_le_bytes(),
        );
        b.extend([0; 8]);
        b
    };
    let mut b = b"wvpk\0\0\0\0".to_vec();
    if header {
        b.extend(footer(true));
    }
    b.extend(&body);
    b.extend(footer(false));
    if id3v1 {
        b.extend(b"TAG");
        b.extend([0; 125]);
    }
    b
}
fn crc(bytes: &[u8]) -> u32 {
    let mut c = 0u32;
    for b in bytes {
        c ^= u32::from(*b) << 24;
        for _ in 0..8 {
            c = if c & 0x80000000 != 0 {
                (c << 1) ^ 0x04c11db7
            } else {
                c << 1
            };
        }
    }
    c
}
fn page(body: &[u8], flags: u8, sequence: u32, lacing: &[u8]) -> Vec<u8> {
    let mut b = b"OggS\0".to_vec();
    b.push(flags);
    b.extend([0; 8]);
    b.extend(7u32.to_le_bytes());
    b.extend(sequence.to_le_bytes());
    b.extend([0; 4]);
    b.push(lacing.len() as u8);
    b.extend(lacing);
    b.extend(body);
    let c = crc(&b);
    b[22..26].copy_from_slice(&c.to_le_bytes());
    b
}
fn ogg(opus: bool, items: &[&str], continued: bool) -> Vec<u8> {
    let head = if opus {
        let mut b = b"OpusHead\x01\x02\0\0".to_vec();
        b.extend(48000u32.to_le_bytes());
        b.extend(1536i16.to_le_bytes());
        b.push(0);
        b
    } else {
        let mut b = b"\x01vorbis".to_vec();
        b.extend([0; 23]);
        b
    };
    let mut b = page(&head, 2, 0, &[head.len() as u8]);
    let mut tags = if opus {
        b"OpusTags".to_vec()
    } else {
        b"\x03vorbis".to_vec()
    };
    tags.extend(comment(items));
    if !opus {
        tags.push(1);
    }
    if continued {
        assert!(tags.len() > 255);
        b.extend(page(&tags[..255], 0, 1, &[255]));
        let tail = &tags[255..];
        let mut lacing = vec![255; tail.len() / 255];
        lacing.push((tail.len() % 255) as u8);
        b.extend(page(tail, 1, 2, &lacing));
    } else {
        let mut lacing = vec![255; tags.len() / 255];
        lacing.push((tags.len() % 255) as u8);
        b.extend(page(&tags, 0, 1, &lacing));
    }
    b
}
fn gain(k: LoudnessKey<ClassicGainDb>) -> f64 {
    match k {
        LoudnessKey::Valid { value, .. } => value.get(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn loudness_exact_decimal_grammar_bounds_and_duplicates() {
    let sandbox = Sandbox::new("loudness-decimal");
    let path = sandbox.paths.root().join("fixture.flac");
    for (a, b) in [("-0 dB", "0"), ("+01.000 dB", "1.0"), (".5", "0.500")] {
        flac(
            &path,
            &[
                &format!("REPLAYGAIN_TRACK_GAIN={a}"),
                &format!("replaygain_track_gain={b}"),
            ],
        );
        assert!(matches!(
            read(&path, Container::Flac).track.gain,
            LoudnessKey::Valid {
                provenance: KeyProvenance { occurrences: 2, .. },
                ..
            }
        ));
    }
    flac(
        &path,
        &[
            "REPLAYGAIN_TRACK_GAIN=1.00000000000000000001",
            "REPLAYGAIN_TRACK_GAIN=1.00000000000000000002",
        ],
    );
    assert!(matches!(
        read(&path, Container::Flac).track.gain,
        LoudnessKey::Conflict { .. }
    ));
    for raw in [
        "60.00000000000000000001",
        "-60.00000000000000000001",
        "NaN",
        "Infinity",
        "1e2",
        "1,5",
        "+",
        ".",
        "1 junk",
        "",
    ] {
        flac(&path, &[&format!("REPLAYGAIN_TRACK_GAIN={raw}")]);
        assert!(
            matches!(
                read(&path, Container::Flac).track.gain,
                LoudnessKey::Invalid { .. }
            ),
            "{raw}"
        );
    }
    for raw in ["0", "-0", "-1", "100.0000000000000001", "NaN", "1 dB"] {
        flac(
            &path,
            &[
                "REPLAYGAIN_TRACK_GAIN=0",
                &format!("REPLAYGAIN_TRACK_PEAK={raw}"),
            ],
        );
        let s = read(&path, Container::Flac);
        assert_eq!(gain(s.track.gain), 0.0);
        assert!(matches!(s.track.peak, LoudnessKey::Invalid { .. }));
    }
    for raw in ["0.0001", "0.5", "1", "100"] {
        flac(
            &path,
            &[
                "REPLAYGAIN_TRACK_GAIN=0",
                &format!("REPLAYGAIN_TRACK_PEAK={raw}"),
            ],
        );
        assert!(matches!(
            read(&path, Container::Flac).track.peak,
            LoudnessKey::Valid { .. }
        ));
    }
    flac(
        &path,
        &["REPLAYGAIN_TRACK_GAIN=1", "REPLAYGAIN_TRACK_GAIN=bad"],
    );
    assert!(matches!(
        read(&path, Container::Flac).track.gain,
        LoudnessKey::Invalid { .. }
    ));
}
#[test]
fn loudness_id3_original_occurrences_encodings_and_containers() {
    let sandbox = Sandbox::new("loudness-id3");
    let path = sandbox.paths.root().join("fixture.bin");
    for (version, encoding) in [(3, 0), (3, 1), (4, 0), (4, 1), (4, 2), (4, 3)] {
        let tag = id3(
            version,
            encoding,
            &[
                ("replaygain_track_gain", "-7 dB"),
                ("REPLAYGAIN_TRACK_PEAK", "0.5"),
            ],
        );
        for container in [
            Container::Mp3,
            Container::Wave,
            Container::Rf64,
            Container::Aiff,
        ] {
            std::fs::write(
                &path,
                if container == Container::Mp3 {
                    tag.clone()
                } else if container == Container::Rf64 {
                    rf64(&tag)
                } else {
                    riff(&tag, container == Container::Aiff)
                },
            )
            .unwrap();
            let s = read(&path, container);
            assert_eq!(gain(s.track.gain), -7.0);
            assert!(matches!(s.track.peak, LoudnessKey::Valid { .. }));
        }
    }
    for values in [
        vec![
            ("REPLAYGAIN_TRACK_GAIN", "1"),
            ("REPLAYGAIN_TRACK_GAIN", "1.0"),
        ],
        vec![("REPLAYGAIN_TRACK_GAIN", "1\0+1.00")],
    ] {
        std::fs::write(&path, id3(4, 3, &values)).unwrap();
        assert!(matches!(
            read(&path, Container::Mp3).track.gain,
            LoudnessKey::Valid {
                provenance: KeyProvenance { occurrences: 2, .. },
                ..
            }
        ));
    }
    let mut tag = id3(4, 3, &[("REPLAYGAIN_TRACK_GAIN", "1")]);
    tag[19] = 8;
    std::fs::write(&path, tag).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    assert!(matches!(
        read_source(
            &source,
            &facts(&source, Container::Mp3),
            &AtomicBool::new(false)
        ),
        DomainRead::Partial(_)
    ));
}
#[test]
fn loudness_mp4_ape_original_multiplicity_namespace_flags_and_priority() {
    let sandbox = Sandbox::new("loudness-mp4-ape");
    let path = sandbox.paths.root().join("fixture.bin");
    std::fs::write(
        &path,
        mp4(&[
            freeform(
                "com.apple.iTunes",
                "REPLAYGAIN_TRACK_GAIN",
                &["-7", "-7.0"],
                1,
            ),
            freeform("com.apple.iTunes", "replaygain_track_gain", &["-07.000"], 1),
        ]),
    )
    .unwrap();
    let s = read(&path, Container::Mp4);
    assert_eq!(gain(s.track.gain), -7.0);
    assert!(matches!(
        s.track.gain,
        LoudnessKey::Valid {
            provenance: KeyProvenance { occurrences: 3, .. },
            ..
        }
    ));
    std::fs::write(
        &path,
        mp4(&[freeform(
            "other.namespace",
            "REPLAYGAIN_TRACK_GAIN",
            &["1"],
            1,
        )]),
    )
    .unwrap();
    assert!(matches!(
        read(&path, Container::Mp4).track.gain,
        LoudnessKey::Unsupported { .. }
    ));
    std::fs::write(
        &path,
        mp4(&[freeform(
            "com.apple.iTunes",
            "REPLAYGAIN_TRACK_GAIN",
            &["1"],
            21,
        )]),
    )
    .unwrap();
    assert!(matches!(
        read(&path, Container::Mp4).track.gain,
        LoudnessKey::Unsupported { .. }
    ));
    for header in [false, true] {
        for old in [false, true] {
            std::fs::write(
                &path,
                ape(
                    &[
                        ("REPLAYGAIN_TRACK_GAIN", "-7\0-7.0", 0),
                        ("REPLAYGAIN_TRACK_GAIN", "-07", 0),
                    ],
                    header,
                    old,
                ),
            )
            .unwrap();
            assert!(matches!(
                read(&path, Container::WavPack).track.gain,
                LoudnessKey::Valid {
                    provenance: KeyProvenance { occurrences: 3, .. },
                    ..
                }
            ));
        }
    }
    std::fs::write(
        &path,
        ape(&[("REPLAYGAIN_TRACK_GAIN", "1", 2)], true, false),
    )
    .unwrap();
    assert!(matches!(
        read(&path, Container::WavPack).track.gain,
        LoudnessKey::Unsupported { .. }
    ));
    let mut b = id3(4, 3, &[("REPLAYGAIN_TRACK_GAIN", "bad")]);
    b.extend(ape(&[("REPLAYGAIN_TRACK_GAIN", "-7", 0)], false, false));
    std::fs::write(&path, b).unwrap();
    assert!(matches!(
        read(&path, Container::Mp3).track.gain,
        LoudnessKey::Invalid { .. }
    ));
}
#[test]
fn loudness_opus_vorbis_header_lacing_crc_r128_strictness() {
    let sandbox = Sandbox::new("loudness-ogg");
    let path = sandbox.paths.root().join("fixture.ogg");
    for padding in [vec![0; 64], vec![1, 255, 0, 1, 2, 3]] {
        let empty = ogg(true, &[], false);
        let mut b = empty[..47].to_vec();
        let mut tags = b"OpusTags".to_vec();
        tags.extend(comment(&["R128_TRACK_GAIN=0"]));
        tags.extend(padding);
        b.extend(page(&tags, 0, 1, &[tags.len() as u8]));
        std::fs::write(&path, b).unwrap();
        assert!(matches!(
            read(&path, Container::Opus).r128_track,
            LoudnessKey::Valid {
                value: R128Gain(0),
                ..
            }
        ));
    }
    for raw in [
        "0", "+0", "-0", "32767", "-32768", "+32767", "000001", "-16384",
    ] {
        std::fs::write(
            &path,
            ogg(true, &[&format!("r128_track_gain={raw}")], false),
        )
        .unwrap();
        let s = read(&path, Container::Opus);
        assert_eq!(s.opus_header_q78, Some(1536));
        assert!(matches!(s.r128_track, LoudnessKey::Valid { .. }), "{raw}");
    }
    for raw in [
        " 0", "0 ", "+", "", "32768", "-32769", "+000001", "1.0", "0dB", "1e0",
    ] {
        std::fs::write(
            &path,
            ogg(true, &[&format!("R128_TRACK_GAIN={raw}")], false),
        )
        .unwrap();
        assert!(
            matches!(
                read(&path, Container::Opus).r128_track,
                LoudnessKey::Invalid { .. }
            ),
            "{raw}"
        );
    }
    std::fs::write(
        &path,
        ogg(true, &["R128_TRACK_GAIN=0", "R128_TRACK_GAIN=0"], false),
    )
    .unwrap();
    assert!(matches!(
        read(&path, Container::Opus).r128_track,
        LoudnessKey::Invalid {
            reason: LoudnessReason::Duplicate,
            ..
        }
    ));
    let padding = format!("PADDING={}", "x".repeat(500));
    for opus in [false, true] {
        std::fs::write(
            &path,
            ogg(
                opus,
                &["REPLAYGAIN_TRACK_GAIN=-7", "R128_TRACK_GAIN=0", &padding],
                true,
            ),
        )
        .unwrap();
        let s = read(
            &path,
            if opus {
                Container::Opus
            } else {
                Container::Vorbis
            },
        );
        assert_eq!(gain(s.track.gain), -7.0);
        if !opus {
            assert!(matches!(s.r128_track, LoudnessKey::Unsupported { .. }));
        }
    }
    let mut corrupt = ogg(true, &["R128_TRACK_GAIN=0"], false);
    *corrupt.last_mut().unwrap() ^= 1;
    std::fs::write(&path, corrupt).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    assert!(matches!(
        read_source(
            &source,
            &facts(&source, Container::Opus),
            &AtomicBool::new(false)
        ),
        DomainRead::Failed(_)
    ));
}
fn captured(snapshot: LoudnessSnapshot) -> CapturedLoudness {
    CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: snapshot.source.clone(),
        metadata_revision: NonZeroU64::new(1),
        availability: LoudnessAvailability::Available,
        snapshot: Some(snapshot),
    }
}
fn policy() -> RuntimePolicyIdentity {
    RuntimePolicyIdentity {
        policy_revision: NonZeroU32::new(1).unwrap(),
        runtime_set_sha256: [1; 32],
        decoder_policy_sha256: [2; 32],
    }
}
#[test]
fn loudness_scope_scheme_target_preamp_zero_and_header_qualification() {
    let sandbox = Sandbox::new("loudness-resolve");
    let path = sandbox.paths.root().join("fixture.ogg");
    for target in [TargetLoudness::Minus18Lufs, TargetLoudness::Minus23Lufs] {
        for (mode, scope) in [
            (ReplayGainMode::Track, GainScope::Track),
            (ReplayGainMode::Album, GainScope::Album),
            (ReplayGainMode::TrackFallbackAlbum, GainScope::Track),
            (ReplayGainMode::AlbumFallbackTrack, GainScope::Album),
        ] {
            for (r128, classic) in [("bad", "-7"), ("0", "-7"), ("-2560", "0")] {
                std::fs::write(
                    &path,
                    ogg(
                        true,
                        &[
                            &format!("R128_TRACK_GAIN={r128}"),
                            &format!("R128_ALBUM_GAIN={r128}"),
                            &format!("REPLAYGAIN_TRACK_GAIN={classic}"),
                            &format!("REPLAYGAIN_ALBUM_GAIN={classic}"),
                            "REPLAYGAIN_TRACK_PEAK=0.5",
                        ],
                        false,
                    ),
                )
                .unwrap();
                let c = captured(read(&path, Container::Opus));
                let h = HeaderGainFacts {
                    source: c.source.clone(),
                    output_gain_q78: 1536,
                    application: HeaderApplication::AppliedOnce,
                    policy: policy(),
                };
                let mut p = EqDocument::default().profiles.as_slice()[0].clone();
                p.rg_mode = mode;
                p.target_loudness = target;
                p.preamp_applied_db = PreampDb::new(2.0).unwrap();
                p.preamp_without_db = PreampDb::new(-3.0).unwrap();
                let r = resolve_gain(&p, &c, Some(&h), Some(policy()));
                let selected = r.selected.unwrap();
                assert_eq!(selected.scope, scope);
                let is_r128 = r128 != "bad";
                assert_eq!(
                    selected.scheme,
                    if is_r128 {
                        GainScheme::R128
                    } else {
                        GainScheme::ClassicReplayGain
                    }
                );
                assert_eq!(
                    selected.raw_db,
                    if is_r128 {
                        r128.parse::<i16>().unwrap() as f64 / 256.0
                    } else {
                        -7.0
                    }
                );
                assert_eq!(
                    r.requested_db,
                    selected.raw_db
                        + f64::from(target.lufs())
                        + if is_r128 { 23.0 } else { 18.0 }
                        + 2.0
                );
                assert_eq!(selected.matching_peak, None);
                assert!(
                    resolve_gain(&p, &c, None, Some(policy()))
                        .selected
                        .is_none()
                );
                let mut stale = h.clone();
                stale.source.modified_ns += 1;
                assert!(
                    resolve_gain(&p, &c, Some(&stale), Some(policy()))
                        .selected
                        .is_none()
                );
                p.rg_mode = ReplayGainMode::Disabled;
                let r = resolve_gain(&p, &c, Some(&h), Some(policy()));
                assert!(r.selected.is_none());
                assert_eq!(r.requested_db, -3.0);
            }
        }
    }
    std::fs::write(
        &path,
        ogg(
            true,
            &["REPLAYGAIN_TRACK_GAIN=-7", "R128_ALBUM_GAIN=-512"],
            false,
        ),
    )
    .unwrap();
    let c = captured(read(&path, Container::Opus));
    let h = HeaderGainFacts {
        source: c.source.clone(),
        output_gain_q78: 1536,
        application: HeaderApplication::AppliedOnce,
        policy: policy(),
    };
    let mut p = EqDocument::default().profiles.as_slice()[0].clone();
    p.rg_mode = ReplayGainMode::TrackFallbackAlbum;
    assert_eq!(
        resolve_gain(&p, &c, Some(&h), Some(policy()))
            .selected
            .unwrap()
            .scheme,
        GainScheme::ClassicReplayGain
    );
}
#[test]
fn loudness_codec_all_states_bound_and_malformed_refusal() {
    let sandbox = Sandbox::new("loudness-codec");
    let path = sandbox.paths.root().join("fixture.ogg");
    std::fs::write(
        &path,
        ogg(
            true,
            &[
                "R128_TRACK_GAIN=-32768",
                "R128_ALBUM_GAIN=32767",
                "REPLAYGAIN_TRACK_GAIN=-60",
                "REPLAYGAIN_ALBUM_GAIN=60",
                "REPLAYGAIN_TRACK_PEAK=100",
                "REPLAYGAIN_ALBUM_PEAK=0.0001",
            ],
            false,
        ),
    )
    .unwrap();
    let mut s = read(&path, Container::Opus);
    s.source.object_key = BoundedVec::new(vec![255; 128]).unwrap();
    s.observed_header_policy = Some(policy());
    s.source.stream.trim = Trim::DecoderOwned {
        leading: u64::MAX,
        trailing: u64::MAX,
    };
    let b = encode(&s).unwrap();
    assert_eq!(b.as_bytes().len(), 395);
    assert_eq!(decode(b.as_bytes()).unwrap(), s);
    for n in 0..b.as_bytes().len() {
        assert!(decode(&b.as_bytes()[..n]).is_err());
    }
    let mut tail = b.as_bytes().to_vec();
    tail.push(0);
    assert!(decode(&tail).is_err());
    assert!(decode(&vec![0; 1025]).is_err());
    for state in [
        LoudnessKey::Missing,
        LoudnessKey::Invalid {
            reason: LoudnessReason::Malformed,
            provenance: KeyProvenance {
                carrier: Carrier::OpusTags,
                association: CarrierAssociation::SelectedStream,
                occurrences: 1,
            },
        },
        LoudnessKey::Conflict {
            provenance: KeyProvenance {
                carrier: Carrier::OpusTags,
                association: CarrierAssociation::SelectedStream,
                occurrences: 2,
            },
        },
        LoudnessKey::Unsupported {
            reason: LoudnessReason::UnsupportedEncoding,
            provenance: None,
        },
    ] {
        s.track.gain = state;
        assert_eq!(decode(encode(&s).unwrap().as_bytes()).unwrap(), s);
    }
}

#[test]
fn loudness_all_candidate_orders_and_preamps_use_captured_raw_data() {
    let sandbox = Sandbox::new("loudness-candidate-matrix");
    let path = sandbox.paths.root().join("matrix.ogg");
    // Four candidates, each Missing / Invalid / Valid0 / ValidNonzero. Every
    // snapshot is obtained through the real framed OpusTags parser once.
    for index in 0usize..256 {
        let mut states = [0usize; 4];
        let mut n = index;
        for s in &mut states {
            *s = n % 4;
            n /= 4;
        }
        let names = [
            "R128_TRACK_GAIN",
            "REPLAYGAIN_TRACK_GAIN",
            "R128_ALBUM_GAIN",
            "REPLAYGAIN_ALBUM_GAIN",
        ];
        let mut owned = Vec::new();
        for (k, state) in states.iter().enumerate() {
            if *state != 0 {
                owned.push(format!(
                    "{}={}",
                    names[k],
                    match *state {
                        1 => "bad",
                        2 => "0",
                        _ =>
                            if k % 2 == 0 {
                                "-2560"
                            } else {
                                "-7"
                            },
                    }
                ));
            }
        }
        let borrowed: Vec<_> = owned.iter().map(String::as_str).collect();
        std::fs::write(&path, ogg(true, &borrowed, false)).unwrap();
        let c = captured(read(&path, Container::Opus));
        let before = encode(c.snapshot.as_ref().unwrap()).unwrap();
        let h = HeaderGainFacts {
            source: c.source.clone(),
            output_gain_q78: 1536,
            application: HeaderApplication::AppliedOnce,
            policy: policy(),
        };
        for (mode, order) in [
            (ReplayGainMode::Track, &[0, 1][..]),
            (ReplayGainMode::Album, &[2, 3][..]),
            (ReplayGainMode::TrackFallbackAlbum, &[0, 1, 2, 3][..]),
            (ReplayGainMode::AlbumFallbackTrack, &[2, 3, 0, 1][..]),
            (ReplayGainMode::Disabled, &[][..]),
        ] {
            for target in [TargetLoudness::Minus18Lufs, TargetLoudness::Minus23Lufs] {
                let mut p = EqDocument::default().profiles.as_slice()[0].clone();
                p.rg_mode = mode;
                p.target_loudness = target;
                p.preamp_applied_db = PreampDb::new(24.0).unwrap();
                p.preamp_without_db = PreampDb::new(-24.0).unwrap();
                let r = resolve_gain(&p, &c, Some(&h), Some(policy()));
                let expected = order.iter().copied().find(|k| states[*k] >= 2);
                if let Some(k) = expected {
                    let selected = r.selected.unwrap();
                    assert_eq!(
                        selected.scope,
                        if k < 2 {
                            GainScope::Track
                        } else {
                            GainScope::Album
                        }
                    );
                    assert_eq!(
                        selected.scheme,
                        if k % 2 == 0 {
                            GainScheme::R128
                        } else {
                            GainScheme::ClassicReplayGain
                        }
                    );
                    let raw = if states[k] == 2 {
                        0.0
                    } else if k % 2 == 0 {
                        -10.0
                    } else {
                        -7.0
                    };
                    assert_eq!(selected.raw_db, raw);
                    assert_eq!(
                        r.requested_db,
                        raw + f64::from(target.lufs())
                            + if k % 2 == 0 { 23.0 } else { 18.0 }
                            + 24.0
                    );
                    assert_eq!(r.preamp_branch, PreampBranch::Applied);
                } else {
                    assert!(r.selected.is_none());
                    assert_eq!(r.requested_db, -24.0);
                    assert_eq!(r.preamp_branch, PreampBranch::WithoutGain);
                }
            }
        }
        assert_eq!(encode(c.snapshot.as_ref().unwrap()).unwrap(), before);
    }
}

#[test]
fn loudness_peak_belongs_to_same_scope_carrier_header_basis_and_source() {
    let sandbox = Sandbox::new("loudness-peak-ownership");
    let path = sandbox.paths.root().join("fixture.flac");
    let mut p = EqDocument::default().profiles.as_slice()[0].clone();
    p.rg_mode = ReplayGainMode::Track;
    for peak in ["0.5", "1", "2"] {
        flac(
            &path,
            &[
                "REPLAYGAIN_TRACK_GAIN=0",
                &format!("REPLAYGAIN_TRACK_PEAK={peak}"),
                "REPLAYGAIN_ALBUM_GAIN=0",
                "REPLAYGAIN_ALBUM_PEAK=0.25",
            ],
        );
        let mut c = captured(read(&path, Container::Flac));
        assert_eq!(
            resolve_gain(&p, &c, None, None)
                .selected
                .unwrap()
                .matching_peak
                .unwrap()
                .get(),
            peak.parse::<f64>().unwrap()
        );
        let snapshot = c.snapshot.as_mut().unwrap();
        if let LoudnessKey::Valid { provenance, .. } = &mut snapshot.track.peak {
            provenance.association = CarrierAssociation::FileContainer;
        }
        assert!(
            resolve_gain(&p, &c, None, None)
                .selected
                .unwrap()
                .matching_peak
                .is_none()
        );
        c.source.modified_ns += 1;
        assert!(resolve_gain(&p, &c, None, None).selected.is_none());
    }
    std::fs::write(
        &path,
        ogg(
            true,
            &["REPLAYGAIN_TRACK_GAIN=0", "REPLAYGAIN_TRACK_PEAK=0.5"],
            false,
        ),
    )
    .unwrap();
    let mut c = captured(read(&path, Container::Opus));
    let h = HeaderGainFacts {
        source: c.source.clone(),
        output_gain_q78: 1536,
        application: HeaderApplication::AppliedOnce,
        policy: policy(),
    };
    assert!(
        resolve_gain(&p, &c, Some(&h), Some(policy()))
            .selected
            .unwrap()
            .matching_peak
            .is_none()
    );
    c.snapshot.as_mut().unwrap().track.peak_basis = PeakBasis::KnownHeaderAdjusted;
    assert_eq!(
        resolve_gain(&p, &c, Some(&h), Some(policy()))
            .selected
            .unwrap()
            .matching_peak
            .unwrap()
            .get(),
        0.5
    );
    let provenance = KeyProvenance {
        carrier: Carrier::OpusTags,
        association: CarrierAssociation::SelectedStream,
        occurrences: 1,
    };
    c.snapshot.as_mut().unwrap().r128_track = LoudnessKey::Valid {
        value: R128Gain(0),
        provenance,
    };
    assert!(
        resolve_gain(&p, &c, Some(&h), Some(policy()))
            .selected
            .unwrap()
            .matching_peak
            .is_none()
    );
}

#[test]
fn loudness_carrier_truncation_extents_and_cancellation_never_publish_empty() {
    let sandbox = Sandbox::new("loudness-framing-refusal");
    let path = sandbox.paths.root().join("fixture.bin");
    let tag = id3(4, 3, &[("REPLAYGAIN_TRACK_GAIN", "-7")]);
    for n in 3..tag.len() {
        std::fs::write(&path, &tag[..n]).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        assert!(
            !matches!(
                read_source(
                    &source,
                    &facts(&source, Container::Mp3),
                    &AtomicBool::new(false)
                ),
                DomainRead::Complete(_)
            ),
            "prefix {n}"
        );
    }
    let mut broken = mp4(&[freeform(
        "com.apple.iTunes",
        "REPLAYGAIN_TRACK_GAIN",
        &["-7"],
        1,
    )]);
    broken[0..4].copy_from_slice(&u32::MAX.to_be_bytes());
    std::fs::write(&path, broken).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    assert!(matches!(
        read_source(
            &source,
            &facts(&source, Container::Mp4),
            &AtomicBool::new(false)
        ),
        DomainRead::Failed(_)
    ));
    let mut broken = ape(&[("REPLAYGAIN_TRACK_GAIN", "-7", 0)], true, false);
    broken[8 + 12] ^= 1;
    std::fs::write(&path, broken).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    assert!(matches!(
        read_source(
            &source,
            &facts(&source, Container::WavPack),
            &AtomicBool::new(false)
        ),
        DomainRead::Failed(_)
    ));
    flac(&path, &["REPLAYGAIN_TRACK_GAIN=-7"]);
    let source = crate::import_source::identify(&path).unwrap();
    let f = facts(&source, Container::Flac);
    assert_eq!(
        read_source_after_text(
            &source,
            &f,
            &AtomicBool::new(false),
            crate::metadata::MAX_METADATA_BYTES + 16 * 1024
        ),
        DomainRead::Failed(LoudnessReason::Limit)
    );
    assert_eq!(
        read_source(&source, &f, &AtomicBool::new(true)),
        DomainRead::Failed(LoudnessReason::Canceled)
    );
    let mut changed = f.clone();
    changed.modified_ns += 1;
    assert_eq!(
        read_source(&source, &changed, &AtomicBool::new(false)),
        DomainRead::Failed(LoudnessReason::SourceChanged)
    );
}

#[test]
fn loudness_r2_id3_original_trailing_empty_and_v23_embedded_values() {
    let sandbox = Sandbox::new("loudness-r2-id3-original-spans");
    let path = sandbox.paths.root().join("fixture.bin");
    for (version, encoding) in [(3, 0), (3, 1), (4, 0), (4, 1), (4, 2), (4, 3)] {
        for container in [Container::Mp3, Container::Wave] {
            for (value, expected) in [
                ("1", 1),
                ("1\0", 1),
                ("1\0\0", 2),
                ("1\0\0\0", 3),
                ("1\0+1", 2),
                ("1\0bad", 2),
                ("\0\0", 2),
            ] {
                let tag = id3(version, encoding, &[("REPLAYGAIN_TRACK_GAIN", value)]);
                std::fs::write(
                    &path,
                    if container == Container::Mp3 {
                        tag
                    } else {
                        riff(&tag, false)
                    },
                )
                .unwrap();
                let s = read(&path, container);
                let valid = matches!(value, "1" | "1\0") || (version == 4 && value == "1\0+1");
                match s.track.gain {
                    LoudnessKey::Valid {
                        value: gain,
                        provenance,
                    } if valid => {
                        assert_eq!(gain.get(), 1.0);
                        assert_eq!(provenance.occurrences, expected);
                    }
                    LoudnessKey::Invalid {
                        reason: LoudnessReason::Malformed,
                        provenance,
                    } if !valid => assert_eq!(provenance.occurrences, expected),
                    other => panic!(
                        "version={version} encoding={encoding} container={container:?} original={value:?} got={other:?}"
                    ),
                }
            }
        }
    }
}

#[test]
fn loudness_r2_mp4_foreign_namespace_cannot_repair_qualified_failure() {
    let sandbox = Sandbox::new("loudness-r2-mp4-sticky");
    let path = sandbox.paths.root().join("fixture.m4a");
    let name = "REPLAYGAIN_TRACK_GAIN";
    let qualified_bad = freeform("com.apple.iTunes", name, &["1"], 21);
    let foreign = freeform("other.namespace", name, &["42"], 1);
    let good = freeform("com.apple.iTunes", name, &["-7"], 1);
    let atoms = [qualified_bad, foreign, good];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        std::fs::write(&path, mp4(&order.map(|i| atoms[i].clone()))).unwrap();
        assert!(
            matches!(
                read(&path, Container::Mp4).track.gain,
                LoudnessKey::Unsupported {
                    reason: LoudnessReason::UnsupportedEncoding,
                    provenance: Some(KeyProvenance { occurrences: 2, .. })
                }
            ),
            "order={order:?}"
        );
    }
    // Unsupported locale behaves identically; all qualified data values count.
    let mut locale = freeform("com.apple.iTunes", name, &["1"], 1);
    let pos = locale.windows(4).position(|b| b == b"data").unwrap();
    locale[pos + 8..pos + 12].copy_from_slice(&1u32.to_be_bytes());
    for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0]] {
        let atoms = [locale.clone(), atoms[1].clone(), atoms[2].clone()];
        std::fs::write(&path, mp4(&order.map(|i| atoms[i].clone()))).unwrap();
        assert!(matches!(
            read(&path, Container::Mp4).track.gain,
            LoudnessKey::Unsupported {
                provenance: Some(KeyProvenance { occurrences: 2, .. }),
                ..
            }
        ));
    }
    let mut mixed = freeform("com.apple.iTunes", name, &["-7", "1", "-7.0"], 1);
    let positions: Vec<_> = mixed
        .windows(4)
        .enumerate()
        .filter_map(|(p, b)| (b == b"data").then_some(p))
        .collect();
    mixed[positions[1] + 4..positions[1] + 8].copy_from_slice(&21u32.to_be_bytes());
    std::fs::write(&path, mp4(&[mixed, atoms[1].clone(), atoms[2].clone()])).unwrap();
    assert!(matches!(
        read(&path, Container::Mp4).track.gain,
        LoudnessKey::Unsupported {
            provenance: Some(KeyProvenance { occurrences: 4, .. }),
            ..
        }
    ));
    for order in [[0, 1], [1, 0]] {
        let pair = [atoms[1].clone(), atoms[2].clone()];
        std::fs::write(&path, mp4(&order.map(|i| pair[i].clone()))).unwrap();
        assert!(
            matches!(read(&path,Container::Mp4).track.gain,LoudnessKey::Valid{value,provenance:KeyProvenance{occurrences:1,..}}if value.get()==-7.0)
        );
    }
    std::fs::write(&path, mp4(&[atoms[1].clone()])).unwrap();
    assert!(matches!(
        read(&path, Container::Mp4).track.gain,
        LoudnessKey::Unsupported {
            reason: LoudnessReason::UnsupportedCarrier,
            provenance: None
        }
    ));
}
