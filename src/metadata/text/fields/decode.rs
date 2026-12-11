//! Application-framed native values decoded through pinned Lofty APIs. Each
//! replacement-prone item is isolated before a container map can merge it.
use super::*;
use lofty::{
    config::{GlobalOptions, ParseOptions, ParsingMode, apply_global_options},
    file::AudioFile,
    flac::FlacFile,
    id3::v2::{ExtendedTextFrame, FrameFlags, FrameId, Id3v2Version, TextInformationFrame},
    iff::wav::WavFile,
    mp4::{AtomData, AtomIdent, Mp4File},
    wavpack::WavPackFile,
};
use std::io::Cursor;

pub(super) fn configure() {
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(MAX_METADATA_BYTES)
            .use_custom_resolvers(false)
            .preserve_format_specific_items(false),
    );
}
fn options() -> ParseOptions {
    ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false)
        .implicit_conversions(false)
        .max_junk_bytes(0)
        .parsing_mode(ParsingMode::Strict)
}
fn bad() -> MetadataError {
    MetadataError::Invalid("Lofty strict field decoding")
}
pub(super) fn utf8(b: &[u8]) -> Result<&str, MetadataError> {
    std::str::from_utf8(b).map_err(|_| MetadataError::Invalid("field UTF-8"))
}
pub(super) fn id3(
    out: &mut Collected<'_>,
    key: &str,
    version: u8,
    payload: Vec<u8>,
    occurrence: u32,
) -> Result<(), MetadataError> {
    if payload.is_empty() {
        return Err(bad());
    }
    super::super::framing::text_extents(key, &payload)?;
    // Reject encodings that Lofty can recover lossily, before decoding.
    match payload[0] {
        0 => {}
        1 => {
            let b = &payload[1..];
            if !b.starts_with(&[255, 254]) && !b.starts_with(&[254, 255]) {
                return Err(MetadataError::Invalid("ID3 UTF-16 BOM missing"));
            }
            let little = b.starts_with(&[255, 254]);
            let units = b.as_chunks::<2>().0.iter().map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            });
            if char::decode_utf16(units).any(|c| c.is_err()) {
                return Err(bad());
            }
        }
        2 | 3 if version != 4 => return Err(MetadataError::Unsupported("ID3 version/encoding")),
        2 => {
            if char::decode_utf16(
                payload[1..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes([c[0], c[1]])),
            )
            .any(|c| c.is_err())
            {
                return Err(bad());
            }
        }
        3 => {
            utf8(&payload[1..])?;
        }
        _ => return Err(MetadataError::Unsupported("ID3 text encoding")),
    }
    let v = match version {
        2 => Id3v2Version::V2,
        3 => Id3v2Version::V3,
        _ => Id3v2Version::V4,
    };
    let mut cursor = Cursor::new(payload);
    let (selector, value) = if key == "TXXX" {
        let f = ExtendedTextFrame::parse(&mut cursor, FrameFlags::default(), v)
            .map_err(|_| bad())?
            .ok_or_else(bad)?;
        if f.description.is_empty() || f.description.len() > 128 || f.description.contains('\0') {
            return Err(bad());
        }
        (
            NativeSelector::Id3UserText {
                description: f.description.into_owned(),
            },
            f.content.into_owned(),
        )
    } else {
        let f = TextInformationFrame::parse(
            &mut cursor,
            FrameId::new(key).map_err(|_| bad())?,
            FrameFlags::default(),
            v,
        )
        .map_err(|_| bad())?
        .ok_or_else(bad)?;
        (
            NativeSelector::Text { key: key.into() },
            f.value.into_owned(),
        )
    };
    if cursor.position() != cursor.get_ref().len() as u64 {
        return Err(bad());
    }
    if !out.wanted(NativeFamily::Id3v2, &selector) {
        return Ok(());
    }
    // ID3v2.4 defines NUL-separated values. Earlier versions retain literal '/'.
    if version == 4 {
        for (position, text) in value.split('\0').enumerate() {
            out.push(
                NativeFamily::Id3v2,
                selector.clone(),
                text,
                Some(version),
                None,
                occurrence,
                Some(position as u32),
            )?;
        }
    } else {
        out.push(
            NativeFamily::Id3v2,
            selector,
            &value,
            Some(version),
            None,
            occurrence,
            None,
        )?;
    }
    Ok(())
}
pub(super) fn comments(
    out: &mut Collected<'_>,
    b: &[u8],
    allow_opus_tail: bool,
    cancel: &AtomicBool,
) -> Result<(), MetadataError> {
    let mut p = 0;
    let vendor = carriers::le(carriers::take(b, &mut p, 4)?) as usize;
    utf8(carriers::take(b, &mut p, vendor)?)?;
    let count = carriers::le(carriers::take(b, &mut p, 4)?) as usize;
    if count > MAX_TAGS {
        return Err(MetadataError::Limit("Vorbis field count"));
    }
    let mut expected = Vec::new();
    for _ in 0..count {
        check_cancel(cancel)?;
        let occurrence = out.item()?;
        let len = carriers::le(carriers::take(b, &mut p, 4)?) as usize;
        let item = carriers::take(b, &mut p, len)?;
        let split = item.iter().position(|v| *v == b'=').ok_or(bad())?;
        let key = utf8(&item[..split])?;
        if key.is_empty()
            || key.len() > 128
            || key.bytes().any(|b| !(32..=125).contains(&b) || b == b'=')
        {
            return Err(bad());
        }
        let selector = NativeSelector::Text {
            key: key.to_ascii_uppercase(),
        };
        if !out.wanted(NativeFamily::Vorbis, &selector) {
            continue;
        }
        let value = utf8(&item[split + 1..])?;
        if value.contains('\0') || value.len() > MAX_FIELD_BYTES {
            return Err(bad());
        }
        expected.push((key, value, occurrence));
    }
    // RFC 7845 permits padding/binary data after the complete OpusTags list.
    // The carrier charged and CRC-checked the full packet, including that tail.
    // FLAC and Vorbis retain their exact declared-list extent requirement.
    if p != b.len() && !allow_opus_tail {
        return Err(MetadataError::Invalid("Vorbis field trailing bytes"));
    }
    // Only selected original entries enter Lofty; cover/base64/lyrics are skipped.
    let comments_len = 8 + expected
        .iter()
        .map(|(k, v, _)| 5 + k.len() + v.len())
        .sum::<usize>();
    let view_len = 46 + comments_len;
    out.view(view_len)?;
    let mut view = Vec::with_capacity(view_len);
    view.extend_from_slice(b"fLaC\0\0\0\x22");
    view.extend_from_slice(&[0; 34]);
    view.push(132);
    view.extend_from_slice(&(comments_len as u32).to_be_bytes()[1..]);
    view.extend_from_slice(&[0; 4]);
    view.extend_from_slice(&(expected.len() as u32).to_le_bytes());
    for (k, v, _) in &expected {
        view.extend_from_slice(&((k.len() + v.len() + 1) as u32).to_le_bytes());
        view.extend_from_slice(k.as_bytes());
        view.push(b'=');
        view.extend_from_slice(v.as_bytes());
    }
    let file = FlacFile::read_from(&mut Cursor::new(view), options()).map_err(|_| bad())?;
    let decoded = file.vorbis_comments().ok_or_else(bad)?;
    if decoded.items().count() != expected.len() {
        return Err(MetadataError::Unsupported("Vorbis multiplicity changed"));
    }
    for ((key, value), (original_key, original, occurrence)) in decoded.items().zip(expected) {
        check_cancel(cancel)?;
        if key != original_key || value != original {
            return Err(MetadataError::Unsupported("Vorbis native spelling changed"));
        }
        out.push(
            NativeFamily::Vorbis,
            NativeSelector::Text {
                key: key.to_ascii_uppercase(),
            },
            value,
            None,
            None,
            occurrence,
            None,
        )?;
    }
    Ok(())
}
pub(super) fn info(
    out: &mut Collected<'_>,
    key: [u8; 4],
    value: &[u8],
    occurrence: u32,
) -> Result<(), MetadataError> {
    let key_str = utf8(&key)?;
    if !key
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(bad());
    }
    let selector = NativeSelector::Text {
        key: key_str.into(),
    };
    if !out.wanted(NativeFamily::RiffInfo, &selector) {
        return Ok(());
    }
    let text = value.strip_suffix(&[0]).unwrap_or(value);
    if text.contains(&0) {
        return Err(MetadataError::Invalid("INFO embedded NUL"));
    }
    // Existing INFO decoder uses UTF-8; refuse replacement rather than publish it.
    let original = utf8(text)?;
    // Lofty omits genuinely empty INFO entries. Their verified empty original
    // is absence, not a discarded nonblank value or an incomplete family.
    if original.is_empty() {
        return Ok(());
    }
    let list_len = 12 + value.len() + value.len() % 2;
    let view_len = 60 + list_len;
    out.view(view_len)?;
    let mut view = Vec::with_capacity(view_len);
    view.extend_from_slice(b"RIFF");
    view.extend_from_slice(&((view_len - 8) as u32).to_le_bytes());
    view.extend_from_slice(b"WAVELIST");
    view.extend_from_slice(&(list_len as u32).to_le_bytes());
    view.extend_from_slice(b"INFO");
    view.extend_from_slice(&key);
    view.extend_from_slice(&(value.len() as u32).to_le_bytes());
    view.extend_from_slice(value);
    if !value.len().is_multiple_of(2) {
        view.push(0);
    }
    view.extend_from_slice(b"data");
    view.extend_from_slice(&32u32.to_le_bytes());
    view.extend_from_slice(&[0; 32]);
    let file = WavFile::read_from(&mut Cursor::new(view), options()).map_err(|_| bad())?;
    let decoded = file
        .riff_info()
        .and_then(|t| t.get(key_str))
        .ok_or_else(bad)?;
    if decoded != original {
        return Err(MetadataError::Unsupported("INFO native spelling changed"));
    }
    out.push(
        NativeFamily::RiffInfo,
        selector,
        decoded,
        None,
        None,
        occurrence,
        None,
    )
}
pub(super) fn ape(
    out: &mut Collected<'_>,
    key: &str,
    flags: u32,
    value: &[u8],
    occurrence: u32,
) -> Result<(), MetadataError> {
    let selector = NativeSelector::Text {
        key: key.to_ascii_uppercase(),
    };
    if !out.wanted(NativeFamily::Ape, &selector) {
        return Ok(());
    }
    if flags & !1 != 0 {
        return Err(MetadataError::Unsupported("selected APE item type"));
    }
    let original = utf8(value)?;
    let item_len = 9 + key.len() + value.len();
    let view_len = 256 + item_len + 32;
    out.view(view_len)?;
    let mut view = Vec::with_capacity(view_len);
    view.extend_from_slice(&[0; 256]);
    view.extend_from_slice(&(value.len() as u32).to_le_bytes());
    view.extend_from_slice(&flags.to_le_bytes());
    view.extend_from_slice(key.as_bytes());
    view.push(0);
    view.extend_from_slice(value);
    view.extend_from_slice(b"APETAGEX");
    view.extend_from_slice(&2000u32.to_le_bytes());
    view.extend_from_slice(&((item_len + 32) as u32).to_le_bytes());
    view.extend_from_slice(&1u32.to_le_bytes());
    view.extend_from_slice(&[0; 12]);
    let file = WavPackFile::read_from(&mut Cursor::new(view), options()).map_err(|_| bad())?;
    let decoded = file.ape().and_then(|t| t.get(key)).ok_or_else(bad)?;
    if !decoded
        .text_values()
        .ok_or_else(bad)?
        .eq(original.split('\0'))
    {
        return Err(MetadataError::Unsupported("APE multiplicity changed"));
    }
    for (position, text) in decoded.text_values().ok_or_else(bad)?.enumerate() {
        out.push(
            NativeFamily::Ape,
            selector.clone(),
            text,
            None,
            None,
            occurrence,
            Some(position as u32),
        )?;
    }
    Ok(())
}
fn atom_header(view: &mut Vec<u8>, kind: &[u8; 4], size: usize) {
    view.extend_from_slice(&(size as u32).to_be_bytes());
    view.extend_from_slice(kind);
}
pub(super) fn mp4(
    out: &mut Collected<'_>,
    selector: NativeSelector,
    key: [u8; 4],
    labels: Option<(&str, &str)>,
    data: &[u8],
    occurrence: u32,
) -> Result<(), MetadataError> {
    let dtype = carriers::be(data);
    if !matches!(dtype, 1 | 2) || carriers::be(&data[4..]) != 0 {
        return Err(MetadataError::Unsupported("selected MP4 text type/locale"));
    }
    // Validate text before Lofty's decode, including unmatched UTF-16 units.
    let wide_units = || {
        data[8..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
    };
    let original = if dtype == 1 {
        Some(utf8(&data[8..])?)
    } else {
        if !(data.len() - 8).is_multiple_of(2) {
            return Err(bad());
        }
        if char::decode_utf16(wide_units()).any(|c| c.is_err()) {
            return Err(bad());
        }
        None
    };
    // Admit the complete view before allocating or copying its payload. Keep
    // validation ahead of admission so malformed-text outcomes retain priority.
    let labels_len = labels.map_or(0, |(mean, name)| 24 + mean.len() + name.len());
    let item_len = 16 + labels_len + data.len();
    let view_len = 56 + item_len;
    out.view(view_len)?;
    // Lofty can omit an empty ilst value. Its checked type/locale and empty
    // original payload establish genuine absence without guessing a value.
    if data.len() == 8 {
        return Ok(());
    }
    // All extents are already bounded by carrier admission. Build the nested
    // view in its final allocation instead of copying each enclosing atom.
    let mut view = Vec::with_capacity(view_len);
    atom_header(&mut view, b"ftyp", 20);
    view.extend_from_slice(b"M4A \0\0\0\0M4A ");
    atom_header(&mut view, b"moov", 36 + item_len);
    atom_header(&mut view, b"udta", 28 + item_len);
    atom_header(&mut view, b"meta", 20 + item_len);
    view.extend_from_slice(&[0; 4]);
    atom_header(&mut view, b"ilst", 8 + item_len);
    atom_header(&mut view, &key, item_len);
    let ident = if let Some((mean, name)) = labels {
        for (k, v) in [(b"mean", mean), (b"name", name)] {
            atom_header(&mut view, k, 12 + v.len());
            view.extend_from_slice(&[0; 4]);
            view.extend_from_slice(v.as_bytes());
        }
        AtomIdent::Freeform {
            mean: mean.into(),
            name: name.into(),
        }
    } else {
        AtomIdent::Fourcc(key)
    };
    atom_header(&mut view, b"data", 8 + data.len());
    view.extend_from_slice(data);
    let file = Mp4File::read_from(&mut Cursor::new(view), options()).map_err(|_| bad())?;
    let mut values = file
        .ilst()
        .and_then(|t| t.get(&ident))
        .ok_or_else(bad)?
        .data();
    let value = values
        .next()
        .ok_or(MetadataError::Unsupported("MP4 data multiplicity changed"))?;
    if values.next().is_some() {
        return Err(MetadataError::Unsupported("MP4 data multiplicity changed"));
    }
    let decoded = match value {
        AtomData::UTF8(v) | AtomData::UTF16(v) => v.as_str(),
        _ => return Err(MetadataError::Unsupported("MP4 decoded data type")),
    };
    // Valid UTF-16 has a unique code-unit representation per scalar. Compare
    // the checked original units directly, without a second decoded String.
    let unchanged = match original {
        Some(original) => decoded == original,
        None => decoded.encode_utf16().eq(wide_units()),
    };
    if !unchanged {
        return Err(MetadataError::Unsupported("MP4 native spelling changed"));
    }
    out.push(
        NativeFamily::Mp4,
        selector,
        decoded,
        None,
        Some(dtype),
        occurrence,
        None,
    )
}
