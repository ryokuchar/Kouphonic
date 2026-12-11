//! Cached Details text retains its original reply/projection admission through
//! every ModelRc/accessibility clone. row_data only clones SharedString handles.
use super::*;
use kouphonic::{
    library_fields::{FieldRegistry, FieldValueKind},
    worker::MetadataDetails,
    worker::metadata::budget::{DETAILS_TEXT_BYTES, ProjectionLease},
};
use slint::{Model, ModelNotify};
use std::fmt::{self, Write};
#[cfg(test)]
#[path = "../../dev/tests/metadata_display_details.rs"]
mod display_tests;
pub(crate) struct DetailsTextRows {
    pub text: SharedString,
    _lease: ProjectionLease,
    tracker: ModelNotify,
}
struct Count(usize);
impl Write for Count {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self
            .0
            .checked_add(text.len())
            .filter(|n| *n <= DETAILS_TEXT_BYTES)
            .ok_or(fmt::Error)?;
        Ok(())
    }
}
impl DetailsTextRows {
    pub fn capture(
        page: &MetadataDetails,
        registry: &FieldRegistry,
    ) -> Result<Option<Self>, String> {
        #[cfg(test)]
        let synthetic = page.admission.is_none().then(|| {
            kouphonic::worker::metadata::budget::DetailsBudget::default()
                .reserve()
                .unwrap()
        });
        let admission = page.admission.as_ref();
        #[cfg(test)]
        let admission = admission.or(synthetic.as_ref());
        let admission = admission.ok_or("Details reply has no payload admission")?;
        let Some(lease) = admission.projection() else {
            return Ok(None);
        };
        let mut count = Count(0);
        write_page(&mut count, page, registry)
            .map_err(|_| "Details projection exceeds its admitted envelope")?;
        let mut text = String::with_capacity(count.0);
        write_page(&mut text, page, registry)
            .map_err(|_| "Details projection formatting failed")?;
        assert_eq!(text.len(), count.0);
        Ok(Some(Self {
            text: SharedString::from(text.as_str()),
            _lease: lease,
            tracker: ModelNotify::default(),
        }))
    }
}
impl Model for DetailsTextRows {
    type Data = SharedString;
    fn row_count(&self) -> usize {
        1
    }
    fn row_data(&self, index: usize) -> Option<SharedString> {
        (index == 0).then(|| self.text.clone())
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.tracker
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn write_page(
    out: &mut impl Write,
    page: &MetadataDetails,
    registry: &FieldRegistry,
) -> fmt::Result {
    if let Some(values) = &page.field_values {
        writeln!(
            out,
            "Selected field provenance: {}",
            if page.mixed_provenance {
                "Mixed; aggregate read observation unavailable"
            } else {
                "Per field"
            }
        )?;
        if let Some((bytes, modified)) = page.technical_observation {
            writeln!(
                out,
                "Current technical observation: {bytes} bytes; modified {modified} ns"
            )?;
        }
        for field in &registry.fields {
            use kouphonic::library_fields::snapshot::FieldState;
            let state = page.field_states.iter().find(|s| s.field == field.id);
            writeln!(
                out,
                "{}: {}{}",
                field.name,
                match state.map(|s| s.state) {
                    None | Some(FieldState::Unread) => "Unread; no successful media observation",
                    Some(FieldState::ConfiguredEmpty) =>
                        "ConfiguredEmpty; extraction disabled; no media observation",
                    Some(FieldState::MediaComplete) => "MediaComplete",
                },
                if state.is_some_and(|s| s.pending) {
                    "; pending saved settings"
                } else {
                    ""
                }
            )?;
            if let Some(state) = state {
                if let Some(basis) = &state.basis {
                    writeln!(out, "  Applied value type: {}", match basis.value_kind() {
                        FieldValueKind::Text => "Single text value",
                        FieldValueKind::TextList => "Multiple text values",
                        FieldValueKind::Date => "Date",
                        FieldValueKind::Number => "Number",
                    })?;
                    match &basis.split_delimiters {
                        Some(values) if !values.is_empty() => writeln!(out, "  Saved split delimiters: {values:?}")?,
                        _ => writeln!(out, "  Saved delimiter splitting: off")?,
                    }
                    writeln!(out, "  Saved extraction order:")?;
                    for family in basis.family_order {
                        write!(
                            out,
                            "    {}: ",
                            super::super::field_settings::family_label(family)
                        )?;
                        let selectors = &basis.selectors[family.index()];
                        if selectors.is_empty() {
                            out.write_str("disabled")?;
                        }
                        for (i, selector) in selectors.iter().enumerate() {
                            if i > 0 {
                                out.write_str(", ")?;
                            }
                            out.write_str(&selector.editor_line())?;
                        }
                        out.write_char('\n')?;
                    }
                }
                if let Some(r) = &state.receipt {
                    writeln!(
                        out,
                        "  Successful adapter: {}; observed {} bytes; modified {} ns; operation {}; work epoch {}",
                        r.adapter, r.file_bytes, r.modified_ns, r.operation_id, r.work_epoch
                    )?;
                }
            }
        }
        write_field_detail_text(out, values, registry)
    } else {
        write_detail_text(out, &page.values)
    }
}
