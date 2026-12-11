//! Sparse container framing, independent from technical/decoder admission.
use super::*;
use crate::metadata::{MAX_CHUNKS, MAX_HEADER_BYTES};

fn bad(s: &'static str) -> MetadataError {
    MetadataError::Invalid(s)
}
pub(super) fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
pub(super) fn be(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn end(p: u64, n: u64, limit: u64) -> Result<u64, MetadataError> {
    p.checked_add(n)
        .filter(|e| *e <= limit)
        .ok_or(bad("field extent"))
}
pub(super) fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], MetadataError> {
    let e = end(*p as u64, n as u64, b.len() as u64)? as usize;
    let v = &b[*p..e];
    *p = e;
    Ok(v)
}
fn region(r: &mut Reader<'_>, p: u64, n: u64) -> Result<Vec<u8>, MetadataError> {
    end(p, n, r.len)?;
    if n > MAX_METADATA_BYTES as u64 {
        return Err(MetadataError::Limit("field region bytes"));
    }
    r.region(p, n as usize)
}
/// Fixed framing headers live on the caller's stack; variable selected payloads
/// retain their separate admitted region owner. Neither path reads ahead.
fn header<const N: usize>(r: &mut Reader<'_>, p: u64) -> Result<[u8; N], MetadataError> {
    end(p, N as u64, r.len)?;
    let mut bytes = [0; N];
    r.read(p, &mut bytes)?;
    Ok(bytes)
}
fn payload(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    p: u64,
    n: u64,
) -> Result<Vec<u8>, MetadataError> {
    o.view(usize::try_from(n).map_err(|_| MetadataError::Limit("field payload bytes"))?)?;
    region(r, p, n)
}
fn traverse(n: u64) -> Result<(), MetadataError> {
    if n > MAX_HEADER_BYTES {
        Err(MetadataError::Limit("field sparse traversal"))
    } else {
        Ok(())
    }
}
fn sync(b: &[u8]) -> Result<u64, MetadataError> {
    if b.len() != 4 || b.iter().any(|b| *b > 127) {
        return Err(bad("ID3 synchsafe size"));
    }
    Ok(b.iter().fold(0, |n, b| (n << 7) | u64::from(*b)))
}
fn mp3(b: &[u8]) -> bool {
    b.len() >= 4
        && b[0] == 255
        && b[1] & 224 == 224
        && b[1] & 24 != 8
        && b[1] & 6 == 2
        && b[2] & 240 != 0
        && b[2] & 240 != 240
        && b[2] & 12 != 12
}
fn adts(b: &[u8], len: u64) -> bool {
    if b.len() < 7 {
        return false;
    }
    let frame = (u64::from(b[3] & 3) << 11) | (u64::from(b[4]) << 3) | u64::from(b[5] >> 5);
    let channels = ((b[2] & 1) << 2) | (b[3] >> 6);
    b[0] == 255
        && b[1] & 246 == 240
        && b[2] >> 6 == 1
        && (b[2] >> 2) & 15 < 13
        && matches!(channels, 1 | 2)
        && frame >= if b[1] & 1 == 0 { 9 } else { 7 }
        && frame <= len
}

pub(super) fn read(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut signature = [0; 12];
    let n = r.len.min(12) as usize;
    r.read(0, &mut signature[..n])?;
    let sig = &signature[..n];
    if sig.starts_with(b"fLaC") {
        flac(r, o, cancel)
    } else if sig.len() == 12 && matches!(&sig[..4], b"RIFF" | b"RF64") && &sig[8..] == b"WAVE" {
        chunks(r, o, sig, false, cancel)
    } else if sig.len() == 12 && &sig[..4] == b"FORM" && matches!(&sig[8..], b"AIFF" | b"AIFC") {
        chunks(r, o, sig, true, cancel)
    } else if sig.starts_with(b"OggS") {
        ogg(r, o, cancel)
    } else if sig.starts_with(b"wvpk") {
        ape(r, o, cancel).map(|_| ())
    } else if sig.len() >= 8 && &sig[4..8] == b"ftyp" {
        mp4_read(r, o, cancel)
    } else if sig.starts_with(b"ID3") {
        if sig.len() < 10 {
            return Err(bad("short leading ID3"));
        }
        let size = 10 + sync(&sig[6..10])?;
        id3(r, o, 0, size, cancel)?;
        let audio = header::<4>(r, size)?;
        if !mp3(&audio) {
            return Err(MetadataError::Unsupported(
                "leading ID3 without admitted MPEG layer III envelope",
            ));
        }
        ape(r, o, cancel)?;
        Ok(())
    } else if mp3(sig) {
        ape(r, o, cancel).map(|_| ())
    } else if adts(sig, r.len) {
        Ok(())
    }
    // Offset-zero ADTS has no accepted embedded envelope.
    else {
        Err(MetadataError::Unsupported("field carrier signature"))
    }
}
fn flac(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut p = 4;
    let mut comments = false;
    for i in 0..MAX_CHUNKS {
        check_cancel(cancel)?;
        let h = header::<4>(r, p)?;
        let size = u64::from(be(&[0, h[1], h[2], h[3]]));
        let start = p + 4;
        p = end(start, size, r.len)?;
        traverse(p)?;
        let kind = h[0] & 127;
        if i == 0 && (kind != 0 || size != 34) {
            return Err(bad("field FLAC STREAMINFO"));
        }
        match kind {
            0 if i == 0 => {}
            0 | 127 => return Err(bad("field FLAC block type/order")),
            4 => {
                if comments {
                    return Err(MetadataError::Unsupported("multiple field Vorbis blocks"));
                }
                comments = true;
                let b = payload(r, o, start, size)?;
                decode::comments(o, &b, false, cancel)?;
            }
            _ => {}
        }
        if h[0] & 128 != 0 {
            return Ok(());
        }
    }
    Err(MetadataError::Limit("field FLAC block count"))
}
fn chunks(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    sig: &[u8],
    aiff: bool,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut signature = [0; 12];
    signature.copy_from_slice(sig);
    let (limit, mut p, mut sizes) = if !aiff && &sig[..4] == b"RF64" {
        crate::metadata::admission::rf64_sizes(r, &signature)?
    } else {
        (
            end(
                8,
                u64::from(if aiff { be(&sig[4..]) } else { le(&sig[4..]) }),
                r.len,
            )?,
            12,
            None,
        )
    };
    if limit != r.len {
        return Err(bad("field FORM/RIFF size"));
    }
    let mut seen_id3 = false;
    let mut audio = false;
    let mut traversed = p;
    for _ in usize::from(sizes.is_some())..MAX_CHUNKS {
        check_cancel(cancel)?;
        if p == limit {
            if sizes.is_some_and(|s| !s.table.is_empty()) {
                return Err(bad("unused field RF64 sizes"));
            }
            return Ok(());
        }
        end(p, 8, limit)?;
        let h = header::<8>(r, p)?;
        let declared = if aiff { be(&h[4..]) } else { le(&h[4..]) };
        let size = match sizes.as_mut() {
            Some(s) if &h[..4] == b"data" => {
                if declared != u32::MAX {
                    return Err(bad("field RF64 data sentinel"));
                }
                s.data_size
            }
            Some(s) if declared == u32::MAX => {
                let i = s
                    .table
                    .iter()
                    .position(|(id, _)| id == &h[..4])
                    .ok_or(bad("missing field RF64 size"))?;
                s.table.remove(i).1
            }
            _ => u64::from(declared),
        };
        let start = p + 8;
        p = end(
            start,
            size.checked_add(size & 1).ok_or(bad("field chunk size"))?,
            limit,
        )?;
        let is_audio = if aiff {
            &h[..4] == b"SSND"
        } else {
            &h[..4] == b"data"
        };
        traversed = traversed
            .checked_add(8 + if is_audio { 0 } else { size })
            .ok_or(bad("field chunk traversal"))?;
        traverse(traversed)?;
        if is_audio {
            if audio {
                return Err(bad("multiple field audio chunks"));
            }
            audio = true;
            continue;
        }
        if matches!(&h[..4], b"ID3 " | b"id3 ") {
            if seen_id3 {
                return Err(MetadataError::Unsupported("multiple field ID3 chunks"));
            }
            seen_id3 = true;
            id3(r, o, start, size, cancel)?;
        } else if !aiff && &h[..4] == b"LIST" {
            if size < 4 {
                return Err(bad("short field LIST"));
            }
            if header::<4>(r, start)? == *b"INFO" {
                info(r, o, start + 4, start + size, cancel)?;
            }
        } else if !aiff && &h[..4] == b"ds64" {
            return Err(bad("unexpected field ds64"));
        }
    }
    if p == limit {
        if sizes.is_some_and(|s| !s.table.is_empty()) {
            return Err(bad("unused field RF64 sizes"));
        }
        Ok(())
    } else {
        Err(MetadataError::Limit("field chunk count"))
    }
}
fn info(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    mut p: u64,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    while p < limit {
        check_cancel(cancel)?;
        end(p, 8, limit)?;
        let h = header::<8>(r, p)?;
        let size = u64::from(le(&h[4..]));
        let start = p + 8;
        p = end(start, size + (size & 1), limit)?;
        let occurrence = o.item()?;
        let key: [u8; 4] = h[..4].try_into().unwrap();
        if !key
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(bad("field INFO key"));
        }
        let selector = NativeSelector::Text {
            key: decode::utf8(&key)?.into(),
        };
        if o.wanted(NativeFamily::RiffInfo, &selector) {
            if size > (MAX_FIELD_BYTES + 1) as u64 {
                return Err(MetadataError::Limit("field INFO value"));
            }
            let b = payload(r, o, start, size)?;
            decode::info(o, key, &b, occurrence)?;
        }
    }
    Ok(())
}
fn id3(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    start: u64,
    size: u64,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    end(start, size, r.len)?;
    if size < 10 {
        return Err(bad("short field ID3 tag"));
    }
    let h = header::<10>(r, start)?;
    if &h[..3] != b"ID3" || !matches!(h[3], 2..=4) || h[4] != 0 {
        return Err(MetadataError::Unsupported("field ID3 version/revision"));
    }
    if h[5] != 0 {
        return Err(MetadataError::Unsupported("field ID3 tag flags/transforms"));
    }
    if sync(&h[6..])? + 10 != size {
        return Err(bad("field ID3 envelope size"));
    }
    traverse(size)?;
    let limit = start + size;
    let mut p = start + 10;
    let header = if h[3] == 2 { 6 } else { 10 };
    while p < limit {
        check_cancel(cancel)?;
        let mut frame = [0; 10];
        let n = (limit - p).min(header) as usize;
        r.read(p, &mut frame[..n])?;
        let f = &frame[..n];
        if f[0] == 0 {
            if f.iter().any(|b| *b != 0) {
                return Err(bad("field ID3 padding"));
            }
            p += f.len() as u64;
            while p < limit {
                check_cancel(cancel)?;
                let n = (limit - p).min(4096);
                if payload(r, o, p, n)?.iter().any(|b| *b != 0) {
                    return Err(bad("field ID3 padding tail"));
                }
                p += n;
            }
            break;
        }
        if f.len() != header as usize {
            return Err(bad("truncated field ID3 frame"));
        }
        let occurrence = o.item()?;
        let k = if h[3] == 2 { 3 } else { 4 };
        if !f[..k]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(bad("field ID3 frame ID"));
        }
        let n = if h[3] == 2 {
            u64::from(be(&[0, f[3], f[4], f[5]]))
        } else if h[3] == 4 {
            sync(&f[4..8])?
        } else {
            u64::from(be(&f[4..8]))
        };
        let content = p + header;
        p = end(content, n, limit)?;
        let key = super::super::contract::normalized_id3_key(decode::utf8(&f[..k])?);
        if !key.starts_with('T')
            || key.len() != 4
            || super::super::contract::structured_id3_key(key)
        {
            continue;
        }
        // Unknown/unsupported transforms make this family incomplete; never fall through.
        let status_mask = if h[3] == 3 { 0xe0 } else { 0x70 };
        if h[3] != 2 && (f[8] & !status_mask != 0 || f[9] != 0) {
            return Err(MetadataError::Unsupported(
                "field ID3 frame transforms/flags",
            ));
        }
        if n == 0 {
            return Err(bad("empty field ID3 text"));
        }
        if n > (MAX_FIELD_BYTES * 2 + 512) as u64 {
            return Err(MetadataError::Limit("field ID3 text bytes"));
        }
        let b = payload(r, o, content, n)?;
        decode::id3(o, key, h[3], b, occurrence)?;
    }
    Ok(())
}
fn ape(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    cancel: &AtomicBool,
) -> Result<bool, MetadataError> {
    check_cancel(cancel)?;
    let mut finish = r.len;
    let mut f = region(r, finish.saturating_sub(32), finish.min(32))?;
    let actual_marker = f.windows(8).any(|bytes| bytes == b"APETAGEX");
    // Prefer the actual footer: a valid binary APE value may contain TAG at
    // EOF-128. Try the ID3v1-adjacent location only without an aligned footer.
    if (f.len() != 32 || !f.starts_with(b"APETAGEX"))
        && finish >= 128
        && header::<3>(r, finish - 128)? == *b"TAG"
    {
        finish -= 128;
        f = region(r, finish.saturating_sub(32), finish.min(32))?;
    }
    if f.len() != 32 || !f.starts_with(b"APETAGEX") {
        // A payload TAG lookalike cannot erase an actual truncated candidate.
        if actual_marker || f.windows(8).any(|bytes| bytes == b"APETAGEX") {
            return Err(bad("truncated field APE footer"));
        }
        return Ok(false);
    }
    if le(&f[8..]) != 2000 {
        return Err(MetadataError::Unsupported("field APE version"));
    }
    let size = u64::from(le(&f[12..]));
    let count = le(&f[16..]) as usize;
    let flags = le(&f[20..]);
    if size < 32 || size > finish {
        return Err(bad("field APE footer size"));
    }
    traverse(size)?;
    if count > MAX_TAGS {
        return Err(MetadataError::Limit("field APE count"));
    }
    if flags & 0x7fffffff != 0 || f[24..].iter().any(|b| *b != 0) {
        return Err(bad("field APE footer flags"));
    }
    let mut p = finish - size;
    let limit = finish - 32;
    if flags & 0x80000000 != 0 {
        if p < 32 {
            return Err(bad("field APE header extent"));
        }
        let h = header::<32>(r, p - 32)?;
        if h[..20] != f[..20] || le(&h[20..]) != (flags | 0x20000000) || h[24..] != f[24..] {
            return Err(bad("field APE header/footer mismatch"));
        }
    }
    for index in 0..count {
        check_cancel(cancel)?;
        let occurrence = o.item()?;
        end(p, 8, limit)?;
        let h = header::<8>(r, p)?;
        p += 8;
        let n = u64::from(le(&h));
        let item_flags = le(&h[4..]);
        if item_flags & !7 != 0 {
            return Err(bad("field APE item flags"));
        }
        // A successful selected APE value charges its original bytes and a
        // reconstructed view, so remaining value reads use at most half the
        // remaining view budget. Reserve worst-case headers/keys as well. If
        // lookahead cannot fit safely, retain exact-byte admission near the cap.
        let worst_reads = (count - index) * (8 + 256) + (MAX_METADATA_BYTES - o.view_bytes) / 2;
        let chunk = if worst_reads <= r.remaining_input_bytes() {
            32
        } else {
            1
        };
        let mut key = [0; 256];
        let mut used = 0;
        loop {
            end(p, 1, limit)?;
            let len = chunk.min(key.len() - used).min((limit - p) as usize);
            if len == 0 {
                return Err(bad("field APE key"));
            }
            r.read(p, &mut key[used..used + len])?;
            let bytes = &key[used..used + len];
            let characters = bytes.iter().position(|b| *b == 0).unwrap_or(len);
            if used + characters > 255
                || bytes[..characters].iter().any(|b| !(32..=126).contains(b))
            {
                return Err(bad("field APE key"));
            }
            used += characters;
            p += characters as u64;
            if characters < len {
                p += 1;
                break;
            }
        }
        let key = decode::utf8(&key[..used])?;
        if !crate::library_fields::selector::valid_ape_key(key) {
            return Err(bad("field APE key identity"));
        }
        let start = p;
        p = end(p, n, limit)?;
        let selector = NativeSelector::Text {
            key: key.to_ascii_uppercase(),
        };
        if o.wanted(NativeFamily::Ape, &selector) {
            let value = payload(r, o, start, n)?;
            decode::ape(o, key, item_flags, &value, occurrence)?;
        }
    }
    if p != limit {
        return Err(bad("field APE trailing bytes"));
    }
    Ok(true)
}

// Carry Ogg's non-reflected CRC across borrowed page fragments without a
// concatenated page allocation. The first fragment uses the zero initial state.
fn crc(mut c: u32, bytes: &[u8]) -> u32 {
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
fn ogg(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut p = 0;
    let mut serial = None;
    let mut seq = 0u32;
    let mut continuation = false;
    let mut packets = 0;
    let mut packet = Vec::new();
    let mut opus = false;
    let mut eos = false;
    for _ in 0..MAX_CHUNKS {
        check_cancel(cancel)?;
        if p == r.len {
            return if packets >= 2 && eos {
                Ok(())
            } else {
                Err(bad("field Ogg incomplete stream"))
            };
        }
        if eos {
            return Err(MetadataError::Unsupported("field chained Ogg"));
        }
        let mut h = header::<27>(r, p)?;
        if &h[..4] != b"OggS" || h[4] != 0 || h[5] & !7 != 0 {
            return Err(bad("field Ogg header"));
        }
        let current = le(&h[14..]);
        if serial.is_none() {
            if h[5] & 2 == 0 || h[5] & 1 != 0 {
                return Err(bad("field Ogg BOS"));
            }
            serial = Some(current);
        }
        if serial != Some(current) {
            return Err(MetadataError::Unsupported("field multiplexed Ogg"));
        }
        if le(&h[18..]) != seq || (h[5] & 1 != 0) != continuation || (seq > 0 && h[5] & 2 != 0) {
            return Err(bad("field Ogg sequence/continuation"));
        }
        seq = seq
            .checked_add(1)
            .ok_or(bad("field Ogg sequence overflow"))?;
        let laces = region(r, p + 27, u64::from(h[26]))?;
        let n = laces.iter().map(|b| u64::from(*b)).sum::<u64>();
        let start = p + 27 + laces.len() as u64;
        p = end(start, n, r.len)?;
        traverse(p)?;
        if packets < 2 {
            let body = payload(r, o, start, n)?;
            let expected = le(&h[22..]);
            h[22..26].fill(0);
            if crc(crc(crc(0, &h), &laces), &body) != expected {
                return Err(bad("field Ogg header CRC"));
            }
            let mut offset = 0;
            for lace in &laces {
                let len = usize::from(*lace);
                if packets < 2 {
                    if packet.len() + len > MAX_METADATA_BYTES {
                        return Err(MetadataError::Limit("field Ogg packet"));
                    }
                    packet.extend(&body[offset..offset + len]);
                    if *lace < 255 {
                        if packets == 0 {
                            opus = packet.starts_with(b"OpusHead");
                            if opus {
                                if packet.len() != 19
                                    || packet[8] != 1
                                    || !matches!(packet[9], 1 | 2)
                                    || packet[18] != 0
                                {
                                    return Err(MetadataError::Unsupported(
                                        "field OpusHead profile",
                                    ));
                                }
                            } else if packet.len() != 30
                                || !packet.starts_with(b"\x01vorbis")
                                || le(&packet[7..]) != 0
                                || packet[11] == 0
                                || le(&packet[12..]) == 0
                                || packet[29] != 1
                            {
                                return Err(MetadataError::Unsupported("field Ogg identification"));
                            }
                        } else {
                            let prefix = if opus {
                                b"OpusTags".as_slice()
                            } else {
                                b"\x03vorbis".as_slice()
                            };
                            let mut b = packet
                                .strip_prefix(prefix)
                                .ok_or(bad("field Ogg comment signature"))?;
                            if !opus {
                                b = b
                                    .strip_suffix(&[1])
                                    .ok_or(bad("field Vorbis framing bit"))?;
                            }
                            decode::comments(o, b, opus, cancel)?;
                        }
                        packets += 1;
                        packet.clear();
                    }
                }
                offset += len;
            }
        }
        continuation = laces.last().map_or(continuation, |b| *b == 255);
        eos = h[5] & 4 != 0;
        if eos && continuation {
            return Err(bad("field Ogg unfinished EOS packet"));
        }
    }
    if p == r.len && packets >= 2 && eos {
        Ok(())
    } else {
        Err(MetadataError::Limit("field Ogg page count"))
    }
}

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}
fn atom(r: &mut Reader<'_>, p: u64, limit: u64, count: &mut usize) -> Result<Atom, MetadataError> {
    *count += 1;
    if *count > MAX_CHUNKS {
        return Err(MetadataError::Limit("field MP4 box count"));
    }
    end(p, 8, limit)?;
    let h = header::<8>(r, p)?;
    let size = be(&h);
    let (size, head) = if size == 1 {
        end(p, 16, limit)?;
        (u64::from_be_bytes(header::<8>(r, p + 8)?), 16)
    } else if size == 0 {
        (limit - p, 8)
    } else {
        (u64::from(size), 8)
    };
    if size < head {
        return Err(bad("field MP4 box size"));
    }
    Ok(Atom {
        kind: h[4..8].try_into().unwrap(),
        body: p + head,
        end: end(p, size, limit)?,
    })
}
fn mp4_read(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut count = 0;
    let mut moov = false;
    let mut ilst = false;
    let mut traversed = 0;
    mp4_boxes(
        r,
        o,
        0,
        r.len,
        0,
        &mut count,
        &mut moov,
        &mut ilst,
        &mut traversed,
        cancel,
    )?;
    if !moov {
        return Err(bad("field MP4 missing moov"));
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn mp4_boxes(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    mut p: u64,
    limit: u64,
    depth: u8,
    count: &mut usize,
    moov: &mut bool,
    ilst: &mut bool,
    traversed: &mut u64,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    while p < limit {
        check_cancel(cancel)?;
        let start = p;
        let a = atom(r, p, limit, count)?;
        p = a.end;
        let container = matches!(
            (&a.kind, depth),
            (b"moov", 0) | (b"udta", 1) | (b"meta", 1 | 2) | (b"ilst", 3)
        );
        let charge = a.body - start
            + if container || depth == 0 && &a.kind == b"mdat" {
                0
            } else {
                a.end - a.body
            };
        *traversed = traversed
            .checked_add(charge)
            .ok_or(bad("field MP4 traversal"))?;
        traverse(*traversed)?;
        match &a.kind {
            b"hdlr" if depth == 3 => {
                if a.end - a.body < 12 {
                    return Err(bad("field MP4 metadata handler"));
                }
                let h = header::<12>(r, a.body)?;
                if h[..4] != [0; 4] || &h[8..12] != b"mdir" {
                    return Err(MetadataError::Unsupported("field MP4 metadata namespace"));
                }
            }
            b"moov" if depth == 0 => {
                if *moov {
                    return Err(MetadataError::Unsupported("multiple field MP4 moov"));
                }
                *moov = true;
                mp4_boxes(r, o, a.body, a.end, 1, count, moov, ilst, traversed, cancel)?;
            }
            b"udta" if depth == 1 => {
                mp4_boxes(r, o, a.body, a.end, 2, count, moov, ilst, traversed, cancel)?
            }
            b"meta" if matches!(depth, 1 | 2) => {
                if a.end - a.body < 4 || header::<4>(r, a.body)? != [0; 4] {
                    return Err(MetadataError::Unsupported("field MP4 meta version"));
                }
                mp4_boxes(
                    r,
                    o,
                    a.body + 4,
                    a.end,
                    3,
                    count,
                    moov,
                    ilst,
                    traversed,
                    cancel,
                )?;
            }
            b"ilst" if depth == 3 => {
                if *ilst {
                    return Err(MetadataError::Unsupported("multiple field MP4 ilst"));
                }
                *ilst = true;
                mp4_boxes(r, o, a.body, a.end, 4, count, moov, ilst, traversed, cancel)?;
            }
            _ if depth == 4 => mp4_item(r, o, a, count, cancel)?,
            _ => {}
        }
    }
    Ok(())
}
/// Admit child ordinals without decoding unselected payloads. Only complete
/// data-only framing is recognized; opaque/unsupported unselected item layouts
/// retain their existing skip behavior. I/O, cancellation and limits still fail.
fn count_unselected_mp4_data(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    a: &Atom,
    count: &mut usize,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut p = a.body;
    let mut framed_count = *count;
    let mut children = 0;
    while p < a.end {
        check_cancel(cancel)?;
        let child = match atom(r, p, a.end, &mut framed_count) {
            Ok(child) => child,
            Err(MetadataError::Invalid(_) | MetadataError::Unsupported(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        if child.kind != *b"data" || child.end - child.body < 8 {
            return Ok(());
        }
        children += 1;
        p = child.end;
    }
    *count = framed_count;
    for _ in 0..children { o.item()?; }
    Ok(())
}

fn mp4_item(
    r: &mut Reader<'_>,
    o: &mut Collected<'_>,
    a: Atom,
    count: &mut usize,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    o.item()?; // Retain parent-item admission; it is not data provenance.
    let key: String = a.kind.iter().map(|b| char::from(*b)).collect();
    let freeform = &a.kind == b"----";
    let numeric = matches!(&a.kind, b"trkn" | b"disk");
    let selector = NativeSelector::Text { key };
    if !freeform && !o.wanted(NativeFamily::Mp4, &selector) {
        return count_unselected_mp4_data(r, o, &a, count, cancel);
    }
    let mut p = a.body;
    let mut mean = None;
    let mut name = None;
    let mut data = Vec::new();
    while p < a.end {
        check_cancel(cancel)?;
        let c = atom(r, p, a.end, count)?;
        p = c.end;
        match &c.kind {
            b"mean" | b"name" if freeform => {
                if !(4..=132).contains(&(c.end - c.body)) {
                    return Err(bad("field MP4 freeform label extent"));
                }
                let b = payload(r, o, c.body, c.end - c.body)?;
                if b[..4] != [0; 4] {
                    return Err(MetadataError::Unsupported(
                        "field MP4 freeform label version",
                    ));
                }
                let s = decode::utf8(&b[4..])?;
                if s.is_empty() || s.contains('\0') {
                    return Err(bad("field MP4 freeform label"));
                }
                let slot = if &c.kind == b"mean" {
                    &mut mean
                } else {
                    &mut name
                };
                if slot.replace(s.to_owned()).is_some() {
                    return Err(bad("duplicate field freeform label"));
                }
            }
            b"data" => {
                if c.end - c.body < 8 {
                    return Err(bad("short field MP4 data"));
                }
                // Each physical data child needs distinct authority, including
                // equal text and zero/unspecified numeric components. Both
                // numeric components decoded from this child share this ID.
                data.push((c, o.item()?));
            }
            _ => return Err(MetadataError::Unsupported("field MP4 item child")),
        }
    }
    let selector = if freeform {
        let (Some(mean), Some(name)) = (mean.as_ref(), name.as_ref()) else {
            return Err(bad("missing field freeform labels"));
        };
        NativeSelector::Mp4Freeform {
            mean: mean.clone(),
            name: name.clone(),
        }
    } else {
        selector
    };
    if freeform && !o.wanted(NativeFamily::Mp4, &selector) {
        return Ok(());
    }
    if data.is_empty() {
        return Err(MetadataError::Unsupported("selected MP4 item without data"));
    }
    for (d, occurrence) in data {
        check_cancel(cancel)?;
        let b = payload(r, o, d.body, d.end - d.body)?;
        let dtype = be(&b);
        if numeric {
            let expected = if &a.kind == b"trkn" {
                8
            } else {
                6
            };
            if dtype != 0
                || be(&b[4..]) != 0
                || b.len() != 8 + expected
                || b[8..10] != [0; 2]
                || (expected == 8 && b[14..16] != [0; 2])
            {
                return Err(MetadataError::Unsupported(
                    "MP4 numeric component layout/type",
                ));
            }
            let n = u16::from_be_bytes([b[10], b[11]]);
            let t = u16::from_be_bytes([b[12], b[13]]);
            o.push_binary(selector.clone(), occurrence, BinaryValue::Pair([n, t]))?;
        } else if &a.kind == b"gnre" {
            if dtype != 0 || be(&b[4..]) != 0 || b.len() != 10 {
                return Err(MetadataError::Unsupported("MP4 numeric genre layout/type"));
            }
            let code = u16::from_be_bytes([b[8], b[9]]);
            o.push_binary(selector.clone(), occurrence, BinaryValue::Genre(code))?;
        } else {
            decode::mp4(
                o,
                selector.clone(),
                a.kind,
                mean.as_deref().zip(name.as_deref()),
                &b,
                occurrence,
            )?;
        }
    }
    Ok(())
}
