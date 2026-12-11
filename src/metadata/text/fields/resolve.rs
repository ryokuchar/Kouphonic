use super::*;
use crate::library_fields::{
    FieldSnapshot, FieldValue, MAX_SNAPSHOT_TEXT_BYTES, MAX_VALUE_BYTES, MAX_VALUES, SelectedField,
    ValueOrigin, decimal, snapshot::NumberDiagnostic, splitting::fragments,
};
use crate::metadata::text::{TypedValue, ValueWarning};
use std::borrow::Cow;

pub(super) fn resolve(
    native: &[Native],
    mapping: &FieldRegistry,
    scope: Option<&[FieldId]>,
    cancel: &AtomicBool,
) -> Result<FieldSnapshot, MetadataError> {
    let mut fields = Vec::with_capacity(mapping.fields.len());
    let mut count = 0;
    let mut bytes = 0;
    for definition in mapping.fields.iter().filter(|f| needed(scope, f.id)) {
        let kind = definition.value_kind();
        let mut values = Vec::new();
        'winner: for family in mapping.enabled_families(definition.id) {
            for selector in &definition.selectors[family.index()] {
                check_cancel(cancel)?;
                let mut candidates = native.iter().filter(|n| {
                    n.family == family
                        && n.selector == *selector.identity()
                        && (n.binary.is_some()
                            || if kind.is_number() {
                                decimal::nonblank(&n.text)
                            } else {
                                !n.text.trim().is_empty()
                            })
                });
                let Some(first) = candidates.next() else {
                    continue;
                };
                let number = if kind.is_number() {
                    let number = match first.binary {
                        Some(BinaryValue::Pair(pair)) => {
                            let NativeSelector::Component { index, .. } = selector else {
                                return Err(MetadataError::Invalid("MP4 pair selector"));
                            };
                            let value = pair[usize::from(*index)];
                            (value != 0).then(|| value.to_string())
                        }
                        Some(BinaryValue::Genre(code)) => Some(code.to_string()),
                        None => decimal::extract(&first.text, selector.component_index()).map_err(
                            |reason| {
                                MetadataError::Number(Box::new(NumberDiagnostic {
                                    field: definition.id,
                                    mapping: mapping.extraction_revision,
                                    adapter: ADAPTER.into(),
                                    family,
                                    selector: selector.clone(),
                                    occurrence: first.occurrence,
                                    value_position: first.value_position,
                                    reason,
                                }))
                            },
                        )?,
                    };
                    let Some(number) = number else { continue };
                    Some(number)
                } else {
                    None
                };
                let ordinary = selector.is_ordinary();
                let delimiters = if ordinary {
                    mapping.effective_delimiters(definition.id)
                } else {
                    &[]
                };
                let conflict =
                    ordinary && !kind.is_list() && candidates.clone().any(|n| n.text != first.text);
                let winners = std::iter::once(first).chain(candidates.take(if kind.is_list() {
                    MAX_TAGS
                } else {
                    0
                }));
                for native in winners {
                    let code = match native.binary {
                        Some(BinaryValue::Pair(pair)) => {
                            selector.component_index().map(|i| pair[usize::from(i)])
                        }
                        Some(BinaryValue::Genre(code)) => Some(code),
                        None => None,
                    };
                    let text = match (&number, native.binary) {
                        (Some(number), _) => Cow::Borrowed(number.as_str()),
                        (None, Some(BinaryValue::Genre(code))) => {
                            if matches!(selector, NativeSelector::Genre { .. }) {
                                crate::library_fields::snapshot::mapped_genre(code)
                            } else {
                                Cow::Owned(code.to_string())
                            }
                        }
                        _ => Cow::Borrowed(native.text.as_str()),
                    };
                    let original_text =
                        (kind.is_number() && code.is_none()).then_some(native.text.as_str());
                    for piece in fragments(&text, delimiters) {
                        check_cancel(cancel)?;
                        let size = piece.len()
                            + original_text.map_or(0, str::len)
                            + number.as_ref().map_or(0, String::len)
                            + code.map_or(0, |_| size_of::<u16>())
                            + native.value_position.map_or(0, |_| size_of::<u32>());
                        if count == MAX_VALUES
                            || bytes + size > MAX_SNAPSHOT_TEXT_BYTES
                            || piece.len() > MAX_VALUE_BYTES
                        {
                            return Err(MetadataError::Limit("selected field values"));
                        }
                        count += 1;
                        bytes += size;
                        let mut warnings = Vec::new();
                        if conflict {
                            warnings.push(ValueWarning::ScalarConflict);
                        }
                        let typed = if let Some(number) = &number {
                            Some(TypedValue::Decimal(number.clone()))
                        } else if kind == FieldValueKind::Date {
                            let projection =
                                super::super::resolver::date(piece).map(TypedValue::Date);
                            if projection.is_none() {
                                warnings.push(ValueWarning::InvalidDate);
                            }
                            projection
                        } else {
                            None
                        };
                        values.push(FieldValue {
                            text: piece.to_owned(),
                            origin: ValueOrigin {
                                family,
                                selector: selector.clone(),
                                id3_version: native.version,
                                occurrence: native.occurrence,
                                data_type: native.data_type,
                                original_text: original_text.map(str::to_owned),
                                value_position: native.value_position,
                                original_code: code,
                            },
                            typed,
                            warnings,
                        });
                    }
                }
                break 'winner;
            }
        }
        fields.push(SelectedField {
            id: definition.id,
            values,
        });
    }
    let snapshot = FieldSnapshot {
        mapping: mapping.clone(),
        adapter: ADAPTER.into(),
        fields,
    };
    snapshot
        .validate()
        .map_err(|_| MetadataError::Limit("selected field snapshot admission"))?;
    Ok(snapshot)
}
