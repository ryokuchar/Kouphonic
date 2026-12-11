//! Dynamic selected fields. The legacy read_source bridge keeps its original policy.
mod carriers;
mod decode;
mod resolve;

use super::{ReadFailure, ReadStats};
use crate::{
    import_source::IdentifiedSource,
    library_fields::{
        FieldId, FieldReadOutcome, FieldRegistry, FieldValueKind, NativeFamily, NativeSelector,
    },
    metadata::{
        MAX_FIELD_BYTES, MAX_METADATA_BYTES, MAX_TAGS, MetadataError, check_cancel,
        reader::BufferedReader as Reader,
    },
};
use std::sync::atomic::AtomicBool;

pub const ADAPTER: &str = crate::library_fields::FIELD_ADAPTER_ID;

#[derive(Debug)]
struct Native {
    family: NativeFamily,
    selector: NativeSelector,
    text: String,
    version: Option<u8>,
    data_type: Option<u32>,
    occurrence: u32,
    value_position: Option<u32>,
    binary: Option<BinaryValue>,
}
#[derive(Clone, Copy, Debug)]
enum BinaryValue {
    Pair([u16; 2]),
    Genre(u16),
}

struct Collected<'a> {
    mapping: &'a FieldRegistry,
    scope: Option<&'a [crate::library_fields::FieldId]>,
    values: Vec<Native>,
    decoded_bytes: usize,
    view_bytes: usize,
    items: usize,
}
fn needed(scope: Option<&[FieldId]>, id: FieldId) -> bool {
    scope.is_none_or(|scope| scope.contains(&id))
}
impl Collected<'_> {
    fn wanted(&self, family: NativeFamily, selector: &NativeSelector) -> bool {
        self.mapping
            .fields
            .iter()
            .filter(|f| needed(self.scope, f.id))
            .any(|f| {
                f.selectors[family.index()]
                    .iter()
                    .any(|s| s.identity() == selector)
            })
    }
    fn item(&mut self) -> Result<u32, MetadataError> {
        let ordinal = self.items;
        self.items += 1;
        if self.items > MAX_TAGS {
            return Err(MetadataError::Limit("field native item count"));
        }
        Ok(ordinal as u32)
    }
    fn view(&mut self, size: usize) -> Result<(), MetadataError> {
        self.view_bytes = self
            .view_bytes
            .checked_add(size)
            .ok_or(MetadataError::Limit("field view bytes"))?;
        if self.view_bytes > MAX_METADATA_BYTES {
            return Err(MetadataError::Limit("field view bytes"));
        }
        Ok(())
    }
    fn push(
        &mut self,
        family: NativeFamily,
        selector: NativeSelector,
        text: &str,
        version: Option<u8>,
        data_type: Option<u32>,
        occurrence: u32,
        value_position: Option<u32>,
    ) -> Result<(), MetadataError> {
        if text.contains('\0') {
            return Err(MetadataError::Invalid("field text NUL"));
        }
        if text.len() > MAX_FIELD_BYTES {
            return Err(MetadataError::Limit("decoded field value"));
        }
        self.admit_value(text.len())?;
        self.values.push(Native {
            family,
            selector,
            text: text.into(),
            version,
            data_type,
            occurrence,
            value_position,
            binary: None,
        });
        Ok(())
    }
    fn push_binary(
        &mut self,
        selector: NativeSelector,
        occurrence: u32,
        value: BinaryValue,
    ) -> Result<(), MetadataError> {
        self.admit_value(match value {
            BinaryValue::Pair(_) => size_of::<[u16; 2]>(),
            BinaryValue::Genre(_) => size_of::<u16>(),
        })?;
        self.values.push(Native {
            family: NativeFamily::Mp4,
            selector,
            text: String::new(),
            version: None,
            data_type: Some(0),
            occurrence,
            value_position: None,
            binary: Some(value),
        });
        Ok(())
    }

    fn admit_value(&mut self, decoded_bytes: usize) -> Result<(), MetadataError> {
        self.decoded_bytes += decoded_bytes;
        if self.decoded_bytes > MAX_METADATA_BYTES || self.values.len() >= MAX_TAGS {
            return Err(MetadataError::Limit("field decoded candidates"));
        }
        Ok(())
    }
}

/// Reads the captured source observation synchronously on one verified read-only
/// overlapped owner. The caller retains job/membership/metadata-revision authority.
/// Only Complete can replace a prior snapshot, including a genuine empty result.
pub fn read_fields(
    source: &IdentifiedSource,
    mapping: &FieldRegistry,
    cancel: &AtomicBool,
) -> FieldReadOutcome {
    read_fields_scoped(source, mapping, None, cancel)
}
/// Scope limits collection and resolution without changing captured bases.
pub fn read_fields_scoped(
    source: &IdentifiedSource,
    mapping: &FieldRegistry,
    scope: Option<&[crate::library_fields::FieldId]>,
    cancel: &AtomicBool,
) -> FieldReadOutcome {
    let mut stats = ReadStats::default();
    let result = (|| {
        check_cancel(cancel)?;
        if mapping
            .normalized()
            .map_err(|_| MetadataError::Invalid("field registry"))?
            != *mapping
        {
            return Err(MetadataError::Invalid("unnormalized field registry"));
        }
        decode::configure();
        let mut reader = Reader::open_source(source, cancel)?;
        let mut native = Collected {
            mapping,
            scope,
            values: Vec::new(),
            decoded_bytes: 0,
            view_bytes: 0,
            items: 0,
        };
        let framed = carriers::read(&mut reader, &mut native, cancel);
        stats.source_bytes_requested = reader.bytes_read;
        stats.view_bytes = native.view_bytes;
        stats.exposed_values = native.values.len();
        framed?;
        check_cancel(cancel)?;
        let snapshot = resolve::resolve(&native.values, mapping, scope, cancel)?;
        check_cancel(cancel)?;
        Ok(snapshot)
    })();
    match result {
        Ok(snapshot) => FieldReadOutcome::Complete { snapshot, stats },
        Err(MetadataError::Unsupported(reason)) => FieldReadOutcome::Partial { reason, stats },
        Err(MetadataError::Number(diagnostic)) => {
            FieldReadOutcome::InvalidNumber { diagnostic, stats }
        }
        Err(error) => FieldReadOutcome::Failed {
            failure: match error {
                MetadataError::Canceled => ReadFailure::Canceled,
                MetadataError::Io(_) => ReadFailure::IoOrSourceChanged,
                MetadataError::Limit(s) => ReadFailure::Limit(s),
                MetadataError::Invalid(s) => ReadFailure::Malformed(s),
                _ => ReadFailure::Parser,
            },
            stats,
        },
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/field_text_reader.rs"]
mod tests;
