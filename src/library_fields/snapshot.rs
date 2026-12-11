//! Whole-snapshot storage admission and exact full-value sort-key framing.
use super::*;
use crate::metadata::text::{TypedValue, ValueWarning};

#[cfg(test)]
#[path = "../../dev/tests/field_provenance_order.rs"]
mod provenance_order_tests;

/// Serialized per-field bases have a separate 64-KiB DDL ceiling. One SQL
/// reader/merge owns at most two 33-field sets plus one bounded incoming read;
/// these are internal payload bounds, not measured process memory.
pub const MAX_STORED_BASE_BYTES: usize = MAX_FIELDS * 65_536;
pub const MAX_STORED_TEXT_SCRATCH_BYTES: usize = 2 * MAX_SNAPSHOT_TEXT_BYTES;

/// Canonical extraction identity for one field, independent of presentation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionBasis {
    pub field: FieldId,
    pub family_order: [NativeFamily; 5],
    pub selectors: [Vec<NativeSelector>; 5],
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "splitting::read_delimiters"
    )]
    pub split_delimiters: Option<Vec<String>>,
    value_kind: FieldValueKind,
}
impl ExtractionBasis {
    pub fn capture(registry: &FieldRegistry, field: FieldId) -> io::Result<Self> {
        let definition = registry
            .field(field)
            .ok_or_else(|| invalid("Field is absent"))?;
        // Keep the fixed-width representation with disabled families in their
        // canonical positions after the ordered enabled families.
        let mut family_order = NativeFamily::ALL;
        for (slot, family) in family_order.iter_mut().zip(
            registry.enabled_families(field).chain(
                NativeFamily::ALL
                    .into_iter()
                    .filter(|f| definition.selectors[f.index()].is_empty()),
            ),
        ) {
            *slot = family;
        }
        let mut delimiters = registry.effective_delimiters(field).to_vec();
        delimiters.sort();
        Ok(Self {
            field,
            family_order,
            selectors: definition.selectors.clone(),
            split_delimiters: (!delimiters.is_empty()).then_some(delimiters),
            value_kind: definition.value_kind(),
        })
    }
    pub fn value_kind(&self) -> FieldValueKind {
        self.value_kind
    }
    pub fn configured_empty(&self) -> bool {
        self.selectors.iter().all(Vec::is_empty)
    }
    pub fn validate(&self) -> io::Result<()> {
        let registry = self.validation_registry()?;
        if registry.normalized()? != registry || Self::capture(&registry, self.field)? != *self {
            return Err(invalid("Noncanonical extraction basis"));
        }
        Ok(())
    }

    fn validation_registry(&self) -> io::Result<FieldRegistry> {
        let mut registry = FieldRegistry::default();
        registry.fields.truncate(1);
        registry.roles.artist = None;
        registry.roles.lyrics = None;
        registry.roles.information = None;
        if self.field != FieldId::TITLE {
            registry.fields.push(default_definition(self.field));
        }
        let definition = registry.fields.last_mut().unwrap();
        definition.selectors = self.selectors.clone();
        definition.split_values = Some(self.split_delimiters.is_some());
        definition.value_kind = Some(self.value_kind);
        registry.next_custom_id = 14.max(
            self.field
                .get()
                .checked_add(1)
                .ok_or_else(|| invalid("Field ID exhausted"))?,
        );
        registry.family_order = self.family_order;
        registry.delimiters = self.split_delimiters.clone();
        Ok(registry)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldState {
    Unread,
    ConfiguredEmpty,
    MediaComplete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadReceipt {
    pub operation_id: u64,
    pub work_epoch: u64,
    pub adapter: String,
    pub object_key: Vec<u8>,
    pub file_bytes: u64,
    pub modified_ns: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredField {
    pub basis: ExtractionBasis,
    pub state: FieldState,
    pub receipt: Option<ReadReceipt>,
    pub selected: SelectedField,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredFieldSet {
    pub fields: Vec<StoredField>,
}
impl StoredFieldSet {
    pub(crate) fn within_limits(&self) -> bool {
        self.fields.len() <= MAX_FIELDS
            && self
                .fields
                .iter()
                .map(|f| f.selected.values.len())
                .sum::<usize>()
                <= MAX_VALUES
            && self
                .fields
                .iter()
                .flat_map(|f| &f.selected.values)
                .map(FieldValue::payload_bytes)
                .sum::<usize>()
                <= MAX_SNAPSHOT_TEXT_BYTES
    }

    pub fn validate(&self) -> io::Result<()> {
        if !self.within_limits() {
            return Err(invalid("Merged snapshot exceeds stored bounds"));
        }
        for (i, field) in self.fields.iter().enumerate() {
            field.basis.validate()?;
            if field.selected.id != field.basis.field
                || self.fields[..i]
                    .iter()
                    .any(|f| f.basis.field == field.basis.field)
            {
                return Err(invalid("Stored field identity mismatch"));
            }
            match (field.state, field.receipt.as_ref()) {
                (FieldState::ConfiguredEmpty, None)
                    if field.basis.configured_empty() && field.selected.values.is_empty() => {}
                (FieldState::MediaComplete, Some(r))
                    if r.operation_id > 0
                        && !r.adapter.is_empty()
                        && r.adapter.len() <= 128
                        && !r.adapter.contains('\0')
                        && !r.object_key.is_empty()
                        && r.object_key.len() <= 128
                        && r.file_bytes <= i64::MAX as u64 => {}
                _ => return Err(invalid("Invalid field state/receipt")),
            }
            FieldSnapshot {
                mapping: field.basis.validation_registry()?,
                adapter: "stored-validator".into(),
                fields: vec![field.selected.clone()],
            }
            .validate()?;
        }
        for (index, field) in self.fields.iter().enumerate().filter(|(_, f)| f.basis.value_kind().is_number()) {
            for other in self.fields[index + 1..].iter().filter(|f|
                f.basis.value_kind().is_number() && f.receipt == field.receipt)
            {
                if let (Some(a), Some(b)) = (field.selected.values.first(), other.selected.values.first())
                    && !numeric_sources_agree(&a.origin, &b.origin)
                {
                    return Err(invalid("Number provenance contradicts its shared read receipt"));
                }
            }
        }
        for (index, field) in self.fields.iter().enumerate() {
            let Some(version) = field.selected.values.first().and_then(|v| v.origin.id3_version) else { continue };
            if self.fields[index + 1..].iter().any(|other|
                other.selected.values.first().and_then(|v| v.origin.id3_version)
                    .is_some_and(|other_version| other_version != version)
                    && other.receipt == field.receipt)
            {
                return Err(invalid("ID3 version contradicts its shared read receipt"));
            }
        }
        for (index, field) in self.fields.iter().enumerate() {
            if self.fields[index + 1..].iter().any(|other|
                !mp4_fields_agree(&field.selected, &other.selected) && other.receipt == field.receipt)
            {
                return Err(invalid("MP4 data child contradicts its shared read receipt"));
            }
        }
        Ok(())
    }
}

/// Stage 2 readers return a dynamic Complete snapshot or an outcome that cannot
/// carry replacement data. Existing stats/failure categories retain their meaning.
#[derive(Debug, PartialEq, Eq)]
pub enum FieldReadOutcome {
    InvalidNumber {
        diagnostic: Box<NumberDiagnostic>,
        stats: crate::metadata::text::ReadStats,
    },
    Complete {
        snapshot: FieldSnapshot,
        stats: crate::metadata::text::ReadStats,
    },
    Partial {
        reason: &'static str,
        stats: crate::metadata::text::ReadStats,
    },
    Failed {
        failure: crate::metadata::text::ReadFailure,
        stats: crate::metadata::text::ReadStats,
    },
}

impl FieldReadOutcome {
    pub(crate) fn stats(&self) -> crate::metadata::text::ReadStats {
        match self {
            Self::InvalidNumber { stats, .. }
            | Self::Complete { stats, .. }
            | Self::Partial { stats, .. }
            | Self::Failed { stats, .. } => *stats,
        }
    }
}

pub(crate) const MAX_DIAGNOSTIC_BYTES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumberDiagnostic {
    pub field: FieldId,
    pub mapping: u64,
    pub adapter: String,
    pub family: NativeFamily,
    pub selector: NativeSelector,
    pub occurrence: u32,
    pub value_position: Option<u32>,
    pub reason: decimal::NumberError,
}
impl NumberDiagnostic {
    pub(crate) fn validate(&self) -> io::Result<()> {
        revision(self.mapping)?;
        FieldId::new(self.field.get())?;
        if self.adapter != FIELD_ADAPTER_ID
            || self.field == FieldId::TITLE
            || self
                .selector
                .normalized(self.family, FieldValueKind::Number)?
                != self.selector
            || self.family == NativeFamily::Mp4
                && matches!(self.selector.key(), "trkn" | "disk" | "gnre")
            || !valid_occurrence(self.family, self.occurrence, self.value_position)
        {
            return Err(invalid("Invalid numeric diagnostic"));
        }
        Ok(())
    }
    pub(crate) fn retained_capacity_bytes(&self) -> usize {
        size_of::<Self>() + self.adapter.capacity() + self.selector.retained_capacity_bytes()
    }
}
impl std::fmt::Display for NumberDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Field #{} · mapping {} · {} · {:?} {} · native occurrence {}",
            self.field.get(),
            self.mapping,
            self.adapter,
            self.family,
            self.selector.editor_line(),
            self.occurrence + 1
        )?;
        if let Some(position) = self.value_position {
            write!(f, " · value {}", position + 1)?;
        }
        write!(f, " · {}", self.reason)
    }
}

fn valid_occurrence(family: NativeFamily, occurrence: u32, value_position: Option<u32>) -> bool {
    (occurrence as usize) < crate::metadata::MAX_TAGS
        && value_position.is_none_or(|position| {
            matches!(family, NativeFamily::Id3v2 | NativeFamily::Ape)
                && (position as usize) < crate::metadata::MAX_TAGS
        })
}

pub(crate) fn mapped_genre(code: u16) -> std::borrow::Cow<'static, str> {
    code.checked_sub(1)
        .and_then(|n| lofty::id3::v1::GENRES.get(usize::from(n)))
        .map_or_else(|| code.to_string().into(), |name| (*name).into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueOrigin {
    pub family: NativeFamily,
    pub selector: NativeSelector,
    pub id3_version: Option<u8>,
    /// Native occurrence and MP4 data type remain independent of selected ordinal.
    pub occurrence: u32,
    pub data_type: Option<u32>,
    pub original_text: Option<String>,
    pub value_position: Option<u32>,
    pub original_code: Option<u16>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldValue {
    pub text: String,
    pub origin: ValueOrigin,
    pub typed: Option<TypedValue>,
    pub warnings: Vec<ValueWarning>,
}
impl FieldValue {
    pub(crate) fn payload_bytes(&self) -> usize {
        self.text.len()
            + self.origin.original_text.as_ref().map_or(0, String::len)
            + self.origin.original_code.map_or(0, |_| size_of::<u16>())
            + self.origin.value_position.map_or(0, |_| size_of::<u32>())
            + match &self.typed {
                Some(TypedValue::Decimal(s)) => s.len(),
                _ => 0,
            }
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        self.text.capacity()
            + self
                .origin
                .original_text
                .as_ref()
                .map_or(0, String::capacity)
            + self.origin.selector.retained_capacity_bytes()
            + self.warnings.capacity() * size_of::<ValueWarning>()
            + match &self.typed {
                Some(TypedValue::Decimal(s)) => s.capacity(),
                _ => 0,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedField {
    pub id: FieldId,
    pub values: Vec<FieldValue>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldSnapshot {
    /// Immutable captured extraction settings, including deleted fields and actual revision.
    pub mapping: FieldRegistry,
    pub adapter: String,
    pub fields: Vec<SelectedField>,
}
impl FieldSnapshot {
    pub fn validate(&self) -> io::Result<()> {
        if self.mapping.normalized()? != self.mapping
            || self.adapter.is_empty()
            || self.adapter.len() > 128
            || self.adapter.contains('\0')
            || self.fields.len() > self.mapping.fields.len()
        {
            return Err(invalid("Invalid captured field snapshot"));
        }
        let mut count = 0usize;
        let mut bytes = 0usize;
        let mut id3_version = None;
        for (index, selected) in self.fields.iter().enumerate() {
            let definition = self
                .mapping
                .field(selected.id)
                .ok_or_else(|| invalid("Uncaptured field"))?;
            if self.fields[..index].iter().any(|f| f.id == selected.id) {
                return Err(invalid("Duplicate selected field identity"));
            }
            if let [first, rest @ ..] = selected.values.as_slice() {
                let winner = &first.origin;
                if !rest.is_empty()
                    && !definition.value_kind().is_list()
                    && (!winner.selector.is_ordinary()
                        || self.mapping.effective_delimiters(selected.id).is_empty())
                {
                    return Err(invalid("Scalar candidate cannot publish multiple values"));
                }
                if rest.iter().any(|v| {
                    v.origin.family != winner.family || v.origin.selector != winner.selector
                }) {
                    return Err(invalid("Selected values must share one winning candidate"));
                }
                if !definition.value_kind().is_list() {
                    if rest.iter().any(|v| v.origin != *winner) {
                        return Err(invalid("Scalar fragments must share one native value"));
                    }
                } else {
                    let fragments = winner.selector.is_ordinary()
                        && !self.mapping.effective_delimiters(selected.id).is_empty();
                    for pair in selected.values.windows(2) {
                        let (a, b) = (&pair[0].origin, &pair[1].origin);
                        let previous = (a.occurrence, a.value_position);
                        let next = (b.occurrence, b.value_position);
                        if previous > next || previous == next && (!fragments || a != b) {
                            return Err(invalid("Selected values must retain native order and boundaries"));
                        }
                    }
                }
            }
            count = count
                .checked_add(selected.values.len())
                .ok_or_else(|| invalid("Value count overflow"))?;
            for v in &selected.values {
                if v.text.trim().is_empty()
                    || v.text.len() > MAX_VALUE_BYTES
                    || v.text.contains('\0')
                    || v.warnings.len() > 128
                {
                    return Err(invalid("Invalid selected value"));
                }
                bytes += v.payload_bytes();
                let normalized = v
                    .origin
                    .selector
                    .normalized(v.origin.family, definition.value_kind())?;
                if normalized != v.origin.selector
                    || !definition.selectors[v.origin.family.index()].contains(&normalized)
                {
                    return Err(invalid(
                        "Selected provenance is absent from captured mapping",
                    ));
                }
                if (v.origin.family == NativeFamily::Id3v2) != v.origin.id3_version.is_some()
                    || v.origin.id3_version.is_some_and(|v| !matches!(v, 2..=4))
                    || ((v.origin.family == NativeFamily::Mp4) != v.origin.data_type.is_some())
                {
                    return Err(invalid("Invalid native version/data-type provenance"));
                }
                if let Some(version) = v.origin.id3_version
                    && id3_version.replace(version).is_some_and(|previous| previous != version)
                {
                    return Err(invalid("One native ID3 envelope must retain one version"));
                }
                if !valid_occurrence(
                    v.origin.family,
                    v.origin.occurrence,
                    v.origin.value_position,
                ) || (v.origin.family == NativeFamily::Id3v2
                    && v.origin.id3_version != Some(4)
                    && v.origin.value_position.is_some())
                {
                    return Err(invalid("Invalid native occurrence"));
                }
                validate_projection(definition.value_kind(), v)?;
            }
            // Framing may exceed the cap even when selected UTF-8 fits. Reject the
            // entire new snapshot before SQL; never trim an authority key.
            field_sort_key(selected)?;
        }
        if count > MAX_VALUES || bytes > MAX_SNAPSHOT_TEXT_BYTES {
            return Err(invalid(
                "Selected snapshot exceeds 128 values or 48 KiB text including provenance and projections",
            ));
        }
        for (index, field) in self.fields.iter().enumerate().filter(|(_, f)|
            self.mapping.field(f.id).unwrap().value_kind().is_number())
        {
            for other in self.fields[index + 1..].iter().filter(|f|
                self.mapping.field(f.id).unwrap().value_kind().is_number())
            {
                if let (Some(a), Some(b)) = (field.values.first(), other.values.first())
                    && !numeric_sources_agree(&a.origin, &b.origin)
                {
                    return Err(invalid("Number selectors must share their chosen native source"));
                }
            }
        }
        for (index, field) in self.fields.iter().enumerate() {
            if self.fields[index + 1..].iter().any(|other| !mp4_fields_agree(field, other)) {
                return Err(invalid("One MP4 data child must retain one source proof"));
            }
        }
        Ok(())
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        self.mapping.retained_capacity_bytes()
            + self.adapter.capacity()
            + self.fields.capacity() * std::mem::size_of::<SelectedField>()
            + self
                .fields
                .iter()
                .map(|f| {
                    f.values.capacity() * std::mem::size_of::<FieldValue>()
                        + f.values
                            .iter()
                            .map(FieldValue::retained_capacity_bytes)
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

/// Different text operations can refer to the same physical MP4 child. Its
/// type and genre code cannot vary between fields. Pair components retain
/// their independent number/total codes; no comparison between them is added.
fn mp4_fields_agree(left: &SelectedField, right: &SelectedField) -> bool {
    let (Some(a), Some(b)) = (left.values.first(), right.values.first()) else { return true };
    if a.origin.family != NativeFamily::Mp4 || b.origin.family != NativeFamily::Mp4
        || a.origin.selector.identity() != b.origin.selector.identity()
    {
        return true;
    }
    let different_components = a.origin.selector.component_index() != b.origin.selector.component_index();
    left.values.iter().all(|a| right.values.iter().all(|b|
        a.origin.occurrence != b.origin.occurrence
            || a.origin.data_type == b.origin.data_type
                && (different_components || a.origin.original_code == b.origin.original_code)))
}

/// Number operations on one identity choose the same native occurrence before
/// examining their components. A merged last-good set checks this only inside
/// one original read receipt; scoped rereads retain independent observations.
fn numeric_sources_agree(a: &ValueOrigin, b: &ValueOrigin) -> bool {
    a.family != b.family || a.selector.identity() != b.selector.identity()
        || a.occurrence == b.occurrence
            && a.value_position == b.value_position
            && a.id3_version == b.id3_version
            && a.data_type == b.data_type
            && a.original_text == b.original_text
            && (a.selector.component_index() != b.selector.component_index()
                || a.original_code == b.original_code)
}
fn validate_projection(kind: FieldValueKind, v: &FieldValue) -> io::Result<()> {
    let o = &v.origin;
    let mp4 = o.family == NativeFamily::Mp4;
    let binary_pair = mp4 && matches!(o.selector.key(), "trkn" | "disk");
    let binary_genre = mp4 && o.selector.key() == "gnre";
    let binary = binary_pair || binary_genre;
    if binary != o.original_code.is_some()
        || (mp4
            && if binary {
                o.data_type != Some(0)
            } else {
                !matches!(o.data_type, Some(1 | 2))
            })
        || (kind.is_number() && !binary) != o.original_text.is_some()
        || v.warnings
            .iter()
            .any(|w| !matches!(w, ValueWarning::ScalarConflict | ValueWarning::InvalidDate))
        || (!o.selector.is_ordinary() || kind.is_list()) && !v.warnings.is_empty()
    {
        return Err(invalid("Invalid selected value provenance"));
    }
    if kind.is_number() {
        let expected = if let Some(code) = o.original_code {
            if binary_pair && code == 0 {
                return Err(invalid("Zero MP4 pair component is absent"));
            }
            Some(code.to_string())
        } else {
            let original = o.original_text.as_deref().unwrap();
            if original.len() > MAX_VALUE_BYTES
                || original.contains('\0')
                || !decimal::nonblank(original)
            {
                return Err(invalid("Invalid original Number text"));
            }
            decimal::extract(original, o.selector.component_index())
                .map_err(|_| invalid("Malformed original Number text"))?
        };
        if expected.as_deref() != Some(v.text.as_str())
            || !matches!(&v.typed, Some(TypedValue::Decimal(n)) if *n == v.text)
        {
            return Err(invalid("Exact decimal projection disagrees with source"));
        }
    } else if kind == FieldValueKind::Date {
        let expected = crate::metadata::text::project_date(&v.text);
        if v.typed != expected.map(TypedValue::Date)
            || v.warnings.contains(&ValueWarning::InvalidDate) != expected.is_none()
        {
            return Err(invalid("Calendar projection disagrees with text"));
        }
    } else if v.typed.is_some() || v.warnings.contains(&ValueWarning::InvalidDate) {
        return Err(invalid("Unexpected typed text"));
    } else if let Some(code) = o.original_code {
        let expected = if matches!(o.selector, NativeSelector::Genre { .. }) {
            mapped_genre(code)
        } else {
            code.to_string().into()
        };
        if expected != v.text {
            return Err(invalid("Genre value disagrees with source code"));
        }
    }
    Ok(())
}

/// BLOB lexicographic ordering of ordered ASCII-folded UTF-8 values, followed
/// externally by TrackId. NUL is excluded from selected text, making 00 a full
/// component delimiter; 00 00 closes the list. The class byte is always charged.
/// Bound = 1 + sum(UTF8 lengths) + value_count + 1, including every delimiter.
pub fn full_text_sort_key(values: &[&str]) -> io::Result<Vec<u8>> {
    if values.len() > MAX_VALUES || values.iter().any(|s| s.contains('\0')) {
        return Err(invalid("Invalid full sort-key components"));
    }
    let size = values
        .iter()
        .try_fold(2usize + values.len(), |b, s| b.checked_add(s.len()))
        .ok_or_else(|| invalid("Sort-key framing overflow"))?;
    if size > MAX_SORT_KEY_BYTES {
        return Err(invalid(
            "Full framed sort key exceeds 49184 bytes; snapshot preserved",
        ));
    }
    let mut key = Vec::with_capacity(size);
    key.push(if values.is_empty() { 0 } else { 1 });
    for value in values {
        key.extend(value.bytes().map(|b| b.to_ascii_lowercase()));
        key.push(0);
    }
    key.push(0);
    Ok(key)
}

/// Use the stored value's projection to select its class. Empty is 0, text
/// is 1, the calendar projection is 2, and exact decimal is 3. Calendar keys
/// retain the framed text as a tie; equal decimals tie by TrackId in SQL.
pub fn field_sort_key(field: &SelectedField) -> io::Result<Vec<u8>> {
    if let Some(TypedValue::Decimal(decimal)) = field.values.first().and_then(|v| v.typed.as_ref())
    {
        return decimal::sort_key(decimal);
    }
    let mut key = full_text_sort_key(
        &field
            .values
            .iter()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>(),
    )?;
    let Some(first) = field.values.first() else {
        return Ok(key);
    };
    let prefix = match &first.typed {
        Some(TypedValue::Number(n)) => Some(n.to_be_bytes()),
        Some(TypedValue::Date(d)) => {
            let y = d.year.to_be_bytes();
            Some([y[0], y[1], d.month.unwrap_or(0), d.day.unwrap_or(0)])
        }
        _ => None,
    };
    if let Some(prefix) = prefix {
        if key
            .len()
            .checked_add(4)
            .is_none_or(|n| n > MAX_SORT_KEY_BYTES)
        {
            return Err(invalid(
                "Full typed sort key exceeds 49184 bytes; snapshot preserved",
            ));
        }
        let mut typed = Vec::with_capacity(key.len() + 4);
        typed.push(2);
        typed.extend(prefix);
        typed.extend_from_slice(&key[1..]);
        key = typed;
    }
    Ok(key)
}
