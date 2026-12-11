//! Extent/count preflight only. Text decoding is exclusively Lofty's job.
use super::contract::{normalized_id3_key, structured_id3_key, timestamp_id3_key};
use crate::metadata::{
    MAX_CHUNKS, MAX_FIELD_BYTES, MAX_HEADER_BYTES, MAX_METADATA_BYTES, MAX_TAGS, MetadataError,
    check_cancel, reader::Reader,
};
use std::sync::atomic::AtomicBool;

pub(super) struct EncodedTimestamp {
    pub key: String,
    pub version: u8,
    pub bytes: Vec<u8>,
}

pub(super) struct View {
    pub bytes: Vec<u8>,
    pub flac: bool,
    pub id3_frames: usize,
    /// Original bounded encoded text, decoded by Lofty's public text-frame API
    /// instead of its lossy TimestampFrame conversion. Never leaves this read.
    pub timestamps: Vec<EncodedTimestamp>,
}
fn invalid(s: &'static str) -> MetadataError {
    MetadataError::Invalid(s)
}
fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn end(start: u64, size: u64, limit: u64) -> Result<u64, MetadataError> {
    start
        .checked_add(size)
        .filter(|e| *e <= limit)
        .ok_or(invalid("text chunk extent"))
}
fn append(out: &mut Vec<u8>, b: &[u8]) -> Result<(), MetadataError> {
    if out
        .len()
        .checked_add(b.len())
        .is_none_or(|n| n > MAX_METADATA_BYTES)
    {
        return Err(MetadataError::Limit("text view bytes"));
    }
    out.extend_from_slice(b);
    Ok(())
}
fn read(reader: &mut Reader<'_>, start: u64, size: u64) -> Result<Vec<u8>, MetadataError> {
    if size > MAX_METADATA_BYTES as u64 {
        return Err(MetadataError::Limit("text region bytes"));
    }
    let mut b = vec![0; size as usize];
    reader.read(start, &mut b)?;
    Ok(b)
}
fn chunk(out: &mut Vec<u8>, id: &[u8; 4], b: &[u8]) -> Result<(), MetadataError> {
    append(out, id)?;
    append(out, &(b.len() as u32).to_le_bytes())?;
    append(out, b)?;
    if b.len() % 2 == 1 {
        append(out, &[0])?;
    }
    Ok(())
}
fn synchsafe(b: &[u8]) -> Result<usize, MetadataError> {
    if b.len() != 4 || b.iter().any(|b| *b > 127) {
        return Err(invalid("ID3 synchsafe size"));
    }
    Ok(b.iter().fold(0usize, |n, b| (n << 7) | usize::from(*b)))
}
fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}

pub(super) fn view(reader: &mut Reader<'_>, cancel: &AtomicBool) -> Result<View, MetadataError> {
    let mut signature = [0; 12];
    reader.read(0, &mut signature)?;
    if &signature[..4] == b"fLaC" {
        flac(reader, cancel)
    } else if matches!(&signature[..4], b"RIFF" | b"RF64") && &signature[8..] == b"WAVE" {
        wav(reader, &signature, cancel)
    } else {
        Err(MetadataError::Unsupported(
            "text slice requires native FLAC or PCM WAV admission",
        ))
    }
}
fn flac(reader: &mut Reader<'_>, cancel: &AtomicBool) -> Result<View, MetadataError> {
    let mut bytes = b"fLaC".to_vec();
    let mut offset = 4u64;
    let mut comments = false;
    for index in 0..MAX_CHUNKS {
        check_cancel(cancel)?;
        let mut h = [0; 4];
        reader.read(offset, &mut h)?;
        let size = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
        let start = offset + 4;
        offset = end(start, size, reader.len)?;
        if offset > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("FLAC text traversal"));
        }
        let kind = h[0] & 127;
        if index == 0 && (kind != 0 || size != 34) {
            return Err(invalid("text STREAMINFO ordering/size"));
        }
        match kind {
            0 if index == 0 => {
                append(&mut bytes, &[0, 0, 0, 34])?;
                append(&mut bytes, &read(reader, start, size)?)?;
            }
            0 | 127 => return Err(invalid("duplicate/reserved FLAC text block")),
            4 => {
                if comments {
                    return Err(invalid("multiple Vorbis comment blocks"));
                }
                comments = true;
                let b = read(reader, start, size)?;
                vorbis_lengths(&b)?;
                append(&mut bytes, &[4, h[1], h[2], h[3]])?;
                append(&mut bytes, &b)?;
            }
            _ => {} // no picture/cue/application body read
        }
        if h[0] & 128 != 0 {
            // An empty terminal padding block gives the view an explicit end.
            append(&mut bytes, &[129, 0, 0, 0])?;
            return Ok(View {
                bytes,
                flac: true,
                id3_frames: 0,
                timestamps: Vec::new(),
            });
        }
    }
    Err(MetadataError::Limit("FLAC text block count"))
}
fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], MetadataError> {
    let e = p
        .checked_add(n)
        .filter(|e| *e <= b.len())
        .ok_or(invalid("Vorbis text extent"))?;
    let value = &b[*p..e];
    *p = e;
    Ok(value)
}
fn vorbis_lengths(b: &[u8]) -> Result<(), MetadataError> {
    let mut p = 0;
    let vendor = le(take(b, &mut p, 4)?) as usize;
    take(b, &mut p, vendor)?;
    let count = le(take(b, &mut p, 4)?) as usize;
    if count > MAX_TAGS {
        return Err(MetadataError::Limit("Vorbis text count"));
    }
    for _ in 0..count {
        let n = le(take(b, &mut p, 4)?) as usize;
        let value = take(b, &mut p, n)?;
        let split = value
            .iter()
            .position(|b| *b == b'=')
            .ok_or(invalid("Vorbis missing separator"))?;
        let key = &value[..split];
        if key.is_empty() || key.len() > 128 || !key.iter().all(|b| (32..=125).contains(b)) {
            return Err(invalid("Vorbis key"));
        }
        let cover = key.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE")
            || key.eq_ignore_ascii_case(b"COVERART");
        if !cover && value[split + 1..].contains(&0) {
            return Err(invalid("Vorbis text NUL"));
        }
        if !cover && n - split - 1 > MAX_FIELD_BYTES {
            return Err(MetadataError::Limit("Vorbis text field"));
        }
    }
    if p != b.len() {
        return Err(invalid("Vorbis trailing bytes"));
    }
    Ok(())
}
fn wav(
    reader: &mut Reader<'_>,
    sig: &[u8; 12],
    cancel: &AtomicBool,
) -> Result<View, MetadataError> {
    let (limit, mut offset, mut sizes) = if &sig[..4] == b"RF64" {
        crate::metadata::admission::rf64_sizes(reader, sig)?
    } else {
        (end(8, u64::from(le(&sig[4..8])), reader.len)?, 12, None)
    };
    if limit != reader.len {
        return Err(invalid("RIFF text size"));
    }
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    let mut traversal = offset;
    let mut id3_frames = 0;
    let mut timestamps = Vec::new();
    let mut seen_id3 = false;
    let mut data = false;
    let mut info_items = 0;
    for _ in usize::from(sizes.is_some())..MAX_CHUNKS {
        check_cancel(cancel)?;
        if offset == limit {
            break;
        }
        let mut h = [0; 8];
        reader.read(offset, &mut h)?;
        let declared = le(&h[4..]);
        let size = match sizes.as_mut() {
            Some(s) if &h[..4] == b"data" => {
                if declared != u32::MAX {
                    return Err(invalid("RF64 text data sentinel"));
                }
                s.data_size
            }
            Some(s) if declared == u32::MAX => {
                let i = s
                    .table
                    .iter()
                    .position(|(id, _)| id == &h[..4])
                    .ok_or(invalid("RF64 text size missing"))?;
                s.table.remove(i).1
            }
            _ => u64::from(declared),
        };
        let start = offset + 8;
        offset = end(
            start,
            size.checked_add(size & 1)
                .ok_or(invalid("WAV text extent"))?,
            limit,
        )?;
        traversal = traversal
            .checked_add(8 + if &h[..4] == b"data" { 0 } else { size })
            .ok_or(invalid("WAV text traversal"))?;
        if traversal > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("WAV text traversal"));
        }
        match &h[..4] {
            b"ds64" => return Err(invalid("unexpected text ds64")),
            b"data" => {
                if data {
                    return Err(invalid("multiple text data chunks"));
                }
                data = true;
            }
            b"LIST" => {
                if size < 4 {
                    return Err(invalid("short text LIST"));
                }
                let mut t = [0; 4];
                reader.read(start, &mut t)?;
                if &t == b"INFO" {
                    let b = read(reader, start + 4, size - 4)?;
                    info_lengths(&b, &mut info_items)?;
                    let mut list = b"INFO".to_vec();
                    append(&mut list, &b)?;
                    chunk(&mut bytes, b"LIST", &list)?;
                }
            }
            b"ID3 " | b"id3 " => {
                if seen_id3 {
                    return Err(MetadataError::Unsupported("multiple ID3 chunks"));
                }
                seen_id3 = true;
                let (tag, count, original_timestamps) = id3(reader, start, size, cancel)?;
                id3_frames = count;
                timestamps = original_timestamps;
                chunk(&mut bytes, b"id3 ", &tag)?;
            }
            _ => {}
        }
    }
    if offset != limit {
        return Err(MetadataError::Limit("WAV text chunk count"));
    }
    if sizes.is_some_and(|s| !s.table.is_empty()) {
        return Err(invalid("unused RF64 text sizes"));
    }
    // Padding avoids a Lofty LIST end check relative to file_len-12. This is
    // synthetic metadata framing, never source audio or technical properties.
    chunk(&mut bytes, b"data", &[0; 32])?;
    if bytes.len() + timestamps.iter().map(|t| t.bytes.len()).sum::<usize>() > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("combined text view bytes"));
    }
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(View {
        bytes,
        flac: false,
        id3_frames,
        timestamps,
    })
}
fn info_lengths(b: &[u8], count: &mut usize) -> Result<(), MetadataError> {
    let mut p = 0;
    while p < b.len() {
        let h = take(b, &mut p, 8)?;
        let n = le(&h[4..]) as usize;
        *count += 1;
        if *count > MAX_TAGS || n > MAX_FIELD_BYTES + 1 {
            return Err(MetadataError::Limit("INFO text items"));
        }
        if !h[..4]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(invalid("INFO text key"));
        }
        let v = take(b, &mut p, n)?;
        // Lofty reads a C string; prevent an embedded NUL from hiding content.
        let v = v.strip_suffix(&[0]).unwrap_or(v);
        if v.contains(&0) {
            return Err(invalid("INFO embedded NUL"));
        }
        take(b, &mut p, n & 1)?;
    }
    Ok(())
}
fn id3(
    reader: &mut Reader<'_>,
    start: u64,
    size: u64,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, usize, Vec<EncodedTimestamp>), MetadataError> {
    if size < 10 {
        return Err(invalid("short ID3 tag"));
    }
    let mut h = [0; 10];
    reader.read(start, &mut h)?;
    if &h[..3] != b"ID3" || !matches!(h[3], 2..=4) || h[4] != 0 {
        return Err(MetadataError::Unsupported("ID3 version/revision"));
    }
    if h[5] != 0 {
        return Err(MetadataError::Unsupported("ID3 tag flags/transforms"));
    }
    let declared = synchsafe(&h[6..])? as u64;
    if declared + 10 != size {
        return Err(invalid("ID3 chunk/tag size mismatch"));
    }
    let limit = end(start + 10, declared, reader.len)?;
    let mut p = start + 10;
    let mut body = Vec::new();
    let mut count = 0;
    let mut timestamps: Vec<EncodedTimestamp> = Vec::new();
    let mut timestamp_bytes = 0;
    let mut all_frames = 0;
    let header_len = if h[3] == 2 { 6 } else { 10 };
    while p < limit {
        check_cancel(cancel)?;
        let n = (limit - p).min(header_len) as usize;
        let mut f = [0; 10];
        reader.read(p, &mut f[..n])?;
        if f[0] == 0 {
            if f[..n].iter().any(|b| *b != 0) {
                return Err(invalid("ID3 padding"));
            }
            let tail = read(reader, p + n as u64, limit - p - n as u64)?;
            if tail.iter().any(|b| *b != 0) {
                return Err(invalid("ID3 padding tail"));
            }
            break;
        }
        if n < header_len as usize {
            return Err(invalid("truncated ID3 frame header"));
        }
        all_frames += 1;
        if all_frames > MAX_TAGS {
            return Err(MetadataError::Limit("ID3 frame count"));
        }
        let key_len = if h[3] == 2 { 3 } else { 4 };
        if !f[..key_len]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(invalid("ID3 frame ID"));
        }
        let frame_size = if h[3] == 2 {
            u32::from_be_bytes([0, f[3], f[4], f[5]]) as u64
        } else if h[3] == 4 {
            synchsafe(&f[4..8])? as u64
        } else {
            u32::from_be_bytes(f[4..8].try_into().unwrap()) as u64
        };
        let content = p + header_len;
        p = end(content, frame_size, limit)?;
        // Pictures/lyrics/binary payloads are skipped by original extent. Only
        // native T* frames enter Lofty. Transformation refusal is conservative.
        if f[0] == b'T' {
            let original_key = std::str::from_utf8(&f[..key_len]).unwrap();
            let key = if h[3] == 2 {
                normalized_id3_key(original_key)
            } else {
                original_key
            };
            // Role/person lists are outside this selected-text slice. They use
            // an existing nonselectable policy, like other structured payloads.
            if structured_id3_key(key) {
                continue;
            }
            if h[3] != 2 && f[9] != 0 {
                return Err(MetadataError::Unsupported(
                    "ID3 frame transforms/compression",
                ));
            }
            if frame_size == 0 {
                return Err(invalid("empty ID3 text frame body"));
            }
            if frame_size > (MAX_FIELD_BYTES * 2 + 512) as u64 {
                return Err(MetadataError::Limit("ID3 text frame bytes"));
            }
            if body.len() + timestamp_bytes + header_len as usize + frame_size as usize
                > MAX_METADATA_BYTES
            {
                return Err(MetadataError::Limit("ID3 combined text bytes"));
            }
            let payload = read(reader, content, frame_size)?;
            text_extents(key, &payload)?;
            if timestamp_id3_key(key) {
                if timestamps.iter().any(|t| t.key == key) {
                    return Err(MetadataError::Unsupported("duplicate ID3 timestamp frame"));
                }
                timestamp_bytes += payload.len();
                timestamps.push(EncodedTimestamp {
                    key: key.to_owned(),
                    version: h[3],
                    bytes: payload,
                });
            } else {
                append(&mut body, &f[..header_len as usize])?;
                append(&mut body, &payload)?;
                count += 1;
            }
        }
    }
    h[6..].copy_from_slice(&sync(body.len()));
    let mut out = h.to_vec();
    append(&mut out, &body)?;
    Ok((out, count, timestamps))
}

/// Lofty's terminated description reader and custom UTF-16 content decoder
/// can consume/discard an unmatched byte or accept EOF instead of a separator.
/// Check the original complete frame, not its decoded values or frame count.
/// This validates framing only; Lofty remains the encoding/text decoder.
pub(crate) fn text_extents(key: &str, payload: &[u8]) -> Result<(), MetadataError> {
    let encoding = payload[0];
    let bytes = &payload[1..];
    let wide = matches!(encoding, 1 | 2);
    if wide && !bytes.len().is_multiple_of(2) {
        return Err(invalid(if encoding == 2 {
            "odd-byte ID3 UTF-16BE text"
        } else {
            "odd-byte ID3 UTF-16 text"
        }));
    }
    if key == "TXXX" {
        let terminated = if wide {
            bytes.as_chunks::<2>().0.contains(&[0, 0])
        } else {
            bytes.contains(&0)
        };
        if !terminated {
            return Err(invalid("unterminated ID3 custom description"));
        }
    }
    // Lofty removes BOM code units anywhere in a UTF-16 buffer and uses one
    // byte order for it. Refuse ambiguous originals rather than silently
    // transforming mixed-order values or an embedded marker into good text.
    if wide {
        let mut bom = None;
        let mut boundary = true;
        for unit in bytes.as_chunks::<2>().0 {
            if matches!(unit, [255, 254] | [254, 255]) {
                if encoding != 1 || !boundary || bom.is_some_and(|b| b != *unit) {
                    return Err(MetadataError::Unsupported("ambiguous ID3 UTF-16 BOM"));
                }
                bom = Some(*unit);
                boundary = false;
            } else {
                boundary = *unit == [0, 0];
            }
        }
    }
    Ok(())
}
