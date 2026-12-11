//! Checked native carrier extents. Unknown audio/opaque bodies are skipped.
//! ID3 frames are decoded independently by Lofty so repeated TXXX descriptions
//! never pass through its replacement-on-insert container representation.
use super::*;
use crate::metadata::{
    MAX_CHUNKS, MAX_HEADER_BYTES, MAX_METADATA_BYTES, MAX_TAGS,
    reader::Reader,
    technical::{Container, Stream},
};
use lofty::{
    config::{GlobalOptions, ParseOptions, ParsingMode, apply_global_options},
    file::AudioFile,
    flac::FlacFile,
    id3::v2::{ExtendedTextFrame, FrameFlags, Id3v2Version},
    mp4::{AtomData, AtomIdent, Mp4File},
    wavpack::WavPackFile,
};
use std::io::Cursor;
fn invalid(s: &'static str) -> MetadataError {
    MetadataError::Invalid(s)
}
fn end(start: u64, n: u64, limit: u64) -> Result<u64, MetadataError> {
    start
        .checked_add(n)
        .filter(|v| *v <= limit)
        .ok_or(invalid("loudness extent"))
}
fn region(r: &mut Reader<'_>, start: u64, n: u64) -> Result<Vec<u8>, MetadataError> {
    end(start, n, r.len)?;
    if n > MAX_METADATA_BYTES as u64 {
        return Err(MetadataError::Limit("loudness region"));
    }
    let mut b = vec![0; n as usize];
    r.read(start, &mut b)?;
    Ok(b)
}
/// Exact fixed headers have no heap owner and preserve the same read charge.
fn fixed_header<const N: usize>(r: &mut Reader<'_>, start: u64) -> Result<[u8; N], MetadataError> {
    end(start, N as u64, r.len)?;
    let mut bytes = [0; N];
    r.read(start, &mut bytes)?;
    Ok(bytes)
}
fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn be(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], MetadataError> {
    let e = p
        .checked_add(n)
        .filter(|e| *e <= b.len())
        .ok_or(invalid("loudness field extent"))?;
    let v = &b[*p..e];
    *p = e;
    Ok(v)
}
fn text(b: &[u8]) -> Result<&str, MetadataError> {
    std::str::from_utf8(b).map_err(|_| MetadataError::Unsupported("loudness text encoding"))
}
fn options() -> ParseOptions {
    ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false)
        .implicit_conversions(false)
        .max_junk_bytes(0)
        .parsing_mode(ParsingMode::Strict)
}
fn comments(bytes: &[u8], carrier: Carrier) -> Result<Native, MetadataError> {
    let mut out = Native::new(carrier, CarrierAssociation::SelectedStream);
    let mut p = 0;
    let vendor = le(take(bytes, &mut p, 4)?) as usize;
    text(take(bytes, &mut p, vendor)?)?;
    let count = le(take(bytes, &mut p, 4)?) as usize;
    if count > MAX_TAGS {
        return Err(MetadataError::Limit("loudness comment count"));
    }
    out.framed_count = count;
    for _ in 0..count {
        let n = le(take(bytes, &mut p, 4)?) as usize;
        let raw = take(bytes, &mut p, n)?;
        let split = raw
            .iter()
            .position(|v| *v == b'=')
            .ok_or(invalid("loudness comment separator"))?;
        let name = &raw[..split];
        if name.is_empty() || name.len() > 128 || !name.iter().all(|b| (32..=125).contains(b)) {
            return Err(invalid("loudness comment key"));
        }
        if let Some(k) = key(text(name)?) {
            out.push(k, text(&raw[split + 1..])?)?;
        }
    }
    if p != bytes.len() && carrier != Carrier::OpusTags {
        return Err(invalid("loudness comment trailing bytes"));
    }
    // RFC 7845 section 5.2 permits opaque binary/padding after the declared
    // OpusTags comment list. It is not another occurrence or a text value.
    let bytes = &bytes[..p];
    // Lofty's native comment decoder receives only the admitted metadata view.
    // Compare every known occurrence with the original framing, so normalization
    // or replacement cannot conceal a malformed/conflicting duplicate.
    let mut view = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((48000u64 << 44) | (1 << 41) | (15 << 36) | 16).to_be_bytes());
    view.extend(stream);
    view.push(132);
    view.extend(&(bytes.len() as u32).to_be_bytes()[1..]);
    view.extend(bytes);
    if view.len() > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("loudness native comment view"));
    }
    let file = FlacFile::read_from(&mut Cursor::new(view), options())
        .map_err(|_| invalid("loudness Lofty comments"))?;
    let mut decoded: [Vec<String>; 6] = Default::default();
    if let Some(tag) = file.vorbis_comments() {
        for (name, value) in tag.items() {
            if let Some(k) = key(name)
                && out.unsupported[k].is_none()
            {
                decoded[k].push(value.to_owned());
            }
        }
    }
    for (k, values) in decoded.iter().enumerate() {
        if out.unsupported[k].is_none() && *values != out.values[k] {
            return Err(MetadataError::Unsupported(
                "loudness native comment multiplicity lost",
            ));
        }
    }
    Ok(out)
}
pub(super) fn read(
    r: &mut Reader<'_>,
    stream: &Stream,
    cancel: &AtomicBool,
) -> Result<(Vec<Native>, Option<i16>), MetadataError> {
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(MAX_METADATA_BYTES)
            .use_custom_resolvers(false),
    );
    if stream.stream_count != 1 {
        return Err(MetadataError::Unsupported(
            "loudness selected stream association",
        ));
    }
    let carriers = match stream.container {
        Container::Flac => vec![flac(r, cancel)?],
        Container::Wave | Container::Rf64 => chunks(r, false, cancel)?,
        Container::Aiff => chunks(r, true, cancel)?,
        Container::Mp3 => {
            let mut prefix = [0; 10];
            let n = r.len.min(prefix.len() as u64) as usize;
            r.read(0, &mut prefix[..n])?;
            let h = &prefix[..n];
            let mut v = Vec::new();
            if h.starts_with(b"ID3") {
                if h.len() < 10 {
                    return Err(invalid("truncated loudness ID3 header"));
                }
                let n = 10 + synchsafe(&h[6..10])? as u64;
                v.push(id3(r, 0, n, cancel)?);
            }
            if let Some(ape) = ape(r, cancel)? {
                v.push(ape);
            }
            v
        }
        Container::Vorbis | Container::Opus => return ogg(r, stream, cancel),
        Container::Mp4 => vec![mp4(r, cancel)?],
        Container::WavPack => ape(r, cancel)?.into_iter().collect(),
        _ => {
            return Err(MetadataError::Unsupported(
                "loudness carrier qualification incomplete",
            ));
        }
    };
    Ok((carriers, None))
}
fn flac(r: &mut Reader<'_>, cancel: &AtomicBool) -> Result<Native, MetadataError> {
    if fixed_header::<4>(r, 0)? != *b"fLaC" {
        return Err(invalid("loudness FLAC signature"));
    }
    let mut p = 4;
    let mut found = None;
    for index in 0..MAX_CHUNKS {
        super::super::check_cancel(cancel)?;
        let h = fixed_header::<4>(r, p)?;
        let n = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
        let start = p + 4;
        p = end(start, n, r.len)?;
        if p > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("loudness FLAC traversal"));
        }
        if index == 0 && (h[0] & 127 != 0 || n != 34) {
            return Err(invalid("loudness STREAMINFO"));
        }
        if (index > 0 && h[0] & 127 == 0) || h[0] & 127 == 127 {
            return Err(invalid("loudness FLAC duplicate/reserved block"));
        }
        if h[0] & 127 == 4 {
            if found.is_some() {
                return Err(invalid("multiple loudness comment blocks"));
            }
            found = Some(comments(&region(r, start, n)?, Carrier::VorbisComments)?);
        }
        if h[0] & 128 != 0 {
            return Ok(found.unwrap_or_else(|| {
                Native::new(Carrier::VorbisComments, CarrierAssociation::SelectedStream)
            }));
        }
    }
    Err(MetadataError::Limit("loudness FLAC blocks"))
}
fn synchsafe(b: &[u8]) -> Result<usize, MetadataError> {
    if b.len() != 4 || b.iter().any(|v| *v > 127) {
        return Err(invalid("loudness ID3 synchsafe"));
    }
    Ok(b.iter().fold(0, |n, v| (n << 7) | usize::from(*v)))
}
fn id3(
    r: &mut Reader<'_>,
    start: u64,
    size: u64,
    cancel: &AtomicBool,
) -> Result<Native, MetadataError> {
    let h = fixed_header::<10>(r, start)?;
    if &h[..3] != b"ID3" || !matches!(h[3], 3 | 4) || h[4] != 0 || h[5] != 0 {
        return Err(MetadataError::Unsupported(
            "loudness ID3 version/transforms",
        ));
    }
    if synchsafe(&h[6..])? as u64 + 10 != size {
        return Err(invalid("loudness ID3 size"));
    }
    let limit = end(start, size, r.len)?;
    let mut p = start + 10;
    let mut out = Native::new(
        Carrier::Id3v2 { major: h[3] },
        CarrierAssociation::FileContainer,
    );
    let mut count = 0;
    while p < limit {
        super::super::check_cancel(cancel)?;
        if count == MAX_TAGS {
            return Err(MetadataError::Limit("loudness ID3 frame count"));
        }
        count += 1;
        let mut frame = [0; 10];
        let n = (limit - p).min(frame.len() as u64) as usize;
        r.read(p, &mut frame[..n])?;
        let f = &frame[..n];
        if f[0] == 0 {
            if region(r, p, limit - p)?.iter().any(|v| *v != 0) {
                return Err(invalid("loudness ID3 padding"));
            }
            break;
        }
        if f.len() != 10
            || !f[..4]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(invalid("loudness ID3 header"));
        }
        let n = if h[3] == 4 {
            synchsafe(&f[4..8])? as u64
        } else {
            u64::from(be(&f[4..8]))
        };
        let content = p + 10;
        p = end(content, n, limit)?;
        if &f[..4] != b"TXXX" {
            continue;
        }
        if f[8] != 0 || f[9] != 0 {
            return Err(MetadataError::Unsupported("loudness ID3 frame transform"));
        }
        if n == 0 || n > (super::super::MAX_FIELD_BYTES * 2 + 512) as u64 {
            return Err(MetadataError::Limit("loudness ID3 payload"));
        }
        let payload = region(r, content, n)?;
        // Share existing original-byte encoding/separator/BOM refusal.
        super::super::text::framing::text_extents("TXXX", &payload)?;
        let version = if h[3] == 4 {
            Id3v2Version::V4
        } else {
            Id3v2Version::V3
        };
        id3_values(&payload, version, &mut out)?;
    }
    out.framed_count = count;
    Ok(out)
}
/// Establish original encoding-aware content spans before Lofty can trim NULs.
/// Admit at most one final encoding-unit terminator. Additional terminators are
/// empty original values; v2.3 never admits embedded multi-value content.
fn id3_values(
    payload: &[u8],
    version: Id3v2Version,
    out: &mut Native,
) -> Result<(), MetadataError> {
    let unit = if matches!(payload[0], 1 | 2) { 2 } else { 1 };
    let separator = payload[1..]
        .chunks_exact(unit)
        .position(|b| b.iter().all(|v| *v == 0))
        .ok_or(invalid("loudness TXXX description separator"))?;
    let start = 1 + (separator + 1) * unit;
    let prefix = &payload[..start];
    let mut content = &payload[start..];
    if content.len() >= unit && content[content.len() - unit..].iter().all(|v| *v == 0) {
        content = &content[..content.len() - unit];
    }
    let mut begin = 0;
    let mut spans = 0;
    let mut known = None;
    for finish in (0..content.len())
        .step_by(unit)
        .filter(|p| content[*p..*p + unit].iter().all(|v| *v == 0))
        .chain(std::iter::once(content.len()))
    {
        spans += 1;
        if spans > MAX_TAGS {
            return Err(MetadataError::Limit("loudness ID3 content occurrences"));
        }
        let mut encoded = prefix.to_vec();
        encoded.extend_from_slice(&content[begin..finish]);
        let mut cursor = Cursor::new(&encoded);
        let native = ExtendedTextFrame::parse(&mut cursor, FrameFlags::default(), version)
            .map_err(|_| invalid("loudness Lofty TXXX span"))?
            .ok_or(invalid("empty loudness TXXX"))?;
        if cursor.position() != encoded.len() as u64 {
            return Err(MetadataError::Unsupported(
                "loudness TXXX unconsumed span bytes",
            ));
        }
        if let Some(k) = key(&native.description) {
            known = Some(k);
            out.push(k, &native.content)?;
        }
        begin = finish + unit;
    }
    if version == Id3v2Version::V3
        && spans > 1
        && let Some(k) = known
    {
        out.invalid[k] = Some(LoudnessReason::Malformed);
    }
    Ok(())
}
fn chunks(
    r: &mut Reader<'_>,
    aiff: bool,
    cancel: &AtomicBool,
) -> Result<Vec<Native>, MetadataError> {
    let h = fixed_header::<12>(r, 0)?;
    let is_rf = &h[..4] == b"RF64";
    let (limit, mut p, mut sizes) = if is_rf && !aiff {
        crate::metadata::admission::rf64_sizes(r, &h)?
    } else {
        let n = if aiff { be(&h[4..8]) } else { le(&h[4..8]) };
        (end(8, u64::from(n), r.len)?, 12, None)
    };
    if limit != r.len
        || (aiff && (&h[..4] != b"FORM" || !matches!(&h[8..], b"AIFF" | b"AIFC")))
        || (!aiff && (!matches!(&h[..4], b"RIFF" | b"RF64") || &h[8..] != b"WAVE"))
    {
        return Err(invalid("loudness chunk signature"));
    }
    let mut out = Vec::new();
    let mut traversal = 12;
    for _ in 0..MAX_CHUNKS {
        super::super::check_cancel(cancel)?;
        if p == limit {
            if sizes.is_some_and(|s| !s.table.is_empty()) {
                return Err(invalid("loudness RF64 unused sizes"));
            }
            return Ok(out);
        }
        let c = fixed_header::<8>(r, p)?;
        let declared = if aiff { be(&c[4..]) } else { le(&c[4..]) };
        let n = match sizes.as_mut() {
            Some(s) if &c[..4] == b"data" => {
                if declared != u32::MAX {
                    return Err(invalid("loudness RF64 data size"));
                }
                s.data_size
            }
            Some(s) if declared == u32::MAX => {
                let i = s
                    .table
                    .iter()
                    .position(|(id, _)| id == &c[..4])
                    .ok_or(invalid("loudness RF64 size"))?;
                s.table.remove(i).1
            }
            _ => u64::from(declared),
        };
        let start = p + 8;
        p = end(
            start,
            n.checked_add(n & 1).ok_or(invalid("loudness chunk pad"))?,
            limit,
        )?;
        traversal += 8;
        if !matches!(&c[..4], b"data" | b"SSND") {
            traversal += n;
        }
        if traversal > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("loudness chunk traversal"));
        }
        if matches!(&c[..4], b"ID3 " | b"id3 ") {
            if !out.is_empty() {
                return Err(MetadataError::Unsupported("multiple loudness ID3 chunks"));
            }
            out.push(id3(r, start, n, cancel)?);
        }
    }
    Err(MetadataError::Limit("loudness chunk count"))
}
// Ogg's non-reflected CRC, initial value zero, without a final XOR. Separate
// spans avoid copying lacing and body into another page-sized allocation.
fn crc(mut value: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        value ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            value = if value & 0x80000000 != 0 {
                (value << 1) ^ 0x04c11db7
            } else {
                value << 1
            };
        }
    }
    value
}
#[cfg(test)]
#[path = "../../../dev/tests/header_parsing_20261109.rs"]
mod header_controls;
fn ogg(
    r: &mut Reader<'_>,
    stream: &Stream,
    cancel: &AtomicBool,
) -> Result<(Vec<Native>, Option<i16>), MetadataError> {
    let opus = stream.container == Container::Opus;
    let mut p = 0;
    let mut serial = None;
    let mut sequence = 0;
    let mut packet = Vec::new();
    let mut packets = 0;
    let mut header = None;
    for _ in 0..MAX_CHUNKS {
        super::super::check_cancel(cancel)?;
        let mut h = fixed_header::<27>(r, p)?;
        if &h[..4] != b"OggS" || h[4] != 0 || h[5] & !7 != 0 {
            return Err(invalid("loudness Ogg header"));
        }
        let page_serial = le(&h[14..]);
        let seq = le(&h[18..]);
        if serial.is_none() {
            if h[5] & 2 == 0 || h[5] & 1 != 0 || seq != 0 {
                return Err(invalid("loudness Ogg BOS"));
            }
            serial = Some(page_serial);
        }
        if serial != Some(page_serial) {
            return Err(MetadataError::Unsupported(
                "loudness multiplexed Ogg association",
            ));
        }
        if seq != sequence
            || (h[5] & 1 != 0) != !packet.is_empty()
            || (sequence > 0 && h[5] & 2 != 0)
        {
            return Err(invalid("loudness Ogg sequence/continuation"));
        }
        sequence = sequence
            .checked_add(1)
            .ok_or(invalid("loudness Ogg sequence overflow"))?;
        let mut segments = [0; 255];
        let lacing = &mut segments[..usize::from(h[26])];
        r.read(p + 27, lacing)?;
        let body_size = lacing.iter().map(|n| u64::from(*n)).sum();
        let body = region(r, p + 27 + lacing.len() as u64, body_size)?;
        let expected = le(&h[22..]);
        h[22..26].fill(0);
        if crc(crc(crc(0, &h), lacing), &body) != expected {
            return Err(invalid("loudness Ogg CRC"));
        }
        p = end(p, 27 + lacing.len() as u64 + body_size, r.len)?;
        if p > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("loudness Ogg traversal"));
        }
        let mut offset = 0;
        for &n in lacing.iter() {
            if packet.len() + usize::from(n) > MAX_METADATA_BYTES {
                return Err(MetadataError::Limit("loudness Ogg packet"));
            }
            packet.extend_from_slice(&body[offset..offset + usize::from(n)]);
            offset += usize::from(n);
            if n == 255 {
                continue;
            }
            if packets == 0 {
                if opus {
                    if packet.len() != 19
                        || &packet[..8] != b"OpusHead"
                        || packet[8] != 1
                        || packet[18] != 0
                    {
                        return Err(MetadataError::Unsupported("loudness OpusHead profile"));
                    }
                    header = Some(i16::from_le_bytes(packet[16..18].try_into().unwrap()));
                } else if packet.len() != 30 || &packet[..7] != b"\x01vorbis" {
                    return Err(invalid("loudness Vorbis identification"));
                }
            } else {
                let prefix = if opus {
                    b"OpusTags".as_slice()
                } else {
                    b"\x03vorbis".as_slice()
                };
                if !packet.starts_with(prefix) {
                    return Err(invalid("loudness Ogg comment signature"));
                }
                let mut comment = &packet[prefix.len()..];
                if !opus {
                    comment = comment
                        .strip_suffix(&[1])
                        .ok_or(invalid("loudness Vorbis framing bit"))?;
                }
                let native = comments(
                    comment,
                    if opus {
                        Carrier::OpusTags
                    } else {
                        Carrier::VorbisComments
                    },
                )?;
                // Symphonia exposes the selected Ogg serial. Optional FFmpeg's
                // single-stream index is independently associated by single BOS.
                if !opus && stream.stream_id != page_serial {
                    return Err(MetadataError::Unsupported(
                        "loudness Ogg selected serial mismatch",
                    ));
                }
                return Ok((vec![native], header));
            }
            packets += 1;
            packet.clear();
        }
        if h[5] & 4 != 0 {
            return Err(invalid("loudness Ogg ended before comments"));
        }
    }
    Err(MetadataError::Limit("loudness Ogg page count"))
}
fn ape(r: &mut Reader<'_>, cancel: &AtomicBool) -> Result<Option<Native>, MetadataError> {
    if r.len < 32 {
        return Ok(None);
    }
    super::super::check_cancel(cancel)?;
    let mut finish = r.len;
    if r.len >= 128 && fixed_header::<3>(r, r.len - 128)? == *b"TAG" {
        finish -= 128;
    }
    if finish < 32 {
        return Ok(None);
    }
    let footer = fixed_header::<32>(r, finish - 32)?;
    if &footer[..8] != b"APETAGEX" {
        return Ok(None);
    }
    let version = le(&footer[8..]);
    if version != 2000 {
        return Err(MetadataError::Unsupported("loudness APE version"));
    }
    let size = u64::from(le(&footer[12..]));
    let count = le(&footer[16..]) as usize;
    let flags = le(&footer[20..]);
    if size < 32 || size > finish || size > MAX_METADATA_BYTES as u64 || count > MAX_TAGS {
        return Err(MetadataError::Limit("loudness APE extent/count"));
    }
    if flags & 0x60000000 != 0 || flags & 0x1fffffff != 0 || footer[24..].iter().any(|v| *v != 0) {
        return Err(invalid("loudness APE footer flags"));
    }
    let start = finish - size;
    if flags & 0x80000000 != 0 {
        if start < 32 {
            return Err(invalid("loudness APE header extent"));
        }
        let head = fixed_header::<32>(r, start - 32)?;
        if head[..20] != footer[..20]
            || le(&head[20..]) != (flags | 0x20000000)
            || head[24..] != footer[24..]
        {
            return Err(invalid("loudness APE header/footer mismatch"));
        }
    }
    let bytes = region(r, start, size - 32)?;
    let mut p = 0;
    let mut out = Native::new(
        Carrier::Ape { version: 2000 },
        CarrierAssociation::FileContainer,
    );
    out.framed_count = count;
    for _ in 0..count {
        super::super::check_cancel(cancel)?;
        let n = le(take(&bytes, &mut p, 4)?) as usize;
        let item_flags = le(take(&bytes, &mut p, 4)?);
        let tail = &bytes[p..];
        let z = tail
            .iter()
            .position(|v| *v == 0)
            .filter(|n| *n >= 2 && *n <= 255)
            .ok_or(invalid("loudness APE key extent"))?;
        let name = text(take(&bytes, &mut p, z)?)?;
        if !name.as_bytes().iter().all(|b| (32..=126).contains(b)) {
            return Err(invalid("loudness APE key"));
        }
        take(&bytes, &mut p, 1)?;
        let value = take(&bytes, &mut p, n)?;
        if let Some(k) = key(name) {
            if item_flags & !1 != 0 {
                out.unavailable(k, LoudnessReason::UnsupportedEncoding, 1)?;
            } else {
                // Parse one original item at a time: ApeTag::insert replaces
                // repeated keys if an entire tag is handed to Lofty.
                let mut item = (n as u32).to_le_bytes().to_vec();
                item.extend(item_flags.to_le_bytes());
                item.extend(name.as_bytes());
                item.push(0);
                item.extend(value);
                let mut view = vec![0; 256];
                view.extend(&item);
                view.extend(b"APETAGEX");
                view.extend(2000u32.to_le_bytes());
                view.extend(((item.len() + 32) as u32).to_le_bytes());
                view.extend(1u32.to_le_bytes());
                view.extend([0; 12]);
                if view.len() > MAX_METADATA_BYTES {
                    return Err(MetadataError::Limit("loudness native APE view"));
                }
                let file = WavPackFile::read_from(&mut Cursor::new(view), options())
                    .map_err(|_| invalid("loudness Lofty APE"))?;
                let native = file
                    .ape()
                    .and_then(|tag| tag.get(name))
                    .and_then(|item| item.text_values())
                    .ok_or(MetadataError::Unsupported(
                        "loudness APE native item unavailable",
                    ))?;
                let decoded: Vec<_> = native.collect();
                let original: Vec<_> = text(value)?.split('\0').collect();
                if decoded != original {
                    return Err(MetadataError::Unsupported(
                        "loudness APE native multiplicity lost",
                    ));
                }
                for part in decoded {
                    out.push(k, part)?;
                }
            }
        }
    }
    if p != bytes.len() {
        return Err(invalid("loudness APE trailing bytes"));
    }
    Ok(Some(out))
}
#[derive(Clone, Copy)]
struct BoxExtent {
    kind: [u8; 4],
    body: u64,
    end: u64,
}
fn atom(
    r: &mut Reader<'_>,
    p: u64,
    limit: u64,
    budget: &mut usize,
) -> Result<BoxExtent, MetadataError> {
    *budget += 1;
    if *budget > MAX_CHUNKS {
        return Err(MetadataError::Limit("loudness MP4 box count"));
    }
    end(p, 8, limit)?;
    let h = fixed_header::<8>(r, p)?;
    let n = be(&h);
    let (size, head) = if n == 1 {
        end(p, 16, limit)?;
        let ext = fixed_header::<8>(r, p + 8)?;
        (u64::from_be_bytes(ext), 16)
    } else if n == 0 {
        (limit - p, 8)
    } else {
        (u64::from(n), 8)
    };
    if size < head {
        return Err(invalid("loudness MP4 box size"));
    }
    Ok(BoxExtent {
        kind: h[4..8].try_into().unwrap(),
        body: p + head,
        end: end(p, size, limit)?,
    })
}
fn mp4(r: &mut Reader<'_>, cancel: &AtomicBool) -> Result<Native, MetadataError> {
    if &fixed_header::<8>(r, 0)?[4..8] != b"ftyp" {
        return Err(invalid("loudness MP4 ftyp"));
    }
    let mut out = Native::new(
        Carrier::Mp4ItunesFreeform,
        CarrierAssociation::FileContainer,
    );
    let mut budget = 0;
    let mut moov = false;
    let mut metadata = false;
    mp4_boxes(
        r,
        0,
        r.len,
        0,
        &mut budget,
        &mut out,
        &mut moov,
        &mut metadata,
        cancel,
    )?;
    if !moov {
        return Err(invalid("loudness MP4 missing moov"));
    }
    Ok(out)
}
#[allow(clippy::too_many_arguments)]
fn mp4_boxes(
    r: &mut Reader<'_>,
    mut p: u64,
    limit: u64,
    depth: u8,
    budget: &mut usize,
    out: &mut Native,
    moov: &mut bool,
    metadata: &mut bool,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    if depth > 5 {
        return Err(MetadataError::Limit("loudness MP4 depth"));
    }
    while p < limit {
        super::super::check_cancel(cancel)?;
        let a = atom(r, p, limit, budget)?;
        p = a.end;
        match &a.kind {
            b"moov" if depth == 0 => {
                if *moov {
                    return Err(MetadataError::Unsupported("multiple loudness MP4 moov"));
                }
                *moov = true;
                mp4_boxes(r, a.body, a.end, 1, budget, out, moov, metadata, cancel)?;
            }
            b"udta" if depth == 1 => {
                mp4_boxes(r, a.body, a.end, 2, budget, out, moov, metadata, cancel)?
            }
            b"meta" if matches!(depth, 1 | 2) => {
                if fixed_header::<4>(r, a.body)? != [0, 0, 0, 0] {
                    return Err(MetadataError::Unsupported("loudness MP4 meta version"));
                }
                mp4_boxes(r, a.body + 4, a.end, 3, budget, out, moov, metadata, cancel)?;
            }
            b"ilst" if depth == 3 => {
                if *metadata {
                    return Err(MetadataError::Unsupported(
                        "multiple loudness MP4 ilst associations",
                    ));
                }
                *metadata = true;
                mp4_boxes(r, a.body, a.end, 4, budget, out, moov, metadata, cancel)?;
            }
            b"----" if depth == 4 => freeform(r, a, budget, out, cancel)?,
            _ => {}
        }
    }
    Ok(())
}
fn freeform(
    r: &mut Reader<'_>,
    a: BoxExtent,
    budget: &mut usize,
    out: &mut Native,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut p = a.body;
    let mut mean = None;
    let mut name = None;
    let mut data = Vec::new();
    while p < a.end {
        super::super::check_cancel(cancel)?;
        let c = atom(r, p, a.end, budget)?;
        p = c.end;
        match &c.kind {
            b"mean" | b"name" => {
                if c.end - c.body < 4 {
                    return Err(invalid("loudness freeform label"));
                }
                let b = region(r, c.body, c.end - c.body)?;
                if b[..4] != [0, 0, 0, 0] {
                    return Err(MetadataError::Unsupported(
                        "loudness freeform label version",
                    ));
                }
                if b.len() > 132 {
                    return Err(MetadataError::Limit("loudness freeform label length"));
                }
                let value = text(&b[4..])?.to_owned();
                let slot = if &c.kind == b"mean" {
                    &mut mean
                } else {
                    &mut name
                };
                if slot.replace(value).is_some() {
                    return Err(invalid("duplicate loudness freeform label"));
                }
            }
            b"data" => {
                if c.end - c.body < 8 {
                    return Err(invalid("loudness freeform data"));
                }
                // Retain every original data atom independently, including its
                // type/locale; never use Ilst::get's merged first atom.
                data.push(region(r, c.body, c.end - c.body)?);
            }
            _ => return Err(MetadataError::Unsupported("loudness freeform child")),
        }
    }
    let (Some(mean), Some(name)) = (mean, name) else {
        return Err(invalid("loudness freeform labels missing"));
    };
    if let Some(k) = key(&name) {
        if mean != "com.apple.iTunes" {
            out.foreign_namespace[k] = true;
            return Ok(());
        }
        out.qualified_namespace[k] = true;
        // Every qualified original data value is counted, even if another
        // occurrence made the key unavailable. Foreign atoms never alter it.
        out.record(k, data.len().max(1))?;
        let mut supported = !data.is_empty();
        if data.is_empty() {
            out.unsupported[k] = Some(LoudnessReason::UnsupportedEncoding);
        }
        for b in &data {
            if be(b) != 1 || be(&b[4..]) != 0 {
                supported = false;
                out.unsupported[k] = Some(LoudnessReason::UnsupportedEncoding);
            }
        }
        if supported {
            // Isolate this original freeform atom before Lofty's Ilst insertion
            // can merge equal identifiers from separate occurrences.
            let box_bytes = |kind: &[u8; 4], data: &[u8]| {
                let mut b = ((data.len() + 8) as u32).to_be_bytes().to_vec();
                b.extend(kind);
                b.extend(data);
                b
            };
            let mut label = vec![0; 4];
            label.extend(mean.as_bytes());
            let mut body = box_bytes(b"mean", &label);
            let mut label = vec![0; 4];
            label.extend(name.as_bytes());
            body.extend(box_bytes(b"name", &label));
            for value in &data {
                body.extend(box_bytes(b"data", value));
            }
            let ilst = box_bytes(b"ilst", &box_bytes(b"----", &body));
            let mut meta = vec![0; 4];
            meta.extend(ilst);
            let mut view = box_bytes(b"ftyp", b"M4A \0\0\0\0M4A ");
            view.extend(box_bytes(
                b"moov",
                &box_bytes(b"udta", &box_bytes(b"meta", &meta)),
            ));
            if view.len() > MAX_METADATA_BYTES {
                return Err(MetadataError::Limit("loudness native MP4 view"));
            }
            let file = Mp4File::read_from(&mut Cursor::new(view), options())
                .map_err(|_| invalid("loudness Lofty freeform"))?;
            let ident = AtomIdent::Freeform {
                mean: mean.as_str().into(),
                name: name.as_str().into(),
            };
            let native =
                file.ilst()
                    .and_then(|tag| tag.get(&ident))
                    .ok_or(MetadataError::Unsupported(
                        "loudness MP4 native atom unavailable",
                    ))?;
            let mut decoded = Vec::new();
            for value in native.data() {
                if let AtomData::UTF8(value) = value {
                    decoded.push(value.as_str());
                } else {
                    return Err(MetadataError::Unsupported("loudness MP4 native data type"));
                }
            }
            let original: Vec<_> = data
                .iter()
                .map(|v| text(&v[8..]))
                .collect::<Result<_, _>>()?;
            if decoded != original {
                return Err(MetadataError::Unsupported(
                    "loudness MP4 native multiplicity lost",
                ));
            }
            for value in decoded {
                out.push_recorded(k, value)?;
            }
        }
    }
    Ok(())
}
