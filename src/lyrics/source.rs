//! Synchronous source owner for an existing bounded lyric job. The caller owns SQL/session fences.
use super::{
    embedded::{self, Input},
    selection::{Issue, Origin, Selection, Selector, decode_sidecar},
};
use crate::{
    import_source::{self, IdentifiedSource},
    lyrics_contract::{DocumentIdentity, MAX_SIDECAR_BYTES},
    metadata::{MetadataError, reader::Reader},
};
use std::{
    fs::File,
    io,
    sync::atomic::{AtomicBool, Ordering},
};

struct MediaInput<'a, 'b>(&'b mut Reader<'a>);
impl Input for MediaInput<'_, '_> {
    fn len(&self) -> u64 {
        self.0.len
    }
    fn read(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), Issue> {
        self.0.read(at, bytes).map_err(metadata_issue)
    }
}
fn metadata_issue(error: MetadataError) -> Issue {
    match error {
        MetadataError::Canceled => Issue::Cancelled,
        MetadataError::Limit(_) => Issue::Limit,
        MetadataError::Unsupported(_) => Issue::Unsupported,
        MetadataError::Invalid(_) => Issue::Malformed,
        _ => Issue::Io,
    }
}
fn io_issue(error: io::Error) -> Issue {
    if error.kind() == io::ErrorKind::Unsupported {
        Issue::Unsupported
    } else {
        Issue::Io
    }
}
fn cancelled(cancel: &AtomicBool) -> Result<(), Issue> {
    if cancel.load(Ordering::Acquire) {
        Err(Issue::Cancelled)
    } else {
        Ok(())
    }
}

/// Keep this owner alive through the caller's final SQL/session publication check and commit/discard.
/// Files are opened read-only without sharing modification/deletion; no filesystem watcher is installed.
pub struct LoadedSource {
    pub document: DocumentIdentity,
    pub media: IdentifiedSource,
    pub sidecar: Option<IdentifiedSource>,
    pub selection: Selection,
    _media_pin: File,
    inspected_sidecars: Vec<IdentifiedSource>,
    _sidecar_pins: Vec<File>,
}
impl LoadedSource {
    /// Reachable user-space payload capacity, for the caller's shared overlap/UI reservation.
    /// Handle/kernel costs and process memory are separate observations.
    pub fn retained_capacity_bytes(&self) -> usize {
        fn source_bytes(s: &IdentifiedSource) -> usize {
            s.path.capacity() + s.path_bytes.capacity() + s.path_key.capacity()
        }
        self.selection.retained_capacity_bytes()
            + source_bytes(&self.media)
            + self.sidecar.as_ref().map_or(0, source_bytes)
            + self.inspected_sidecars.capacity() * std::mem::size_of::<IdentifiedSource>()
            + self
                .inspected_sidecars
                .iter()
                .map(source_bytes)
                .sum::<usize>()
            + self._sidecar_pins.capacity() * std::mem::size_of::<File>()
    }
    /// This checks filesystem observations only. The caller must ALSO recheck current SQL membership,
    /// active playing source/session/incarnation and cancellation before publishing.
    pub fn observations_current(&self) -> bool {
        self.observations_match(|old| {
            import_source::identify(&old.path).is_ok_and(|now| now == *old)
        })
    }
    /// Injected identity observer for deterministic fence checks. Production callers use
    /// observations_current; this does not certify SQL/playback/source authority.
    pub fn observations_match(&self, mut current: impl FnMut(&IdentifiedSource) -> bool) -> bool {
        current(&self.media) && self.inspected_sidecars.iter().all(current)
    }
}

/// Only the actually consumed playing/paused source may call this entry. Same-document transport
/// changes reuse the result; an explicit successful reread supplies a fresh document incarnation.
pub fn load(
    document: DocumentIdentity,
    source: &IdentifiedSource,
    cancel: &AtomicBool,
) -> Result<LoadedSource, Issue> {
    load_selected(
        document,
        source,
        cancel,
        &crate::library_fields::RoleText::Empty,
        true,
    )
}

pub fn load_selected(
    document: DocumentIdentity,
    source: &IdentifiedSource,
    cancel: &AtomicBool,
    selected: &crate::library_fields::RoleText,
    external: bool,
) -> Result<LoadedSource, Issue> {
    if !document.valid() {
        return Err(Issue::SourceChanged);
    }
    if matches!(
        selected,
        crate::library_fields::RoleText::Disabled | crate::library_fields::RoleText::Unavailable
    ) {
        return Err(Issue::Unsupported);
    }
    cancelled(cancel)?;
    let media_pin = import_source::open_verified(source).map_err(io_issue)?;
    let mut selector = Selector::default();
    match selected {
        crate::library_fields::RoleText::Present { field, text } => {
            selector.consider(Origin::Configured { field: *field }, text)?;
        }
        crate::library_fields::RoleText::Empty => {
            match Reader::open_lyrics_source(source, cancel) {
                Ok(mut reader) => embedded::scan(&mut MediaInput(&mut reader), &mut selector),
                Err(error) => selector.issue(metadata_issue(error)),
            }
        }
        _ => return Err(Issue::Unsupported),
    }
    cancelled(cancel)?;
    let mut selected_sidecar = None;
    let mut sidecar_pins = Vec::with_capacity(2);
    let mut inspected_sidecars = Vec::with_capacity(2);
    let embedded = selector.finish();
    let use_external = external && embedded.definitive_absence();
    let mut selector = Selector::from_selection(embedded);
    for (extension, origin) in [("lrc", Origin::Lrc), ("txt", Origin::Txt)]
        .into_iter()
        .filter(|_| use_external)
    {
        cancelled(cancel)?;
        // Exactly two siblings of the verified canonical path. No directory search or format guessing.
        let path = source.path.with_extension(extension);
        let observed = match import_source::identify(&path) {
            Ok(source) => source,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                selector.issue(io_issue(error));
                continue;
            }
        };
        inspected_sidecars.push(observed.clone());
        let result = (|| {
            // Pin every existing inspected candidate, including empty/malformed/losing files,
            // until the final ranking publication. Only absent paths are snapshot-only.
            let pin = import_source::open_verified(&observed).map_err(io_issue)?;
            sidecar_pins.push(pin);
            if observed.size > MAX_SIDECAR_BYTES as u64 {
                return Err(Issue::Limit);
            }
            let mut reader =
                Reader::open_lyrics_source(&observed, cancel).map_err(metadata_issue)?;
            selector.admit_candidate(&origin, observed.size as usize)?;
            selector.charge_read(observed.size as usize)?;
            let mut bytes = vec![0; observed.size as usize];
            reader.read(0, &mut bytes).map_err(metadata_issue)?;
            let text = decode_sidecar(&bytes)?;
            let changed = selector.consider_admitted(origin, &text)?;
            if changed {
                selected_sidecar = Some(observed);
            }
            Ok(())
        })();
        if let Err(issue) = result {
            if issue == Issue::Cancelled {
                return Err(issue);
            }
            selector.issue(issue);
        }
    }
    cancelled(cancel)?;
    let loaded = LoadedSource {
        document,
        media: source.clone(),
        sidecar: selected_sidecar,
        selection: selector.finish(),
        _media_pin: media_pin,
        inspected_sidecars,
        _sidecar_pins: sidecar_pins,
    };
    if !loaded.observations_current() {
        return Err(Issue::SourceChanged);
    }
    Ok(loaded)
}

#[cfg(test)]
mod metadata_roles_tests {
    use super::*;
    use crate::{
        library_fields::{FieldId, RoleText},
        query::TrackId,
        test_support::Sandbox,
    };

    #[test]
    fn metadata_roles_source_selected_plain_and_external_switch() {
        let sandbox = Sandbox::new("metadata-roles-lyrics");
        let path = sandbox.paths.root().join("generated.wav");
        crate::import::tests::tagged_wav(&path, "Generated");
        std::fs::write(path.with_extension("lrc"), b"[00:01.00]External").unwrap();
        let source = import_source::identify(&path).unwrap();
        let id = DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        };
        let cancel = AtomicBool::new(false);
        let selected = RoleText::Present {
            field: FieldId::ARTIST,
            text: "Selected plain text".into(),
        };
        let loaded = load_selected(id, &source, &cancel, &selected, true).unwrap();
        assert!(matches!(
            loaded.selection.selected.as_ref().unwrap().origin,
            Origin::Configured {
                field: FieldId::ARTIST
            }
        ));
        assert!(
            !loaded
                .selection
                .selected
                .as_ref()
                .unwrap()
                .document
                .synchronized
        );
        assert!(loaded.inspected_sidecars.is_empty());
        drop(loaded);
        let off = load_selected(id, &source, &cancel, &RoleText::Empty, false).unwrap();
        assert!(off.selection.definitive_absence());
        assert!(off.inspected_sidecars.is_empty());
        drop(off);
        let on = load_selected(id, &source, &cancel, &RoleText::Empty, true).unwrap();
        assert!(matches!(
            on.selection.selected.as_ref().unwrap().origin,
            Origin::Lrc
        ));
        drop(on);
        let invalid = RoleText::Present {
            field: FieldId::LYRICS,
            text: "[ar:Header only]".into(),
        };
        assert!(matches!(
            load_selected(id, &source, &cancel, &invalid, true),
            Err(Issue::Malformed)
        ));
        assert!(matches!(
            load_selected(id, &source, &cancel, &RoleText::Unavailable, true),
            Err(Issue::Unsupported)
        ));
    }

    #[test]
    fn metadata_roles_embedded_tier_beats_external_synchronization() {
        use crate::lyrics::selection::EmbeddedKind;
        let mut selector = Selector::default();
        selector
            .consider(
                Origin::Embedded {
                    kind: EmbeddedKind::VorbisLyrics,
                    ordinal: 0,
                    language: None,
                    description: String::new(),
                },
                "Embedded plain",
            )
            .unwrap();
        selector
            .consider(Origin::Lrc, "[00:01.00]External synchronized")
            .unwrap();
        assert!(matches!(
            selector.finish().selected.unwrap().origin,
            Origin::Embedded { .. }
        ));
    }
}
