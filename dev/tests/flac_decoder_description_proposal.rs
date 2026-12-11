//! Decoder-only omission and metadata-preservation regressions; no endpoint is opened.
use super::provider_pcm;
use super::*;
use crate::metadata::{technical, text};

/// Test-only injected descriptor service. This inspects synthetic headers and
/// exercises Probe/Facts preservation; it neither opens nor qualifies a FLAC
/// decoder or optional runtime. The fixture's explicit layout is stereo.
struct FixtureTechnicalProbe {
    omit_descriptions: bool,
}
impl technical::Probe for FixtureTechnicalProbe {
    fn probe(
        &self,
        source: &crate::import_source::IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<technical::Facts, technical::ProbeError> {
        let map_error = |error| match error {
            MetadataError::Canceled => technical::ProbeError::Canceled,
            MetadataError::Limit(_) => technical::ProbeError::Limit,
            MetadataError::Io(_) => technical::ProbeError::Io,
            _ => technical::ProbeError::Unsupported,
        };
        let mut reader = reader::Reader::open_source(source, cancel).map_err(map_error)?;
        let header = if self.omit_descriptions {
            admission::admit_playback(&mut reader, cancel)
        } else {
            admission::admit(&mut reader, cancel)
        }
        .map_err(map_error)?;
        assert_eq!(
            header.channels, 2,
            "This fixture declares positioned stereo"
        );
        let total = (header.duration_frames != 0).then_some(header.duration_frames);
        if cancel.load(Ordering::Acquire) {
            return Err(technical::ProbeError::Canceled);
        }
        technical::Facts::new(
            source,
            technical::Stream {
                backend: technical::Backend::OptionalFfmpeg,
                container: technical::Container::Flac,
                codec: technical::Codec::Flac,
                profile: 0,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: header.rate,
                channel_mask: 3,
                native: technical::Native::Integer {
                    signed: true,
                    container_bits: 32,
                    valid_bits: header.bits as u8,
                },
                total_kind: if total.is_some() {
                    technical::TotalKind::Declared
                } else {
                    technical::TotalKind::Unknown
                },
                total_frames: total,
                trim: technical::Trim::None,
                timebase_num: 1,
                timebase_den: u64::from(header.rate),
                capability_revision: 1,
                spec_revision: 1,
            },
        )
    }
}

fn selected_source(
    source: &crate::import_source::IdentifiedSource,
    cancel: &AtomicBool,
) -> text::Snapshot {
    let text::ReadOutcome::Complete { snapshot, .. } =
        text::read_source(source, &text::Mapping::defaults(41).unwrap(), cancel)
    else {
        panic!("Synthetic supported carrier must provide a complete selected snapshot")
    };
    snapshot
}

fn project(file: &Fixture, playback: bool) -> (admission::Projection, usize) {
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = if playback {
        admission::admit_playback(&mut reader, &cancel)
    } else {
        admission::admit(&mut reader, &cancel)
    }
    .unwrap();
    (projection, reader.bytes_read)
}

#[test]
fn decoder_descriptions_omitted_while_probe_facts_and_selected_text_survive() {
    let source = flac(
        &[
            "tItLe=Source 曲".as_bytes(),
            b"TITLE=Second",
            "ArTiSt=Artist 音".as_bytes(),
            b"ALBUM=Collection",
            b"YEAR=  ",
            b"dAtE=2024;2024-02-29",
            b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x3",
        ],
        4096,
    );
    let file = Fixture::new(&source, "flac");
    let cancel = AtomicBool::new(false);
    let (import, import_reads) = project(&file, false);
    let (playback, playback_reads) = project(&file, true);
    assert!(import.bytes.len() > 54);
    assert_eq!((playback.bytes.len(), playback.bytes.capacity()), (54, 54));
    assert_eq!(&playback.bytes[..42], &import.bytes[..42]);
    assert_eq!(&playback.bytes[8..42], &source[8..42]);
    assert_eq!(&playback.bytes[42..], b"\x84\0\0\x08\0\0\0\0\0\0\0\0");
    assert_eq!(playback.virtual_len, 54);
    assert_eq!(playback.audio_offset, source.len() as u64);
    assert_eq!(playback.audio_offset, import.audio_offset);
    assert_eq!(playback.audio_len, import.audio_len);
    assert_eq!(playback_reads, import_reads);
    let observation = crate::import_source::identify(&file.0).unwrap();
    let selected = selected_source(&observation, &cancel);
    let import_probe: &dyn technical::Probe = &FixtureTechnicalProbe {
        omit_descriptions: false,
    };
    let decoder_probe: &dyn technical::Probe = &FixtureTechnicalProbe {
        omit_descriptions: true,
    };
    let import_facts = import_probe.probe(&observation, &cancel).unwrap();
    let decoder_facts = decoder_probe.probe(&observation, &cancel).unwrap();
    assert!(import_facts.matches(&observation));
    assert_eq!(decoder_facts, import_facts);
    assert_eq!(
        decoder_facts.stream.fingerprint().unwrap(),
        import_facts.stream.fingerprint().unwrap()
    );
    assert_eq!(import_facts.stream.sample_rate, 44_100);
    assert_eq!(import_facts.stream.channels(), 2);
    assert_eq!(
        import_facts.stream.native,
        technical::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: 16
        }
    );
    assert_eq!(
        import_facts.stream.total_kind,
        technical::TotalKind::Declared
    );
    assert_eq!(import_facts.stream.total_frames, Some(44_100));
    // Policy 3 selects a scalar title with conflict provenance and preserves
    // literal DATE text; it neither joins FFmpeg dictionaries nor normalizes it.
    assert_eq!(
        selected.field(text::FieldId::Title).values[0].text,
        "Source 曲"
    );
    assert!(
        selected.field(text::FieldId::Title).values[0]
            .warnings
            .contains(&text::ValueWarning::ScalarConflict)
    );
    assert_eq!(
        selected.field(text::FieldId::Artist).values[0].text,
        "Artist 音"
    );
    assert_eq!(
        selected.field(text::FieldId::Album).values[0].text,
        "Collection"
    );
    assert_eq!(
        selected.field(text::FieldId::Date).values[0].text,
        "2024;2024-02-29"
    );
    assert!(
        selected.field(text::FieldId::Date).values[0]
            .warnings
            .contains(&text::ValueWarning::InvalidDate)
    );
    assert_eq!(selected_source(&observation, &cancel), selected);
    cancel.store(true, Ordering::Release);
    assert_eq!(
        import_probe.probe(&observation, &cancel),
        Err(technical::ProbeError::Canceled)
    );
    assert_eq!(
        decoder_probe.probe(&observation, &cancel),
        Err(technical::ProbeError::Canceled)
    );
    assert_eq!(fs::read(&file.0).unwrap(), source);
}

#[test]
fn original_projection_cap_still_applies_across_comment_blocks_before_omission() {
    let mut tag = b"TITLE=".to_vec();
    tag.resize(4090, b'x');
    for (last, accepted) in [(b"TITLE=".as_slice(), true), (b"TITLE=x".as_slice(), false)] {
        let mut source = flac(&vec![tag.as_slice(); 16], 0);
        source[42] = 4;
        let mut second = vec![tag.as_slice(); 16];
        second.push(last);
        source.extend_from_slice(&flac(&second, 0)[42..]);
        let file = Fixture::new(&source, "flac");
        let cancel = AtomicBool::new(false);
        for playback in [false, true] {
            let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
            let result = if playback {
                admission::admit_playback(&mut reader, &cancel)
            } else {
                admission::admit(&mut reader, &cancel)
            };
            if accepted {
                let projection = result.unwrap();
                assert_eq!(
                    projection.bytes.len(),
                    if playback { 54 } else { MAX_METADATA_BYTES }
                );
                assert_eq!(projection.bytes.capacity(), projection.bytes.len());
                assert_eq!(projection.audio_offset, source.len() as u64);
            } else {
                assert!(matches!(result, Err(MetadataError::Limit("tag total"))));
            }
        }
        if accepted {
            // The projection cap still applies before omission. Policy 3
            // separately refuses multiple comment blocks without replacement;
            // there is no native joined-field limit or Complete-empty fallback.
            let observation = crate::import_source::identify(&file.0).unwrap();
            assert!(matches!(
                text::read_source(&observation, &text::Mapping::defaults(41).unwrap(), &cancel),
                text::ReadOutcome::Failed {
                    failure: text::ReadFailure::Malformed("multiple Vorbis comment blocks"),
                    ..
                }
            ));
        }
        assert_eq!(fs::read(&file.0).unwrap(), source);
    }
}

#[test]
fn dropped_descriptions_and_ignored_fields_keep_malformed_and_cancel_refusals() {
    let mut sources = vec![
        flac(&[b"TITLE=\xff"], 0),
        flac(&[b"TITLE=bad\0"], 0),
        flac(&[b"COMMENT=\xff"], 0),
        flac(&[b"missing-separator"], 0),
        flac(&vec![b"TITLE=a".as_slice(); MAX_TAGS + 1], 0),
        flac(&[&vec![b'x'; MAX_FIELD_BYTES + 1]], 0),
    ];
    let mut vendor = flac(&[], 0);
    vendor[46..50].copy_from_slice(&1u32.to_le_bytes());
    vendor.insert(50, 0xff);
    vendor[45] += 1;
    sources.push(vendor);
    let mut trailing = flac(&[], 0);
    trailing.push(0);
    trailing[45] += 1;
    sources.push(trailing);
    let mut truncated = flac(&[b"TITLE=valid"], 0);
    truncated.pop();
    sources.push(truncated);
    for source in sources {
        let file = Fixture::new(&source, "flac");
        let cancel = AtomicBool::new(false);
        let mut errors = Vec::new();
        for playback in [false, true] {
            let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
            let result = if playback {
                admission::admit_playback(&mut reader, &cancel)
            } else {
                admission::admit(&mut reader, &cancel)
            };
            let Err(error) = result else {
                panic!("malformed source was admitted")
            };
            errors.push((error.to_string(), reader.bytes_read));
        }
        assert_eq!(errors[0], errors[1]);
        assert_eq!(fs::read(&file.0).unwrap(), source);
    }
    let file = Fixture::new(&flac(&[b"TITLE=valid"], 0), "flac");
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        admission::admit_playback(&mut reader, &cancel),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(reader.bytes_read, 0);
}

#[test]
fn tagged_and_empty_descriptions_keep_independent_pcm_seek_eof_and_unknown_total() {
    use provider_pcm::Decoder;
    use std::sync::Arc;

    if !crate::playback::runtime::get().available() {
        for tagged in [false, true] {
            for unknown in [false, true] {
                let tags: &[&[u8]] = if tagged {
                    &[
                        b"TITLE=Different filename",
                        b"ARTIST=Retained for preparation",
                        b"ALBUM=Collection",
                        b"DATE=2026",
                        b"YEAR=1999",
                    ]
                } else {
                    &[]
                };
                let mut source = flac(tags, 0);
                if unknown {
                    let packed = u64::from_be_bytes(source[18..26].try_into().unwrap())
                        & !((1u64 << 36) - 1);
                    source[18..26].copy_from_slice(&packed.to_be_bytes());
                }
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
                let (projection, _) = project(&fixture, true);
                assert_eq!(projection.duration_frames, if unknown { 0 } else { 44_100 });
                let observation = crate::import_source::identify(&fixture.0).unwrap();
                let selected = selected_source(&observation, &AtomicBool::new(false));
                assert_eq!(
                    selected
                        .field(text::FieldId::Title)
                        .values
                        .first()
                        .map(|v| v.text.as_str()),
                    tagged.then_some("Different filename")
                );
                assert_eq!(fs::read(&fixture.0).unwrap(), source);
            }
        }
        println!(
            "Default absent-runtime FLAC description/total gate passed; optional-present independent PCM/seek branch was not executed"
        );
        return;
    }

    let original_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/research/results/deterministic.flac");
    let original = fs::read(&original_path).unwrap();
    let mut audio = 4;
    loop {
        let last = original[audio] & 128 != 0;
        let size = u32::from_be_bytes([
            0,
            original[audio + 1],
            original[audio + 2],
            original[audio + 3],
        ]) as usize;
        audio += 4 + size;
        assert!(audio <= original.len());
        if last {
            break;
        }
    }
    for tagged in [false, true] {
        for unknown in [false, true] {
            let tags: &[&[u8]] = if tagged {
                &[
                    b"TITLE=Different filename",
                    b"ARTIST=Retained for preparation",
                    b"ALBUM=Collection",
                    b"DATE=2026",
                    b"YEAR=1999",
                ]
            } else {
                &[]
            };
            let mut source = flac(tags, 0);
            source[8..42].copy_from_slice(&original[8..42]);
            if unknown {
                let packed =
                    u64::from_be_bytes(source[18..26].try_into().unwrap()) & !((1u64 << 36) - 1);
                source[18..26].copy_from_slice(&packed.to_be_bytes());
            }
            let physical_audio = source.len();
            source.extend_from_slice(&original[audio..]);
            assert_eq!(&source[physical_audio..], &original[audio..]);
            let fixture = Fixture::new(&source, "flac");
            let flag = Arc::new(AtomicBool::new(false));
            let opened = Decoder::open(&fixture.0, flag.clone());
            let mut decoder = opened.unwrap();
            assert_eq!(decoder.format().channels, 2);
            assert_eq!(decoder.total_frames_known(), !unknown);
            let mut output = vec![f32::NAN; 137 * 2];
            let mut cursor = 0;
            loop {
                let count = decoder.read(&mut output).unwrap();
                if count == 0 {
                    break;
                }
                for frame in 0..count {
                    let integer = (((cursor + frame as u64) * 73) % 60_001) as i32 - 30_000;
                    assert_eq!(
                        output[frame * 2].to_bits(),
                        (integer as f32 / 32768.0).to_bits()
                    );
                    assert_eq!(
                        output[frame * 2 + 1].to_bits(),
                        (-integer as f32 / 32768.0).to_bits()
                    );
                }
                cursor += count as u64;
            }
            assert_eq!(cursor, 44_100);
            assert!(decoder.total_frames_known());
            assert_eq!(decoder.format().total_frames, 44_100);
            assert_eq!(decoder.read(&mut output).unwrap(), 0);
            for target in [0, 1, 22_050, 44_099, 44_100] {
                decoder.seek_frame(target).unwrap();
                assert_eq!(decoder.position(), target);
                let count = decoder.read(&mut output).unwrap();
                assert_eq!(count == 0, target == 44_100);
                for frame in 0..count {
                    let integer = (((target + frame as u64) * 73) % 60_001) as i32 - 30_000;
                    assert_eq!(
                        output[frame * 2].to_bits(),
                        (integer as f32 / 32768.0).to_bits()
                    );
                    assert_eq!(
                        output[frame * 2 + 1].to_bits(),
                        (-integer as f32 / 32768.0).to_bits()
                    );
                }
            }
            let before = decoder.work();
            flag.store(true, Ordering::Release);
            assert!(matches!(
                decoder.read(&mut output),
                Err(crate::playback::typed_transport::SourceFault::Canceled)
            ));
            assert_eq!(decoder.work().read_calls, before.read_calls);
            drop(decoder);
            assert_eq!(fs::read(&fixture.0).unwrap(), source);
        }
    }
    assert_eq!(fs::read(&original_path).unwrap(), original);
}
