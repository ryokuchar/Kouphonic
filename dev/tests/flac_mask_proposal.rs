//! Proposed controls: real admission/metadata paths, no endpoint or audio payload.
//! The refusal test is expected to fail on the unmodified production base.
use super::provider_pcm;
use super::*;

fn masked_source(channels: u16, tags: &[&[u8]]) -> Vec<u8> {
    let mut source = flac(tags, 0);
    // Set the independent STREAMINFO count, not a value inferred from the mask.
    let mut packed = u64::from_be_bytes(source[18..26].try_into().unwrap());
    packed = (packed & !(7 << 41)) | (u64::from(channels - 1) << 41);
    source[18..26].copy_from_slice(&packed.to_be_bytes());
    source
}

fn playback_projection(source: &[u8]) -> Result<admission::Projection, MetadataError> {
    let fixture = Fixture::new(source, "flac");
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&fixture.0, &cancel).unwrap();
    let result = admission::admit_playback(&mut reader, &cancel);
    assert_eq!(fs::read(&fixture.0).unwrap(), source);
    result
}

#[test]
fn flac_mask_absent_and_default_mono_stereo_preserve_metadata_and_projection() {
    for (channels, mask) in [
        (1, None),
        (2, None),
        (1, Some("0x4")),
        (2, Some("0x3")),
        (1, Some("0X0004")),
        (2, Some(" 3 ")),
    ] {
        let mask = mask.map(|value| format!("waveformatextensible_channel_mask={value}"));
        let mut tags: Vec<&[u8]> = vec![
            "TITLE=Source 曲".as_bytes(),
            "ARTIST=Artist 音".as_bytes(),
            b"ALBUM=Collection",
            b"DATE=2024-02-29",
        ];
        if let Some(mask) = &mask {
            tags.push(mask.as_bytes());
        }
        let source = masked_source(channels, &tags);
        let fixture = Fixture::new(&source, "flac");
        let cancel = AtomicBool::new(false);
        let metadata = probe(&fixture.0, &cancel).unwrap();
        assert_eq!(metadata.title, "Source 曲");
        assert_eq!(metadata.artist, "Artist 音");
        assert_eq!(metadata.album, "Collection");
        assert_eq!(metadata.date, "2024-02-29");
        assert_eq!(metadata.channels, channels);
        let mut reader = reader::Reader::open(&fixture.0, &cancel).unwrap();
        let imported = admission::admit(&mut reader, &cancel).unwrap();
        let playback = playback_projection(&source).unwrap();
        assert_eq!(playback.bytes.len(), 54);
        assert_eq!(playback.bytes.capacity(), 54);
        assert_eq!(&playback.bytes[..42], &imported.bytes[..42]);
        assert_eq!(&playback.bytes[42..], b"\x84\0\0\x08\0\0\0\0\0\0\0\0");
        assert_eq!(playback.audio_offset, source.len() as u64);
        assert_eq!(playback.audio_offset, imported.audio_offset);
        assert_eq!(playback.duration_frames, imported.duration_frames);
    }
}

#[test]
fn flac_mask_nondefault_or_ambiguous_mono_stereo_is_unsupported_only_for_playback() {
    for (channels, value) in [
        (1, "0x1"), // Valid front-left mono; current playback routes mono as center.
        (1, "0x8"), // Valid one-channel LFE example from RFC 9639.
        (2, "0x5"), // Valid FL+FC; current playback routes stereo as FL+FR.
        (2, "0xC"), // Valid FC+LFE.
        (2, "0x4"), // Count disagreement, not a supported default layout.
        (2, "0x0"),
        (2, "0x40003"),
        (2, "0x3junk"),
        (2, "+3"),
        (2, ""),
        (2, "0xFFFFFFFFFFFFFFFFFFFFFFFF"),
    ] {
        let mask = format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK={value}");
        let source = masked_source(
            channels,
            &[
                b"TITLE=Preserved source",
                b"ARTIST=Preserved artist",
                mask.as_bytes(),
            ],
        );
        let fixture = Fixture::new(&source, "flac");
        let metadata = probe(&fixture.0, &AtomicBool::new(false)).unwrap();
        assert_eq!(metadata.title, "Preserved source");
        assert_eq!(metadata.artist, "Preserved artist");
        assert_eq!(metadata.channels, channels);
        assert!(
            matches!(
                playback_projection(&source),
                Err(MetadataError::Unsupported("FLAC playback channel layout"))
            ),
            "channels={channels}, value={value:?}"
        );
    }
}

#[test]
fn flac_mask_duplicate_declarations_are_checked_across_comment_blocks() {
    for (declarations, accepted) in [
        (vec!["0x3", "3"], true),
        (vec!["0x3", "0x5"], false),
        (vec!["0x5", "0x3"], false),
        (vec!["unreadable", "0x3"], false),
        (vec!["0x3", "0x3junk", "0x3"], false),
        (vec!["0x0", "0x3"], false),
    ] {
        let tags: Vec<String> = declarations
            .iter()
            .map(|value| format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK={value}"))
            .collect();
        let borrowed: Vec<&[u8]> = tags.iter().map(|tag| tag.as_bytes()).collect();
        assert_eq!(
            playback_projection(&masked_source(2, &borrowed)).is_ok(),
            accepted
        );
        let mut cross_block = masked_source(2, &[borrowed[0]]);
        for tag in &borrowed[1..] {
            let previous = cross_block.len();
            // Each test block has exactly one field. Locate the previous
            // metadata header independently of the production mask parser.
            let mut offset = 4;
            while offset < previous {
                cross_block[offset] &= 0x7f;
                let size = u32::from_be_bytes([
                    0,
                    cross_block[offset + 1],
                    cross_block[offset + 2],
                    cross_block[offset + 3],
                ]) as usize;
                offset += 4 + size;
            }
            assert_eq!(offset, previous);
            cross_block.extend_from_slice(&masked_source(2, &[*tag])[42..]);
        }
        assert_eq!(playback_projection(&cross_block).is_ok(), accepted);
    }
    for (second, accepted) in [("0x3", true), ("3", true), ("0x5", false)] {
        let first = b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x3";
        let second = format!("waveformatextensible_channel_mask={second}");
        // Keep both source blocks. Admission has always bounded their combined
        // source count; mask agreement must not reset at a block boundary.
        let mut source = masked_source(2, &[first]);
        source[42] = 4;
        source.extend_from_slice(&masked_source(2, &[second.as_bytes()])[42..]);
        assert_eq!(playback_projection(&source).is_ok(), accepted);
        probe(&Fixture::new(&source, "flac").0, &AtomicBool::new(false)).unwrap();
    }
    // The device's mono/stereo contract is not a new standalone decoder limit.
    let three = masked_source(3, &[b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x7"]);
    assert_eq!(playback_projection(&three).unwrap().channels, 3);
}

#[test]
fn flac_mask_real_mono_stereo_decode_or_refuse_with_independent_pcm() {
    use provider_pcm::Decoder;
    use std::sync::Arc;

    if !crate::playback::runtime::get().available() {
        // Header recognition and historical metadata-layout policy are still
        // exercised. No unavailable codec is claimed to have decoded PCM.
        for channels in [1, 2] {
            let default = if channels == 1 { "0x4" } else { "0x3" };
            let alternate = if channels == 1 { "0x8" } else { "0x5" };
            for (mask, projection_accepted) in [
                (None, true),
                (Some(default), true),
                (Some(alternate), false),
                (Some("0x0"), false),
            ] {
                let mask = mask.map(|mask| format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK={mask}"));
                let mut tags: Vec<&[u8]> = vec![b"TITLE=Native source", b"ARTIST=Native artist"];
                if let Some(mask) = &mask {
                    tags.push(mask.as_bytes());
                }
                let source = masked_source(channels, &tags);
                let fixture = Fixture::new(&source, "flac");
                let Err(error) = Decoder::open(&fixture.0, Arc::new(AtomicBool::new(false))) else {
                    panic!("Absent runtime admitted native FLAC")
                };
                assert_eq!(
                    error.fault,
                    crate::playback::typed_transport::SourceFault::RuntimeUnavailable
                );
                assert_eq!(
                    error.diagnostic.cause,
                    crate::decoder_provider::Cause::CapabilityPending
                );
                assert!(
                    error
                        .diagnostic
                        .detail
                        .contains("Optional FFmpeg unavailable")
                );
                assert_eq!(playback_projection(&source).is_ok(), projection_accepted);
                assert_eq!(fs::read(&fixture.0).unwrap(), source);
            }
        }
        println!(
            "Default absent-runtime FLAC mask gate passed; optional-present independent PCM branch was not executed"
        );
        return;
    }

    fn audio_offset(bytes: &[u8]) -> usize {
        assert_eq!(&bytes[..4], b"fLaC");
        assert_eq!(bytes[4] & 0x7f, 0);
        assert_eq!(&bytes[5..8], b"\0\0\x22");
        let mut offset = 4;
        loop {
            let last = bytes[offset] & 0x80 != 0;
            let size =
                u32::from_be_bytes([0, bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
                    as usize;
            offset += 4 + size;
            assert!(offset <= bytes.len());
            if last {
                return offset;
            }
        }
    }

    let mono_root = crate::test_support::fixture_path("dev/target/flac-seek-fixtures");
    let mono_path = mono_root.join("single-44100-rate0-255.flac");
    let stereo_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/research/results/deterministic.flac");
    for (channels, frames, path) in [(1, 255, mono_path), (2, 44_100, stereo_path)] {
        let original = fs::read(&path).unwrap();
        let audio = audio_offset(&original);
        let default = if channels == 1 { "0x4" } else { "0x3" };
        let alternate = if channels == 1 { "0x8" } else { "0x5" };
        for (mask, accepted) in [
            (None, true),
            (Some(default), true),
            (Some(alternate), false),
            (Some("0x0"), false),
        ] {
            let mask = mask.map(|mask| format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK={mask}"));
            let mut tags: Vec<&[u8]> = vec![b"TITLE=Native source", b"ARTIST=Native artist"];
            if let Some(mask) = &mask {
                tags.push(mask.as_bytes());
            }
            let mut source = flac(&tags, 0);
            source[8..42].copy_from_slice(&original[8..42]);
            let projected_audio = source.len();
            source.extend_from_slice(&original[audio..]);
            assert_eq!(&source[8..42], &original[8..42]);
            assert_eq!(&source[projected_audio..], &original[audio..]);
            let fixture = Fixture::new(&source, "flac");
            let metadata = probe(&fixture.0, &AtomicBool::new(false)).unwrap();
            assert_eq!(metadata.channels, channels);
            assert_eq!(metadata.title, "Native source");
            assert_eq!(metadata.artist, "Native artist");
            let opened = Decoder::open(&fixture.0, Arc::new(AtomicBool::new(false)));
            if !accepted {
                assert!(matches!(
                    opened,
                    Err(crate::decoder_provider::Error {
                        fault: crate::playback::typed_transport::SourceFault::Unsupported,
                        ..
                    })
                ));
                continue;
            }
            let mut decoder = opened.unwrap();
            assert_eq!(decoder.format().total_frames, frames);
            assert_eq!(decoder.format().channels, channels);
            assert!(decoder.total_frames_known());
            let mut cursor = 0;
            let mut output = vec![f32::NAN; 137 * usize::from(channels)];
            loop {
                let count = decoder.read(&mut output).unwrap();
                if count == 0 {
                    break;
                }
                for frame in 0..count {
                    let position = cursor + frame as u64;
                    let integer = if channels == 1 {
                        ((position * 104_729 + (position / 65_521) * 15_485_863) % 65_536) as i32
                            - 32_768
                    } else {
                        ((position * 73) % 60_001) as i32 - 30_000
                    };
                    for channel in 0..usize::from(channels) {
                        let expected =
                            if channel == 0 { integer } else { -integer } as f32 / 32768.0;
                        assert_eq!(
                            output[frame * usize::from(channels) + channel].to_bits(),
                            expected.to_bits()
                        );
                    }
                }
                cursor += count as u64;
            }
            assert_eq!(cursor, frames);
            assert_eq!(decoder.position(), frames);
            assert!(decoder.work().read_calls > 0);
            assert_eq!(decoder.read(&mut output).unwrap(), 0);
            decoder.seek_frame(0).unwrap();
            assert_eq!(decoder.position(), 0);
            assert!(decoder.read(&mut output).unwrap() > 0);
            assert_eq!(
                output[0],
                if channels == 1 {
                    -1.0
                } else {
                    -30_000.0 / 32768.0
                }
            );
            drop(decoder);
            assert_eq!(fs::read(&fixture.0).unwrap(), source);
        }
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}
