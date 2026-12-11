//! Stable configurable-field contracts. Stored values never use display prefixes.
use caseless::Caseless;
use serde::{Deserialize, Serialize};
use std::io;

pub mod projection;
pub(crate) mod decimal;
pub mod information;
pub mod selector;
pub mod snapshot;
pub mod splitting;
pub use selector::NativeSelector;
pub use snapshot::{FieldReadOutcome, FieldSnapshot, FieldValue, SelectedField, ValueOrigin};

pub const MAX_FIELDS: usize = 33;
pub const FIELD_ADAPTER_ID: &str = "kouphonic-fields/3;lofty/0.25.4";
pub const MAX_SELECTORS: usize = 16;
pub const MAX_DRAFT_BYTES: usize = 33_792;
pub const MAX_SNAPSHOT_TEXT_BYTES: usize = 48 * 1024;
pub const MAX_SORT_KEY_BYTES: usize = 49_184;
pub const MAX_VALUES: usize = 128;
pub const MAX_VALUE_BYTES: usize = 4096;
pub const GROUP_ALGORITHM: &str = "unicode16.0.0/default-cf/caseless0.2.2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FieldId(u64);
impl FieldId {
    pub const TITLE: Self = Self(1);
    pub const ARTIST: Self = Self(2);
    pub const ALBUM: Self = Self(3);
    pub const DATE: Self = Self(4);
    pub const ALBUM_ARTIST: Self = Self(5);
    pub const TRACK_NUMBER: Self = Self(6);
    pub const TRACK_TOTAL: Self = Self(7);
    pub const DISC_NUMBER: Self = Self(8);
    pub const DISC_TOTAL: Self = Self(9);
    pub const GENRE: Self = Self(10);
    pub const COMPOSER: Self = Self(11);
    pub const ORIGINAL_ARTIST: Self = Self(12);
    pub const LYRICS: Self = Self(13);
    pub const INITIAL_FIELDS: [Self; 13] = [
        Self(1),
        Self(2),
        Self(3),
        Self(4),
        Self(5),
        Self(6),
        Self(7),
        Self(8),
        Self(9),
        Self(10),
        Self(11),
        Self(12),
        Self(13),
    ];
    pub fn new(value: u64) -> io::Result<Self> {
        if value == 0 || value > i64::MAX as u64 {
            return Err(invalid("Invalid stable field ID"));
        }
        Ok(Self(value))
    }
    pub const fn get(self) -> u64 {
        self.0
    }
    /// Canonical names keep the existing metadata SQL bridge readable.
    pub fn storage_key(self) -> String {
        match self.0 {
            1 => "title",
            2 => "artist",
            3 => "album",
            4 => "date",
            5 => "album_artist",
            6 => "track_number",
            7 => "track_total",
            8 => "disc_number",
            9 => "disc_total",
            10 => "genre",
            11 => "composer",
            12 => "original_artist",
            13 => "lyrics",
            _ => return format!("custom_{}", self.0),
        }
        .into()
    }
}

/// The saved, nonempty set of stable field IDs used by the track search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<FieldId>", into = "Vec<FieldId>")]
pub struct SearchFields([Option<FieldId>; MAX_FIELDS]);

impl Default for SearchFields {
    fn default() -> Self {
        let mut fields = [None; MAX_FIELDS];
        fields[0] = Some(FieldId::TITLE);
        Self(fields)
    }
}

impl SearchFields {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn ids(&self) -> impl Iterator<Item = FieldId> + '_ {
        self.0.iter().copied().map_while(|id| id)
    }

    pub fn contains(&self, field: FieldId) -> bool {
        self.ids().any(|id| id == field)
    }

    pub fn active(&self, registry: &FieldRegistry) -> Self {
        self.ids()
            .filter(|id| registry.field(*id).is_some())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or_default()
    }
}

impl TryFrom<Vec<FieldId>> for SearchFields {
    type Error = io::Error;

    fn try_from(mut ids: Vec<FieldId>) -> io::Result<Self> {
        if ids.is_empty() || ids.len() > MAX_FIELDS {
            return Err(invalid("Search fields must contain between 1 and 33 field IDs"));
        }
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(invalid("Search fields contain duplicate field IDs"));
        }
        let mut result = [None; MAX_FIELDS];
        for (slot, id) in result.iter_mut().zip(ids) {
            *slot = Some(FieldId::new(id.get())?);
        }
        Ok(Self(result))
    }
}

impl From<SearchFields> for Vec<FieldId> {
    fn from(fields: SearchFields) -> Self {
        fields.ids().collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeFamily {
    Vorbis,
    Id3v2,
    Ape,
    Mp4,
    RiffInfo,
}
impl NativeFamily {
    pub const ALL: [Self; 5] = [
        Self::Vorbis,
        Self::Id3v2,
        Self::Ape,
        Self::Mp4,
        Self::RiffInfo,
    ];
    pub const fn index(self) -> usize {
        match self {
            Self::Vorbis => 0,
            Self::Id3v2 => 1,
            Self::Ape => 2,
            Self::Mp4 => 3,
            Self::RiffInfo => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldIcon {
    #[default]
    Default,
    ArtistSong,
    Album,
    Date,
    ArtistAlbum,
    TrackNumber,
    DiscNumber,
    Genre,
    Composer,
    CustomTag,
    AddToPlaylist,
    AllPlaylists,
    AllSongs,
    CustomPlaylist,
    Equalizer,
}

impl FieldIcon {
    /// The original icon for documents that stored the legacy default marker.
    pub fn initial_for(id: FieldId) -> Self {
        match id {
            FieldId::TITLE => Self::AllSongs,
            FieldId::ARTIST | FieldId::ORIGINAL_ARTIST => Self::ArtistSong,
            FieldId::ALBUM => Self::Album,
            FieldId::DATE => Self::Date,
            FieldId::ALBUM_ARTIST => Self::ArtistAlbum,
            FieldId::TRACK_NUMBER | FieldId::TRACK_TOTAL => Self::TrackNumber,
            FieldId::DISC_NUMBER | FieldId::DISC_TOTAL => Self::DiscNumber,
            FieldId::GENRE => Self::Genre,
            FieldId::COMPOSER => Self::Composer,
            _ => Self::CustomTag,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldValueKind {
    Text,
    TextList,
    Date,
    Number,
}

impl FieldValueKind {
    pub const ALL: [Self; 4] = [Self::Text, Self::TextList, Self::Date, Self::Number];

    fn initial(id: FieldId) -> Self {
        match id {
            FieldId::DATE => Self::Date,
            FieldId::TRACK_NUMBER | FieldId::TRACK_TOTAL | FieldId::DISC_NUMBER | FieldId::DISC_TOTAL => Self::Number,
            FieldId::TITLE | FieldId::ALBUM | FieldId::LYRICS => Self::Text,
            _ => Self::TextList,
        }
    }
    pub(crate) fn is_list(self) -> bool { self == Self::TextList }
    pub(crate) fn is_number(self) -> bool { self == Self::Number }
}

fn read_value_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<FieldValueKind>, D::Error> {
    FieldValueKind::deserialize(d).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDefinition {
    pub id: FieldId,
    pub name: String,
    pub icon: FieldIcon,
    pub songs: bool,
    pub sidebar: bool,
    pub width: u16,
    /// Omitted only by immutable historical snapshots; omission means unsplit.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_split_values")]
    pub split_values: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_value_kind")]
    pub value_kind: Option<FieldValueKind>,
    /// Indexed by NativeFamily::index. Empty means disabled, including totals.
    pub selectors: [Vec<NativeSelector>; 5],
}
fn read_split_values<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}
impl FieldDefinition {
    pub fn value_kind(&self) -> FieldValueKind {
        self.value_kind.unwrap_or_else(|| FieldValueKind::initial(self.id))
    }

    pub fn effective_icon(&self) -> FieldIcon {
        match self.icon {
            FieldIcon::Default => FieldIcon::initial_for(self.id),
            icon => icon,
        }
    }

    pub fn normalized(&self) -> io::Result<Self> {
        FieldId::new(self.id.get())?;
        if self.id == FieldId::TITLE && self.split_values == Some(true) {
            return Err(invalid("Title splitting is always disabled"));
        }
        if self.id == FieldId::TITLE && self.value_kind() != FieldValueKind::Text {
            return Err(invalid("Title always uses a single text value"));
        }
        if self.name.trim().is_empty()
            || self.name.len() > 320
            || self.name.chars().take(81).count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid(
                "Field name needs 1–80 characters, at most 320 UTF-8 bytes, without controls",
            ));
        }
        if !(40..=2000).contains(&self.width) {
            return Err(invalid("Field widths must be 40–2000"));
        }
        let kind = self.value_kind();
        if kind.is_number() && self.split_values != Some(false) {
            return Err(invalid("Number splitting must be disabled"));
        }
        let mut result = self.clone();
        result.name = self.name.trim().to_owned();
        for family in NativeFamily::ALL {
            let list = &mut result.selectors[family.index()];
            if list.len() > MAX_SELECTORS {
                return Err(invalid("Use at most 16 candidates per family"));
            }
            for i in 0..list.len() {
                list[i] = list[i].normalized(family, kind)?;
                if list[..i].contains(&list[i]) {
                    return Err(invalid("Duplicate normalized native selector"));
                }
            }
        }
        if self.id == FieldId::TITLE && (!result.songs || !result.sidebar) {
            return Err(invalid("Title visibility is fixed"));
        }
        let draft_bytes = result
            .selectors
            .iter()
            .flatten()
            .try_fold(result.name.len(), |used, selector| {
                let bytes = selector.editor_line_len();
                if bytes > selector::MAX_SELECTOR_LINE_BYTES {
                    return Err(invalid("Canonical selector line exceeds its bound"));
                }
                used.checked_add(bytes + 1)
                    .ok_or_else(|| invalid("Field draft size overflow"))
            })?;
        if draft_bytes > MAX_DRAFT_BYTES {
            return Err(invalid("Field draft exceeds 33792 UTF-8 bytes"));
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationTextRoles {
    pub revision: u64,
    pub title: FieldId,
    pub artist: Option<FieldId>,
    pub lyrics: Option<FieldId>,
    pub same_folder_lyrics: bool,
    /// May be absent in immutable registry snapshot representations. Omission
    /// round-trips exactly for immutable snapshot mappings. Current settings11
    /// requires this member; no older settings-file reader is provided.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_information_roles")]
    pub information: Option<InformationRoles>,
}
fn read_information_roles<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<InformationRoles>, D::Error> {
    InformationRoles::deserialize(d).map(Some)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InformationRoles {
    /// Album, album artist, track number/total, disc number/total, genre, composer.
    pub fields: [Option<FieldId>; 8],
}
pub const INFORMATION_FIELDS: [FieldId; 8] = [FieldId::ALBUM, FieldId::ALBUM_ARTIST,
    FieldId::TRACK_NUMBER, FieldId::TRACK_TOTAL, FieldId::DISC_NUMBER, FieldId::DISC_TOTAL,
    FieldId::GENRE, FieldId::COMPOSER];
impl Default for InformationRoles {
    fn default() -> Self { Self { fields: INFORMATION_FIELDS.map(Some) } }
}
impl Default for ApplicationTextRoles {
    fn default() -> Self {
        Self {
            revision: 1,
            title: FieldId::TITLE,
            artist: Some(FieldId::ARTIST),
            lyrics: Some(FieldId::LYRICS),
            same_folder_lyrics: true,
            information: Some(InformationRoles::default()),
        }
    }
}
pub const ARTIST_DISABLED: &str =
    "Artist display is disabled. Select a field in Settings > Library.";
pub const LYRICS_DISABLED: &str = "Lyrics are disabled. Select a field in Settings > Library.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionCompatibility {
    Exact,
    RolePolicyOnly,
    Incompatible,
}

/// A bounded selected text result. Unavailable is never fallback authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleText {
    Disabled,
    Empty,
    Present { field: FieldId, text: String },
    Unavailable,
}

/// Unicode16 full default folding, without normalization, after surrounding trim.
pub fn display_name_key(name: &str) -> String {
    name.trim().chars().default_case_fold().collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldRegistry {
    pub presentation_revision: u64,
    pub extraction_revision: u64,
    pub next_custom_id: u64,
    pub family_order: [NativeFamily; 5],
    /// Historical omission round-trips exactly; current settings require a list.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "splitting::read_delimiters")]
    pub delimiters: Option<Vec<String>>,
    pub fields: Vec<FieldDefinition>,
    pub roles: ApplicationTextRoles,
}
impl Default for FieldRegistry {
    fn default() -> Self {
        Self {
            presentation_revision: 1,
            extraction_revision: 1,
            next_custom_id: 14,
            family_order: NativeFamily::ALL,
            delimiters: Some(vec![";".into(), ",".into(), "ft.".into()]),
            fields: FieldId::INITIAL_FIELDS
                .into_iter()
                .map(default_definition)
                .collect(),
            roles: ApplicationTextRoles::default(),
        }
    }
}
impl FieldRegistry {
    pub fn collection_compatibility(&self, other: &Self) -> CollectionCompatibility {
        if self == other {
            CollectionCompatibility::Exact
        } else if self.same_collection_definition(other) {
            CollectionCompatibility::RolePolicyOnly
        } else {
            CollectionCompatibility::Incompatible
        }
    }
    /// Role-only policy is outside table membership, order and extraction.
    /// Revisions remain part of this comparator; exact document ACK is separate.
    pub fn same_collection_definition(&self, other: &Self) -> bool {
        self.presentation_revision == other.presentation_revision
            && self.extraction_revision == other.extraction_revision
            && self.next_custom_id == other.next_custom_id
            && self.family_order == other.family_order
            && self.delimiters == other.delimiters
            && self.fields == other.fields
    }
    pub fn validate_display_name(&self, id: FieldId, name: &str) -> io::Result<()> {
        let name = name.trim();
        let ascii = name.is_ascii();
        // Fold the candidate at most once, and only for a Unicode comparison.
        // Registered names can stop at the first unequal folded scalar.
        let mut key = None;
        if self.fields.iter().any(|f| {
            if f.id == id {
                return false;
            }
            let other = f.name.trim();
            if ascii && other.is_ascii() {
                other.eq_ignore_ascii_case(name)
            } else {
                let key = key.get_or_insert_with(|| display_name_key(name));
                other.chars().default_case_fold().eq(key.chars())
            }
        }) {
            return Err(invalid("Display name is already used by another field"));
        }
        Ok(())
    }
    pub fn same_extraction(&self, other: &Self) -> bool {
        self.fields.len() == other.fields.len()
            && self.fields.iter().all(|f| {
                other.field(f.id).is_some_and(|previous| {
                    previous.selectors == f.selectors && previous.value_kind() == f.value_kind()
                        && self.enabled_families(f.id).eq(other.enabled_families(f.id))
                        && self.effective_delimiters(f.id).len() == other.effective_delimiters(f.id).len()
                        && self.effective_delimiters(f.id).iter().all(|d| other.effective_delimiters(f.id).contains(d))
                })
            })
    }
    pub(crate) fn enabled_families(&self, id: FieldId) -> impl Iterator<Item = NativeFamily> + '_ {
        self.family_order.into_iter().filter(move |family| {
            self.field(id).is_some_and(|f| !f.selectors[family.index()].is_empty())
        })
    }
    /// A width-only (or unchanged) registry cannot change a prepared SQL order
    /// or checked membership. Reorder, mappings and identity changes still retire
    /// selection authority, even where they need no new extraction coverage.
    pub fn preserves_selection_from(&self, previous: &Self) -> bool {
        self.presentation_revision >= previous.presentation_revision
            && self.extraction_revision == previous.extraction_revision
            && self.next_custom_id == previous.next_custom_id
            && self.delimiters == previous.delimiters
            && self.same_extraction(previous)
            && self.fields.iter().zip(&previous.fields).all(|(a, b)| {
                let mut prior = b.clone();
                prior.width = a.width;
                *a == prior
            })
    }
    /// Reachable heap capacities, excluding allocator overhead and clones.
    pub fn retained_capacity_bytes(&self) -> usize {
        self.delimiters.as_ref().map_or(0, |d| d.capacity() * std::mem::size_of::<String>() + d.iter().map(String::capacity).sum::<usize>())
            + self.fields.capacity() * std::mem::size_of::<FieldDefinition>()
            + self
                .fields
                .iter()
                .map(|f| {
                    f.name.capacity()
                        + f.selectors
                            .iter()
                            .map(|list| {
                                list.capacity() * std::mem::size_of::<NativeSelector>()
                                    + list
                                        .iter()
                                        .map(NativeSelector::retained_capacity_bytes)
                                        .sum::<usize>()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
    pub fn effective_delimiters(&self, id: FieldId) -> &[String] {
        if self.field(id).is_some_and(|f| f.split_values == Some(true)
            && f.selectors.iter().flatten().any(NativeSelector::is_ordinary)) {
            self.delimiters.as_deref().unwrap_or(&[])
        } else { &[] }
    }
    pub fn field(&self, id: FieldId) -> Option<&FieldDefinition> {
        self.fields.iter().find(|f| f.id == id)
    }
    /// The legacy shape has canonical defaults only for fields still active.
    /// Do not materialize this policy during admission or historical validation.
    pub fn information_roles(&self) -> InformationRoles {
        self.roles.information.unwrap_or_else(|| InformationRoles {
            fields: INFORMATION_FIELDS.map(|id| self.field(id).map(|_| id)),
        })
    }
    pub fn materialize_information_roles(&mut self) {
        self.roles.information = Some(self.information_roles());
    }
    pub fn normalized(&self) -> io::Result<Self> {
        if let Some(delimiters) = &self.delimiters { splitting::validate_delimiters(delimiters)?; }
        revision(self.presentation_revision)?;
        revision(self.extraction_revision)?;
        revision(self.roles.revision)?;
        if !(14..=i64::MAX as u64).contains(&self.next_custom_id)
            || self.fields.is_empty()
            || self.fields.len() > MAX_FIELDS
            || self.fields[0].id != FieldId::TITLE
        {
            return Err(invalid(
                "Registry requires fixed first Title, at most 33 fields and a monotonic custom ID",
            ));
        }
        for (i, f) in self.family_order.iter().enumerate() {
            if self.family_order[..i].contains(f) {
                return Err(invalid("Family order must contain each native family once"));
            }
        }
        let mut result = self.clone();
        for i in 0..result.fields.len() {
            result.fields[i] = result.fields[i].normalized()?;
            let id = result.fields[i].id;
            if id.get() >= self.next_custom_id || result.fields[..i].iter().any(|f| f.id == id) {
                return Err(invalid("Duplicate or unallocated stable field ID"));
            }
            result.validate_display_name(id, &result.fields[i].name)?;
        }
        if result.roles.title != FieldId::TITLE
            || [result.roles.artist, result.roles.lyrics]
                .into_iter()
                .flatten()
                .any(|id| result.field(id).is_none())
        {
            return Err(invalid(
                "Application roles must reference active stable fields",
            ));
        }
        if result.information_roles().fields.into_iter().flatten().any(|id| result.field(id).is_none()) {
            return Err(invalid("Information roles must reference active stable fields"));
        }
        Ok(result)
    }
    pub fn add_custom(&mut self, name: String) -> io::Result<FieldId> {
        if self.fields.len() >= MAX_FIELDS {
            return Err(invalid("At most 33 active fields are allowed"));
        }
        let id = FieldId::new(self.next_custom_id)?;
        let next = self
            .next_custom_id
            .checked_add(1)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or_else(|| invalid("Custom field IDs exhausted"))?;
        let mut f = default_definition(id);
        f.name = name;
        let f = f.normalized()?;
        self.validate_display_name(id, &f.name)?;
        self.fields.push(f);
        self.next_custom_id = next;
        Ok(id)
    }
    pub fn delete(&mut self, id: FieldId) -> io::Result<()> {
        if id == FieldId::TITLE {
            return Err(invalid("Title cannot be deleted"));
        }
        let i = self
            .fields
            .iter()
            .position(|f| f.id == id)
            .ok_or_else(|| invalid("Field no longer exists"))?;
        self.materialize_information_roles();
        self.fields.remove(i);
        for role in &mut self.roles.information.as_mut().unwrap().fields {
            if *role == Some(id) { *role = None; }
        }
        if self.roles.artist == Some(id) {
            self.roles.artist = None;
        }
        if self.roles.lyrics == Some(id) {
            self.roles.lyrics = None;
        }
        Ok(())
    }
    /// Explicit all-fields reset. Unrelated settings are outside this value.
    pub fn reset_fields(&self) -> io::Result<Self> {
        let mut reset = Self {
            next_custom_id: self.next_custom_id,
            // Global delimiter choices are outside field definitions.
            delimiters: self.delimiters.clone(),
            ..Self::default()
        };
        reset.roles = self.roles.clone();
        reset.roles.information = Some(self.information_roles());
        for role in &mut reset.roles.information.as_mut().unwrap().fields {
            if role.is_some_and(|id| !reset.fields.iter().any(|f| f.id == id)) { *role = None; }
        }
        if reset
            .roles
            .artist
            .is_some_and(|id| reset.field(id).is_none())
        {
            reset.roles.artist = None;
        }
        if reset
            .roles
            .lyrics
            .is_some_and(|id| reset.field(id).is_none())
        {
            reset.roles.lyrics = None;
        }
        reset.saved_after(self)
    }
    /// A complete absolute candidate against an exact admitted baseline. No I/O.
    pub fn saved_after(&self, previous: &Self) -> io::Result<Self> {
        let mut result = self.normalized()?;
        let previous = previous.normalized()?;
        result.validate_id_transition(&previous)?;
        let extraction_changed = !result.same_extraction(&previous);
        let mut roles = result.roles.clone();
        roles.revision = previous.roles.revision;
        result.roles.revision = if roles != previous.roles {
            advance(previous.roles.revision)?
        } else {
            previous.roles.revision
        };
        result.extraction_revision = if extraction_changed {
            advance(previous.extraction_revision)?
        } else {
            previous.extraction_revision
        };
        result.presentation_revision = previous.presentation_revision;
        if !result.same_collection_definition(&previous) {
            result.presentation_revision = advance(previous.presentation_revision)?;
        }
        Ok(result)
    }

    pub(crate) fn validate_id_transition(&self, previous: &Self) -> io::Result<()> {
        if self.next_custom_id < previous.next_custom_id {
            return Err(invalid("Field IDs cannot be reused"));
        }
        let restores_id = self.fields.iter().any(|f| {
            f.id.get() < previous.next_custom_id && previous.field(f.id).is_none()
        });
        if restores_id {
            let defaults = Self::default();
            let mut fields = self.fields.clone();
            for field in &mut fields {
                field.icon = field.effective_icon();
                field.value_kind = Some(field.value_kind());
            }
            if fields != defaults.fields || self.family_order != defaults.family_order
                || self.next_custom_id != previous.next_custom_id
            {
                return Err(invalid("Retired field IDs cannot be restored outside a reset"));
            }
        }
        Ok(())
    }
    /// Merge a popup's definition-only edit without overwriting row order/visibility.
    pub fn merge_editor(&self, baseline: &Self, edited: &FieldDefinition) -> io::Result<Self> {
        let old = baseline
            .field(edited.id)
            .ok_or_else(|| invalid("Editor baseline field is missing"))?;
        let current = self
            .field(edited.id)
            .ok_or_else(|| invalid("Field was deleted while editing"))?;
        if old.name != current.name
            || old.icon != current.icon
            || old.selectors != current.selectors
            || old.split_values != current.split_values
            || old.value_kind != current.value_kind
            || baseline.family_order != self.family_order
        {
            return Err(invalid(
                "Field mapping changed while editing; reopen the editor",
            ));
        }
        let mut draft = self.clone();
        let f = draft.fields.iter_mut().find(|f| f.id == edited.id).unwrap();
        f.name = edited.name.clone();
        f.icon = edited.icon;
        f.split_values = edited.split_values;
        f.value_kind = edited.value_kind;
        f.selectors = edited.selectors.clone();
        draft.saved_after(self)
    }
}

pub fn default_definition(id: FieldId) -> FieldDefinition {
    use NativeSelector::{Genre, Mp4Freeform, Text};
    let text = |s: &str| Text { key: s.into() };
    let pair = |s: &str| NativeSelector::component(1, s);
    let mut s: [Vec<NativeSelector>; 5] = Default::default();
    type BuiltinSelectors<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [&'a str],
        &'a [&'a str],
        &'a [&'a str],
        &'a [&'a str],
    );
    let (name, v, i, a, m, r): BuiltinSelectors<'_> = match id.get() {
        1 => (
            "Title",
            &["TITLE"],
            &["TIT2"],
            &["TITLE"],
            &["©nam"],
            &["INAM"],
        ),
        2 => (
            "Artist",
            &["ARTIST"],
            &["TPE1"],
            &["ARTIST"],
            &["©ART"],
            &["IART"],
        ),
        3 => (
            "Album",
            &["ALBUM"],
            &["TALB"],
            &["ALBUM"],
            &["©alb"],
            &["IPRD"],
        ),
        4 => (
            "Date",
            &["DATE", "YEAR"],
            &["TDRC", "TYER"],
            &["DATE", "YEAR"],
            &["©day"],
            &["ICRD"],
        ),
        5 => (
            "Album Artist",
            &["ALBUMARTIST", "ALBUM ARTIST"],
            &["TPE2"],
            &["ALBUMARTIST", "ALBUM ARTIST"],
            &["aART"],
            &[],
        ),
        6 => (
            "Track Number",
            &["TRACKNUMBER"],
            &["TRCK"],
            &["TRACK", "TRACKNUMBER"],
            &[],
            &["IPRT", "ITRK"],
        ),
        7 => (
            "Total Tracks",
            &["TRACKTOTAL", "TOTALTRACKS"],
            &[],
            &["TRACKTOTAL", "TOTALTRACKS"],
            &[],
            &["IFRM"],
        ),
        8 => (
            "Disc Number",
            &["DISCNUMBER"],
            &["TPOS"],
            &["DISCNUMBER", "DISC"],
            &[],
            &[],
        ),
        9 => (
            "Total Discs",
            &["DISCTOTAL", "TOTALDISCS"],
            &[],
            &["DISCTOTAL", "TOTALDISCS"],
            &[],
            &[],
        ),
        10 => (
            "Genre",
            &["GENRE"],
            &["TCON"],
            &["GENRE"],
            &["©gen"],
            &["IGNR"],
        ),
        11 => (
            "Composer",
            &["COMPOSER"],
            &["TCOM"],
            &["COMPOSER"],
            &["©wrt"],
            &["IMUS"],
        ),
        12 => (
            "Original Artist",
            &["ORIGINALARTIST"],
            &["TOPE"],
            &["ORIGINALARTIST"],
            &[],
            &[],
        ),
        13 => ("Lyrics", &[], &[], &[], &[], &[]),
        _ => ("Custom", &[], &[], &[], &[], &[]),
    };
    let kind = FieldValueKind::initial(id);
    for (dest, keys) in s.iter_mut().zip([v, i, a, m, r]) {
        *dest = keys.iter().map(|s| if kind.is_number() { NativeSelector::component(0, s) } else { text(s) }).collect();
    }
    match id.get() {
        6 => s[3].push(NativeSelector::component(0, "trkn")),
        8 => s[3].push(NativeSelector::component(0, "disk")),
        7 | 9 => {
            let disc = id == FieldId::DISC_TOTAL;
            s[0].push(pair(if disc { "DISCNUMBER" } else { "TRACKNUMBER" }));
            s[1].push(pair(if disc { "TPOS" } else { "TRCK" }));
            for key in if disc {
                ["DISCNUMBER", "DISC"]
            } else {
                ["TRACK", "TRACKNUMBER"]
            } {
                s[2].push(pair(key));
            }
            s[3].push(pair(if disc { "disk" } else { "trkn" }));
            if !disc {
                s[4].extend([pair("IPRT"), pair("ITRK")]);
            }
        }
        10 => s[3].push(Genre { identity: Box::new(text("gnre")) }),
        12 => s[3].push(Mp4Freeform {
            mean: "com.apple.iTunes".into(),
            name: "ORIGINALARTIST".into(),
        }),
        _ => {}
    }
    FieldDefinition {
        id,
        name: name.into(),
        icon: FieldIcon::initial_for(id),
        songs: matches!(id.get(), 1..=4),
        sidebar: matches!(id.get(), 1 | 2 | 3 | 10 | 11),
        width: if id == FieldId::TITLE { 300 } else { 150 },
        selectors: s,
        split_values: Some(!kind.is_number() && matches!(id.get(), 2..=12)),
        value_kind: Some(kind),
    }
}
pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn revision(n: u64) -> io::Result<()> {
    if n == 0 || n > i64::MAX as u64 {
        Err(invalid("Invalid field revision"))
    } else {
        Ok(())
    }
}
fn advance(n: u64) -> io::Result<u64> {
    n.checked_add(1)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or_else(|| invalid("Field revision exhausted"))
}

#[cfg(test)]
#[path = "../dev/tests/metadata_roles_contract.rs"]
mod metadata_roles_tests;
