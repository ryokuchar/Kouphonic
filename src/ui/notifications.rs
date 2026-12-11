// GPL-3.0-only. Sole mutable notification state; display lifetime never ACKs owners.
use std::{cell::Cell, rc::Rc, sync::Arc};
pub const MAX_ENTRIES: usize = 16;
pub const MAX_TEXT: usize = 4096;
pub const ENTRY_BYTES: usize = 64 * 1024;
pub const LIVE_BYTES: usize = 64 * 1024;
pub const RETIRING_BYTES: usize = 64 * 1024;
pub const MENU_BYTES: usize = 4096;
pub const CLIPBOARD_BYTES: usize = 16 * 1024;
// One aggregate retained domain, unchanged from the original five allowances.
// Projection charges include generated strings/records but never canonical Arc
// text: capture borrows the center and the finished model keeps only its lease.
pub const RETAINED_BYTES: usize =
    ENTRY_BYTES + LIVE_BYTES + RETIRING_BYTES + MENU_BYTES + CLIPBOARD_BYTES;
const ARC_HEADER: usize = 2 * std::mem::size_of::<usize>();
pub(super) const CENTER_METADATA_BYTES: usize = 2048;
// Canonical entry vector/Arc allocations, one retained shutdown text and fixed
// owner/adapter metadata. Producer formatting and bounded conversion scratch
// are transient, not retained generations (at most two MAX_TEXT buffers).
const CENTER_BYTES: usize = ENTRY_BYTES
    + MAX_TEXT
    + MAX_ENTRIES * (std::mem::size_of::<Entry>() + ARC_HEADER)
    + CENTER_METADATA_BYTES;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Owner {
    Shutdown,
    Maintenance,
    PendingApply,
    RetainedRetry,
    Transport,
    Gain,
    Feedback,
    Queue,
    Collection,
    Artwork,
    Library,
    Lyrics,
    #[cfg(test)]
    Source,
    Metadata = 13,
    Audio,
    Fields,
    Clipboard,
    Initialization,
    MaintenanceError,
    MaintenanceHistory,
    PlaybackInterruption,
    WindowLifecycle,
    ThumbnailFill,
    SourceImport,
    SourceRemoval,
    EqualizerSave,
    EqualizerApply,
    EqualizerEdit,
    LayoutSettings,
    ThumbnailSettings,
    AudioEdit,
    FieldEdit,
    EqualizerCompiler,
    ThumbnailStorage,
}
pub(super) const OWNER_COUNT: usize = Owner::ThumbnailStorage as usize + 1;
impl Owner {
    pub(super) fn setting_result(self) -> bool {
        matches!(
            self,
            Self::Audio | Self::Fields | Self::EqualizerSave
                | Self::EqualizerApply | Self::EqualizerEdit | Self::LayoutSettings
                | Self::ThumbnailSettings | Self::Metadata | Self::AudioEdit
                | Self::FieldEdit | Self::EqualizerCompiler | Self::ThumbnailStorage
        )
    }
    fn protected(self) -> bool {
        (self as usize) < 4 || self == Self::ThumbnailFill
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Progress,
    Error,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Apply(u64),
    ApplyAudio(kouphonic::application::AudioApplyTarget),
    ApplyEq(kouphonic::application::EqApplyTarget),
    Retry { retained: u64, saved: u64 },
    Cancel(u64),
    CancelThumbnailFill(u64),
    Waiting(u64),
    AcknowledgeExit(u64),
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub owner: Owner,
    pub event: u64,
    pub generation: u64,
    pub severity: Severity,
    pub text: Arc<str>,
    pub action: Action,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Published(u64),
    Duplicate,
    Obsolete,
    Suppressed,
    Busy,
    Exhausted,
}
#[derive(Clone, Default)]
struct Seen {
    generation: u64,
    event: u64,
    present: bool,
}
#[derive(Clone)]
struct Budget {
    used: Rc<Cell<usize>>,
    limit: usize,
}
impl Budget {
    fn new(limit: usize) -> Self {
        Self {
            used: Rc::new(Cell::new(0)),
            limit,
        }
    }
    fn reserve(&self, bytes: usize) -> Option<Lease> {
        let next = self.used.get().checked_add(bytes)?;
        if next > self.limit {
            return None;
        }
        self.used.set(next);
        Some(Lease {
            _charge: Rc::new(Charge {
                used: self.used.clone(),
                bytes,
            }),
        })
    }
}
#[derive(Clone)]
struct Lease {
    _charge: Rc<Charge>,
}
struct Charge {
    used: Rc<Cell<usize>>,
    bytes: usize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.used.set(self.used.get() - self.bytes);
    }
}
/// Lease only: a finished generated model must not also retain canonical text.
/// Clones share the original charge and generation slot through final release.
#[derive(Clone)]
pub struct Projection {
    _lease: Lease,
    _slot: Lease,
}
#[derive(Clone)]
pub struct MenuCapture {
    pub text: Arc<str>,
    _lease: Lease,
    _slot: Lease,
}
pub struct ClipboardRequest {
    pub serial: u64,
    pub text: Arc<str>,
    _lease: Lease,
    _slot: Lease,
}
pub struct NotificationCenter {
    entries: Vec<Entry>,
    seen: [Seen; OWNER_COUNT],
    next: u64,
    suppressed: u64,
    retained: Budget,
    projection_slots: Budget,
    _center: Lease,
    menu: Budget,
    clipboard: Budget,
    copy_id: u64,
    copy_pending: Option<u64>,
    revision: u64,
}
impl Default for NotificationCenter {
    fn default() -> Self {
        let retained = Budget::new(RETAINED_BYTES);
        let center = retained
            .reserve(CENTER_BYTES)
            .expect("fixed notification center fits");
        Self {
            entries: Vec::with_capacity(MAX_ENTRIES),
            seen: std::array::from_fn(|_| Seen::default()),
            next: 0,
            suppressed: 0,
            retained,
            projection_slots: Budget::new(2),
            _center: center,
            menu: Budget::new(1),
            clipboard: Budget::new(1),
            copy_id: 0,
            copy_pending: None,
            revision: 0,
        }
    }
}
impl NotificationCenter {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    fn changed(&mut self) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("notification revision exhausted");
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn suppressed(&self) -> u64 {
        self.suppressed
    }
    /// Input is borrowed. Truncation reserves UTF-8 space including its marker
    /// before constructing the owned display text. No unbounded event history.
    pub fn publish(
        &mut self,
        owner: Owner,
        event: u64,
        generation: u64,
        severity: Severity,
        text: &str,
        action: Action,
    ) -> Admission {
        let seen = &self.seen[owner as usize];
        if generation < seen.generation || (generation == seen.generation && event < seen.event) {
            return Admission::Obsolete;
        }
        if seen.present && generation == seen.generation && event == seen.event {
            return Admission::Duplicate;
        }
        let Some(id) = self.next.checked_add(1) else {
            return Admission::Exhausted;
        };
        self.seen[owner as usize] = Seen {
            generation,
            event,
            present: true,
        };
        // Protected actions and progress coalesce. Distinct ordinary error
        // occurrences coexist until display dismissal, resolution or overflow.
        if owner.protected() || severity == Severity::Progress {
            self.entries.retain(|e| e.owner != owner);
        }
        let ordinary = self.entries.iter().filter(|e| !e.owner.protected()).count();
        if (!owner.protected() && ordinary >= MAX_ENTRIES - 4) || self.entries.len() == MAX_ENTRIES
        {
            if let Some((index, _)) = self.entries.iter().enumerate()
                .filter(|(_, entry)| !entry.owner.protected())
                .filter(|(_, entry)| {
                    !owner.setting_result() || severity == Severity::Error
                        || entry.severity != Severity::Error
                })
                .min_by_key(|(_, entry)| entry.id)
            {
                self.entries.remove(index);
                self.suppressed = self.suppressed.saturating_add(1);
            } else {
                self.suppressed = self.suppressed.saturating_add(1);
                self.changed();
                return Admission::Suppressed;
            }
        }
        let text = bounded_text(text);
        self.next = id;
        let entry = Entry {
            id,
            owner,
            event,
            generation,
            severity,
            text: text.into(),
            action,
        };
        if owner == Owner::ThumbnailFill {
            self.entries.insert(0, entry);
        } else if matches!(owner, Owner::SourceImport | Owner::SourceRemoval | Owner::Shutdown) {
            let index = usize::from(self.entries.first().is_some_and(|e| e.owner == Owner::ThumbnailFill));
            self.entries.insert(index, entry);
        } else {
            self.entries.push(entry);
        }
        self.changed();
        Admission::Published(id)
    }
    /// Put a newly published settings result where it is visible even when
    /// the notification viewport is full. Keep thumbnail progress first.
    pub(super) fn promote_settings_result(&mut self, id: u64) {
        let first = self.entries.iter().take_while(|entry| {
            entry.owner == Owner::ThumbnailFill || matches!(entry.action, Action::AcknowledgeExit(_))
        }).count();
        if let Some(index) = self.entries.iter().position(|entry| entry.id == id)
            && index > first
        {
            let entry = self.entries.remove(index);
            self.entries.insert(first, entry);
            self.changed();
        }
    }

    /// Progress is an update to one original operation, not a fresh poll event.
    pub fn update_progress(
        &mut self,
        owner: Owner,
        operation: u64,
        generation: u64,
        text: &str,
        action: Action,
    ) -> Admission {
        if let Some(id) = self.update_existing(owner, operation, generation, text, action) {
            return Admission::Published(id);
        }
        self.publish(
            owner,
            operation,
            generation,
            Severity::Progress,
            text,
            action,
        )
    }
    pub(super) fn update_existing(
        &mut self,
        owner: Owner,
        event: u64,
        generation: u64,
        text: &str,
        action: Action,
    ) -> Option<u64> {
        self.update_existing_with_severity(owner, event, generation, text, action, None)
    }
    pub(super) fn update_existing_with_severity(
        &mut self,
        owner: Owner,
        event: u64,
        generation: u64,
        text: &str,
        action: Action,
        severity: Option<Severity>,
    ) -> Option<u64> {
        let entry = self.entries.iter_mut().find(|entry| {
            entry.owner == owner && entry.event == event && entry.generation == generation
        })?;
        let text_changed = !bounded_text_matches(&entry.text, text);
        let severity = severity.unwrap_or(entry.severity);
        let changed = text_changed || entry.action != action || entry.severity != severity;
        if text_changed {
            entry.text = bounded_text(text).into();
        }
        entry.action = action;
        entry.severity = severity;
        let id = entry.id;
        if changed {
            self.changed();
        }
        Some(id)
    }
    pub fn clear_display(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if self.entries.len() != before {
            self.changed();
        }
        self.entries.len() != before
    }
    pub fn resolve_owner(&mut self, owner: Owner, event: u64, generation: u64) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !(e.owner == owner && e.event == event && e.generation == generation));
        if self.entries.len() != before {
            self.changed();
        }
        self.entries.len() != before
    }
    /// Legacy observation only. No mutable compatibility field or setter exists.
    #[cfg(test)]
    pub fn error_message(&self) -> &str {
        self.entries
            .iter()
            .filter(|e| e.severity == Severity::Error)
            .max_by_key(|e| e.id)
            .map_or("", |e| &e.text)
    }
    pub fn projection(&self, generated_bytes: usize) -> Option<Projection> {
        let slot = self.projection_slots.reserve(1)?;
        let lease = self.retained.reserve(generated_bytes)?;
        Some(Projection {
            _lease: lease,
            _slot: slot,
        })
    }
    pub fn capture_menu(&self, id: u64, generation: u64) -> Option<MenuCapture> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.id == id && e.generation == generation)?;
        let slot = self.menu.reserve(1)?;
        let lease = self
            .retained
            .reserve(MENU_BYTES + ARC_HEADER + std::mem::size_of::<MenuCapture>())?;
        Some(MenuCapture {
            text: entry.text.clone(),
            _lease: lease,
            _slot: slot,
        })
    }
    /// Fresh focus-copy intent. Current center identity, not an old displayed
    /// model, admits the capture. The request owns exact text until completion.
    pub fn begin_focused_copy(
        &mut self,
        token: &str,
        progress_suffix: &str,
    ) -> Result<Option<ClipboardRequest>, Admission> {
        if token.len() > 41 {
            return Ok(None);
        }
        let Some((id, generation)) = token.split_once(':') else {
            return Ok(None);
        };
        let (Ok(id), Ok(generation)) = (id.parse::<u64>(), generation.parse::<u64>()) else {
            return Ok(None);
        };
        if token != format!("{id}:{generation}")
            || !self.entries.iter().any(|entry| entry.id == id && entry.generation == generation)
        {
            return Ok(None);
        }
        let capture = self.capture_menu(id, generation).ok_or(Admission::Busy)?;
        // Reserve room for both UTF-8 and its worst-case UTF-16 copy with a terminator.
        if progress_suffix.len() > (CLIPBOARD_BYTES - 2) / 3 - capture.text.len() {
            return Err(Admission::Exhausted);
        }
        let mut request = self.begin_copy(&capture)?;
        if !progress_suffix.is_empty() {
            request.text = format!("{}{progress_suffix}", capture.text).into();
        }
        Ok(Some(request))
    }
    pub fn begin_copy(&mut self, menu: &MenuCapture) -> Result<ClipboardRequest, Admission> {
        if self.copy_pending.is_some() {
            return Err(Admission::Busy);
        }
        let slot = self.clipboard.reserve(1).ok_or(Admission::Busy)?;
        let lease = self
            .retained
            .reserve(CLIPBOARD_BYTES + std::mem::size_of::<ClipboardRequest>())
            .ok_or(Admission::Busy)?;
        let serial = self.copy_id.checked_add(1).ok_or(Admission::Exhausted)?;
        self.copy_id = serial;
        self.copy_pending = Some(serial);
        Ok(ClipboardRequest {
            serial,
            text: menu.text.clone(),
            _lease: lease,
            _slot: slot,
        })
    }
    /// Exact original request returns; closing/dismissing can't manufacture this.
    pub fn complete_copy(&mut self, request: ClipboardRequest, result: Result<(), String>) -> bool {
        if self.copy_pending != Some(request.serial) {
            return false;
        }
        self.copy_pending = None;
        if let Err(error) = result {
            self.publish(
                Owner::Clipboard,
                request.serial,
                request.serial,
                Severity::Error,
                &error,
                Action::None,
            );
        }
        true
    }
    #[cfg(test)]
    pub fn copy_busy(&self) -> bool {
        self.copy_pending.is_some()
    }
    #[cfg(test)]
    pub fn charged_bytes(&self) -> usize {
        self.retained.used.get()
    }
}
fn bounded_parts(text: &str) -> (&str, &str) {
    if text.len() <= MAX_TEXT {
        return (text, "");
    }
    let mut end = MAX_TEXT - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], "…")
}
/// Compare the same bounded UTF-8 display without allocating polling scratch.
pub(super) fn bounded_text_matches(stored: &str, text: &str) -> bool {
    let (prefix, suffix) = bounded_parts(text);
    stored.strip_prefix(prefix) == Some(suffix)
}
fn bounded_text(text: &str) -> String {
    let (prefix, suffix) = bounded_parts(text);
    if suffix.is_empty() {
        return prefix.to_owned();
    }
    let mut out = String::with_capacity(MAX_TEXT);
    out.push_str(prefix);
    out.push_str(suffix);
    out
}

/// Copy on the original UI thread. The pinned public Slint API supplies no
/// result-bearing clipboard writer; use a narrow synchronous Windows adapter.
#[cfg(windows)]
pub fn copy_to_clipboard(request: &ClipboardRequest, window_handle: usize) -> Result<(), String> {
    if window_handle == 0 {
        return Err("Clipboard owner window is unavailable".into());
    }
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(handle: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(handle: *mut c_void) -> i32;
        fn GlobalFree(handle: *mut c_void) -> *mut c_void;
    }
    if request.text.contains('\0') {
        return Err("Notification text contains a NUL; clipboard copy was refused".into());
    }
    let wide_len = request.text.encode_utf16().count() + 1;
    if request.text.len() + wide_len * 2 > CLIPBOARD_BYTES {
        return Err("Clipboard text exceeds its reservation".into());
    }
    // SAFETY: one bounded movable allocation, locked only through initialization;
    // clipboard takes ownership only on successful SetClipboardData. Every failure
    // closes the opened clipboard and frees our still-owned allocation.
    unsafe {
        let data = GlobalAlloc(0x0002, wide_len * 2);
        if data.is_null() {
            return Err("Clipboard allocation failed".into());
        }
        let ptr = GlobalLock(data);
        if ptr.is_null() {
            GlobalFree(data);
            return Err("Clipboard allocation could not be locked".into());
        }
        for (i, unit) in request.text.encode_utf16().chain(Some(0)).enumerate() {
            ptr.cast::<u16>().add(i).write(unit);
        }
        GlobalUnlock(data);
        if OpenClipboard(window_handle as *mut c_void) == 0 {
            GlobalFree(data);
            return Err("Clipboard is busy; use Copy again".into());
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(13, data).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(data);
            return Err("Clipboard copy failed".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_orchestration_bounded_comparison_matches_unicode_projection() {
        for scalar in ["a", "é", "音", "😀"] {
            for length in [0, 1, MAX_TEXT - 3, MAX_TEXT, MAX_TEXT + 1] {
                let text = scalar.repeat(length);
                let stored = bounded_text(&text);
                assert!(stored.len() <= MAX_TEXT);
                assert!(bounded_text_matches(&stored, &text));
                assert!(!bounded_text_matches(&format!("x{stored}"), &text));
                assert!(!bounded_text_matches(&format!("{stored}x"), &text));
            }
        }
        assert!(bounded_text_matches("literal …", "literal …"));
        assert!(!bounded_text_matches("literal …", "literal ..."));
    }
    #[test]
    fn notification_orchestration_action_change_preserves_progress_text_allocation() {
        let mut center = NotificationCenter::default();
        center.update_progress(Owner::Maintenance, 7, 1, "Progress 音楽", Action::Cancel(7));
        let original = center.entries()[0].text.clone();
        let revision = center.revision();
        let id = center.entries()[0].id;
        assert_eq!(
            center.update_progress(
                Owner::Maintenance,
                7,
                1,
                "Progress 音楽",
                Action::Waiting(7)
            ),
            Admission::Published(id)
        );
        assert!(Arc::ptr_eq(&original, &center.entries()[0].text));
        assert_eq!(center.revision(), revision + 1);
        assert_eq!(center.entries()[0].action, Action::Waiting(7));
        center.update_progress(
            Owner::Maintenance,
            7,
            1,
            "Progress 音楽",
            Action::Waiting(7),
        );
        assert_eq!(center.revision(), revision + 1);
    }
    fn put(c: &mut NotificationCenter, o: Owner, n: u64) -> u64 {
        match c.publish(o, n, n, Severity::Error, "equal text", Action::None) {
            Admission::Published(id) => id,
            v => panic!("{v:?}"),
        }
    }
    #[test]
    fn concurrent_errors_actions_equal_text_and_dismiss_are_not_receipts() {
        let mut c = NotificationCenter::default();
        let a = put(&mut c, Owner::Transport, 1);
        put(&mut c, Owner::Source, 1);
        c.publish(
            Owner::PendingApply,
            1,
            1,
            Severity::Info,
            "Apply settings",
            Action::Apply(7),
        );
        c.publish(
            Owner::RetainedRetry,
            1,
            1,
            Severity::Info,
            "Retry remaining",
            Action::Retry {
                retained: 4,
                saved: 7,
            },
        );
        assert_eq!(c.entries.len(), 4);
        assert!(c.clear_display(a));
        assert_eq!(
            c.publish(
                Owner::Transport,
                1,
                1,
                Severity::Error,
                "equal text",
                Action::None
            ),
            Admission::Duplicate
        );
        put(&mut c, Owner::Transport, 2);
        assert_eq!(c.entries.len(), 4);
        assert!(!c.resolve_owner(Owner::Source, 2, 2));
        assert_eq!(c.error_message(), "equal text");
    }
    #[test]
    fn stale_generation_resolution_preserves_restarted_event_number() {
        let mut c = NotificationCenter::default();
        c.publish(Owner::Source, 1, 1, Severity::Error, "old", Action::None);
        c.publish(Owner::Source, 1, 2, Severity::Error, "new", Action::None);
        assert!(c.resolve_owner(Owner::Source, 1, 1));
        assert_eq!(c.entries().len(), 1);
        assert_eq!(&*c.entries()[0].text, "new");
        assert!(!c.resolve_owner(Owner::Source, 1, 1));
        assert!(c.resolve_owner(Owner::Source, 1, 2));
        assert!(c.entries().is_empty());
    }
    #[test]
    fn distinct_equal_text_events_from_one_producer_coexist() {
        let mut c = NotificationCenter::default();
        let a = put(&mut c, Owner::Source, 1);
        let b = put(&mut c, Owner::Source, 2);
        assert_ne!(a, b);
        assert_eq!(c.entries().len(), 2);
        assert!(c.resolve_owner(Owner::Source, 1, 1));
        assert_eq!(c.entries()[0].id, b);
    }
    #[test]
    fn protected_overflow_and_finite_producer_history() {
        let mut c = NotificationCenter::default();
        for o in [
            Owner::Shutdown,
            Owner::Maintenance,
            Owner::PendingApply,
            Owner::RetainedRetry,
            Owner::Transport,
            Owner::Gain,
            Owner::Feedback,
            Owner::Queue,
            Owner::Collection,
            Owner::Artwork,
            Owner::Library,
            Owner::Lyrics,
            Owner::Source,
            Owner::Metadata,
            Owner::Audio,
            Owner::Fields,
            Owner::Clipboard,
            Owner::Initialization,
        ] {
            put(&mut c, o, 1);
        }
        assert_eq!(c.entries.len(), 16);
        assert_eq!(c.suppressed, 2);
        assert_eq!(c.entries.iter().filter(|e| e.owner.protected()).count(), 4);
        assert_eq!(
            c.publish(
                Owner::Transport,
                0,
                0,
                Severity::Error,
                "stale",
                Action::None
            ),
            Admission::Obsolete
        );
    }
    #[test]
    fn thumbnail_cancel_remains_available_under_notification_pressure() {
        let mut center = NotificationCenter::default();
        for event in 1..=12 {
            put(&mut center, Owner::Source, event);
        }
        let action = Action::CancelThumbnailFill(1);
        center.update_progress(Owner::ThumbnailFill, 1, 0, "Creating thumbnail cache", action);
        let id = center.entries()[0].id;
        for owner in [Owner::Shutdown, Owner::Maintenance, Owner::PendingApply, Owner::RetainedRetry] {
            put(&mut center, owner, 1);
        }
        for event in 13..=32 {
            put(&mut center, Owner::Source, event);
        }
        assert_eq!(center.entries().len(), MAX_ENTRIES);
        assert_eq!(center.entries()[0].id, id);
        assert_eq!(center.entries()[0].action, action);
        center.update_progress(Owner::ThumbnailFill, 1, 0, "Stopping thumbnail cache creation", Action::Waiting(1));
        assert_eq!(center.entries()[0].id, id);
        assert_eq!(center.entries()[0].action, Action::Waiting(1));
    }
    #[test]
    fn settings_success_at_capacity_keeps_errors_and_action_receipts() {
        let mut center = NotificationCenter::default();
        for event in 1..=12 {
            put(&mut center, Owner::Source, event);
        }
        let cancel = Action::CancelThumbnailFill(7);
        center.update_progress(Owner::ThumbnailFill, 7, 0, "Creating thumbnails", cancel);
        let apply = Action::Apply(12);
        center.publish(Owner::PendingApply, 12, 0, Severity::Info, "Reload settings", apply);
        assert_eq!(
            center.publish(Owner::Audio, 1, 0, Severity::Info, "Audio settings saved", Action::None),
            Admission::Suppressed
        );
        assert_eq!(center.entries().iter().filter(|e| e.severity == Severity::Error).count(), 12);
        let Admission::Published(rejected) = center.publish(
            Owner::Audio, 2, 0, Severity::Error, "Audio save rejected", Action::None
        ) else { panic!("settings rejection must be visible at capacity") };
        center.promote_settings_result(rejected);
        assert_eq!(center.entries()[0].action, cancel);
        assert_eq!(center.entries()[1].id, rejected);
        assert!(center.entries().iter().any(|e| e.action == apply));
        assert!(center.clear_display(rejected));
        assert_eq!(
            center.publish(Owner::Audio, 2, 0, Severity::Error, "Audio save rejected", Action::None),
            Admission::Duplicate
        );
    }
    #[test]
    fn immutable_copy_after_replacement_busy_failure_and_release() {
        let mut c = NotificationCenter::default();
        let id = put(&mut c, Owner::Source, 1);
        let menu = c.capture_menu(id, 1).unwrap();
        assert!(c.capture_menu(id, 1).is_none());
        put(&mut c, Owner::Source, 2);
        c.clear_display(id);
        let request = c.begin_copy(&menu).unwrap();
        assert_eq!(&*request.text, "equal text");
        assert!(matches!(c.begin_copy(&menu), Err(Admission::Busy)));
        drop(menu);
        assert!(c.copy_busy());
        assert!(c.complete_copy(request, Err("Clipboard unavailable".into())));
        assert!(!c.copy_busy());
        assert_eq!(c.entries.len(), 2);
        assert!(c.entries.iter().any(|e| e.owner == Owner::Source));
    }
    #[test]
    fn all_text_reservations_survive_clones_and_are_bounded() {
        let mut c = NotificationCenter::default();
        c.publish(
            Owner::Source,
            1,
            1,
            Severity::Error,
            &"音".repeat(10000),
            Action::None,
        );
        assert!(c.entries[0].text.len() <= 4096);
        let p = c.projection(MAX_TEXT + 1024).unwrap();
        let held = p.clone();
        drop(p);
        let second = c.projection(MAX_TEXT + 1024).unwrap();
        assert!(c.projection(MAX_TEXT + 1024).is_none());
        let menu = c.capture_menu(c.entries[0].id, 1).unwrap();
        let request = c.begin_copy(&menu).unwrap();
        assert!(c.charged_bytes() <= 212 * 1024);
        drop(held);
        assert!(c.projection(MAX_TEXT + 1024).is_some());
        drop(second);
        assert!(c.complete_copy(request, Ok(())));
    }
    #[test]
    fn focus_copy_current_identity_exact_text_busy_stale_and_failure_are_owned() {
        let mut center = NotificationCenter::default();
        let exact = "Exact error 音楽\r\n  x  y\n終";
        let id = match center.publish(
            Owner::Shutdown,
            1,
            7,
            Severity::Error,
            exact,
            Action::AcknowledgeExit(9),
        ) {
            Admission::Published(id) => id,
            _ => panic!("publication"),
        };
        let token = format!("{id}:7");
        let generation1 = center.projection(MAX_TEXT + 1024).unwrap();
        let generation2 = center.projection(MAX_TEXT + 1024).unwrap();
        assert!(center.projection(MAX_TEXT + 1024).is_none());
        let request = center.begin_focused_copy(&token, "").unwrap().unwrap();
        assert_eq!(request.text.as_ref(), exact);
        assert!(matches!(
            center.begin_focused_copy(&token, ""),
            Err(Admission::Busy)
        ));
        assert_eq!(
            center
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .action,
            Action::AcknowledgeExit(9)
        );
        center.clear_display(id);
        center.publish(
            Owner::Source,
            2,
            8,
            Severity::Error,
            "Newer error",
            Action::None,
        );
        assert!(center.begin_focused_copy(&token, "").unwrap().is_none());
        assert_eq!(request.text.as_ref(), exact);
        assert!(center.complete_copy(request, Err("Generated clipboard failure".into())));
        assert!(
            center
                .entries()
                .iter()
                .any(|entry| entry.owner == Owner::Clipboard
                    && entry.text.as_ref() == "Generated clipboard failure")
        );
        for malformed in ["1", "01:7", "1:07", "1:7:1", "-1:7", "x:7"] {
            assert!(center.begin_focused_copy(malformed, "").unwrap().is_none());
        }
        assert!(center.charged_bytes() <= RETAINED_BYTES);
        drop(generation1);
        drop(generation2);
        assert!(center.projection(MAX_TEXT + 1024).is_some());
    }
}
