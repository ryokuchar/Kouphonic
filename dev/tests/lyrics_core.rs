use kouphonic::{
    lyrics::{
        embedded::{self, Input},
        parser::*,
        selection::*,
        state::*,
    },
    lyrics_contract::*,
    query::TrackId,
};

fn embedded_origin(kind: EmbeddedKind, ordinal: u32) -> Origin {
    Origin::Embedded {
        kind,
        ordinal,
        language: Some(*b"eng"),
        description: "fixture".into(),
    }
}
fn document(incarnation: u64) -> DocumentIdentity {
    DocumentIdentity {
        track: TrackId::new(7).unwrap(),
        source_session: 11,
        incarnation,
    }
}
fn transport(generation: u64) -> Transport {
    Transport {
        document: document(1),
        generation,
        output_epoch: generation + 20,
        request_id: generation + 40,
    }
}
fn clock(t: Transport, ms: u64) -> Clock {
    Clock {
        transport: t,
        source_sample_rate: 1000,
        played_position_frames: ms,
        clock_available: true,
    }
}

#[test]
fn positive_and_negative_offset_independent_oracles() {
    assert_eq!(
        parse("[00:10]A\n[offset:+1000]").unwrap().cues[0].effective_ms,
        9000
    );
    assert_eq!(
        parse("[offset:-1000]\n[00:10]A").unwrap().cues[0].effective_ms,
        11000
    );
}
#[test]
fn last_valid_offset_is_global_and_malformed_headers_remain_untimed() {
    let d=parse("[offset:100]\n[00:10]A\n[offset: \t+1000 \t]\n[offset:600001]\n[offset:999999999999999999999999]\n[offset:--1]").unwrap();
    assert_eq!(d.offset_ms, 1000);
    assert_eq!(d.cues[0].effective_ms, 9000);
    assert_eq!(d.rows.len(), 4);
    assert!(d.rows[1].text.starts_with("[offset:600001]"));
    assert_eq!(
        parse("[offset:-600000]\n[00:00]A").unwrap().cues[0].effective_ms,
        600000
    );
    assert_eq!(
        parse("[offset:600000]\n[00:10]A").unwrap().cues[0].effective_ms,
        0
    );
    assert!(timestamp_ms("999999999999999999999999:00").is_none());
    assert!(effective_time_ms(i64::MAX as u64, -1).is_none());
}
#[test]
fn repeated_equal_and_clamped_times_keep_source_order_and_ids() {
    let d = parse("[00:02][00:01]first\n[00:01]second\n[00:00.5]third\n[offset:1000]").unwrap();
    assert_eq!(
        d.groups
            .iter()
            .map(|g| (g.effective_ms, g.cue_count))
            .collect::<Vec<_>>(),
        vec![(0, 3), (1000, 1)]
    );
    assert_eq!(
        d.cues.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![1, 2, 3, 0]
    );
    assert_eq!(d.cue(0).unwrap().effective_ms, 1000);
    assert_eq!(d.active_group(0), Some(0));
    assert_eq!(d.active_group(1000), Some(1));
}
#[test]
fn grammar_unicode_blanks_mixed_and_word_markers() {
    let d=parse("[ar:Fixture]\n\n  untimed 世界 \n \t[01:02.3][01:02.34] <01:02.345>歌<bad>\n[01:62]bad\n[01:02.1234]bad").unwrap();
    assert_eq!(d.rows[0].text, "");
    assert_eq!(d.rows[1].text, "  untimed 世界 ");
    assert_eq!(d.rows[2].text, " 歌<bad>");
    assert_eq!(d.cues.len(), 2);
    assert_eq!(d.cues[0].raw_ms, 62300);
    assert_eq!(d.cues[1].raw_ms, 62340);
    assert_eq!(timestamp_ms("01:02"), Some(62000));
    assert_eq!(timestamp_ms("01:02.123"), Some(62123));
    assert!(timestamp_ms("1:02").is_none());
    assert!(timestamp_ms("01:02.").is_none());
}
#[test]
fn timestamps_headers_and_word_markers_alone_cannot_win() {
    for text in [
        "",
        " \n\t",
        "[ar:Fixture]\n[ti:fixture]",
        "[00:01]\n[00:02] <00:02.1>",
        "[offset:+1000]",
        "[00:01][ar:Fixture]",
    ] {
        let d = parse(text).unwrap();
        assert!(!d.eligible, "{text:?}");
        assert!(!d.synchronized);
    }
    let mixed = parse("[00:01]\nplain").unwrap();
    assert!(mixed.eligible);
    assert!(!mixed.synchronized);
}
#[test]
fn parser_limits_do_not_truncate_or_panic() {
    assert_eq!(
        parse(&"a".repeat(MAX_DOCUMENT_BYTES + 1)).unwrap_err(),
        ParseError::DocumentLimit
    );
    assert_eq!(
        parse(&"x".repeat(MAX_LINE_BYTES + 1)).unwrap_err(),
        ParseError::LineLimit
    );
    assert_eq!(
        parse(&"\n".repeat(MAX_ROWS)).unwrap_err(),
        ParseError::RowLimit
    );
    let row = "[00:00]".repeat(1024) + "x\n";
    assert_eq!(parse(&row.repeat(5)).unwrap_err(), ParseError::CueLimit);
    assert_eq!(parse("x\0y").unwrap_err(), ParseError::InvalidText);
    let d = parse(&("[00:01]".to_owned() + &"界".repeat(2700))).unwrap();
    assert!(d.retained_capacity_bytes() < MAX_RETAINED_BYTES);
}
#[test]
fn dense_word_markers_preserve_literal_unicode_and_empty_rows() {
    for suffix in ["", "a", "世界🎵", "<bad>", "<<00:02>>", "<unfinished"] {
        let input = "<00:01>".repeat(1100) + suffix;
        let d = parse(&input).unwrap();
        assert_eq!(d.rows[0].text, suffix.replace("<00:02>", ""));
        if suffix.is_empty() {
            assert_eq!(d.rows[0].text.capacity(), 0);
            assert!(!d.eligible);
        }
    }
}

#[test]
fn repeated_clock_intervals_boundaries_and_backward_ack_follow_exact_time() {
    // Two occurrences per row reach the cue limit without reaching the row limit.
    let input: String = (0..MAX_ROWS)
        .map(|n| {
            let a = n * 2 + 1;
            let b = a + 1;
            format!("[{:02}:{:02}][{:02}:{:02}]x", a / 60, a % 60, b / 60, b % 60)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let d = parse(&input).unwrap();
    assert_eq!(d.groups.len(), MAX_CUES);
    let mut s = FollowState::new(document(1));
    assert!(s.admit_transport(transport(1), Mode::Running));
    for group in [0, 1, 100, MAX_CUES - 1] {
        let start = d.groups[group].effective_ms;
        for ms in [start - 1, start, start, start + 1, start + 999] {
            assert!(s.observe_clock(&d, clock(transport(1), ms)));
            assert_eq!(s.active_group, d.active_group(ms));
        }
    }
    let last = s.active_group;
    for (frames, rate) in [(0, 0), (u64::MAX, 1)] {
        let mut invalid = clock(transport(1), frames);
        invalid.source_sample_rate = rate;
        assert!(!s.observe_clock(&d, invalid));
        assert_eq!(s.active_group, last);
    }
    assert!(s.admit_transport(transport(2), Mode::Paused(AckKind::PausedSeek)));
    for ms in [4096000, 999, 1000, 1999, 2000, 0] {
        assert!(s.observe_ack(&d, PositionAck {
            transport: transport(2),
            kind: AckKind::PausedSeek,
            frames: ms,
            source_sample_rate: 1000,
        }));
        assert_eq!(s.active_group, d.active_group(ms));
    }
    assert!(s.admit_transport(transport(3), Mode::Running));
    let mut fractional = clock(transport(3), 44099);
    fractional.source_sample_rate = 44100;
    assert!(s.observe_clock(&d, fractional));
    assert_eq!(s.active_group, None);
    fractional.played_position_frames += 1;
    assert!(s.observe_clock(&d, fractional));
    assert_eq!(s.active_group, Some(0));
}
#[test]
fn synchronized_later_keys_and_uslt_occurrences_beat_earlier_plain() {
    for (first, later) in [
        (
            EmbeddedKind::VorbisLyrics,
            EmbeddedKind::VorbisUnsyncedLyrics,
        ),
        (EmbeddedKind::Id3Uslt, EmbeddedKind::Id3Uslt),
        (EmbeddedKind::Mp4Lyrics, EmbeddedKind::Mp4FreeformLyrics),
    ] {
        let mut s = Selector::default();
        s.consider(embedded_origin(first, 0), "plain").unwrap();
        s.consider(embedded_origin(later, 1), "[00:01]later")
            .unwrap();
        assert_eq!(
            s.finish().selected.unwrap().origin,
            embedded_origin(later, 1)
        );
    }
}
#[test]
fn source_tier_precedes_synchronization_and_ties_keep_fixed_order() {
    let kinds = [
        EmbeddedKind::VorbisLyrics,
        EmbeddedKind::Id3Uslt,
        EmbeddedKind::ApeLyrics,
        EmbeddedKind::Mp4Lyrics,
    ];
    let mut s = Selector::default();
    for kind in kinds {
        s.consider(embedded_origin(kind, 0), "plain").unwrap();
    }
    s.consider(Origin::Lrc, "plain sidecar").unwrap();
    s.consider(Origin::Txt, "[00:01]txt sync").unwrap();
    assert_eq!(
        s.finish().selected.unwrap().origin,
        embedded_origin(EmbeddedKind::VorbisLyrics, 0),
    );
    let mut s = Selector::default();
    s.consider(Origin::Lrc, "plain sidecar").unwrap();
    s.consider(Origin::Txt, "[00:01]txt sync").unwrap();
    assert_eq!(s.finish().selected.unwrap().origin, Origin::Txt);
    let mut s = Selector::default();
    s.consider(Origin::Txt, "[00:01]txt").unwrap();
    s.consider(Origin::Lrc, "[00:01]lrc").unwrap();
    for kind in kinds.into_iter().rev() {
        s.consider(embedded_origin(kind, 0), "[00:01]sync").unwrap();
    }
    s.consider(
        embedded_origin(EmbeddedKind::VorbisLyrics, 1),
        "[00:01]later",
    )
    .unwrap();
    assert_eq!(
        s.finish().selected.unwrap().origin,
        embedded_origin(EmbeddedKind::VorbisLyrics, 0)
    );
}
#[test]
fn aggregate_candidate_read_decode_limits_qualify_fallback() {
    let mut s = Selector::default();
    s.consider(Origin::Lrc, "plain fallback").unwrap();
    for ordinal in 0..MAX_EMBEDDED_CANDIDATES {
        s.consider(embedded_origin(EmbeddedKind::Id3Uslt, ordinal as u32), "")
            .unwrap();
    }
    assert_eq!(
        s.consider(
            embedded_origin(EmbeddedKind::Id3Uslt, 128),
            "[00:01]hidden sync"
        ),
        Err(Issue::Limit)
    );
    assert!(s.finish().qualified_fallback());
    let mut s = Selector::default();
    assert!(s.charge_read(MAX_SOURCE_READ_BYTES).is_ok());
    assert_eq!(s.charge_read(1), Err(Issue::Limit));
    assert!(!s.finish().definitive_absence());
    let text = ("a".repeat(8191) + "\n").repeat(15);
    let mut s = Selector::default();
    for n in 0..8 {
        s.consider(embedded_origin(EmbeddedKind::Id3Uslt, n), &text)
            .unwrap();
    }
    assert_eq!(
        s.consider(embedded_origin(EmbeddedKind::Id3Uslt, 8), &text),
        Err(Issue::Limit)
    );
    let result = s.finish();
    assert!(result.qualified_fallback());
    assert!(result.work.decoded_bytes <= MAX_DECODED_WORK_BYTES);
}
#[test]
fn strict_sidecar_unicode_and_no_legacy_encoding_guess() {
    assert_eq!(
        decode_sidecar(b"\xef\xbb\xbf[00:01]text").unwrap(),
        "[00:01]text"
    );
    for little in [true, false] {
        let mut b = if little {
            vec![255, 254]
        } else {
            vec![254, 255]
        };
        for unit in "[00:01]世界 🎵".encode_utf16() {
            b.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        assert_eq!(decode_sidecar(&b).unwrap(), "[00:01]世界 🎵");
    }
    assert_eq!(decode_sidecar(&[0xe9]), Err(Issue::Unsupported));
    assert_eq!(decode_sidecar(&[255, 254, 0]), Err(Issue::Malformed));
    assert_eq!(decode_sidecar(&[255, 254, 0, 0xd8]), Err(Issue::Malformed));
}

struct Memory {
    bytes: Vec<u8>,
    reads: usize,
}
impl Input for Memory {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read(&mut self, at: u64, b: &mut [u8]) -> Result<(), Issue> {
        self.reads += b.len();
        let source = self
            .bytes
            .get(at as usize..at as usize + b.len())
            .ok_or(Issue::Malformed)?;
        b.copy_from_slice(source);
        Ok(())
    }
}
fn scan(b: Vec<u8>) -> Selection {
    let mut input = Memory { bytes: b, reads: 0 };
    let mut s = Selector::default();
    embedded::scan(&mut input, &mut s);
    let result = s.finish();
    assert_eq!(result.work.source_read_bytes, input.reads);
    result
}
fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}
fn id3(occurrences: &[(&[u8; 3], &str, &str)]) -> Vec<u8> {
    let mut frames = Vec::new();
    for (language, description, text) in occurrences {
        let mut payload = vec![3];
        payload.extend_from_slice(*language);
        payload.extend(description.as_bytes());
        payload.push(0);
        payload.extend(text.as_bytes());
        frames.extend(b"USLT");
        frames.extend(sync(payload.len()));
        frames.extend([0, 0]);
        frames.extend(payload);
    }
    let mut b = b"ID3\x04\0\0".to_vec();
    b.extend(sync(frames.len()));
    b.extend(frames);
    b.extend([0; 16]);
    b
}
fn comments(items: &[(&str, &str)]) -> Vec<u8> {
    let mut b = 0u32.to_le_bytes().to_vec();
    b.extend((items.len() as u32).to_le_bytes());
    for (k, v) in items {
        let text = format!("{k}={v}");
        b.extend((text.len() as u32).to_le_bytes());
        b.extend(text.as_bytes());
    }
    b
}
fn flac(c: Vec<u8>) -> Vec<u8> {
    let mut b = b"fLaC\0\0\0\x22".to_vec();
    b.extend([0; 34]);
    b.push(0x84);
    b.extend(&(c.len() as u32).to_be_bytes()[1..]);
    b.extend(c);
    b
}
fn atom(kind: &[u8; 4], body: Vec<u8>) -> Vec<u8> {
    let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(body);
    b
}
fn recorded(name: &str, bytes: Vec<u8>) -> Vec<u8> {
    if let Some(root) = std::env::var_os("KOUPHONIC_LYRICS_FIXTURE_OUTPUT") {
        use std::io::Write;
        let root = std::path::PathBuf::from(root).canonicalize().unwrap();
        let executable = std::env::current_exe().unwrap();
        let base = executable.parent().unwrap().canonicalize().unwrap();
        assert!(root.starts_with(base));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(name))
            .unwrap();
        file.write_all(&bytes).unwrap();
    }
    bytes
}
#[test]
fn generated_flac_and_id3_preserve_occurrences_and_sync_ranking() {
    let result = scan(recorded(
        "vorbis.flac",
        flac(comments(&[
            ("LYRICS", "plain"),
            ("UNSYNCEDLYRICS", "[00:01]sync"),
        ])),
    ));
    assert!(result.diagnostics.complete());
    assert!(matches!(
        result.selected.unwrap().origin,
        Origin::Embedded {
            kind: EmbeddedKind::VorbisUnsyncedLyrics,
            ..
        }
    ));
    let result = scan(recorded(
        "uslt.mp3",
        id3(&[
            (b"eng", "first", "plain"),
            (b"jpn", "second", "[00:02]同期"),
        ]),
    ));
    assert!(result.diagnostics.complete());
    let selected = result.selected.unwrap();
    assert_eq!(
        selected.origin,
        Origin::Embedded {
            kind: EmbeddedKind::Id3Uslt,
            ordinal: 1,
            language: Some(*b"jpn"),
            description: "second".into()
        }
    );
}
#[test]
fn generated_riff_aiff_ape_and_mp4_native_lyric_inputs() {
    for big in [true, false] {
        let tag = id3(&[(b"eng", "", "[00:01]embedded")]);
        let mut chunk = b"ID3 ".to_vec();
        chunk.extend(if big {
            (tag.len() as u32).to_be_bytes()
        } else {
            (tag.len() as u32).to_le_bytes()
        });
        chunk.extend(tag);
        if chunk.len() % 2 == 1 {
            chunk.push(0);
        }
        let mut b = if big {
            b"FORM".to_vec()
        } else {
            b"RIFF".to_vec()
        };
        b.extend(if big {
            ((chunk.len() + 4) as u32).to_be_bytes()
        } else {
            ((chunk.len() + 4) as u32).to_le_bytes()
        });
        b.extend(if big { b"AIFF" } else { b"WAVE" });
        b.extend(chunk);
        assert!(
            scan(recorded(
                if big { "embedded.aiff" } else { "embedded.wav" },
                b
            ))
            .selected
            .unwrap()
            .document
            .synchronized
        );
    }
    let value = b"[00:01]ape";
    let mut items = (value.len() as u32).to_le_bytes().to_vec();
    items.extend(0u32.to_le_bytes());
    items.extend(b"LYRICS\0");
    items.extend(value);
    let mut b = b"wvpk".to_vec();
    b.extend([0; 28]);
    b.extend(&items);
    b.extend(b"APETAGEX");
    b.extend(2000u32.to_le_bytes());
    b.extend(((items.len() + 32) as u32).to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend([0; 12]);
    let result = scan(recorded("lyrics.wv", b));
    assert!(result.diagnostics.complete());
    assert!(result.selected.unwrap().document.synchronized);
    let mut data = 1u32.to_be_bytes().to_vec();
    data.extend([0; 4]);
    data.extend(b"[00:01]mp4");
    let item = atom(&[0xa9, b'l', b'y', b'r'], atom(b"data", data));
    let ilst = atom(b"ilst", item);
    let mut meta = vec![0; 4];
    meta.extend(ilst);
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0".to_vec());
    b.extend(atom(b"moov", atom(b"udta", atom(b"meta", meta))));
    let result = scan(recorded("lyrics.m4a", b));
    assert!(result.diagnostics.complete());
    assert!(result.selected.unwrap().document.synchronized);
}

fn l3_tag(unrelated_frames: usize, lyrics: &[&str]) -> Vec<u8> {
    let mut frames = Vec::new();
    for index in 0..unrelated_frames {
        frames.extend([b"TIT2", b"TPE1", b"TALB"][index % 3]);
        frames.extend(sync(5));
        frames.extend([0, 0, 3]);
        frames.extend(b"text");
    }
    for (index, lyric) in lyrics.iter().enumerate() {
        let mut payload = b"\x03eng".to_vec();
        payload.extend(format!("occurrence {index}").as_bytes());
        payload.push(0);
        payload.extend(lyric.as_bytes());
        frames.extend(b"USLT");
        frames.extend(sync(payload.len()));
        frames.extend([0, 0]);
        frames.extend(payload);
    }
    let mut tag = b"ID3\x04\0\0".to_vec();
    tag.extend(sync(frames.len()));
    tag.extend(frames);
    tag
}
fn l3_container(big: bool, tags: &[Vec<u8>]) -> Vec<u8> {
    let mut chunks = Vec::new();
    for tag in tags {
        chunks.extend(b"ID3 ");
        chunks.extend(if big {
            (tag.len() as u32).to_be_bytes()
        } else {
            (tag.len() as u32).to_le_bytes()
        });
        chunks.extend(tag);
        if tag.len() % 2 == 1 {
            chunks.push(0);
        }
    }
    let mut bytes = if big {
        b"FORM".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    bytes.extend(if big {
        ((chunks.len() + 4) as u32).to_be_bytes()
    } else {
        ((chunks.len() + 4) as u32).to_le_bytes()
    });
    bytes.extend(if big { b"AIFF" } else { b"WAVE" });
    bytes.extend(chunks);
    bytes
}
fn l3_ordinal(selection: &Selection) -> u32 {
    match &selection.selected.as_ref().unwrap().origin {
        Origin::Embedded {
            kind: EmbeddedKind::Id3Uslt,
            ordinal,
            ..
        } => *ordinal,
        other => panic!("Unexpected lyric origin: {other:?}"),
    }
}

#[test]
fn l3_id3_physical_order_across_chunks_ignores_unrelated_frames() {
    for big in [false, true] {
        for unrelated in [0, 1, 3] {
            let result = scan(l3_container(
                big,
                &[
                    l3_tag(unrelated, &["[00:01]Earlier physical lyric"]),
                    l3_tag(0, &["[00:02]Later physical lyric"]),
                ],
            ));
            assert!(result.diagnostics.complete());
            assert_eq!(result.work.embedded_candidates, 2);
            assert_eq!(
                result.selected.as_ref().unwrap().document.rows[0].text,
                "Earlier physical lyric"
            );
            assert_eq!(l3_ordinal(&result), unrelated as u32);
        }
    }
}

#[test]
fn l3_id3_sync_class_and_frame_order_span_multiple_chunks() {
    for big in [false, true] {
        let result = scan(l3_container(
            big,
            &[
                l3_tag(0, &["plain first chunk"]),
                l3_tag(
                    3,
                    &[
                        "plain second chunk",
                        "[00:02]First synchronized",
                        "[00:03]Later same tag",
                    ],
                ),
                l3_tag(0, &["[00:04]Later final chunk"]),
            ],
        ));
        assert!(result.diagnostics.complete());
        assert_eq!(
            result.selected.as_ref().unwrap().document.rows[0].text,
            "First synchronized"
        );
        assert_eq!(l3_ordinal(&result), 5);
        let result = scan(l3_container(
            big,
            &[l3_tag(3, &["Earlier plain"]), l3_tag(0, &["Later plain"])],
        ));
        assert!(result.diagnostics.complete());
        assert_eq!(
            result.selected.as_ref().unwrap().document.rows[0].text,
            "Earlier plain"
        );
        let result = scan(l3_container(
            big,
            &[
                l3_tag(1, &["[00:04]Earlier in source"]),
                l3_tag(0, &["[00:01]Earlier timestamp"]),
            ],
        ));
        assert!(result.diagnostics.complete());
        assert_eq!(
            result.selected.as_ref().unwrap().document.rows[0].text,
            "Earlier in source"
        );
    }
}

#[test]
fn l3_id3_later_chunk_failure_and_bounds_preserve_qualified_candidate() {
    for big in [false, true] {
        let first = l3_tag(1, &["[00:01]Prior candidate"]);
        let mut truncated = l3_tag(0, &["[00:02]Truncated"]);
        truncated.pop();
        let mut transformed = l3_tag(0, &["[00:02]Unsupported"]);
        transformed[19] = 1;
        let mut malformed = l3_tag(0, &["[00:02]Bad UTF8"]);
        *malformed.last_mut().unwrap() = 255;
        for (later, issue) in [
            (truncated, Issue::Malformed),
            (transformed, Issue::Unsupported),
            (malformed, Issue::Malformed),
            (l3_tag(4096, &[]), Issue::Limit),
        ] {
            let result = scan(l3_container(big, &[first.clone(), later]));
            assert!(result.qualified_fallback());
            assert!(result.diagnostics.contains(issue));
            assert_eq!(
                result.selected.as_ref().unwrap().document.rows[0].text,
                "Prior candidate"
            );
        }
        let result = scan(l3_container(
            big,
            &[
                l3_tag(1, &vec!["[00:01]First"; 64]),
                l3_tag(0, &vec!["[00:02]Later"; 65]),
            ],
        ));
        assert!(result.qualified_fallback());
        assert!(result.diagnostics.contains(Issue::Limit));
        assert_eq!(result.work.embedded_candidates, MAX_EMBEDDED_CANDIDATES);
        assert!(result.work.source_read_bytes <= MAX_SOURCE_READ_BYTES);
        assert!(result.work.decoded_bytes <= MAX_DECODED_WORK_BYTES);
        assert_eq!(
            result.selected.as_ref().unwrap().document.rows[0].text,
            "First"
        );
    }
}

fn ogg_page(serial: u32, seq: u32, flags: u8, packets: &[Vec<u8>]) -> Vec<u8> {
    let mut b = b"OggS\0".to_vec();
    b.push(flags);
    b.extend([0; 8]);
    b.extend(serial.to_le_bytes());
    b.extend(seq.to_le_bytes());
    b.extend([0; 4]);
    let mut lace = Vec::new();
    let mut body: Vec<u8> = Vec::new();
    for packet in packets {
        let mut rest = packet.as_slice();
        while rest.len() >= 255 {
            lace.push(255);
            body.extend(&rest[..255]);
            rest = &rest[255..];
        }
        lace.push(rest.len() as u8);
        body.extend(rest);
    }
    b.push(lace.len() as u8);
    b.extend(lace);
    b.extend(body);
    let crc = embedded::ogg_crc(&b);
    b[22..26].copy_from_slice(&crc.to_le_bytes());
    b
}
fn ogg_ident(opus: bool) -> Vec<u8> {
    if opus {
        let mut b = b"OpusHead\x01\x02\0\0".to_vec();
        b.extend(48000u32.to_le_bytes());
        b.extend([0; 3]);
        b
    } else {
        let mut b = b"\x01vorbis".to_vec();
        b.extend([0; 4]);
        b.push(2);
        b.extend(48000u32.to_le_bytes());
        b.extend([0; 12]);
        b.extend([0x86, 1]);
        b
    }
}
fn ogg_comment(opus: bool) -> Vec<u8> {
    let mut b = if opus {
        b"OpusTags".to_vec()
    } else {
        b"\x03vorbis".to_vec()
    };
    b.extend(comments(&[("LYRICS", "[00:01]ogg")]));
    if !opus {
        b.push(1);
    }
    b
}
fn ogg_file(opus: bool) -> Vec<u8> {
    let mut b = ogg_page(1, 0, 2, &[ogg_ident(opus), ogg_comment(opus)]);
    b.extend(ogg_page(1, 1, 4, &[]));
    b
}
#[test]
fn generated_ogg_vorbis_and_opus_comment_packets() {
    for opus in [false, true] {
        let result = scan(recorded(
            if opus { "lyrics.opus" } else { "lyrics.ogg" },
            ogg_file(opus),
        ));
        assert!(result.diagnostics.complete());
        assert!(result.selected.unwrap().document.synchronized);
    }
}
#[test]
fn early_e2_ogg_requires_matching_family_framing_and_single_completed_stream() {
    for opus in [false, true] {
        let valid = ogg_file(opus);
        let header = ogg_page(1, 0, 2, &[ogg_ident(opus), ogg_comment(opus)]);
        for broken in [
            header.clone(),
            {
                let mut b = valid.clone();
                b.extend(ogg_page(2, 0, 2, &[ogg_ident(opus)]));
                b
            },
            {
                let mut b = header.clone();
                b.extend(ogg_page(2, 1, 4, &[]));
                b
            },
            {
                let mut b = valid.clone();
                b.pop();
                b
            },
        ] {
            let result = scan(broken);
            assert!(!result.diagnostics.complete());
            assert!(!result.definitive_absence());
        }
        let wrong = ogg_page(1, 0, 6, &[ogg_ident(opus), ogg_comment(!opus)]);
        let result = scan(wrong);
        assert!(!result.diagnostics.complete());
        assert!(result.selected.is_none());
        let no_bos = ogg_page(1, 0, 4, &[ogg_ident(opus), ogg_comment(opus)]);
        assert!(!scan(no_bos).diagnostics.complete());
    }
    for suffix in [vec![], vec![0], vec![1, 0]] {
        let mut comment = b"\x03vorbis".to_vec();
        comment.extend(comments(&[("LYRICS", "[00:01]text")]));
        comment.extend(suffix);
        let result = scan(ogg_page(1, 0, 6, &[ogg_ident(false), comment]));
        assert!(!result.diagnostics.complete());
    }
}
#[test]
fn early_e1_mp4_meta_handler_fullbox_and_text_locale_are_admitted_before_candidates() {
    fn envelope(handler: Option<&[u8; 4]>, after: bool, flags: [u8; 4], locale: u32) -> Vec<u8> {
        let mut data = 1u32.to_be_bytes().to_vec();
        data.extend(locale.to_be_bytes());
        data.extend(b"[00:01]text");
        let ilst = atom(
            b"ilst",
            atom(&[0xa9, b'l', b'y', b'r'], atom(b"data", data)),
        );
        let hdlr = handler
            .map(|h| {
                let mut b = vec![0; 8];
                b.extend(h);
                atom(b"hdlr", b)
            })
            .unwrap_or_default();
        let mut meta = flags.to_vec();
        if !after {
            meta.extend(&hdlr);
        }
        meta.extend(ilst);
        if after {
            meta.extend(hdlr);
        }
        let mut b = atom(b"ftyp", b"M4A \0\0\0\0".to_vec());
        b.extend(atom(b"moov", atom(b"udta", atom(b"meta", meta))));
        b
    }
    for after in [false, true] {
        for handler in [None, Some(b"mdir")] {
            let result = scan(envelope(handler, after, [0; 4], 0));
            assert!(result.diagnostics.complete());
            assert!(result.selected.unwrap().document.synchronized);
        }
        let result = scan(envelope(Some(b"mdta"), after, [0; 4], 0));
        assert!(result.diagnostics.contains(Issue::Unsupported));
        assert!(result.selected.is_none());
    }
    for flags in [[1, 0, 0, 0], [0, 0, 0, 1]] {
        let result = scan(envelope(Some(b"mdir"), false, flags, 0));
        assert!(result.diagnostics.contains(Issue::Unsupported));
        assert!(result.selected.is_none());
    }
    let result = scan(envelope(None, false, [0; 4], 1));
    assert!(result.diagnostics.contains(Issue::Unsupported));
    assert!(result.selected.is_none());
}

#[test]
fn malformed_embedded_payload_is_qualified_and_never_definitive_absence() {
    let mut b = flac(comments(&[("LYRICS", "plain")]));
    b[42] = 4; // remove last-block marker, force incomplete next envelope
    let result = scan(b);
    assert!(result.qualified_fallback());
    let mut b = id3(&[(b"eng", "", "plain")]);
    b[5] = 0x80;
    let result = scan(b);
    assert!(!result.definitive_absence());
    assert!(result.diagnostics.contains(Issue::Unsupported));
}
#[test]
fn fake_time_pause_seek_active_click_resume_without_document_reload() {
    let d = parse("[00:01]one\n[00:02]two\n[00:03]three").unwrap();
    let mut state = FollowState::new(document(1));
    assert!(state.admit_transport(transport(1), Mode::Running));
    assert!(state.observe_clock(&d, clock(transport(1), 2200)));
    assert_eq!(state.active_group, Some(1));
    let held = state.action(&d, 1).unwrap();
    assert!(state.admit_transport(transport(2), Mode::Paused(AckKind::Pause)));
    assert!(!state.validate_action(&d, held));
    assert!(state.observe_ack(
        &d,
        PositionAck {
            transport: transport(2),
            kind: AckKind::Pause,
            frames: 2200,
            source_sample_rate: 1000
        }
    ));
    let action = state.action(&d, 1).unwrap();
    assert_eq!(action.effective_ms, 2000);
    assert!(state.validate_action(&d, action));
    assert!(state.admit_transport(transport(3), Mode::PendingSeek));
    assert!(!state.observe_clock(&d, clock(transport(2), 3100)));
    assert_eq!(state.active_group, Some(1));
    assert!(state.seeking());
    assert!(!state.validate_action(&d, action));
    assert!(state.admit_transport(transport(3), Mode::Paused(AckKind::PausedSeek)));
    assert!(state.observe_ack(
        &d,
        PositionAck {
            transport: transport(3),
            kind: AckKind::PausedSeek,
            frames: 2000,
            source_sample_rate: 1000
        }
    ));
    assert_eq!(state.basis, Some(PositionBasis::AcknowledgedPausedSeek));
    assert!(state.action(&d, 1).is_some());
    let same_active = state.action(&d, 1).unwrap();
    assert!(state.validate_action(&d, same_active));
    assert_eq!(same_active.effective_ms, 2000);
    assert!(state.admit_transport(transport(4), Mode::Running));
    assert!(state.observe_clock(&d, clock(transport(4), 2100)));
}
#[test]
fn click_and_display_share_offset_once_and_click_keeps_scroll_suspension() {
    let d = parse("[offset:+1000]\n[00:10]one").unwrap();
    let mut s = FollowState::new(document(1));
    s.admit_transport(transport(1), Mode::Running);
    s.manual_scroll(1000, 5);
    let action = s.action(&d, 0).unwrap();
    assert_eq!(action.effective_ms, 9000);
    assert_eq!(action.effective_ms, d.groups[0].effective_ms);
    assert!(s.validate_action(&d, action));
    let mut forged = action;
    forged.effective_ms = 8000;
    assert!(!s.validate_action(&d, forged));
    assert_eq!(s.deadline_ms(), Some(6000));
}
#[test]
fn initial_missing_pending_and_old_epoch_clocks_cannot_advance() {
    let d = parse("[00:00]zero\n[00:10]ten").unwrap();
    let mut s = FollowState::new(document(1));
    s.admit_transport(transport(1), Mode::Running);
    let mut c = clock(transport(1), 10000);
    c.clock_available = false;
    assert!(!s.observe_clock(&d, c));
    assert_eq!(s.active_group, None);
    c.clock_available = true;
    c.transport.output_epoch += 1;
    assert!(!s.observe_clock(&d, c));
    c.transport = transport(1);
    c.transport.request_id += 1;
    assert!(!s.observe_clock(&d, c));
    assert!(s.observe_clock(&d, clock(transport(1), 10000)));
    assert!(!s.observe_clock(&d, clock(transport(1), 0)));
    s.admit_transport(transport(2), Mode::PendingSeek);
    assert!(!s.observe_clock(&d, clock(transport(2), 0)));
    assert_eq!(s.active_group, Some(1));
    s.admit_transport(transport(2), Mode::Running);
    assert!(s.observe_clock(&d, clock(transport(2), 0)));
    assert_eq!(s.active_group, Some(0));
}
#[test]
fn pending_owner_completion_can_replace_epoch_and_paused_ack_needs_no_live_clock() {
    let d = parse("[00:01]one").unwrap();
    let mut s = FollowState::new(document(1));
    let mut pending = transport(2);
    pending.output_epoch = 21;
    s.admit_transport(pending, Mode::PendingSeek);
    assert!(s.admit_transport(transport(2), Mode::Running));
    assert!(!s.observe_clock(&d, clock(pending, 2000)));
    assert!(s.observe_clock(&d, clock(transport(2), 2000)));
    let mut paused = transport(3);
    paused.output_epoch = 0;
    assert!(s.admit_transport(paused, Mode::Paused(AckKind::PausedSeek)));
    assert!(s.observe_ack(
        &d,
        PositionAck {
            transport: paused,
            kind: AckKind::PausedSeek,
            frames: 1000,
            source_sample_rate: 1000
        }
    ));
    assert_eq!(s.basis, Some(PositionBasis::AcknowledgedPausedSeek));
    assert!(s.action(&d, 0).is_some());
}
#[test]
fn reread_and_a_b_a_cannot_revive_old_actions_or_documents() {
    let d = parse("[00:01]one").unwrap();
    let mut a = FollowState::new(document(1));
    a.admit_transport(transport(1), Mode::Running);
    let action = a.action(&d, 0).unwrap();
    let mut replacement = FollowState::new(document(2));
    let mut t = transport(3);
    t.document = document(2);
    replacement.admit_transport(t, Mode::Running);
    assert!(!replacement.validate_action(&d, action));
    let mut t = transport(5);
    t.document.source_session = 12;
    assert!(!a.admit_transport(t, Mode::Running));
    assert!(!replacement.admit_transport(transport(1), Mode::Running));
}
#[test]
fn manual_scroll_deadline_latest_event_wins_and_recenters_without_cue_change() {
    let d = parse("[00:01]one\n[00:02]two\n[00:03]three").unwrap();
    let mut s = FollowState::new(document(1));
    s.admit_transport(transport(1), Mode::Running);
    s.observe_clock(&d, clock(transport(1), 1000));
    assert_eq!(s.take_center(1000), Some(0));
    assert_eq!(s.take_center(1001), None);
    assert!(s.manual_scroll(1000, 5));
    s.observe_clock(&d, clock(transport(1), 3000));
    assert_eq!(s.active_group, Some(2));
    assert_eq!(s.take_center(5000), None);
    assert!(s.manual_scroll(5000, 5));
    assert!(!s.manual_scroll(4000, 5));
    assert_eq!(s.deadline_ms(), Some(10000));
    assert_eq!(s.take_center(6000), None);
    assert_eq!(s.take_center(10000), Some(2));
    assert_eq!(s.deadline_ms(), None);
    assert_eq!(s.take_center(10001), None);
    assert!(s.manual_scroll(11000, 1));
    assert_eq!(s.take_center(12000), Some(2)); // no cue transition needed
}

#[test]
fn generated_mp4_freeform_namespace_type_and_child_order() {
    fn freeform(mean: &str, name: &str, kind: u32, text: &[u8]) -> Vec<u8> {
        let mut data = kind.to_be_bytes().to_vec();
        data.extend([0; 4]);
        data.extend(text);
        let mut namespace = vec![0; 4];
        namespace.extend(mean.as_bytes());
        let mut key = vec![0; 4];
        key.extend(name.as_bytes());
        let mut item = atom(b"data", data);
        item.extend(atom(b"name", key));
        item.extend(atom(b"mean", namespace));
        atom(b"----", item)
    }
    let mut items = freeform("other.namespace", "LYRICS", 1, b"[00:01]wrong");
    items.extend(freeform("com.apple.iTunes", "LYRICS", 1, b"plain"));
    items.extend(freeform(
        "com.apple.iTunes",
        "UNSYNCEDLYRICS",
        2,
        &"[00:02]sync"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    ));
    let mut meta = vec![0; 4];
    meta.extend(atom(b"ilst", items));
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0".to_vec());
    b.extend(atom(b"moov", atom(b"meta", meta)));
    let result = scan(b);
    assert!(result.diagnostics.complete());
    assert!(matches!(
        result.selected.unwrap().origin,
        Origin::Embedded {
            kind: EmbeddedKind::Mp4FreeformUnsyncedLyrics,
            ..
        }
    ));
}
#[test]
fn malformed_carrier_prefixes_and_ogg_crc_are_rejected_without_panics() {
    let fixtures = [
        flac(comments(&[("LYRICS", "[00:01]fixture")])),
        id3(&[(b"eng", "", "[00:01]fixture")]),
    ];
    for fixture in fixtures {
        for end in 0..fixture.len().min(50) {
            let result = scan(fixture[..end].to_vec());
            assert!(!result.definitive_absence());
        }
    }
    let mut b = b"OggS\0\x02".to_vec();
    b.extend([0; 8]);
    b.extend(1u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([0; 4]);
    b.extend([1, 8]);
    b.extend(b"OpusHead");
    let result = scan(b);
    assert!(result.diagnostics.contains(Issue::Malformed));
    assert!(result.selected.is_none());
    let mut tiny = b"ID3\x04\0\0\0\0\0\0".to_vec();
    tiny.extend(b"TAG");
    tiny.extend([0; 125]);
    assert!(scan(tiny).diagnostics.complete());
}

// These two cases use the actual verified Windows/Reader adapter when the lead registers
// this target. The standalone pure harness has no application-queue-tests feature.
#[cfg(all(windows, feature = "application-queue-tests"))]
mod local_source {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base = std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .to_path_buf();
            let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let workspace_dev = manifest
                .ancestors()
                .find(|root| root.join("AGENTS.md").is_file())
                .unwrap()
                .join("dev");
            assert!(base.starts_with(&workspace_dev));
            let path = base.join(format!(
                "lyrics-core-fixture-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn media(&self) -> kouphonic::import_source::IdentifiedSource {
            let path = self.0.join("generated.flac");
            std::fs::write(&path, flac(comments(&[("LYRICS", "plain embedded")]))).unwrap();
            kouphonic::import_source::identify(&path).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn exact_sibling_txt_lrc_and_verified_read_only_pins() {
        let fixture = Fixture::new();
        let media = fixture.media();
        std::fs::write(
            media.path.with_extension("lrc"),
            b"[ar:only metadata]\n[00:01]",
        )
        .unwrap();
        std::fs::write(media.path.with_extension("txt"), "[00:02]generated 世界").unwrap();
        let loaded =
            kouphonic::lyrics::source::load(document(1), &media, &AtomicBool::new(false)).unwrap();
        assert!(loaded.observations_current());
        assert!(loaded.selection.diagnostics.complete());
        assert_eq!(
            loaded.selection.selected.as_ref().unwrap().origin,
            Origin::Txt
        );
        assert!(loaded.retained_capacity_bytes() < MAX_RETAINED_BYTES);
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&media.path)
                .is_err()
        );
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(media.path.with_extension("lrc"))
                .is_err()
        );
        assert!(
            !loaded.observations_match(|source| source.path != media.path.with_extension("lrc"))
        );
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&loaded.sidecar.as_ref().unwrap().path)
                .is_err()
        );
    }
    #[test]
    fn invalid_sidecar_is_qualified_and_cancelled_load_is_not_published() {
        let fixture = Fixture::new();
        let media = fixture.media();
        std::fs::write(media.path.with_extension("lrc"), [0xe9]).unwrap();
        let loaded =
            kouphonic::lyrics::source::load(document(1), &media, &AtomicBool::new(false)).unwrap();
        assert!(loaded.selection.qualified_fallback());
        assert!(loaded.selection.diagnostics.contains(Issue::Unsupported));
        assert!(loaded.sidecar.is_none());
        assert!(matches!(
            kouphonic::lyrics::source::load(document(2), &media, &AtomicBool::new(true)),
            Err(Issue::Cancelled)
        ));
    }
    #[test]
    fn early_e4_losing_plain_and_empty_sidecars_remain_pinned_and_revalidated() {
        for text in ["plain losing sidecar", ""] {
            let fixture = Fixture::new();
            let media = fixture.media();
            let lrc = media.path.with_extension("lrc");
            std::fs::write(&lrc, text).unwrap();
            std::fs::write(media.path.with_extension("txt"), "[00:01]winner").unwrap();
            let loaded =
                kouphonic::lyrics::source::load(document(1), &media, &AtomicBool::new(false))
                    .unwrap();
            assert_eq!(
                loaded.selection.selected.as_ref().unwrap().origin,
                Origin::Txt
            );
            // A competing source cannot change while its original read-only pin is retained.
            assert!(std::fs::write(&lrc, "[00:01]new higher-priority sync").is_err());
            assert!(loaded.observations_current());
            // Inject the race's changed observation: final publication must reject it, even
            // though media and the selected .txt still match their observations.
            assert!(!loaded.observations_match(|old| old.path != lrc));
        }
    }
}
