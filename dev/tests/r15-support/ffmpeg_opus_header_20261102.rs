// GPL-3.0-only. Shared host/native grammar and matched resource boundary controls.
use super::*;
fn packet(
    channels: u8,
    streams: u8,
    coupled: u8,
    mapping: &[u8],
    version: u8,
    extra: usize,
) -> Vec<u8> {
    let mut p = b"OpusHead".to_vec();
    p.extend([version, channels, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0, 1]);
    p.extend([streams, coupled]);
    p.extend(mapping);
    p.resize(p.len() + extra, 0x83);
    p
}
pub(super) fn page(packet: &[u8]) -> Vec<u8> {
    let count = packet.len() / 255 + 1;
    assert!(count <= 255);
    let mut p = vec![0; 27 + count];
    p[..6].copy_from_slice(b"OggS\0\x02");
    p[14..18].copy_from_slice(&123u32.to_le_bytes());
    p[26] = count as u8;
    p[27..].fill(255);
    p[26 + count] = (packet.len() % 255) as u8;
    p.extend(packet);
    // Independent table recurrence, rather than the production bit loop.
    let table: [u32; 256] = std::array::from_fn(|n| {
        (0..8).fold((n as u32) << 24, |v, _| {
            (v << 1) ^ if v >> 31 != 0 { 0x04c11db7 } else { 0 }
        })
    });
    let crc = p.iter().fold(0u32, |v, &b| {
        (v << 8) ^ table[((v >> 24) as u8 ^ b) as usize]
    });
    p[22..26].copy_from_slice(&crc.to_le_bytes());
    p
}
#[test]
fn d09_legal_noncanonical_maps_versions_and_full_page_crc() {
    let mut cases = 0;
    for c in 1..=8 {
        for (n, m, value) in [(1, 0, 0), (1, 1, 0), (255, 0, 254), (254, 1, 255)] {
            for version in [0, 1, 2, 15] {
                let extra = if version == 1 { 0 } else { 333 };
                let p = packet(c, n, m, &vec![value; c as usize], version, extra);
                let carrier = page(&p);
                let h = validate_page(&carrier).unwrap();
                assert_eq!((h.channels, h.streams, h.coupled), (c, n, m));
                assert_eq!(&h.mapping[..c as usize], &vec![value; c as usize]);
                assert_eq!(h.mask().count_ones(), u32::from(c));
                assert_eq!(h.packet_bytes as usize, p.len());
                for at in [0, 22, 28, carrier.len() - 1] {
                    let mut changed = carrier.clone();
                    changed[at] ^= 1;
                    assert!(validate_page(&changed).is_err());
                }
                cases += 1;
            }
        }
    }
    let p = packet(1, 255, 0, &[255], 15, 65024 - 22);
    let full = page(&p);
    assert_eq!(full.len(), MAX_PAGE - 1); // largest completed single packet on 255 laces
    assert_eq!(validate_page(&full).unwrap().streams, 255);
    for end in (0..312).chain([full.len() - 2, full.len() - 1]) {
        assert!(validate_page(&full[..end]).is_err());
    }
    println!(
        "D09_SHARED valid_maps_versions={cases} max_completed_page={} truncation_boundaries={}",
        full.len(),
        314
    );
}
#[test]
fn d09_invalid_grammar_is_distinct_from_policy_and_resources() {
    for (c, n, m, map) in [
        (0, 1, 0, 0),
        (9, 1, 0, 0),
        (1, 0, 0, 0),
        (1, 1, 2, 0),
        (1, 255, 1, 0),
        (1, 1, 0, 1),
    ] {
        let p = packet(c, n, m, &vec![map; c as usize], 1, 0);
        assert_eq!(parse(&p, p.len()).unwrap_err().kind, Kind::Invalid);
    }
    let mut p = packet(1, 1, 0, &[0], 16, 0);
    assert_eq!(parse(&p, p.len()).unwrap_err().kind, Kind::Unsupported);
    p[8] = 1;
    p[18] = 255;
    assert_eq!(parse(&p, p.len()).unwrap_err().kind, Kind::Unsupported);
    let p = packet(1, 1, 0, &[0], 1, 1);
    assert_eq!(parse(&p, p.len()).unwrap_err().kind, Kind::Invalid);
}
#[test]
fn d09_exact_all_encoded_state_and_operation_boundaries() {
    let mut tuples = 0;
    let mut maximum = 0;
    for n in 1..=255u16 {
        for m in 0..=n.min(255 - n) {
            let p = packet(1, n as u8, m as u8, &[255], 1, 0);
            let h = parse(&p, p.len()).unwrap();
            let exact = 272 + u64::from(m) * 27240 + u64::from(n - m) * 18472;
            assert_eq!(h.admit_resources(exact).unwrap(), exact);
            assert_eq!(h.admit_resources(exact - 1).unwrap_err().kind, Kind::Limit);
            assert_eq!(h.admit_resources(exact + 1).unwrap(), exact);
            assert!(exact <= STATE_LIMIT);
            maximum = maximum.max(exact);
            tuples += 1;
        }
    }
    assert_eq!(maximum, 4_710_632);
    for map in [0, 254, 255] {
        let p = packet(1, 255, 0, &[map], 1, 0);
        let h = parse(&p, p.len()).unwrap();
        let mut work = Work::default();
        for _ in 0..32 {
            work.reserve(h).unwrap();
        }
        assert_eq!(work.used, 8160);
        assert_eq!(work.reserve(h).unwrap_err().kind, Kind::Limit);
        assert_eq!(work.used, 8160);
        work.reset();
        assert_eq!(work.used, 0);
    }
    let p = packet(1, 1, 0, &[255], 1, 0);
    let h = parse(&p, p.len()).unwrap();
    let mut work = Work::default();
    for _ in 0..CHANNEL_STEPS {
        work.reserve(h).unwrap();
    }
    assert_eq!(work.reserve(h).unwrap_err().kind, Kind::Limit);
    println!(
        "D09_SHARED exact_legal_state_tuples={tuples} maximum_state_bytes={maximum} exact_channel_steps={CHANNEL_STEPS} FirstPage_bytes={}",
        std::mem::size_of::<FirstPage>()
    );
}
