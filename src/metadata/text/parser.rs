use super::{contract::NativeValue, framing::View, *};
use crate::metadata::{MAX_FIELD_BYTES, MAX_METADATA_BYTES, MetadataError, check_cancel};
use lofty::{
    config::{GlobalOptions, ParseOptions, ParsingMode, apply_global_options},
    file::AudioFile,
    flac::FlacFile,
    id3::v2::{Frame, FrameFlags, FrameId, Id3v2Version, TextInformationFrame},
    iff::wav::WavFile,
};
use std::{io::Cursor, sync::atomic::AtomicBool};

pub(super) fn parse(view: View, cancel: &AtomicBool) -> Result<Vec<NativeValue>, MetadataError> {
    check_cancel(cancel)?;
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(MAX_METADATA_BYTES)
            .use_custom_resolvers(false)
            .preserve_format_specific_items(false),
    );
    let options = ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false)
        .implicit_conversions(false)
        .max_junk_bytes(0)
        .parsing_mode(ParsingMode::Strict);
    let mut native = Vec::new();
    let mut total = 0usize;
    let mut push =
        |selector: Selector, text: &str, version: Option<u8>| -> Result<(), MetadataError> {
            check_cancel(cancel)?;
            if text.len() > MAX_FIELD_BYTES || text.contains('\0') {
                return Err(MetadataError::Limit("decoded text value"));
            }
            total += text.len();
            if total > MAX_METADATA_BYTES || native.len() >= MAX_VALUES {
                return Err(MetadataError::Limit("native text candidates"));
            }
            native.push(NativeValue {
                selector,
                text: text.to_owned(),
                id3_version: version,
            });
            Ok(())
        };
    let malformed = || MetadataError::Invalid("Lofty strict text parse");
    if view.flac {
        let f =
            FlacFile::read_from(&mut Cursor::new(view.bytes), options).map_err(|_| malformed())?;
        if let Some(tag) = f.vorbis_comments() {
            for (key, value) in tag.items() {
                // Non-text payloads are deliberately outside the selectable slice.
                if let Ok(selector) = Selector::new(Family::Vorbis, key, None) {
                    push(selector, value, None)?;
                }
            }
        }
    } else {
        let f =
            WavFile::read_from(&mut Cursor::new(view.bytes), options).map_err(|_| malformed())?;
        if f.id3v2().map_or(0, |tag| tag.into_iter().count()) != view.id3_frames {
            return Err(MetadataError::Unsupported(
                "Lofty replaced/discarded ID3 text frames",
            ));
        }
        if let Some(tag) = f.id3v2() {
            let version = Some(match tag.original_version() {
                lofty::id3::v2::Id3v2Version::V2 => 2,
                lofty::id3::v2::Id3v2Version::V3 => 3,
                _ => 4,
            });
            for frame in tag.into_iter() {
                let key = frame.id().as_str();
                match frame {
                    Frame::Text(text) => {
                        let selector =
                            Selector::new(Family::Id3v2, key, None).map_err(|_| malformed())?;
                        if version == Some(4) {
                            for value in text.value.split('\0') {
                                push(selector.clone(), value, version)?;
                            }
                        } else {
                            push(selector, &text.value, version)?;
                        }
                    }
                    Frame::UserText(text) => {
                        let selector =
                            Selector::new(Family::Id3v2, "TXXX", Some(&text.description))
                                .map_err(|_| malformed())?;
                        if version == Some(4) {
                            for value in text.content.split('\0') {
                                push(selector.clone(), value, version)?;
                            }
                        } else {
                            push(selector, &text.content, version)?;
                        }
                    }
                    // Timestamp payloads must never pass through the container's
                    // truncating conversion. Framing routes them separately.
                    Frame::Timestamp(_) => {
                        return Err(MetadataError::Unsupported(
                            "unexpected converted ID3 timestamp",
                        ));
                    }
                    _ => return Err(MetadataError::Unsupported("unexposed ID3 text frame")),
                }
            }
        }
        if let Some(tag) = f.riff_info() {
            for (key, value) in tag {
                push(
                    Selector::new(Family::RiffInfo, key, None).map_err(|_| malformed())?,
                    value,
                    None,
                )?;
            }
        }
        for timestamp in view.timestamps {
            check_cancel(cancel)?;
            let mut original = Cursor::new(timestamp.bytes);
            let version = match timestamp.version {
                2 => Id3v2Version::V2,
                3 => Id3v2Version::V3,
                _ => Id3v2Version::V4,
            };
            let text = TextInformationFrame::parse(
                &mut original,
                FrameId::new(&timestamp.key).map_err(|_| malformed())?,
                FrameFlags::default(),
                version,
            )
            .map_err(|_| malformed())?
            .ok_or_else(malformed)?;
            if original.position() != original.get_ref().len() as u64 {
                return Err(MetadataError::Unsupported("unconsumed ID3 timestamp text"));
            }
            let selector =
                Selector::new(Family::Id3v2, &timestamp.key, None).map_err(|_| malformed())?;
            if timestamp.version == 4 {
                for value in text.value.split('\0') {
                    push(selector.clone(), value, Some(timestamp.version))?;
                }
            } else {
                push(selector, &text.value, Some(timestamp.version))?;
            }
        }
    }
    Ok(native)
}
