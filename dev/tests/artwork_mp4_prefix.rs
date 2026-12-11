//! Checked container boundaries, never embedded signatures or extension hints.
use super::*;
#[test]
fn artwork_improvement_decisive_audio_headers_keep_ape_cover_before_weak_bmff() {
    let root = crate::test_support::Sandbox::new("artwork-decisive-signatures");
    // Header-precedence controls, not complete playable audio or a prevalence
    // claim. The opaque source body has a real bounded APE footer and pixels.
    for (i, header) in [*b"wvpk", [0xff, 0xfb, 0x90, 0x64]].iter().enumerate() {
        for kind in [b"ftyp", b"free", b"skip", b"wide", b"moov", b"mdat"] {
            let mut bytes = ape(&[(3, png(4, 2, [8, 28, 48, 255]))]);
            bytes[..4].copy_from_slice(header);
            bytes[4..8].copy_from_slice(kind);
            let path = root
                .paths
                .root()
                .join(format!("{i}-{}.bin", std::str::from_utf8(kind).unwrap()));
            std::fs::write(&path, bytes).unwrap();
            let result = Core::new()
                .load(request(&path, 256), &AtomicBool::new(false))
                .unwrap();
            assert_eq!(image(&result).rgba(), [8, 28, 48, 255].repeat(8));
        }
    }
}
fn extended(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = 1u32.to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(((body.len() + 16) as u64).to_be_bytes());
    b.extend(body);
    b
}
fn movie(kind: u32, art: &[u8]) -> Vec<u8> {
    let mut data = kind.to_be_bytes().to_vec();
    data.extend([0; 4]);
    data.extend(art);
    let mut meta = vec![0; 4];
    meta.extend(atom(b"ilst", &atom(b"covr", &atom(b"data", &data))));
    atom(b"moov", &atom(b"udta", &atom(b"meta", &meta)))
}
#[test]
fn artwork_improvement_mp4_checked_prefix_reaches_jpeg_png_bmp_covr() {
    let root = crate::test_support::Sandbox::new("artwork-mp4-prefix");
    for (kind, art) in [
        (13, jpeg()),
        (14, png(4, 2, [21, 42, 63, 84])),
        (27, bitmap()),
    ] {
        let mov = movie(kind, &art);
        let mut prefixes = vec![Vec::new(), atom(b"mdat", b"opaque")];
        for k in [b"free", b"skip", b"wide"] {
            for pad in [atom(k, b"opaque"), extended(k, b"opaque")] {
                for anchor in [
                    atom(b"ftyp", b"M4A \0\0\0\0"),
                    extended(b"ftyp", b"M4A \0\0\0\0"),
                ] {
                    let mut p = pad.clone();
                    // Vendor boxes after a recognized first box remain opaque.
                    p.extend(extended(b"vend", b"ftyp is not an anchor inside this box"));
                    p.extend(anchor);
                    prefixes.push(p);
                }
            }
        }
        for (i, prefix) in prefixes.into_iter().enumerate() {
            let mut bytes = prefix;
            // Include an extended moov anchor as well as ordinary moov.
            bytes.extend(if i % 2 == 0 {
                mov.clone()
            } else {
                extended(b"moov", &mov[8..])
            });
            let path = root.paths.root().join(format!("{kind}-{i}.bin"));
            std::fs::write(&path, bytes).unwrap();
            let result = Core::new()
                .load(request(&path, 256), &AtomicBool::new(false))
                .unwrap();
            let expected = match kind {
                13 => [128, 128, 128, 255].repeat(8),
                14 => [21, 42, 63, 84].repeat(8),
                _ => vec![255, 0, 0, 255, 0, 0, 255, 255],
            };
            assert_eq!(image(&result).rgba(), expected, "{kind}/{i}");
        }
    }
}
#[test]
fn artwork_improvement_mp4_prefix_refuses_truncation_extents_and_hidden_anchors() {
    let root = crate::test_support::Sandbox::new("artwork-mp4-prefix-refusals");
    let mov = movie(14, &png(1, 1, [1, 2, 3, 255]));
    let mut oversize = 1u32.to_be_bytes().to_vec();
    oversize.extend(b"free");
    oversize.extend(u64::MAX.to_be_bytes());
    let mut truncated = 1u32.to_be_bytes().to_vec();
    truncated.extend(b"free"); // Extended size itself is missing.
    let cases = [
        (truncated, Terminal::Malformed),
        (oversize, Terminal::Malformed),
        (atom(b"free", &mov), Terminal::Unsupported),
        (
            [atom(b"vend", b"opaque"), mov.clone()].concat(),
            Terminal::Unsupported,
        ),
        (
            [
                atom(b"free", b"opaque"),
                atom(b"ftyp", &[0; 4]),
                mov.clone(),
            ]
            .concat(),
            Terminal::Malformed,
        ),
        (
            [
                atom(b"free", b"opaque"),
                [7u32.to_be_bytes().as_slice(), b"vend"].concat(),
                mov,
            ]
            .concat(),
            Terminal::Malformed,
        ),
    ];
    for (i, (bytes, expected)) in cases.into_iter().enumerate() {
        let path = root.paths.root().join(format!("{i}.m4a"));
        std::fs::write(&path, bytes).unwrap();
        let result = Core::new()
            .load(request(&path, 256), &AtomicBool::new(false))
            .unwrap();
        terminal(&result, expected);
    }
}
#[test]
fn artwork_improvement_mp4_prefix_keeps_byte_and_count_bounds() {
    let root = crate::test_support::Sandbox::new("artwork-mp4-prefix-bounds");
    let mov = movie(14, &png(1, 1, [1, 2, 3, 255]));
    for (i, mut bytes) in [
        atom(b"free", &vec![0; 65536]),
        atom(b"free", &[]).repeat(64),
    ]
    .into_iter()
    .enumerate()
    {
        bytes.extend(mov.clone());
        let path = root.paths.root().join(format!("{i}.m4a"));
        std::fs::write(&path, bytes).unwrap();
        let result = Core::new()
            .load(request(&path, 256), &AtomicBool::new(false))
            .unwrap();
        terminal(&result, Terminal::OverBudget);
    }
}
