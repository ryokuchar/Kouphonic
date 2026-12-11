// GPL-3.0-only. Pure field-settings intent adapter; no files, SQL or UI callbacks.
use kouphonic::library_fields::{
    FieldDefinition, FieldIcon, FieldId, FieldRegistry, FieldValueKind, MAX_DRAFT_BYTES, MAX_FIELDS, MAX_SELECTORS,
    NativeFamily, NativeSelector, default_definition,
};
use std::io;

pub const ICONS: [FieldIcon; 14] = [
    FieldIcon::AllSongs,
    FieldIcon::ArtistSong,
    FieldIcon::Album,
    FieldIcon::Date,
    FieldIcon::ArtistAlbum,
    FieldIcon::TrackNumber,
    FieldIcon::DiscNumber,
    FieldIcon::Genre,
    FieldIcon::Composer,
    FieldIcon::CustomTag,
    FieldIcon::AddToPlaylist,
    FieldIcon::AllPlaylists,
    FieldIcon::CustomPlaylist,
    FieldIcon::Equalizer,
];
#[cfg(test)]
pub const ICON_LABELS: [&str; 14] = [
    "All songs",
    "Artist / song",
    "Album",
    "Date",
    "Album artist",
    "Track number",
    "Disc number",
    "Genre",
    "Composer",
    "Custom tag",
    "Add to playlist",
    "All playlists",
    "Custom playlist",
    "Equalizer",
];
pub const FAMILY_LABELS: [&str; 5] = [
    "Vorbis Comment",
    "ID3v2",
    "APEv2",
    "MP4 / iTunes",
    "RIFF INFO",
];
pub fn icon_index(icon: FieldIcon) -> usize {
    ICONS.iter().position(|v| *v == icon).unwrap()
}
pub fn effective_icon_index(field: &FieldDefinition) -> usize {
    icon_index(field.effective_icon())
}
pub fn family_label(family: NativeFamily) -> &'static str {
    FAMILY_LABELS[family.index()]
}
pub fn parse_id(token: &str) -> io::Result<FieldId> {
    FieldId::new(
        token
            .parse()
            .map_err(|_| invalid("Invalid field identity"))?,
    )
}
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[derive(Clone, Debug)]
pub struct PopupDraft {
    pub baseline: FieldRegistry,
    pub definition: FieldDefinition,
    /// Indexed by NativeFamily::index, independent of the displayed family order.
    pub candidates: [String; 5],
    pub family_order: [NativeFamily; 5],
    pub is_new: bool,
}
impl PopupDraft {
    fn new(baseline: &FieldRegistry, definition: FieldDefinition, is_new: bool) -> Self {
        let candidates = std::array::from_fn(|i| {
            definition.selectors[i]
                .iter()
                .map(NativeSelector::editor_line)
                .collect::<Vec<_>>()
                .join("\n")
        });
        Self {
            baseline: baseline.clone(),
            definition,
            candidates,
            family_order: baseline.family_order,
            is_new,
        }
    }
    pub fn validate(&self) -> io::Result<FieldDefinition> {
        let bytes = self
            .candidates
            .iter()
            .try_fold(self.definition.name.len(), |n, s| n.checked_add(s.len()))
            .ok_or_else(|| invalid("Field draft size overflow"))?;
        if bytes > MAX_DRAFT_BYTES {
            return Err(invalid("Field draft exceeds 33792 UTF-8 bytes"));
        }
        let mut field = self.definition.clone();
        if let Some(saved) = self.baseline.field(field.id) {
            // Preserve the original stored representation for an unchanged choice.
            if field.effective_icon() == saved.effective_icon() {
                field.icon = saved.icon;
            }
            if field.value_kind() == saved.value_kind() {
                field.value_kind = saved.value_kind;
            }
        }
        for family in NativeFamily::ALL {
            let text = &self.candidates[family.index()];
            // Blank lines do not become implicit defaults. Other whitespace belongs
            // to the native identity; JSON quoting supports exact TXXX descriptions.
            let mut selectors = Vec::new();
            let mut positions = Vec::new();
            for (index, line) in text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
                let line_number = index + 1;
                if selectors.len() == MAX_SELECTORS {
                    return Err(invalid(format!("{}: use at most 16 candidates", family_label(family))));
                }
                let selector = NativeSelector::parse_line(line, family, field.value_kind())
                    .map_err(|e| invalid(format!("{}, line {line_number}: {e}", family_label(family))))?;
                if let Some(duplicate) = selectors.iter().position(|earlier| earlier == &selector) {
                    return Err(invalid(format!(
                        "{}, line {line_number}: duplicates line {}",
                        family_label(family), positions[duplicate]
                    )));
                }
                selectors.push(selector);
                positions.push(line_number);
            }
            field.selectors[family.index()] = selectors;
        }
        let field = field.normalized()?;
        self.baseline.validate_display_name(field.id, &field.name)?;
        Ok(field)
    }
    pub fn set_value_kind(&mut self, kind: FieldValueKind) {
        if kind != self.definition.value_kind() {
            self.definition.value_kind = Some(kind);
            if kind == FieldValueKind::Number {
                self.definition.split_values = Some(false);
            }
        }
    }
    pub fn move_family(&mut self, index: usize, delta: i32) -> io::Result<()> {
        let to = index as i32 + delta;
        if index >= 5 || !(0..5).contains(&to) || delta.abs() != 1 {
            return Err(invalid("Invalid family move"));
        }
        self.family_order.swap(index, to as usize);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListAction {
    Songs(FieldId, bool),
    Width(FieldId, u16),
    Sidebar(FieldId, bool),
    /// Absolute destination in the current registry; Title is never a target.
    Move(FieldId, usize),
    Delete(FieldId),
    ResetFields,
    ArtistRole(Option<FieldId>),
    LyricsRole(Option<FieldId>),
    InformationRole(usize, Option<FieldId>),
    SameFolderLyrics(bool),
}
#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub request_id: u64,
    pub baseline: FieldRegistry,
    pub draft: FieldRegistry,
}
#[derive(Clone, Debug)]
struct Pending {
    request: SaveRequest,
    popup: bool,
    delimiter: Option<DelimiterChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DelimiterChange {
    Set(u64),
    Remove(u64),
}

impl DelimiterChange {
    fn row_id(self) -> u64 {
        match self {
            Self::Set(id) | Self::Remove(id) => id,
        }
    }
}

struct FailedDelimiter {
    change: DelimiterChange,
    message: String,
}

struct DelimiterRow {
    id: u64,
    text: String,
    saved: Option<String>,
}

/// The integration owner supplies IDs from its single settings request allocator.
/// A pending/uncertain save is retained until the original writer reports its
/// terminal readback outcome. No timeout, equal label or later request grants ACK.
pub struct FieldSettingsEditor {
    saved: FieldRegistry,
    pending: Option<Pending>,
    pub popup: Option<PopupDraft>,
    pub message: String,
    pub failed_list: Option<FieldRegistry>,
    last_request: u64,
    delimiter_rows: Vec<DelimiterRow>,
    delimiter_serial: u64,
    failed_delimiter: Option<FailedDelimiter>,
}
impl FieldSettingsEditor {
    pub fn new(saved: FieldRegistry) -> io::Result<Self> {
        let saved = saved.normalized()?;
        let delimiter_rows: Vec<_> = saved.delimiters.iter().flatten().enumerate()
            .map(|(i, text)| DelimiterRow { id: i as u64 + 1, text: text.clone(), saved: Some(text.clone()) })
            .collect();
        Ok(Self {
            saved,
            pending: None,
            popup: None,
            message: String::new(),
            failed_list: None,
            last_request: 0,
            delimiter_serial: delimiter_rows.len() as u64,
            delimiter_rows,
            failed_delimiter: None,
        })
    }
    pub fn delimiter_rows(&self) -> impl ExactSizeIterator<Item = (u64, &str)> {
        self.delimiter_rows.iter().map(|row| (row.id, row.text.as_str()))
    }
    pub fn delimiter_revision(&self) -> String { format!("{}:{}", self.event_revision(), self.delimiter_serial) }
    pub fn delimiter_error(&self) -> String {
        self.delimiter_rows.iter().enumerate()
            .find_map(|(index, row)| self.validate_delimiter(row).err()
                .map(|error| format!("Delimiter {}. {error}", index + 1)))
            .unwrap_or_default()
    }
    fn validate_delimiter(&self, row: &DelimiterRow) -> io::Result<()> {
        kouphonic::library_fields::splitting::validate_delimiters(std::slice::from_ref(&row.text))?;
        if self.delimiter_rows.iter().any(|other| other.id != row.id && other.saved.as_ref() == Some(&row.text)) {
            return Err(invalid("Duplicate delimiter"));
        }
        Ok(())
    }
    fn check_delimiter_revision(&self, revision: &str) -> io::Result<()> {
        self.idle()?;
        if self.popup.is_some() { return Err(invalid("Finish the open field editor first")); }
        if revision != self.delimiter_revision() { return Err(invalid("Delimiters changed; use their current controls")); }
        Ok(())
    }
    fn advance_delimiter_revision(&mut self) -> io::Result<()> {
        self.delimiter_serial = self.delimiter_serial.checked_add(1)
            .ok_or_else(|| invalid("Delimiter edit identities exhausted"))?;
        Ok(())
    }
    fn delimiter_index(&self, id: u64) -> io::Result<usize> {
        self.delimiter_rows.iter().position(|row| row.id == id)
            .ok_or_else(|| invalid("Delimiter no longer exists"))
    }
    pub fn add_delimiter(&mut self, revision: &str) -> io::Result<()> {
        self.check_delimiter_revision(revision)?;
        if self.delimiter_rows.len() >= kouphonic::library_fields::splitting::MAX_DELIMITERS {
            return Err(invalid("Use at most 16 delimiters"));
        }
        self.advance_delimiter_revision()?;
        self.delimiter_rows.push(DelimiterRow { id: self.delimiter_serial, text: String::new(), saved: None });
        Ok(())
    }
    pub fn edit_delimiter(&mut self, revision: &str, id: u64, text: String) -> io::Result<bool> {
        self.check_delimiter_revision(revision)?;
        let index = self.delimiter_index(id)?;
        if text.len() > kouphonic::library_fields::splitting::MAX_DELIMITER_BYTES
            || text.chars().count() > kouphonic::library_fields::splitting::MAX_DELIMITER_CHARS
        {
            return Err(invalid("Delimiter is too long; previous draft was kept"));
        }
        if text == self.delimiter_rows[index].text {
            return Ok(false);
        }
        self.advance_delimiter_revision()?;
        self.delimiter_rows[index].text = text;
        if self.failed_delimiter.as_ref().is_some_and(|failure| failure.change.row_id() == id) {
            self.failed_delimiter = None;
        }
        Ok(true)
    }
    pub fn discard_unsaved_delimiter(&mut self, revision: &str, id: u64) -> io::Result<bool> {
        self.check_delimiter_revision(revision)?;
        let index = self.delimiter_index(id)?;
        if self.delimiter_rows[index].saved.is_some() {
            return Ok(false);
        }
        self.advance_delimiter_revision()?;
        self.delimiter_rows.remove(index);
        if self.failed_delimiter.as_ref().is_some_and(|failure| failure.change.row_id() == id) {
            self.failed_delimiter = None;
        }
        Ok(true)
    }
    pub fn delimiter_needs_commit(&self, id: u64) -> bool {
        !self.failed_delimiter.as_ref().is_some_and(|failure| failure.change.row_id() == id)
            && self.delimiter_index(id).ok().is_some_and(|index| {
                let row = &self.delimiter_rows[index];
                row.saved.as_ref() != Some(&row.text) && self.validate_delimiter(row).is_ok()
            })
    }
    pub fn commit_delimiter(&mut self, revision: &str, id: u64, request_id: u64) -> io::Result<SaveRequest> {
        self.check_delimiter_revision(revision)?;
        if !self.delimiter_needs_commit(id) {
            return Err(invalid("No valid delimiter edit to save"));
        }
        self.save_delimiter(DelimiterChange::Set(id), request_id)
    }
    pub fn remove_delimiter(&mut self, revision: &str, id: u64, request_id: u64) -> io::Result<SaveRequest> {
        self.check_delimiter_revision(revision)?;
        if self.delimiter_rows[self.delimiter_index(id)?].saved.is_none() {
            return Err(invalid("Delimiter has not been saved"));
        }
        self.save_delimiter(DelimiterChange::Remove(id), request_id)
    }
    fn save_delimiter(&mut self, change: DelimiterChange, request_id: u64) -> io::Result<SaveRequest> {
        let mut draft = self.saved.clone();
        draft.delimiters = Some(self.delimiter_rows.iter().filter_map(|row| {
            match change {
                DelimiterChange::Set(id) if id == row.id => Some(row.text.clone()),
                DelimiterChange::Remove(id) if id == row.id => None,
                _ => row.saved.clone(),
            }
        }).collect());
        self.advance_delimiter_revision()?;
        let request = self.begin(draft, request_id, false)?;
        self.pending.as_mut().unwrap().delimiter = Some(change);
        if self.failed_delimiter.as_ref().is_some_and(|failure| failure.change.row_id() == change.row_id()) {
            self.failed_delimiter = None;
        }
        Ok(request)
    }
    pub fn delimiter_save_pending(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| pending.delimiter.is_some())
    }
    pub fn delimiter_save_failed(&self) -> bool {
        self.failed_delimiter.is_some()
    }
    pub fn delimiter_message(&self) -> &str {
        if self.delimiter_save_pending() {
            &self.message
        } else {
            self.failed_delimiter.as_ref().map_or("", |failure| failure.message.as_str())
        }
    }
    pub fn retry_delimiter(&mut self, request_id: u64) -> io::Result<SaveRequest> {
        let change = self.failed_delimiter.as_ref()
            .map(|failure| failure.change)
            .ok_or_else(|| invalid("No failed delimiter change to retry"))?;
        let result = self.save_delimiter(change, request_id);
        if let Err(error) = &result {
            self.failed_delimiter.as_mut().unwrap().message = error.to_string();
        }
        result
    }
    pub fn saved(&self) -> &FieldRegistry {
        &self.saved
    }
    pub fn projected(&self) -> &FieldRegistry {
        self.pending
            .as_ref()
            .map_or(&self.saved, |p| &p.request.draft)
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn pending_request(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.request.request_id)
    }
    #[cfg(test)]
    pub(crate) fn pending_save(&self) -> Option<&SaveRequest> {
        self.pending.as_ref().map(|p| &p.request)
    }
    pub fn event_revision(&self) -> String {
        let r = self.projected();
        format!(
            "{}:{}:{}:{}",
            r.presentation_revision, r.extraction_revision, r.next_custom_id, r.roles.revision
        )
    }
    pub fn accepts_event(&self, revision: &str) -> bool {
        !self.busy() && revision == self.event_revision()
    }
    fn idle(&self) -> io::Result<()> {
        if self.busy() {
            Err(invalid("Waiting for the original field save outcome"))
        } else {
            Ok(())
        }
    }
    pub fn open(&mut self, id: FieldId) -> io::Result<()> {
        self.idle()?;
        if self.popup.is_some() {
            return Err(invalid("Finish the open field editor first"));
        }
        let field = self
            .saved
            .field(id)
            .ok_or_else(|| invalid("Field no longer exists"))?
            .clone();
        self.popup = Some(PopupDraft::new(&self.saved, field, false));
        self.message.clear();
        Ok(())
    }
    pub fn add(&mut self) -> io::Result<()> {
        self.idle()?;
        if self.popup.is_some() {
            return Err(invalid("Finish the open field editor first"));
        }
        if self.saved.fields.len() == MAX_FIELDS {
            return Err(invalid("At most 33 active fields are allowed"));
        }
        let id = FieldId::new(self.saved.next_custom_id)?;
        let mut field = default_definition(id);
        field.name = "New field".into();
        self.popup = Some(PopupDraft::new(&self.saved, field, true));
        self.message.clear();
        Ok(())
    }
    pub fn cancel(&mut self) -> io::Result<()> {
        self.idle()?;
        self.popup = None;
        self.message.clear();
        Ok(())
    }
    pub fn edit(&mut self, edit: impl FnOnce(&mut PopupDraft)) -> io::Result<()> {
        self.idle()?;
        let popup = self
            .popup
            .as_mut()
            .ok_or_else(|| invalid("No field editor is open"))?;
        let mut next = popup.clone();
        edit(&mut next);
        let bytes = next
            .candidates
            .iter()
            .try_fold(next.definition.name.len(), |n, s| n.checked_add(s.len()))
            .ok_or_else(|| invalid("Field draft size overflow"))?;
        if bytes > MAX_DRAFT_BYTES {
            return Err(invalid(
                "Field draft exceeds 33792 UTF-8 bytes; previous draft was kept",
            ));
        }
        *popup = next;
        Ok(())
    }
    fn begin(
        &mut self,
        draft: FieldRegistry,
        request_id: u64,
        popup: bool,
    ) -> io::Result<SaveRequest> {
        self.idle()?;
        if request_id == 0 || request_id <= self.last_request {
            return Err(invalid("Use a fresh settings request identity"));
        }
        let draft = draft.saved_after(&self.saved)?;
        let request = SaveRequest {
            request_id,
            baseline: self.saved.clone(),
            draft,
        };
        self.last_request = request_id;
        self.pending = Some(Pending {
            request: request.clone(),
            popup,
            delimiter: None,
        });
        self.failed_list = None;
        self.message = "Saving fields…".into();
        Ok(request)
    }
    pub fn list(&mut self, action: ListAction, request_id: u64) -> io::Result<SaveRequest> {
        self.idle()?;
        let mut draft = self.saved.clone();
        match action {
            ListAction::Songs(id, value) | ListAction::Sidebar(id, value) => {
                if id == FieldId::TITLE {
                    return Err(invalid("Title visibility is fixed"));
                }
                let f = draft
                    .fields
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or_else(|| invalid("Field no longer exists"))?;
                if matches!(action, ListAction::Songs(..)) {
                    f.songs = value;
                } else {
                    f.sidebar = value;
                }
            }
            ListAction::Width(id, width) => {
                if !(40..=2000).contains(&width) {
                    return Err(invalid("Invalid field width"));
                }
                draft
                    .fields
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or_else(|| invalid("Field no longer exists"))?
                    .width = width;
            }
            ListAction::Move(id, to) => {
                if id == FieldId::TITLE || to == 0 || to >= draft.fields.len() {
                    return Err(invalid("Title stays first"));
                }
                let from = draft
                    .fields
                    .iter()
                    .position(|f| f.id == id)
                    .ok_or_else(|| invalid("Field no longer exists"))?;
                let field = draft.fields.remove(from);
                draft.fields.insert(to, field);
            }
            ListAction::Delete(id) => {
                draft.delete(id)?;
            }
            ListAction::ResetFields => {
                draft = self.saved.reset_fields()?;
            }
            ListAction::ArtistRole(field) => draft.roles.artist = field,
            ListAction::LyricsRole(field) => draft.roles.lyrics = field,
            ListAction::InformationRole(index, field) => {
                if index >= 8 { return Err(invalid("Invalid Information role")); }
                draft.materialize_information_roles();
                draft.roles.information.as_mut().unwrap().fields[index] = field;
            }
            ListAction::SameFolderLyrics(enabled) => draft.roles.same_folder_lyrics = enabled,
        }
        self.begin(draft, request_id, false)
    }
    /// Only the modal's exact saved baseline can authorize an all-fields reset.
    pub fn reset_fields(
        &mut self,
        expected: &FieldRegistry,
        request_id: u64,
    ) -> io::Result<SaveRequest> {
        if expected != &self.saved || self.popup.is_some() {
            return Err(invalid("Fields changed; reopen the reset confirmation"));
        }
        self.list(ListAction::ResetFields, request_id)
    }
    pub fn commit(&mut self, request_id: u64) -> io::Result<SaveRequest> {
        self.idle()?;
        let popup = self
            .popup
            .as_ref()
            .ok_or_else(|| invalid("No field editor is open"))?;
        let edited = popup.validate()?;
        // Family order is global; reject a competing extraction-order edit.
        if self.saved.family_order != popup.baseline.family_order {
            return Err(invalid(
                "Family order changed; cancel and reopen the editor",
            ));
        }
        let mut draft = if popup.is_new {
            if self.saved.next_custom_id != edited.id.get() {
                return Err(invalid(
                    "Custom field allocation changed; cancel and reopen",
                ));
            }
            let mut draft = self.saved.clone();
            let id = draft.add_custom(edited.name.clone())?;
            *draft.fields.iter_mut().find(|f| f.id == id).unwrap() = edited;
            draft
        } else {
            self.saved.merge_editor(&popup.baseline, &edited)?
        };
        draft.family_order = popup.family_order;
        self.begin(draft, request_id, true)
    }
    /// Definite admission/write failure only. An uncertain write remains pending.
    pub fn failed(&mut self, request_id: u64, message: impl Into<String>) -> bool {
        if self.pending_request() != Some(request_id) {
            return false;
        }
        let pending = self.pending.take().unwrap();
        if let Some(change) = pending.delimiter {
            self.failed_delimiter = Some(FailedDelimiter { change, message: message.into() });
            self.message.clear();
            return true;
        }
        if !pending.popup {
            self.failed_list = Some(pending.request.draft);
        }
        self.message = message.into();
        true
    }
    /// Called only for a matching terminal durable writer ACK/readback. Exact
    /// expected document equality prevents publication from a same-revision peer.
    pub fn durable(&mut self, request_id: u64, saved: &FieldRegistry) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        if request_id != pending.request.request_id || saved != &pending.request.draft {
            return false;
        }
        let popup = pending.popup;
        match pending.delimiter {
            Some(DelimiterChange::Set(id)) => {
                let row = self.delimiter_rows.iter_mut().find(|row| row.id == id).unwrap();
                row.saved = Some(row.text.clone());
            }
            Some(DelimiterChange::Remove(id)) => {
                self.delimiter_rows.retain(|row| row.id != id);
            }
            None => {}
        }
        self.saved = saved.clone();
        self.pending = None;
        if popup {
            self.popup = None;
        }
        self.message = "Saved settings; applying library fields…".into();
        true
    }
    pub fn retry_list(&mut self, request_id: u64) -> io::Result<SaveRequest> {
        let draft = self
            .failed_list
            .clone()
            .ok_or_else(|| invalid("No failed list change to retry"))?;
        self.begin(draft, request_id, false)
    }
    /// Mirror status is deliberately distinct from durable settings status.
    pub fn mirror_outcome(&mut self, saved: &FieldRegistry, result: Result<(), String>) -> bool {
        if self.busy() || saved != &self.saved {
            return false;
        }
        self.message = match result {
            Ok(()) => "Saved".into(),
            Err(e) => format!("Saved; library fields unavailable: {e}"),
        };
        true
    }
}
