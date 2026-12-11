use super::{ADAPTER_ID, MAX_VALUES};

/// Use the same pinned normalization as the concrete ID3 reader. Four-character
/// v2.3 IDs (notably TYER) stay distinct with implicit conversions disabled.
pub(super) fn normalized_id3_key(key: &str) -> &str {
    if key.len() == 3 {
        lofty::id3::v2::upgrade_v2(key).unwrap_or(key)
    } else {
        key
    }
}
pub(super) fn structured_id3_key(key: &str) -> bool {
    matches!(key, "TIPL" | "TMCL")
}
pub(super) fn timestamp_id3_key(key: &str) -> bool {
    // These are the five TimestampFrame dispatch IDs in pinned Lofty 0.25.4.
    matches!(key, "TDEN" | "TDOR" | "TDRC" | "TDRL" | "TDTG")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldId {
    Title,
    Artist,
    Album,
    Date,
    AlbumArtist,
    TrackNumber,
    TrackTotal,
    DiscNumber,
    DiscTotal,
    Genre,
    Composer,
    OriginalArtist,
}
impl FieldId {
    pub const ALL: [Self; 12] = [
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Date,
        Self::AlbumArtist,
        Self::TrackNumber,
        Self::TrackTotal,
        Self::DiscNumber,
        Self::DiscTotal,
        Self::Genre,
        Self::Composer,
        Self::OriginalArtist,
    ];
    pub const fn id(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Date => "date",
            Self::AlbumArtist => "album_artist",
            Self::TrackNumber => "track_number",
            Self::TrackTotal => "track_total",
            Self::DiscNumber => "disc_number",
            Self::DiscTotal => "disc_total",
            Self::Genre => "genre",
            Self::Composer => "composer",
            Self::OriginalArtist => "original_artist",
        }
    }
    pub const fn is_list(self) -> bool {
        matches!(
            self,
            Self::Artist | Self::AlbumArtist | Self::Genre | Self::Composer | Self::OriginalArtist
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Vorbis,
    Id3v2,
    RiffInfo,
}

/// Structured selector; colons in descriptions are literal, never split syntax.
/// ID3 frame IDs are uppercase; TXXX descriptions are exact Unicode strings.
/// Vorbis keys are ASCII case-insensitive. There is no punctuation normalization.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selector {
    family: Family,
    key: String,
    description: Option<String>,
}
impl Selector {
    pub fn new(family: Family, key: &str, description: Option<&str>) -> Result<Self, MappingError> {
        if key.is_empty()
            || key.len() > 128
            || !key.is_ascii()
            || key.bytes().any(|b| !(32..=125).contains(&b) || b == b'=')
        {
            return Err(MappingError::InvalidSelector);
        }
        let key = match family {
            Family::Vorbis => key.to_ascii_uppercase(),
            Family::Id3v2 => {
                let key = normalized_id3_key(key);
                if structured_id3_key(key) {
                    return Err(MappingError::UnsupportedSelector);
                }
                if key.len() != 4
                    || !key.starts_with('T')
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                {
                    return Err(MappingError::InvalidSelector);
                }
                key.to_owned()
            }
            Family::RiffInfo => {
                if key.len() != 4
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                {
                    return Err(MappingError::InvalidSelector);
                }
                key.to_owned()
            }
        };
        if (family == Family::Id3v2 && key == "TXXX") != description.is_some()
            || description.is_some_and(|s| s.is_empty() || s.len() > 128 || s.contains('\0'))
        {
            return Err(MappingError::InvalidSelector);
        }
        // Cover/lyrics are outside the selectable text slice.
        if family == Family::Vorbis
            && matches!(
                key.as_str(),
                "METADATA_BLOCK_PICTURE"
                    | "COVERART"
                    | "COVERARTMIME"
                    | "LYRICS"
                    | "UNSYNCEDLYRICS"
            )
        {
            return Err(MappingError::InvalidSelector);
        }
        Ok(Self {
            family,
            key,
            description: description.map(str::to_owned),
        })
    }
    pub fn family(&self) -> Family {
        self.family
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingError {
    InvalidSelector,
    UnsupportedSelector,
    InvalidRevision,
    TooManySelectors,
    DuplicateSelector,
}

#[derive(Debug, Clone)]
pub struct Mapping {
    pub(super) revision: u64,
    pub(super) artist: Vec<Selector>,
}
impl Mapping {
    /// A saved immutable job snapshot. Order is priority; each selector is one
    /// group. Empty artist lists deliberately disable selected artist metadata.
    pub fn new(revision: u64, artist: Vec<Selector>) -> Result<Self, MappingError> {
        if revision == 0 {
            return Err(MappingError::InvalidRevision);
        }
        if artist.len() > 32 || artist.len() > MAX_VALUES {
            return Err(MappingError::TooManySelectors);
        }
        for (i, s) in artist.iter().enumerate() {
            if artist[..i].contains(s) {
                return Err(MappingError::DuplicateSelector);
            }
        }
        Ok(Self { revision, artist })
    }
    pub fn defaults(revision: u64) -> Result<Self, MappingError> {
        Self::new(
            revision,
            vec![
                Selector::new(Family::Vorbis, "ARTIST", None).unwrap(),
                Selector::new(Family::Id3v2, "TPE1", None).unwrap(),
                Selector::new(Family::RiffInfo, "IART", None).unwrap(),
            ],
        )
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn artist_selectors(&self) -> &[Selector] {
        &self.artist
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarDate {
    pub year: u16,
    pub month: Option<u8>,
    pub day: Option<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedValue {
    Number(u32),
    Decimal(String),
    Date(CalendarDate),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueWarning {
    ScalarConflict,
    InvalidNumber,
    InvalidDate,
    ConflictingTotal,
    NumberExceedsTotal,
    LiteralId3Genre,
}
impl ValueWarning {
    /// The persisted literal-genre warning retains its existing wire code. The
    /// native family in ValueOrigin distinguishes ID3 TCON from numeric MP4 gnre;
    /// a dynamic details presenter must use that provenance for its label.
    #[allow(non_upper_case_globals)]
    pub const LiteralMp4Genre: Self = Self::LiteralId3Genre;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedValue {
    /// Parser-exposed spelling, including whitespace and literal punctuation.
    pub text: String,
    pub selector: Selector,
    pub id3_version: Option<u8>,
    pub typed: Option<TypedValue>,
    pub warnings: Vec<ValueWarning>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedField {
    pub field: FieldId,
    pub values: Vec<SelectedValue>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub(super) fields: Vec<SelectedField>,
    pub(super) mapping_revision: u64,
}
impl Snapshot {
    /// All twelve fields, in registry order; an empty values list is removed.
    pub fn fields(&self) -> &[SelectedField] {
        &self.fields
    }
    pub fn field(&self, id: FieldId) -> &SelectedField {
        self.fields.iter().find(|f| f.field == id).unwrap()
    }
    pub fn mapping_revision(&self) -> u64 {
        self.mapping_revision
    }
    pub fn adapter_id(&self) -> &'static str {
        ADAPTER_ID
    }
    /// Capacities of heap storage reachable from this snapshot, for later batch
    /// accounting. This excludes allocator overhead, clones and parser scratch.
    pub fn retained_capacity_bytes(&self) -> usize {
        self.fields.capacity() * std::mem::size_of::<SelectedField>()
            + self
                .fields
                .iter()
                .map(|f| {
                    f.values.capacity() * std::mem::size_of::<SelectedValue>()
                        + f.values
                            .iter()
                            .map(|v| {
                                v.text.capacity()
                                    + v.selector.key.capacity()
                                    + v.selector.description.as_ref().map_or(0, String::capacity)
                                    + v.warnings.capacity() * std::mem::size_of::<ValueWarning>()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Charged requested lengths, including a request refused by the reader's
    /// budget or failing at I/O. This is not a completed-I/O byte measurement.
    pub source_bytes_requested: usize,
    pub view_bytes: usize,
    pub exposed_values: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFailure {
    Canceled,
    IoOrSourceChanged,
    Limit(&'static str),
    Malformed(&'static str),
    Parser,
}
#[derive(Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Complete {
        snapshot: Snapshot,
        stats: ReadStats,
    },
    /// Unsupported/recovered text read: no replacement, including no empty clears.
    Partial {
        reason: &'static str,
        stats: ReadStats,
    },
    Failed {
        failure: ReadFailure,
        stats: ReadStats,
    },
}

pub(super) struct NativeValue {
    pub selector: Selector,
    pub text: String,
    pub id3_version: Option<u8>,
}
