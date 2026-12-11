//! Current-only persisted native selectors. Adapter constructors own semantics.
use crate::metadata::text::{Family, Mapping, MappingError, Selector};
use serde::{Deserialize, Serialize};
use std::io;

pub const MAX_ARTIST_SELECTORS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeFamily {
    Vorbis,
    Id3v2,
    RiffInfo,
}
impl NativeFamily {
    pub fn index(self) -> i32 {
        match self {
            Self::Vorbis => 0,
            Self::Id3v2 => 1,
            Self::RiffInfo => 2,
        }
    }
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Vorbis),
            1 => Some(Self::Id3v2),
            2 => Some(Self::RiffInfo),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtistSelector {
    pub family: NativeFamily,
    pub key: String,
    pub description: Option<String>,
}
impl ArtistSelector {
    pub fn selector(&self) -> Result<Selector, MappingError> {
        let family = match self.family {
            NativeFamily::Vorbis => Family::Vorbis,
            NativeFamily::Id3v2 => Family::Id3v2,
            NativeFamily::RiffInfo => Family::RiffInfo,
        };
        Selector::new(family, &self.key, self.description.as_deref())
    }
    fn from_selector(s: &Selector) -> Self {
        Self {
            family: match s.family() {
                Family::Vorbis => NativeFamily::Vorbis,
                Family::Id3v2 => NativeFamily::Id3v2,
                Family::RiffInfo => NativeFamily::RiffInfo,
            },
            key: s.key().into(),
            description: s.description().map(str::to_owned),
        }
    }
}
/// The registry is the persisted authority. `artist`/`revision` are a temporary
/// three-family reader/editor bridge; new code uses from_registry()/registry().
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataSettings {
    pub revision: u64,
    pub artist: Vec<ArtistSelector>,
    pub registry: crate::library_fields::FieldRegistry,
}
impl Default for MetadataSettings {
    fn default() -> Self {
        Self::from_registry(crate::library_fields::FieldRegistry::default())
            .expect("default registry")
    }
}
impl Serialize for MetadataSettings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.normalized()
            .map_err(serde::ser::Error::custom)?
            .registry
            .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for MetadataSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_registry(crate::library_fields::FieldRegistry::deserialize(
            deserializer,
        )?)
        .map_err(serde::de::Error::custom)
    }
}
impl MetadataSettings {
    /// Scoped collection compatibility; never replaces exact saved-document admission.
    pub fn selection_compatible(&self, other: &Self) -> bool {
        self.collection_compatibility(other) != crate::library_fields::CollectionCompatibility::Incompatible
    }
    pub fn collection_compatibility(&self, other: &Self) -> crate::library_fields::CollectionCompatibility {
        self.registry.collection_compatibility(&other.registry)
    }
    /// The retained old editor edits Artist candidates only. Rebase that intent
    /// on the current registry so it cannot undo unrelated saved definitions.
    pub fn rebase_artist_edit(&self, previous: &Self) -> io::Result<Self> {
        let mut rebased = previous.normalized()?;
        rebased.artist = self.artist.clone();
        rebased.revision = self.revision;
        rebased.normalized()
    }
    pub fn from_registry(registry: crate::library_fields::FieldRegistry) -> io::Result<Self> {
        let registry = registry.normalized()?;
        let artist = legacy_artist(&registry);
        Ok(Self {
            revision: registry.extraction_revision,
            artist,
            registry,
        })
    }
    pub fn registry(&self) -> io::Result<crate::library_fields::FieldRegistry> {
        Ok(self.normalized()?.registry)
    }
    pub fn from_mapping(mapping: &Mapping) -> Self {
        let mut result = Self {
            revision: mapping.revision(),
            ..Self::default()
        };
        result.registry.extraction_revision = mapping.revision();
        result.artist = mapping
            .artist_selectors()
            .iter()
            .map(ArtistSelector::from_selector)
            .collect();
        result.normalized().expect("admitted legacy mapping")
    }
    /// Transitional reader only. Stage 2 consumes registry() for every field.
    pub fn mapping(&self) -> io::Result<Mapping> {
        let normalized = self.normalized()?;
        let selectors = normalized
            .artist
            .iter()
            .map(|s| s.selector().map_err(|e| invalid(validation_message(e))))
            .collect::<io::Result<Vec<_>>>()?;
        Mapping::new(normalized.revision, selectors).map_err(|e| invalid(validation_message(e)))
    }
    pub fn normalized(&self) -> io::Result<Self> {
        use crate::library_fields::{FieldId, NativeFamily as F, NativeSelector as S};
        if self.revision == 0 || self.revision > i64::MAX as u64 {
            return Err(invalid("Invalid mapping revision"));
        }
        let mut registry = self.registry.normalized()?;
        let expected = legacy_artist(&registry);
        if self.artist != expected {
            if self.artist.len() > MAX_ARTIST_SELECTORS {
                return Err(invalid("Use at most 32 bridge artist selectors"));
            }
            let mut artist = Vec::new();
            for row in &self.artist {
                let selected = row.selector().map_err(|e| invalid(validation_message(e)))?;
                let row = ArtistSelector::from_selector(&selected);
                if artist.contains(&row) {
                    return Err(invalid(
                        "Artist source duplicates an earlier normalized source",
                    ));
                }
                artist.push(row);
            }
            let definition = registry
                .fields
                .iter_mut()
                .find(|f| f.id == FieldId::ARTIST)
                .ok_or_else(|| invalid("Canonical Artist is deleted"))?;
            for f in [F::Vorbis, F::Id3v2, F::RiffInfo] {
                definition.selectors[f.index()].clear();
            }
            let mut order = Vec::new();
            for row in artist {
                let family = match row.family {
                    NativeFamily::Vorbis => F::Vorbis,
                    NativeFamily::Id3v2 => F::Id3v2,
                    NativeFamily::RiffInfo => F::RiffInfo,
                };
                if !order.contains(&family) {
                    order.push(family);
                } else if order.last() != Some(&family) {
                    return Err(invalid(
                        "Interleaved families cannot be represented by the field registry; group each family's candidates together",
                    ));
                }

                definition.selectors[family.index()].push(match row.description {
                    Some(description) => S::Id3UserText { description },
                    None => S::Text { key: row.key },
                });
            }
            // Replace only represented legacy-family positions. Five-family
            // defaults remain stable under alias-only edits in the old editor.
            for family in registry.family_order {
                if matches!(family, F::Vorbis | F::Id3v2 | F::RiffInfo) && !order.contains(&family)
                {
                    order.push(family);
                }
            }
            let mut ordered = order.into_iter();
            for family in &mut registry.family_order {
                if matches!(family, F::Vorbis | F::Id3v2 | F::RiffInfo) {
                    *family = ordered.next().expect("three represented families");
                }
            }
        }
        registry.extraction_revision = self.revision;
        Self::from_registry(registry)
    }
    pub fn saved_after(&self, previous: &Self) -> io::Result<Self> {
        let draft = self.normalized()?;
        let previous = previous.normalized()?;
        Self::from_registry(draft.registry.saved_after(&previous.registry)?)
    }
}
fn legacy_artist(registry: &crate::library_fields::FieldRegistry) -> Vec<ArtistSelector> {
    use crate::library_fields::{FieldId, NativeFamily as F, NativeSelector as S};
    let Some(field) = registry.field(FieldId::ARTIST) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for family in registry.family_order {
        let legacy = match family {
            F::Vorbis => NativeFamily::Vorbis,
            F::Id3v2 => NativeFamily::Id3v2,
            F::RiffInfo => NativeFamily::RiffInfo,
            _ => continue,
        };
        for selector in &field.selectors[family.index()] {
            match selector {
                S::Text { key } => result.push(ArtistSelector {
                    family: legacy,
                    key: key.clone(),
                    description: None,
                }),
                S::Id3UserText { description } => result.push(ArtistSelector {
                    family: legacy,
                    key: "TXXX".into(),
                    description: Some(description.clone()),
                }),
                _ => {}
            }
        }
    }
    result
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn validation_message(error: MappingError) -> &'static str {
    match error {
        MappingError::UnsupportedSelector => {
            "This native text field is unsupported; structured role/person credits cannot be artist selectors."
        }
        MappingError::InvalidSelector => {
            "Use a native ASCII key (up to 128 bytes), uppercase ID3/INFO IDs, and an exact nonempty description (up to 128 UTF-8 bytes) only for ID3 TXXX. Artwork and lyrics are excluded."
        }
        MappingError::DuplicateSelector => {
            "Duplicate normalized source; aliases are the same field."
        }
        MappingError::InvalidRevision => "Invalid mapping revision.",
        MappingError::TooManySelectors => "Use at most 32 artist source fields.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn field_integration_legacy_artist_edit_preserves_unrelated_registry() {
        let mut registry = crate::library_fields::FieldRegistry::default();
        registry.fields[2].name = "Renamed Album".into();
        let custom = registry.add_custom("Custom field".into()).unwrap();
        let saved = MetadataSettings::from_registry(registry).unwrap();
        let mut legacy = MetadataSettings::default();
        legacy.artist.swap(0, 1);
        let edited = legacy
            .rebase_artist_edit(&saved)
            .unwrap()
            .saved_after(&saved)
            .unwrap();
        assert_eq!(edited.registry.fields[2].name, "Renamed Album");
        assert!(edited.registry.field(custom).is_some());
        assert_eq!(edited.revision, 2);
    }
    #[test]
    fn metadata_settings_aliases_order_literals_and_revision() {
        let previous = MetadataSettings::default();
        let mut draft = previous.clone();
        draft.artist[0].key = "artist".into();
        draft.artist[1].key = "TP1".into();
        assert_eq!(draft.saved_after(&previous).unwrap(), previous);
        draft.artist.swap(0, 1);
        let saved = draft.saved_after(&previous).unwrap();
        assert_eq!(saved.revision, 2);
        assert_eq!(saved.artist[0].key, "TPE1");
        draft.artist.insert(
            1,
            ArtistSelector {
                family: NativeFamily::Id3v2,
                key: "TXXX".into(),
                description: Some("Artist: 演奏者".into()),
            },
        );
        let saved = draft.saved_after(&previous).unwrap();
        assert_eq!(
            serde_json::from_slice::<MetadataSettings>(&serde_json::to_vec(&saved).unwrap())
                .unwrap(),
            saved
        );
        assert_eq!(
            saved.artist[1].description.as_deref(),
            Some("Artist: 演奏者")
        );
        draft.artist.clear();
        assert!(draft.mapping().unwrap().artist_selectors().is_empty());
    }
    #[test]
    fn metadata_settings_invalid_inputs_are_rejected() {
        let mut draft = MetadataSettings::default();
        draft.artist.push(ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TP1".into(),
            description: None,
        });
        assert!(
            draft
                .mapping()
                .unwrap_err()
                .to_string()
                .contains("duplicates")
        );
        for (key, description) in [
            ("TIPL", None),
            ("TXXX", None),
            ("TPE1", Some("x")),
            ("TXXX", Some("")),
        ] {
            draft.artist = vec![ArtistSelector {
                family: NativeFamily::Id3v2,
                key: key.into(),
                description: description.map(str::to_owned),
            }];
            assert!(draft.mapping().is_err());
        }
        draft = MetadataSettings::default();
        draft.artist[0].key = "x".repeat(129);
        assert!(draft.mapping().is_err());
        draft = MetadataSettings::default();
        draft.revision = 0;
        assert!(draft.mapping().is_err());
        draft.revision = i64::MAX as u64 + 1;
        assert!(draft.mapping().is_err());
    }
}
