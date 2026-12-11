// GPL-3.0-only. Bounded display projection and worker injection, never a compiler.
use super::{EqGraphTick, MainWindow, eq_graph::*, eq_graph_worker::Worker};
use kouphonic::eq_contract::*;
use slint::{ComponentHandle, SharedString};
use std::sync::Arc;

pub struct GraphUi {
    // Keep startup silent and owner-free until the graph is first requested.
    // Once initialized, the same original worker retains all existing lifetime,
    // failure, cache and join behavior across subsequent hide/reopen cycles.
    worker: std::cell::OnceCell<Option<Worker>>,
    view: slint::Weak<MainWindow>,
    pub intent: Option<Intent>,
    source: Option<Arc<Publication>>,
    pub result: Option<ResultView>,
    pub visible: bool,
    dirty: bool,
    preview_requested: bool,
    // Exact dispatch identity survives cosmetic labels until its sole reply is
    // collected. Geometry changes and owner cancellation retire it together.
    submitted: Option<Intent>,
    error: Option<GraphError>,
    selection: Option<PointId>,
    applied_key: Option<DspKey>,
    receipt_withheld: bool,
    main_path: SharedString,
    disabled_preview_path: SharedString,
    selected_path: SharedString,
    actual_path: SharedString,
    pub main_path_builds: u64,
    pub selected_path_builds: u64,
}
pub struct Projection {
    pub main: SharedString,
    pub disabled_preview: SharedString,
    pub selected: SharedString,
    pub actual: SharedString,
    pub ticks: Vec<EqGraphTick>,
    pub status: SharedString,
    pub zero: f32,
    pub range: Range,
}
impl GraphUi {
    pub fn new(view: &MainWindow) -> Self {
        Self {
            worker: std::cell::OnceCell::new(),
            view: view.as_weak(),
            intent: None,
            source: None,
            result: None,
            visible: false,
            dirty: false,
            preview_requested: false,
            submitted: None,
            error: None,
            selection: None,
            applied_key: None,
            receipt_withheld: false,
            main_path: Default::default(),
            disabled_preview_path: Default::default(),
            selected_path: Default::default(),
            actual_path: Default::default(),
            main_path_builds: 0,
            selected_path_builds: 0,
        }
    }
    fn ensure_worker(&self) -> Option<&Worker> {
        self.worker
            .get_or_init(|| {
                let weak = self.view.clone();
                Worker::new(move || {
                    let weak = weak.clone();
                    slint::invoke_from_event_loop(move || {
                        if let Some(view) = weak.upgrade() {
                            view.invoke_eq_graph_ready();
                        }
                    })
                    .is_ok()
                })
                .ok()
            })
            .as_ref()
    }
    fn worker(&self) -> Option<&Worker> {
        self.worker.get().and_then(Option::as_ref)
    }
    pub fn hide(&mut self) {
        self.visible = false;
        self.preview_requested = false;
        self.submitted = None;
        if let Some(w) = self.worker() {
            w.visible(false);
        }
        self.dirty = self.source.is_some();
    }
    /// True requests fresh immutable coefficients from I/R, not from UI math.
    pub fn sync(&mut self, intent: Intent, applied_key: Option<DspKey>) -> bool {
        let reopened = !self.visible;
        self.visible = true;
        if let Some(w) = self.ensure_worker() {
            w.visible(true);
        }
        let receipt_changed = self.applied_key != applied_key;
        let same = self
            .intent
            .as_ref()
            .is_some_and(|old| same_shape(old, &intent));
        let flags_changed = self.intent.as_ref().is_some_and(|old| old != &intent);
        self.applied_key = applied_key;
        self.intent = Some(intent.clone());
        if same {
            let awaiting = self.submitted.is_some();
            if let Some(r) = &mut self.result {
                r.intent = intent;
            }
            // A receipt is a provenance fence, not a coefficient identity. Keep
            // the geometry while I/R validates the new exact key. Projection
            // withholds the old actual overlay until matching reinjection.
            if flags_changed && self.source.is_none() && !awaiting {
                if let Some(worker) = self.worker() {
                    worker.cancel();
                }
                self.preview_requested = false;
            }
            return receipt_changed
                || ((reopened || flags_changed) && self.source.is_none() && !awaiting);
        }
        self.result = None;
        self.main_path = Default::default();
        self.disabled_preview_path = Default::default();
        self.selected_path = Default::default();
        self.actual_path = Default::default();
        self.error = None;
        self.preview_requested = false;
        self.submitted = None;
        if let Some(w) = self.worker() {
            w.cancel();
        }
        if self
            .source
            .as_ref()
            .is_some_and(|p| same_shape(&p.intent, &intent))
        {
            self.dirty = true;
            false
        } else {
            self.source = None;
            self.dirty = false;
            true
        }
    }
    pub fn inject(
        &mut self,
        mut publication: Publication,
        actual: Option<&DspKey>,
    ) -> Result<(), GraphError> {
        publication.validate()?;
        if self.visible
            && !self
                .intent
                .as_ref()
                .is_some_and(|i| same_shape(i, &publication.intent))
        {
            return Err(GraphError::Identity);
        }
        if publication.applied.as_ref().is_some_and(|(key, r)| {
            Some(key) != actual || key.rate != r.rate() || key.precision != r.precision()
        }) {
            return Err(GraphError::Identity);
        }
        if publication.applied.is_some() {
            self.receipt_withheld = false;
        }
        if let Some(intent) = &self.intent
            && same_shape(intent, &publication.intent)
        {
            publication.intent = intent.clone();
        }
        if let Some(previous) = self
            .source
            .as_ref()
            .filter(|old| same_shape(&old.intent, &publication.intent))
        {
            // I's scalar/source candidate availability is not display geometry.
            // Keep only matching display-only preview coefficients; never copy
            // a previous Applied key/span into a newer owner publication.
            if publication.saved_or_draft.is_none() && previous.display_only {
                publication.saved_or_draft = previous.saved_or_draft.clone();
                publication.display_only |= publication.saved_or_draft.is_some();
            }
            if publication.disabled_preview.is_none() {
                publication.disabled_preview = previous.disabled_preview.clone();
                publication.display_only |=
                    previous.display_only && publication.disabled_preview.is_some();
            }
        }
        // Full receipt validation above (plus Binding's owner/profile checks)
        // precedes reuse. Receipt fields do not describe response geometry.
        let identical = self.source.as_ref().is_some_and(|old| {
            same_shape(&old.intent, &publication.intent)
                && same_optional_response(&old.saved_or_draft, &publication.saved_or_draft)
                && match (&old.disabled_preview, &publication.disabled_preview) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.same_response(b),
                    _ => false,
                }
                && match (&old.applied, &publication.applied) {
                    (None, None) => true,
                    (Some((_, x)), Some((_, y))) => x.same_response(y),
                    _ => false,
                }
        });
        // The first owner poll can arrive after source-free preview dispatch but
        // before its ready event. Missing owner coefficients add provenance,
        // not geometry: retain that sole job and let collect fill its rounded
        // response into this publication. New coefficients/Applied still cancel.
        let awaiting_first_preview = self.source.is_none()
            && self
                .submitted
                .as_ref()
                .is_some_and(|intent| same_shape(intent, &publication.intent))
            && publication.saved_or_draft.is_none()
            && publication.disabled_preview.is_none()
            && publication.applied.is_none();
        if identical || awaiting_first_preview {
            if let Some(r) = &mut self.result {
                r.intent = publication.intent.clone();
            }
            self.source = Some(Arc::new(publication));
            return Ok(());
        }
        if let Some(w) = self.worker() {
            w.cancel();
        }
        // Release the old all-band UI vertex owners before a replacing job.
        self.submitted = None;
        self.result = None;
        self.main_path = Default::default();
        self.disabled_preview_path = Default::default();
        self.selected_path = Default::default();
        self.actual_path = Default::default();
        self.selection = None;
        self.source = Some(Arc::new(publication));
        self.dirty = true;
        self.error = None;
        Ok(())
    }
    pub fn pending(&self) -> bool {
        self.visible && self.dirty && (self.source.is_some() || self.preview_requested)
    }
    pub fn request_preview(&mut self, intent: &Intent) -> Result<(), GraphError> {
        if !self.visible {
            return Err(GraphError::Canceled);
        }
        if self.intent.as_ref() != Some(intent) {
            return Err(GraphError::Identity);
        }
        self.preview_requested = true;
        self.dirty = true;
        Ok(())
    }
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Qualification injects explicit coefficient refusal; retain its normal error path"
        )
    )]
    pub fn unavailable(
        &mut self,
        intent: &Intent,
        reason: kouphonic::processing::eq::DspError,
    ) -> Result<(), GraphError> {
        if self.visible && !self.intent.as_ref().is_some_and(|i| same_shape(i, intent)) {
            return Err(GraphError::Identity);
        }
        if let Some(w) = self.worker() {
            w.cancel();
        }
        self.source = None;
        self.result = None;
        self.dirty = false;
        self.preview_requested = false;
        self.submitted = None;
        self.error = Some(GraphError::CoefficientsUnavailable(reason));
        self.main_path = Default::default();
        self.disabled_preview_path = Default::default();
        self.selected_path = Default::default();
        self.actual_path = Default::default();
        Ok(())
    }
    pub fn start(&mut self) {
        if !self.pending() {
            return;
        }
        self.dirty = false;
        if self.ensure_worker().is_none() {
            self.error = Some(GraphError::WorkerUnavailable);
            return;
        }
        if let Some(worker) = self.worker.get().and_then(Option::as_ref) {
            let source = self.source.clone().unwrap_or_else(|| {
                Arc::new(Publication {
                    intent: self.intent.clone().expect("visible pending intent"),
                    saved_or_draft: None,
                    preview_current: false,
                    display_only: true,
                    preview_error: None,
                    disabled_preview: None,
                    applied: None,
                })
            });
            let source = if source.intent == *self.intent.as_ref().expect("visible pending intent")
            {
                source
            } else {
                let mut current = (*source).clone();
                current.intent = self.intent.clone().unwrap();
                Arc::new(current)
            };
            let preview = std::mem::take(&mut self.preview_requested);
            let submitted_intent = source.intent.clone();
            let submitted = if preview {
                worker.submit_preview(source)
            } else {
                worker.submit(source)
            };
            match submitted {
                Ok(()) => self.submitted = Some(submitted_intent),
                Err(e) => {
                    self.submitted = None;
                    self.error = Some(e);
                }
            }
        }
    }
    pub fn collect(&mut self) {
        let Some(reply) = self.worker().and_then(Worker::take) else {
            return;
        };
        let submitted = self.submitted.take();
        match reply {
            Ok(reply)
                if self.visible
                    && submitted.as_ref() == Some(&reply.sampled.intent)
                    && reply.publication.intent == reply.sampled.intent
                    && reply.publication.validate().is_ok()
                    && self
                        .intent
                        .as_ref()
                        .is_some_and(|i| same_shape(i, &reply.sampled.intent)) =>
            {
                // Worker::take already checks its live epoch. Above, both reply
                // owners match the exact dispatched Intent and current complete
                // shape/tuple. Only draft/fallback labels may change, so rebind
                // those labels below without redesign, resampling or borrowing
                // an Applied identity from the old publication.
                let mut result = reply.sampled;
                let mut current = self
                    .source
                    .as_deref()
                    .cloned()
                    .unwrap_or_else(|| (*reply.publication).clone());
                if current.saved_or_draft.is_none() {
                    current.saved_or_draft = reply.publication.saved_or_draft.clone();
                    current.display_only |= reply.publication.display_only;
                }
                if current.disabled_preview.is_none() {
                    current.disabled_preview = reply.publication.disabled_preview.clone();
                    current.display_only |= reply.publication.display_only;
                }
                current.intent = self.intent.clone().unwrap();
                self.source = Some(Arc::new(current));
                result.intent = self.intent.clone().unwrap();
                self.main_path =
                    if result.disabled_preview_available && result.disabled_flat.is_none() {
                        Default::default()
                    } else {
                        result
                            .path(
                                result.disabled_flat.as_ref().unwrap_or(&result.composite),
                                false,
                            )
                            .into()
                    };
                self.disabled_preview_path = if result.disabled_preview_available {
                    result.path(&result.composite, true).into()
                } else {
                    Default::default()
                };
                self.actual_path = result
                    .actual
                    .as_ref()
                    .map(|c| result.path(c, false))
                    .unwrap_or_default()
                    .into();
                self.main_path_builds = self.main_path_builds.saturating_add(1);
                self.result = Some(result);
                self.selection = None;
                self.error = None;
            }
            Ok(_) | Err(GraphError::Canceled) => (),
            Err(e) => self.error = Some(e),
        }
    }
    pub fn range(&self) -> Range {
        self.result.as_ref().map(|r| r.range).unwrap_or(Range {
            minimum: -24.,
            maximum: 24.,
            tick: 6.,
        })
    }
    fn actual_current(&self) -> bool {
        !self.receipt_withheld
            && self.applied_key.as_ref().is_some_and(|expected| {
                self.source
                    .as_ref()
                    .and_then(|p| p.applied.as_ref())
                    .is_some_and(|(key, _)| key == expected)
            })
    }
    /// A negative application receipt fence only. It cannot create Applied or
    /// discard geometry; only a subsequently validated injection clears it.
    pub fn withhold_actual(&mut self) -> bool {
        !std::mem::replace(&mut self.receipt_withheld, true)
    }
    pub fn projection(&mut self, selected: Option<PointId>) -> Projection {
        if self.selection != selected {
            self.selected_path = self
                .result
                .as_ref()
                .and_then(|r| {
                    selected.and_then(|id| r.selected(id).map(|curve| r.path(curve, r.disabled)))
                })
                .unwrap_or_default()
                .into();
            self.selected_path_builds = self.selected_path_builds.saturating_add(1);
            self.selection = selected;
        }
        let range = self.range();
        let intent = self.intent.as_ref();
        let tuple = intent
            .map(|i| {
                format!(
                    "Preview: {} Hz, {}",
                    i.rate,
                    if i.precision == kouphonic::pcm::Precision::F32 {
                        "f32"
                    } else {
                        "f64"
                    }
                )
            })
            .unwrap_or_else(|| "Preview unavailable".into());
        let state = if let Some(error) = self.error {
            format!("Response unavailable: {error:?}")
        } else if let Some(r) = &self.result {
            let preview = if r.preview_available {
                let mut preview = format!(
                    "{} composite (blue{})",
                    if r.intent.draft {
                        "Draft"
                    } else {
                        "Saved EQ preview"
                    },
                    if r.disabled && r.disabled_preview_available {
                        ", dashed Saved EQ (disabled) preview"
                    } else if r.disabled {
                        ", disabled saved flat; enabled preview unavailable"
                    } else {
                        ""
                    }
                );
                if self.source.as_ref().is_some_and(|p| p.display_only) {
                    preview += " · Display preview; not Applied";
                    if let Some(error) = self.source.as_ref().and_then(|p| p.preview_error) {
                        preview +=
                            &format!(" · Current numerical candidate unavailable: {error:?}");
                    }
                } else if !self.source.as_ref().is_some_and(|p| p.preview_current) {
                    if let Some(error) = self.source.as_ref().and_then(|p| p.preview_error) {
                        preview += &format!(
                            " · Current candidate unavailable: {error:?}; retained coefficient preview"
                        );
                    } else {
                        preview +=
                            " · Current candidate not supplied; retained coefficient preview";
                    }
                }
                preview
            } else if let Some(error) = self.source.as_ref().and_then(|p| p.preview_error) {
                format!("Saved/Draft response unavailable: {error:?}")
            } else {
                "Saved/Draft rounded coefficients not supplied; markers only".into()
            };
            format!(
                "{preview}{}{}{}{}",
                if selected.is_some() {
                    " · Selected band (amber)"
                } else {
                    ""
                },
                if r.disabled_preview_available && r.disabled_flat.is_none() {
                    "; disabled saved response unavailable"
                } else if r.disabled && r.preview_available {
                    "; disabled saved EQ response is flat"
                } else {
                    ""
                },
                if r.actual.is_some() && self.actual_current() {
                    " · Actual applied static response (white)"
                } else {
                    " · No confirmed applied response"
                },
                if r.limited() {
                    " · Curve resolution limited"
                } else {
                    " · Approximate curve"
                }
            )
        } else if self.source.is_some() {
            "Response pending bounded sampling".into()
        } else {
            "Rounded coefficients unavailable for this editor shape; markers only".into()
        };
        let fallback = if intent.is_some_and(|i| i.fallback) {
            "; actual output may differ"
        } else {
            ""
        };
        let selected_unavailable = if selected.is_some_and(|id| {
            !self
                .result
                .as_ref()
                .is_some_and(|r| r.selected(id).is_some())
        }) {
            " · Selected band response inactive or unavailable"
        } else {
            ""
        };
        let status = format!(
            "{tuple}{fallback} · {state}{selected_unavailable} · EQ-only response; gain excluded."
        )
        .into();
        Projection {
            main: self.main_path.clone(),
            disabled_preview: self.disabled_preview_path.clone(),
            selected: self.selected_path.clone(),
            actual: if self.actual_current() {
                self.actual_path.clone()
            } else {
                Default::default()
            },
            ticks: range
                .labels()
                .into_iter()
                .map(|(y, label)| EqGraphTick {
                    y: y as f32,
                    label: label.into(),
                })
                .collect(),
            status,
            zero: range.y(0.) as f32,
            range,
        }
    }
    #[cfg(test)]
    pub fn counters(&self) -> Counters {
        self.worker().map(Worker::counters).unwrap_or_default()
    }
    #[cfg(test)]
    pub(crate) fn resource_probe(&self) -> super::eq_graph_worker::resource_probe::Handle {
        self.ensure_worker()
            .expect("graph worker unavailable")
            .resource_probe()
    }
    #[cfg(test)]
    pub fn wait_idle(&self) {
        if let Some(w) = self.worker() {
            w.wait_idle();
        }
    }
}
pub fn same_shape(a: &Intent, b: &Intent) -> bool {
    a.shape == b.shape && a.rate == b.rate && a.precision == b.precision
}
fn same_optional_response(a: &Option<RoundedResponse>, b: &Option<RoundedResponse>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_response(b),
        _ => false,
    }
}

#[cfg(test)]
#[path = "../../dev/tests/startup_graph_retention.rs"]
mod startup_retention;
