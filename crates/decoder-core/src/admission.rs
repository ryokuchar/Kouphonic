//! Bounded container framing checks, not a tag reader or alternative decoder.
use crate::source::{Meter, View};
use crate::*;
use std::sync::{Arc, Mutex};

struct Header<'a> {
    source: &'a mut dyn AdmittedSource,
    cancel: &'a Cancellation,
    read: u64,
}
impl Header<'_> {
    fn check_range(&mut self, offset: u64, n: usize) -> Result<()> {
        if self.cancel.is_requested() {
            return Err(Error::Canceled);
        }
        self.read = self
            .read
            .checked_add(n as u64)
            .ok_or(Error::Limit("header bytes"))?;
        if self.read > MAX_HEADER_BYTES {
            return Err(Error::Limit("header bytes"));
        }
        if offset
            .checked_add(n as u64)
            .is_none_or(|end| end > self.source.byte_len())
        {
            return Err(Error::Invalid("truncated container header"));
        }
        Ok(())
    }
    fn read_into(&mut self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        for (i, chunk) in bytes.chunks_mut(MAX_READ_BYTES).enumerate() {
            let result =
                self.source
                    .read_exact_at(offset + (i * MAX_READ_BYTES) as u64, chunk, self.cancel);
            source::complete_read(result, self.cancel)?;
        }
        Ok(())
    }
    fn get(&mut self, offset: u64, n: usize) -> Result<Vec<u8>> {
        self.check_range(offset, n)?;
        let mut bytes = vec![0; n];
        self.read_into(offset, &mut bytes)?;
        Ok(bytes)
    }
    fn fixed<const N: usize>(&mut self, offset: u64) -> Result<[u8; N]> {
        self.check_range(offset, N)?;
        let mut bytes = [0; N];
        self.read_into(offset, &mut bytes)?;
        Ok(bytes)
    }
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().expect("checked field"))
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().expect("checked field"))
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().expect("checked field"))
}

pub(crate) fn admit(
    mut source: Box<dyn AdmittedSource>,
    cancel: Cancellation,
) -> Result<(View, SourceIdentity, StreamSpec)> {
    let identity = source.identity();
    if identity.object_key.is_empty()
        || identity.object_key.len() > 128
        || identity.size != source.byte_len()
        || identity.size > i64::MAX as u64
    {
        return Err(Error::Invalid("admitted source identity/extent"));
    }
    let mut r = Header {
        source: source.as_mut(),
        cancel: &cancel,
        read: 0,
    };
    let magic = r.get(0, 4)?;
    let (header, offset, len, mut spec) = match magic.as_slice() {
        b"fLaC" => flac(&mut r)?,
        b"RIFF" => wave(&mut r, false)?,
        b"RF64" => wave(&mut r, true)?,
        _ => {
            return Err(Error::Unsupported(
                "content container; only native FLAC and PCM/float WAV/RF64",
            ));
        }
    };
    if !source_rate_supported(spec.sample_rate)
        || !(1..=MAX_POSITIONED_CHANNELS).contains(&spec.channels)
    {
        return Err(Error::Unsupported("source rate/channel count"));
    }
    spec.time_base = Rational {
        numerator: 1,
        denominator: spec.sample_rate,
    };
    let view = View {
        source,
        cancel,
        header,
        audio_offset: offset,
        audio_len: len,
        pos: 0,
        meter: Arc::new(Mutex::new(Meter::default())),
    };
    Ok((view, identity, spec))
}
fn spec(
    container: Container,
    rate: u32,
    mask: u32,
    native: NativeEncoding,
    total: Option<u64>,
) -> StreamSpec {
    StreamSpec {
        container,
        sample_rate: rate,
        channel_mask: mask,
        channels: mask.count_ones() as usize,
        native,
        declared_frames: total,
        trim: Trim::NoDelayOrPadding,
        time_base: Rational {
            numerator: 1,
            denominator: rate,
        },
        stream_id: 0,
        revision: 1,
    }
}
fn flac(r: &mut Header<'_>) -> Result<(Vec<u8>, u64, u64, StreamSpec)> {
    let first = r.get(4, 38)?;
    if first[0] & 127 != 0 || first[1..4] != [0, 0, 34] {
        return Err(Error::Invalid("FLAC STREAMINFO must be first and 34 bytes"));
    }
    let info = &first[4..];
    let min = u16::from_be_bytes(info[..2].try_into().unwrap());
    let max = u16::from_be_bytes(info[2..4].try_into().unwrap());
    let frame_size = u32::from_be_bytes([0, info[7], info[8], info[9]]) as usize;
    if min < 16 || max < min || frame_size > MAX_PACKET_BYTES {
        return Err(Error::Limit("FLAC block/frame extent"));
    }
    let word = u64::from_be_bytes(info[10..18].try_into().unwrap());
    let rate = (word >> 44) as u32;
    let channels = ((word >> 41) & 7) as usize + 1;
    let bits = ((word >> 36) & 31) as u8 + 1;
    if bits < 4 {
        return Err(Error::Unsupported("FLAC precision"));
    }
    let total = word & 0xF_FFFF_FFFF;
    let masks = [4, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f];
    let mask = masks[channels - 1];
    let mut offset = 42u64;
    let mut last = first[0] & 128 != 0;
    let mut count = 1;
    while !last {
        count += 1;
        if count > 4096 {
            return Err(Error::Limit("FLAC metadata blocks"));
        }
        let head = r.get(offset, 4)?;
        let kind = head[0] & 127;
        let len = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
        if kind == 0 || kind == 127 {
            return Err(Error::Invalid("FLAC metadata type"));
        }
        offset = offset.checked_add(4).ok_or(Error::Limit("header offset"))?;
        if offset
            .checked_add(len as u64)
            .is_none_or(|v| v > r.source.byte_len())
        {
            return Err(Error::Invalid("truncated FLAC metadata"));
        }
        if offset + len as u64 > MAX_HEADER_BYTES {
            return Err(Error::Limit("FLAC metadata extent"));
        }
        if kind == 4 {
            check_flac_mask(&r.get(offset, len)?, mask)?;
        }
        offset += len as u64;
        last = head[0] & 128 != 0;
    }
    let mut header = b"fLaC".to_vec();
    header.extend_from_slice(&first);
    header[4] = 128;
    Ok((
        header,
        offset,
        r.source.byte_len() - offset,
        spec(
            Container::Flac,
            rate,
            mask,
            NativeEncoding::Integer {
                signed: true,
                container_bits: bits,
                valid_bits: bits,
            },
            (total != 0).then_some(total),
        ),
    ))
}
fn check_flac_mask(bytes: &[u8], mask: u32) -> Result<()> {
    let mut pos = 0;
    let mut next = || -> Result<&[u8]> {
        let len = bytes
            .get(pos..pos + 4)
            .ok_or(Error::Invalid("FLAC comment length"))?;
        pos += 4;
        let end = pos
            .checked_add(u32le(len) as usize)
            .ok_or(Error::Invalid("FLAC comment extent"))?;
        let item = bytes
            .get(pos..end)
            .ok_or(Error::Invalid("FLAC comment extent"))?;
        pos = end;
        Ok(item)
    };
    // Vendor, then count; use a separate cursor after the vendor.
    let vendor = next()?;
    let mut pos = 4 + vendor.len();
    let count = u32le(
        bytes
            .get(pos..pos + 4)
            .ok_or(Error::Invalid("FLAC comment count"))?,
    );
    pos += 4;
    if count > 4096 {
        return Err(Error::Limit("FLAC comments"));
    }
    let mut seen = false;
    for _ in 0..count {
        let n = u32le(
            bytes
                .get(pos..pos + 4)
                .ok_or(Error::Invalid("FLAC comment length"))?,
        ) as usize;
        pos += 4;
        let end = pos
            .checked_add(n)
            .ok_or(Error::Invalid("FLAC comment extent"))?;
        let v = bytes
            .get(pos..end)
            .ok_or(Error::Invalid("FLAC comment extent"))?;
        pos = end;
        if let Some(eq) = v.iter().position(|c| *c == b'=')
            && v[..eq].eq_ignore_ascii_case(b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK")
        {
            if seen {
                return Err(Error::Invalid("duplicate FLAC channel mask"));
            }
            seen = true;
            let text = std::str::from_utf8(&v[eq + 1..])
                .map_err(|_| Error::Invalid("FLAC channel mask"))?;
            let parsed =
                if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16)
                } else {
                    text.parse()
                };
            if parsed.ok() != Some(mask) {
                return Err(Error::Unsupported("conflicting FLAC channel mask"));
            }
        }
    }
    if pos != bytes.len() {
        return Err(Error::Invalid("FLAC comment trailing bytes"));
    }
    Ok(())
}
const MAX_WAVE_CHUNKS: u64 = 4096;
fn rf64_error(error: crate::rf64_sizes::Error) -> Error {
    match error.class() {
        crate::rf64_sizes::Class::Invalid => Error::Invalid("RF64 table shape/size authority"),
        crate::rf64_sizes::Class::Limit => Error::Limit("RF64 table arithmetic/work"),
    }
}
struct Rf64Control {
    end: u64,
    next: u64,
    data_size: u64,
    samples: u64,
    count: u32,
    table: Vec<u8>,
    used: Vec<u8>,
}
#[cfg(test)]
pub(crate) fn rf64_control_layout() -> (usize, usize, usize) {
    (
        std::mem::size_of::<Rf64Control>(),
        std::mem::size_of::<crate::rf64_sizes::Resolver<'_, '_>>(),
        std::mem::size_of::<crate::rf64_sizes::TableLayout>(),
    )
}
fn rf64_control(r: &mut Header<'_>, raw_root: u32) -> Result<Rf64Control> {
    let chunk = r.fixed::<8>(12)?;
    let bytes = u32le(&chunk[4..]);
    if &chunk[..4] != b"ds64" || bytes == u32::MAX || bytes < 28 {
        return Err(Error::Invalid("RF64 first ds64 shape"));
    }
    let next = crate::rf64_sizes::checked_padded_end(20, u64::from(bytes)).map_err(rf64_error)?;
    if next > r.source.byte_len() {
        return Err(Error::Invalid("RF64 physical ds64 extent"));
    }
    let d = r.fixed::<28>(20)?;
    // Ordinary 32-bit sizes stay authoritative. The 64-bit field is a
    // substitution only for its sentinel, never a competing size authority.
    let end = if raw_root == u32::MAX {
        u64le(&d)
            .checked_add(8)
            .ok_or(Error::Limit("RF64 root extent"))?
    } else {
        u64::from(raw_root) + 8
    };
    if end != r.source.byte_len() || end < next {
        return Err(Error::Invalid("RF64 physical/root extent"));
    }
    let count = u32le(&d[24..]);
    let layout =
        crate::rf64_sizes::TableLayout::new(u64::from(bytes), count).map_err(rf64_error)?;
    let (table_bytes, scratch_bytes) = layout.host_lengths().map_err(rf64_error)?;
    debug_assert_eq!(table_bytes as u64, layout.table_bytes());
    debug_assert_eq!(scratch_bytes as u64, layout.scratch_bytes());
    let _opaque_reservation_bytes = layout.trailing_bytes();
    // Header::get charges the complete counted acquisition before allocation,
    // including previous control reads. Opaque reservation is never acquired.
    let table = r.get(48, table_bytes)?;
    let used = vec![0; scratch_bytes];
    Ok(Rf64Control {
        end,
        next,
        data_size: u64le(&d[8..]),
        samples: u64le(&d[16..]),
        count,
        table,
        used,
    })
}
fn wave(r: &mut Header<'_>, rf64: bool) -> Result<(Vec<u8>, u64, u64, StreamSpec)> {
    let root = r.fixed::<12>(0)?;
    if &root[8..12] != b"WAVE" {
        return Err(Error::Unsupported("RIFF form"));
    }
    let raw_root = u32le(&root[4..8]);
    let mut control = if rf64 {
        Some(rf64_control(r, raw_root)?)
    } else {
        None
    };
    let end = control.as_ref().map_or(u64::from(raw_root) + 8, |c| c.end);
    if end > r.source.byte_len() || end < 12 || (!rf64 && u32le(&root[4..8]) == u32::MAX) {
        return Err(Error::Invalid("RIFF extent"));
    }
    let mut offset = control.as_ref().map_or(12, |c| c.next);
    let mut fmt = None;
    let mut data = None;
    let ds64 = control.as_ref().map(|c| (c.end, c.data_size, c.samples));
    let mut sizes = if let Some(c) = control.as_mut() {
        let work = MAX_WAVE_CHUNKS
            .checked_mul(u64::from(c.count))
            .ok_or(Error::Limit("RF64 table lookup work"))?;
        Some(
            crate::rf64_sizes::Resolver::new(c.data_size, c.count, &c.table, &mut c.used, work)
                .map_err(rf64_error)?,
        )
    } else {
        None
    };
    let mut fact = None;
    let mut count = u64::from(rf64);
    while offset < end {
        count += 1;
        if count > MAX_WAVE_CHUNKS {
            return Err(Error::Limit("WAV chunks"));
        }
        if end - offset < 8 {
            return Err(Error::Invalid("partial WAV chunk header"));
        }
        let chunk = r.fixed::<8>(offset)?;
        let payload = offset + 8;
        let raw = u32le(&chunk[4..]);
        let size = if let Some(resolver) = sizes.as_mut() {
            resolver
                .resolve(chunk[..4].try_into().unwrap(), raw)
                .map_err(rf64_error)?
        } else {
            u64::from(raw)
        };
        let next = payload
            .checked_add(size)
            .and_then(|v| v.checked_add(size & 1))
            .ok_or(Error::Limit("WAV chunk extent"))?;
        if next > end {
            return Err(Error::Invalid("truncated WAV chunk"));
        }
        match &chunk[..4] {
            b"ds64" => {
                return Err(Error::Invalid("RF64 duplicate/nonfirst ds64"));
            }
            b"fmt " => {
                if fmt.is_some() || data.is_some() {
                    return Err(Error::Unsupported("WAV format chunk shape/order"));
                }
                if size < 16 {
                    return Err(Error::Invalid("WAV format prefix extent"));
                }
                // The complete physical chunk was checked above. Acquire only
                // the recognized control prefix; a PCM tail is opaque and its
                // cbSize is explicitly ignored. Distance is not read work.
                let mut prefix = [0; 40];
                prefix[..16].copy_from_slice(&r.fixed::<16>(payload)?);
                let mut prefix_len = 16;
                match u16le(&prefix) {
                    0xfffe => {
                        if size < 40 {
                            return Err(Error::Invalid("WAVE extensible shape"));
                        }
                        prefix[16..].copy_from_slice(&r.fixed::<24>(payload + 16)?);
                        prefix_len = 40;
                    }
                    3 if size == 18 => {
                        prefix[16..18].copy_from_slice(&r.fixed::<2>(payload + 16)?);
                        prefix_len = 18;
                    }
                    3 if size != 16 => {
                        return Err(Error::Unsupported("WAV extended float format"));
                    }
                    _ => {}
                }
                fmt = Some((prefix, prefix_len, size));
            }
            b"data" => {
                if data.is_some() || fmt.is_none() {
                    return Err(Error::Unsupported("WAV multiple data or data before fmt"));
                }
                data = Some((payload, size));
            }
            b"fact" => {
                if fact.is_some() || size < 4 {
                    return Err(Error::Unsupported("WAV fact shape"));
                }
                fact = Some(u64::from(u32le(&r.fixed::<4>(payload)?)));
            }
            _ => (),
        }
        offset = next;
    }
    // Reject unexplained bytes beyond the root, rather than hiding another data region.
    if end != r.source.byte_len() || (rf64 && ds64.is_none()) {
        return Err(Error::Invalid("WAV physical/root extent mismatch"));
    }
    let (prefix, prefix_len, fmt_size) = fmt.ok_or(Error::Invalid("WAV missing fmt"))?;
    let f = &prefix[..prefix_len];
    let (audio_offset, audio_len) = data.ok_or(Error::Invalid("WAV missing data"))?;
    let tag = u16le(&f);
    let channels = u16le(&f[2..]);
    let rate = u32le(&f[4..]);
    let align = u16le(&f[12..]);
    let bits = u16le(&f[14..]);
    let (kind, valid, mut mask) = if tag == 0xfffe {
        if f.len() != 40 || u16le(&f[16..]) < 22 || u64::from(u16le(&f[16..])) + 18 > fmt_size {
            return Err(Error::Invalid("WAVE extensible shape"));
        }
        if f[26..40] != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] {
            return Err(Error::Unsupported("WAVE subtype GUID"));
        }
        (u16le(&f[24..]), u16le(&f[18..]), u32le(&f[20..]))
    } else {
        if tag != 1 && f.len() != 16 && !(f.len() == 18 && u16le(&f[16..]) == 0) {
            return Err(Error::Unsupported("WAV extended format"));
        }
        (
            tag,
            bits,
            match channels {
                1 => 4,
                2 => 3,
                _ => {
                    return Err(Error::Unsupported(
                        "WAV multichannel requires explicit mask",
                    ));
                }
            },
        )
    };
    if channels == 0
        || usize::from(channels) > MAX_POSITIONED_CHANNELS
        || mask.count_ones() < u32::from(channels)
        || mask & !WAVE_POSITION_MASK != 0
    {
        return Err(Error::Unsupported("WAV channel mask"));
    }
    // WAVE assigns stored channels to increasing set-bit order; excess highest
    // bits are ignored. This never discards a stored channel or invents a role.
    let mut effective = 0;
    for _ in 0..channels {
        let role = 1 << mask.trailing_zeros();
        effective |= role;
        mask &= !role;
    }
    let mask = effective;
    // Classic PCM describes precision, with each sample occupying the minimum
    // whole bytes. Extensible describes stored width separately from precision.
    let stored = if tag == 1 && (1..=32).contains(&bits) {
        bits.div_ceil(8) * 8
    } else {
        bits
    };
    let native = match (kind, stored, valid) {
        (1, 8 | 16 | 24 | 32, valid) if (1..=stored).contains(&valid) => NativeEncoding::Integer {
            signed: stored != 8,
            container_bits: stored as u8,
            valid_bits: valid as u8,
        },
        (3, 32, 32) => NativeEncoding::F32,
        (3, 64, 64) => NativeEncoding::F64,
        _ => return Err(Error::Unsupported("WAV codec/precision profile")),
    };
    if align != channels * (stored / 8)
        || align == 0
        || audio_len % u64::from(align) != 0
        || u64::from(u32le(&f[8..])) != u64::from(rate) * u64::from(align)
    {
        return Err(Error::Invalid("WAV PCM frame/block/byte rate"));
    }
    let total = audio_len / u64::from(align);
    if fact.is_some_and(|v| v != total) || ds64.is_some_and(|(_, _, v)| v != 0 && v != total) {
        return Err(Error::Invalid("WAV contradictory sample count"));
    }
    if let Some(sizes) = sizes.as_ref() {
        let _unused_auxiliary_records = sizes.finish();
        let _lookup_record_visits = sizes.lookup_steps();
    }
    // No table/scratch/history survives admission or overlaps codec creation.
    drop(control);
    // Symphonia 0.6.1 lacks RF64. Present one bounded canonical RIFF header,
    // preserving physical PCM bytes and separately validated 64-bit extents.
    // Set valid bits to container bits to prevent upstream valid-bit shifting;
    // retain actual valid bits in StreamSpec and discard only padding at copy.
    let mut header = Vec::with_capacity(68);
    header.extend_from_slice(b"RIFF\xff\xff\xff\xffWAVEfmt ");
    header.extend_from_slice(&40u32.to_le_bytes());
    header.extend_from_slice(&0xfffeu16.to_le_bytes());
    header.extend_from_slice(&channels.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    header.extend_from_slice(&align.to_le_bytes());
    header.extend_from_slice(&stored.to_le_bytes());
    header.extend_from_slice(&22u16.to_le_bytes());
    header.extend_from_slice(&stored.to_le_bytes());
    header.extend_from_slice(&mask.to_le_bytes());
    header.extend_from_slice(&kind.to_le_bytes());
    header.extend_from_slice(&[0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    header.extend_from_slice(b"data");
    header.extend_from_slice(&if audio_len < u64::from(u32::MAX) {
        (audio_len as u32).to_le_bytes()
    } else {
        u32::MAX.to_le_bytes()
    });
    Ok((
        header,
        audio_offset,
        audio_len,
        spec(
            if rf64 {
                Container::Rf64
            } else {
                Container::Wave
            },
            rate,
            mask,
            native,
            Some(total),
        ),
    ))
}

#[cfg(test)]
#[path = "../../../dev/tests/decoder_wav_parsing_20261109.rs"]
mod wav_parsing_tests;
