use super::{
    MAX_CHUNKS, MAX_FIELD_BYTES, MAX_HEADER_BYTES, MAX_METADATA_BYTES, MAX_TAGS, MetadataError,
    check_cancel, reader::Reader,
};
use std::sync::atomic::AtomicBool;

const MIN_RETAINED_CAPACITY: usize = 256;

pub(crate) struct Projection {
    #[cfg_attr(
        not(any(test, feature = "legacy-diagnostics")),
        allow(
            dead_code,
            reason = "Legacy decoder/test projection payload; default metadata diagnostics use technical fields only"
        )
    )]
    pub bytes: Vec<u8>,
    #[cfg_attr(
        not(any(test, feature = "legacy-diagnostics")),
        allow(dead_code, reason = "Legacy decoder/test parser hint")
    )]
    pub format: &'static std::ffi::CStr,
    pub duration_ms: u64,
    pub duration_frames: u64,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    #[cfg_attr(
        not(any(test, feature = "legacy-diagnostics")),
        allow(dead_code, reason = "Legacy decoder/test virtual projection extent")
    )]
    pub virtual_len: u64,
    /// Playback maps only this original payload after the bounded projection.
    #[cfg_attr(
        not(any(test, feature = "legacy-diagnostics")),
        allow(dead_code, reason = "Legacy decoder/test source payload extent")
    )]
    pub audio_offset: u64,
    #[cfg_attr(
        not(any(test, feature = "legacy-diagnostics")),
        allow(dead_code, reason = "Legacy decoder/test source payload extent")
    )]
    pub audio_len: u64,
}
fn invalid(s: &'static str) -> MetadataError {
    MetadataError::Invalid(s)
}
fn u32le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}
fn field(bytes: &[u8]) -> Result<&str, MetadataError> {
    if bytes.len() > MAX_FIELD_BYTES {
        return Err(MetadataError::Limit("tag field"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("tag UTF-8"))?;
    if text.contains('\0') {
        return Err(invalid("tag NUL"));
    }
    Ok(text)
}
fn bounded_end(start: u64, size: u64, len: u64) -> Result<u64, MetadataError> {
    start
        .checked_add(size)
        .filter(|end| *end <= len)
        .ok_or(invalid("chunk extent"))
}
fn format_fields(rate: u32, channels: u16, bits: u16) -> Result<(), MetadataError> {
    if rate == 0
        || rate > 768_000
        || channels == 0
        || channels > 32
        || !matches!(bits, 8 | 16 | 24 | 32)
    {
        return Err(MetadataError::Unsupported("sample format"));
    }
    Ok(())
}
pub(super) fn admit(
    reader: &mut Reader<'_>,
    cancel: &AtomicBool,
) -> Result<Projection, MetadataError> {
    admit_inner(reader, cancel, false)
}
/// Playback additionally admits IEEE float WAV and checks explicit mono/stereo
/// FLAC layouts. Ordinary metadata admission keeps its existing format contract.
#[cfg(any(test, feature = "legacy-diagnostics"))]
pub(crate) fn admit_playback(
    reader: &mut Reader<'_>,
    cancel: &AtomicBool,
) -> Result<Projection, MetadataError> {
    admit_inner(reader, cancel, true)
}
fn admit_inner(
    reader: &mut Reader<'_>,
    cancel: &AtomicBool,
    allow_float: bool,
) -> Result<Projection, MetadataError> {
    let mut signature = [0; 12];
    reader.read(0, &mut signature)?;
    if &signature[..4] == b"fLaC" {
        flac(reader, &signature, cancel, allow_float)
    } else if matches!(&signature[..4], b"RIFF" | b"RF64") && &signature[8..] == b"WAVE" {
        wav(reader, &signature, cancel, allow_float)
    } else {
        Err(MetadataError::Unsupported(
            "native FLAC or RIFF/RF64 PCM WAV required",
        ))
    }
}
fn flac(
    reader: &mut Reader<'_>,
    signature: &[u8; 12],
    cancel: &AtomicBool,
    playback: bool,
) -> Result<Projection, MetadataError> {
    let mut offset = 4;
    let mut info = None;
    let mut comments = Vec::new();
    let mut source_tag_count = 0u32;
    let mut channel_mask = FlacChannelMask::Absent;
    let mut ended = false;
    for index in 0..MAX_CHUNKS {
        check_cancel(cancel)?;
        let mut header = [0; 4];
        if index == 0 {
            header.copy_from_slice(&signature[4..8]);
        } else {
            reader.read(offset, &mut header)?;
        }
        let size = u32::from_be_bytes([0, header[1], header[2], header[3]]) as u64;
        let kind = header[0] & 127;
        let start = offset + 4;
        offset = bounded_end(start, size, reader.len)?;
        if offset > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("FLAC header traversal"));
        }
        if index == 0 && kind != 0 {
            return Err(invalid("FLAC STREAMINFO ordering"));
        }
        match kind {
            0 => {
                if info.is_some() || size != 34 {
                    return Err(invalid("FLAC STREAMINFO"));
                }
                let mut bytes = [0; 34];
                // Ordering and uniqueness above admit only the first block here.
                // The same pinned reader already completed these four bytes.
                bytes[..4].copy_from_slice(&signature[8..]);
                reader.read(start + 4, &mut bytes[4..])?;
                let min_block = u16::from_be_bytes(bytes[..2].try_into().unwrap());
                let max_block = u16::from_be_bytes(bytes[2..4].try_into().unwrap());
                if min_block < 16 || max_block < min_block {
                    return Err(invalid("FLAC block size"));
                }
                info = Some(bytes);
            }
            4 => {
                if size > MAX_METADATA_BYTES as u64 {
                    return Err(MetadataError::Limit("Vorbis comments"));
                }
                let mut bytes = vec![0; size as usize];
                reader.read(start, &mut bytes)?;
                vorbis(
                    &bytes,
                    &mut comments,
                    &mut source_tag_count,
                    playback.then_some(&mut channel_mask),
                )?;
            }
            127 => return Err(invalid("reserved FLAC block")),
            // Artwork, seek tables, application blocks and cues are traversed
            // using declared extents, never read/materialized or passed native.
            _ => {}
        }
        if header[0] & 128 != 0 {
            ended = true;
            break;
        }
    }
    if !ended {
        return Err(MetadataError::Limit("FLAC block count"));
    }
    let info = info.ok_or(invalid("missing STREAMINFO"))?;
    let packed = u64::from_be_bytes(info[10..18].try_into().unwrap());
    let rate = (packed >> 44) as u32;
    let channels = ((packed >> 41) & 7) as u16 + 1;
    let bits = ((packed >> 36) & 31) as u16 + 1;
    let samples = packed & ((1u64 << 36) - 1);
    if rate == 0 || rate > 655_350 || !(4..=32).contains(&bits) {
        return Err(MetadataError::Unsupported("FLAC sample format"));
    }
    // Device playback currently interprets mono/stereo by count. A valid
    // nondefault mask is unsupported here, not an invalid FLAC file. Preserve
    // standalone multichannel decoder admission; device playback rejects it.
    if playback && channels <= 2 && !channel_mask.is_default_for(channels) {
        return Err(MetadataError::Unsupported("FLAC playback channel layout"));
    }
    // All retained tags are already bounded. Reserve only the final projected
    // header; playback retains this buffer for the whole decoder lifetime.
    let projection_size = 54 + comments.len();
    if projection_size > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("metadata projection"));
    }
    // Preserve every original tag/projection check above. Only the decoder's
    // native projection omits descriptions; import/preparation still need them.
    if playback {
        comments = Vec::new();
    }
    let projection_size = 54 + comments.len();
    let mut bytes = Vec::with_capacity(projection_size);
    bytes.extend_from_slice(b"fLaC\0\0\0\x22");
    bytes.extend_from_slice(&info);
    let mut count_cursor = 0;
    let mut tag_count = 0u32;
    while count_cursor < comments.len() {
        let size = u32le(&comments[count_cursor..]) as usize;
        count_cursor += 4 + size;
        tag_count += 1;
    }
    let size = comments.len() + 8;
    bytes.extend_from_slice(&[132, (size >> 16) as u8, (size >> 8) as u8, size as u8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&tag_count.to_le_bytes());
    bytes.extend_from_slice(&comments);
    debug_assert_eq!(bytes.len(), projection_size);
    if bytes.len() > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("metadata projection"));
    }
    Ok(Projection {
        audio_offset: offset,
        audio_len: reader.len - offset,
        virtual_len: bytes.len() as u64,
        bytes,
        format: c"flac",
        duration_ms: samples * 1000 / u64::from(rate),
        duration_frames: samples,
        rate,
        channels,
        bits,
    })
}
fn take<'a>(bytes: &'a [u8], offset: &mut usize, n: usize) -> Result<&'a [u8], MetadataError> {
    let end = offset
        .checked_add(n)
        .filter(|end| *end <= bytes.len())
        .ok_or(invalid("Vorbis length"))?;
    let result = &bytes[*offset..end];
    *offset = end;
    Ok(result)
}
/// Grow only for retained fields. Reserve before either part of a record is
/// appended so Vec's implicit geometric growth cannot exceed the existing cap.
fn reserve_retained(output: &mut Vec<u8>, additional: usize) -> Result<(), MetadataError> {
    let needed = output
        .len()
        .checked_add(additional)
        .filter(|needed| *needed <= MAX_METADATA_BYTES)
        .ok_or(MetadataError::Limit("tag scratch bytes"))?;
    if needed > output.capacity() {
        let capacity = output
            .capacity()
            .saturating_mul(2)
            .max(MIN_RETAINED_CAPACITY)
            .max(needed)
            .min(MAX_METADATA_BYTES);
        output.reserve_exact(capacity - output.len());
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum FlacChannelMask {
    Absent,
    Value(u32),
    Unsupported,
}
impl FlacChannelMask {
    fn observe(&mut self, value: &str) {
        let value = value.trim_ascii();
        let (digits, radix) = value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
            .map_or((value, 10), |digits| (digits, 16));
        // RFC 9639 uses hexadecimal. Accept exact decimal values too for
        // compatibility with existing FFmpeg numeric-mask inputs; no signs,
        // partial parses, or implicit octal interpretation are admitted.
        let parsed = (!digits.is_empty()
            && digits.bytes().all(|byte| {
                if radix == 16 {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
            }))
        .then(|| u32::from_str_radix(digits, radix).ok())
        .flatten()
        .filter(|mask| *mask != 0 && *mask & !0x3ffff == 0);
        *self = match (*self, parsed) {
            (Self::Absent, Some(mask)) => Self::Value(mask),
            (Self::Value(previous), Some(mask)) if previous == mask => Self::Value(mask),
            _ => Self::Unsupported,
        };
    }
    fn is_default_for(self, channels: u16) -> bool {
        match self {
            Self::Absent => true,
            Self::Value(mask) => matches!((channels, mask), (1, 4) | (2, 3)),
            Self::Unsupported => false,
        }
    }
}
fn vorbis(
    bytes: &[u8],
    output: &mut Vec<u8>,
    total: &mut u32,
    mut channel_mask: Option<&mut FlacChannelMask>,
) -> Result<(), MetadataError> {
    let mut cursor = 0;
    let vendor_size = u32le(take(bytes, &mut cursor, 4)?) as usize;
    field(take(bytes, &mut cursor, vendor_size)?)?;
    let count = u32le(take(bytes, &mut cursor, 4)?) as usize;
    if count > MAX_TAGS || count + *total as usize > MAX_TAGS {
        return Err(MetadataError::Limit("tag count"));
    }
    for _ in 0..count {
        let size = u32le(take(bytes, &mut cursor, 4)?) as usize;
        let tag = take(bytes, &mut cursor, size)?;
        let text = field(tag)?;
        let (key, value) = text
            .split_once('=')
            .ok_or(invalid("Vorbis tag separator"))?;
        if key.eq_ignore_ascii_case("WAVEFORMATEXTENSIBLE_CHANNEL_MASK")
            && let Some(mask) = channel_mask.as_deref_mut()
        {
            mask.observe(value);
        }
        if ["title", "artist", "album", "date", "year"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            if output.len() + tag.len() + 4 + 54 > MAX_METADATA_BYTES {
                return Err(MetadataError::Limit("tag total"));
            }
            reserve_retained(output, 4 + tag.len())?;
            output.extend_from_slice(&(size as u32).to_le_bytes());
            output.extend_from_slice(tag);
        }
    }
    // Count all source tags across blocks; projected count is calculated below.
    *total += count as u32;
    if cursor != bytes.len() {
        return Err(invalid("Vorbis trailing bytes"));
    }
    Ok(())
}
fn wav(
    reader: &mut Reader<'_>,
    signature: &[u8; 12],
    cancel: &AtomicBool,
    allow_float: bool,
) -> Result<Projection, MetadataError> {
    let rf64 = &signature[..4] == b"RF64";
    let (end, mut offset, mut sizes) = if rf64 {
        rf64_sizes(reader, signature)?
    } else {
        (
            bounded_end(8, u32le(&signature[4..8]) as u64, reader.len)?,
            12,
            None,
        )
    };
    if end != reader.len {
        return Err(invalid("RIFF size"));
    }
    let mut traversed = offset;
    let mut fmt = None;
    let mut data_size = None;
    let mut audio_offset = 0;
    let mut tags = Vec::new();
    let mut tag_count = 0;
    for _ in usize::from(rf64)..MAX_CHUNKS {
        check_cancel(cancel)?;
        if offset == end {
            break;
        }
        let mut header = [0; 8];
        reader.read(offset, &mut header)?;
        let declared = u32le(&header[4..]);
        let size = match sizes.as_mut() {
            Some(sizes) if &header[..4] == b"data" => {
                if declared != u32::MAX {
                    return Err(invalid("RF64 data size sentinel"));
                }
                sizes.data_size
            }
            Some(sizes) if declared == u32::MAX => {
                let index = sizes
                    .table
                    .iter()
                    .position(|(id, _)| id == &header[..4])
                    .ok_or(invalid("RF64 missing chunk size"))?;
                sizes.table.remove(index).1
            }
            _ => u64::from(declared),
        };
        let start = offset + 8;
        let padded = size.checked_add(size & 1).ok_or(invalid("chunk extent"))?;
        offset = bounded_end(start, padded, end)?;
        traversed = traversed
            .checked_add(8 + if &header[..4] == b"data" { 0 } else { size })
            .ok_or(invalid("header arithmetic"))?;
        if traversed > MAX_HEADER_BYTES {
            return Err(MetadataError::Limit("WAV header traversal"));
        }
        match &header[..4] {
            b"ds64" => return Err(invalid("unexpected ds64 chunk")),
            b"fmt " => {
                if fmt.is_some() || !(16..=40).contains(&size) {
                    return Err(MetadataError::Unsupported("WAV fmt chunk"));
                }
                let mut bytes = vec![0; size as usize];
                reader.read(start, &mut bytes)?;
                fmt = Some(bytes);
            }
            b"data" => {
                audio_offset = start;
                if data_size.replace(size).is_some() {
                    return Err(MetadataError::Unsupported("multiple WAV data chunks"));
                }
            }
            b"LIST" => wav_list(reader, start, size, &mut tags, &mut tag_count)?,
            _ => {}
        }
    }
    if offset != end {
        return Err(MetadataError::Limit("WAV chunk count"));
    }
    let mut fmt = fmt.ok_or(invalid("missing WAV fmt"))?;
    let code = u16::from_le_bytes(fmt[..2].try_into().unwrap());
    let channels = u16::from_le_bytes(fmt[2..4].try_into().unwrap());
    let rate = u32le(&fmt[4..8]);
    let align = u16::from_le_bytes(fmt[12..14].try_into().unwrap());
    let bits = u16::from_le_bytes(fmt[14..16].try_into().unwrap());
    let mut valid_bits = bits;
    let mut subformat = code;
    if code == 65534 {
        if fmt.len() != 40
            || u16::from_le_bytes(fmt[16..18].try_into().unwrap()) != 22
            || &fmt[26..40] != b"\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71"
        {
            return Err(MetadataError::Unsupported("WAV extensible subformat"));
        }
        subformat = u16::from_le_bytes(fmt[24..26].try_into().unwrap());
        let valid = u16::from_le_bytes(fmt[18..20].try_into().unwrap());
        if valid != bits && !(subformat == 1 && valid == 24 && bits == 32) {
            return Err(MetadataError::Unsupported("WAV padded sample format"));
        }
        valid_bits = valid;
        if allow_float {
            // Playback currently exposes count-only mono/stereo source layout.
            // A zero mask is direct-out, and e.g. FL+FC is not stereo. Admit
            // only layouts that the downstream default can represent exactly.
            let mask = u32le(&fmt[20..24]);
            if !matches!((channels, mask), (1, 4) | (2, 3)) {
                return Err(MetadataError::Unsupported("WAV playback channel layout"));
            }
        }
    }
    if subformat != 1 && !(allow_float && subformat == 3 && bits == 32) {
        return Err(MetadataError::Unsupported("WAV requires integer PCM"));
    }
    format_fields(rate, channels, bits)?;
    if valid_bits != bits {
        // FFmpeg 8.0.3 interprets valid24/align32 as its legacy PCM_F24LE
        // format. Project the same left-aligned integer payload as PCM_S32LE
        // instead; retain the source's valid precision separately in bits.
        fmt[18..20].copy_from_slice(&bits.to_le_bytes());
    }
    if u32::from(align) != u32::from(channels) * u32::from(bits) / 8
        || u32le(&fmt[8..12])
            != rate
                .checked_mul(u32::from(align))
                .ok_or(invalid("WAV byte rate"))?
    {
        return Err(invalid("WAV alignment or byte rate"));
    }
    let data_size = data_size.ok_or(invalid("missing WAV data"))?;
    if data_size % u64::from(align) != 0 {
        return Err(invalid("partial PCM frame"));
    }
    let frames = data_size / u64::from(align);
    if let Some(sizes) = &sizes {
        if !sizes.table.is_empty() {
            return Err(invalid("unused RF64 chunk size"));
        }
        if sizes.samples != 0 && sizes.samples != frames {
            return Err(invalid("RF64 sample count"));
        }
    }
    // RIFF/RF64 prefix, fmt header/padding, optional INFO and data header.
    // fmt is at most 40 bytes and tags are bounded before this calculation.
    let projection_size = if rf64 { 64 } else { 28 }
        + fmt.len()
        + (fmt.len() & 1)
        + if tags.is_empty() { 0 } else { 12 + tags.len() };
    if projection_size > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("metadata projection"));
    }
    let mut bytes = Vec::with_capacity(projection_size);
    if rf64 {
        bytes.extend_from_slice(b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0");
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.extend_from_slice(&frames.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"fmt ");
    } else {
        bytes.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
    }
    bytes.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&fmt);
    if fmt.len() & 1 != 0 {
        bytes.push(0);
    }
    if !tags.is_empty() {
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&((tags.len() + 4) as u32).to_le_bytes());
        bytes.extend_from_slice(b"INFO");
        bytes.extend_from_slice(&tags);
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(if rf64 { u32::MAX } else { data_size as u32 }).to_le_bytes());
    debug_assert_eq!(bytes.len(), projection_size);
    if bytes.len() > MAX_METADATA_BYTES {
        return Err(MetadataError::Limit("metadata projection"));
    }
    let virtual_len = (bytes.len() as u64)
        .checked_add(data_size)
        .filter(|len| *len <= i64::MAX as u64)
        .ok_or(MetadataError::Limit("projected WAV size"))?;
    if rf64 {
        bytes[20..28].copy_from_slice(&(virtual_len - 8).to_le_bytes());
    } else {
        let riff_size = u32::try_from(virtual_len - 8)
            .map_err(|_| MetadataError::Limit("projected RIFF size"))?;
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    }
    let duration_ms = u64::try_from(u128::from(frames) * 1000 / u128::from(rate))
        .map_err(|_| MetadataError::Limit("WAV duration"))?;
    Ok(Projection {
        audio_offset,
        audio_len: data_size,
        bytes,
        virtual_len,
        format: c"wav",
        duration_ms,
        duration_frames: frames,
        rate,
        channels,
        bits: valid_bits,
    })
}

/// The caller has already checked the complete chunk extent, required padding
/// and traversal budget. Only INFO payload is materialized for native metadata.
fn wav_list(
    reader: &mut Reader<'_>,
    start: u64,
    size: u64,
    tags: &mut Vec<u8>,
    tag_count: &mut usize,
) -> Result<(), MetadataError> {
    if size < 4 {
        return Err(invalid("short WAV LIST type"));
    }
    let mut list_type = [0; 4];
    reader.read(start, &mut list_type)?;
    if &list_type != b"INFO" {
        return Ok(());
    }
    if size > MAX_METADATA_BYTES as u64 {
        return Err(MetadataError::Limit("WAV INFO"));
    }
    let mut bytes = vec![0; size as usize - 4];
    if !bytes.is_empty() {
        reader.read(start + 4, &mut bytes)?;
    }
    riff_info(&bytes, tags, tag_count)
}

pub(super) struct Rf64Sizes {
    pub(super) data_size: u64,
    samples: u64,
    // At most MAX_CHUNKS entries; unrelated chunks are skipped by extent.
    pub(super) table: Vec<([u8; 4], u64)>,
}

pub(super) fn rf64_sizes(
    reader: &mut Reader<'_>,
    signature: &[u8; 12],
) -> Result<(u64, u64, Option<Rf64Sizes>), MetadataError> {
    if u32le(&signature[4..8]) != u32::MAX {
        return Err(invalid("RF64 size sentinel"));
    }
    let mut header = [0; 8];
    reader.read(12, &mut header)?;
    let size = u32le(&header[4..]);
    if &header[..4] != b"ds64" || size < 28 {
        return Err(invalid("RF64 first ds64 chunk"));
    }
    if u64::from(size) > 28 + MAX_CHUNKS as u64 * 12 {
        return Err(MetadataError::Limit("RF64 size table"));
    }
    let offset = bounded_end(20, u64::from(size) + u64::from(size & 1), reader.len)?;
    let mut bytes = vec![0; size as usize];
    reader.read(20, &mut bytes)?;
    let count = u32le(&bytes[24..28]) as usize;
    if count > MAX_CHUNKS {
        return Err(MetadataError::Limit("RF64 size table"));
    }
    if bytes.len() != 28 + count * 12 {
        return Err(invalid("RF64 size table length"));
    }
    let end = bounded_end(
        8,
        u64::from_le_bytes(bytes[..8].try_into().unwrap()),
        reader.len,
    )?;
    let data_size = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    let samples = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    if data_size > i64::MAX as u64 || samples > i64::MAX as u64 {
        return Err(invalid("RF64 size range"));
    }
    let mut table = Vec::with_capacity(count);
    for entry in bytes[28..].as_chunks::<12>().0 {
        let id = entry[..4].try_into().unwrap();
        if matches!(&id, b"data" | b"ds64") {
            return Err(invalid("RF64 size table identifier"));
        }
        table.push((id, u64::from_le_bytes(entry[4..].try_into().unwrap())));
    }
    Ok((
        end,
        offset,
        Some(Rf64Sizes {
            data_size,
            samples,
            table,
        }),
    ))
}
fn riff_info(bytes: &[u8], output: &mut Vec<u8>, count: &mut usize) -> Result<(), MetadataError> {
    let mut cursor = 0;
    while cursor < bytes.len() {
        *count += 1;
        if *count > MAX_TAGS {
            return Err(MetadataError::Limit("INFO tag count"));
        }
        let header = take(bytes, &mut cursor, 8)?;
        let size = u32le(&header[4..]) as usize;
        let value = take(bytes, &mut cursor, size)?;
        if size & 1 != 0 {
            take(bytes, &mut cursor, 1)?;
        }
        let value = value.strip_suffix(&[0]).unwrap_or(value);
        field(value)?;
        if matches!(&header[..4], b"INAM" | b"IART" | b"IPRD" | b"ICRD") {
            if output.len() + size + 8 + 64 > MAX_METADATA_BYTES {
                return Err(MetadataError::Limit("INFO tag total"));
            }
            reserve_retained(output, 8 + size + (size & 1))?;
            output.extend_from_slice(header);
            output.extend_from_slice(value);
            if value.len() != size {
                output.push(0);
            }
            if size & 1 != 0 {
                output.push(0);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_scratch_batch2.rs"]
mod scratch_batch2;

#[cfg(test)]
#[path = "../../dev/tests/wav_list_admission.rs"]
mod list_admission_tests;
