//! Lossless ordered editor syntax over the existing supported native selectors.
use kouphonic::settings::{
    MetadataSettings,
    metadata::{ArtistSelector, NativeFamily},
};
pub(super) const MAX_TEXT_BYTES: usize = 32 * (128 * 8 + 32);

pub(super) fn format(settings: &MetadataSettings) -> String {
    settings
        .artist
        .iter()
        .map(|row| {
            let family = match row.family {
                NativeFamily::Vorbis => "Vorbis",
                NativeFamily::Id3v2 => "ID3v2",
                NativeFamily::RiffInfo => "RIFF INFO",
            };
            let description = row
                .description
                .as_ref()
                .map(|s| {
                    format!(
                        ":{}",
                        serde_json::to_string(s).expect("string serialization")
                    )
                })
                .unwrap_or_default();
            let key = if row.key.trim() != row.key || row.key.starts_with('"') {
                serde_json::to_string(&row.key).expect("string serialization")
            } else {
                row.key.clone()
            };
            format!("{family}:{key}{description}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn parse(text: &str, revision: u64) -> Result<MetadataSettings, String> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!(
            "The editor is limited to {MAX_TEXT_BYTES} UTF-8 bytes. Shorten the text before saving."
        ));
    }
    let mut draft = MetadataSettings {
        revision,
        artist: Vec::new(),
        ..MetadataSettings::default()
    };
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if draft.artist.len() == 32 {
            return Err("Use at most 32 artist source fields.".into());
        }
        let invalid = || {
            format!(
                "Line {}: use Vorbis:KEY, ID3v2:FRAME, ID3v2:TXXX:exact description or RIFF INFO:KEY.",
                index + 1
            )
        };
        let (family, key) = line.split_once(':').ok_or_else(invalid)?;
        let family = match family.trim().to_ascii_lowercase().as_str() {
            "vorbis" => NativeFamily::Vorbis,
            "id3v2" => NativeFamily::Id3v2,
            "riff info" => NativeFamily::RiffInfo,
            _ => return Err(invalid()),
        };
        // Never trim or split an exact TXXX description beyond its first colon.
        let (key, description) = if family == NativeFamily::Id3v2 {
            if let Some((key, description)) = key.split_once(':') {
                let description = if description.starts_with('"') {
                    serde_json::from_str::<String>(description).map_err(|_| {
                        format!(
                            "Line {}: invalid quoted description; use JSON string escapes.",
                            index + 1
                        )
                    })?
                } else {
                    description.to_owned()
                };
                (key.trim().to_owned(), Some(description))
            } else {
                (key.trim().to_owned(), None)
            }
        } else {
            let key = if key.starts_with('"') {
                serde_json::from_str::<String>(key)
                    .map_err(|_| format!("Line {}: invalid quoted native key.", index + 1))?
            } else {
                key.trim().to_owned()
            };
            (key, None)
        };
        draft.artist.push(ArtistSelector {
            family,
            key,
            description,
        });
    }
    draft.mapping().map_err(|e| e.to_string())?;
    Ok(draft)
}
