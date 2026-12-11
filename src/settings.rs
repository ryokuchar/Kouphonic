//! Bounded, versioned settings with same-directory atomic replacement.

use crate::ownership::InstallationGuard;
use crate::platform::replace_file;
use crate::storage::AppPaths;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub mod audio;
pub mod eq;
pub mod metadata;
mod encoded;
pub use audio::AudioSettings;
pub use metadata::MetadataSettings;
pub const SETTINGS_SCHEMA_VERSION: u32 = 14;
pub const MAX_SETTINGS_BYTES: usize = 64 * 1024;
static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
mod memory_tests;
#[cfg(all(test, windows))]
mod memory_refusal_tests;

/// Global collection playback policy; queue membership remains in SQLite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    Queue,
    One,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackPreferences {
    pub revision: u64,
    pub repeat_mode: RepeatMode,
    pub launch_autoplay: bool,
}
impl Default for PlaybackPreferences {
    fn default() -> Self {
        Self {
            revision: 1,
            repeat_mode: RepeatMode::Off,
            launch_autoplay: false,
        }
    }
}
impl PlaybackPreferences {
    pub fn validate(&self) -> io::Result<()> {
        if self.revision == 0 {
            return Err(invalid("Playback preferences revision must be nonzero"));
        }
        Ok(())
    }
    pub fn saved_after(mut self, previous: Self) -> io::Result<Self> {
        self.validate()?;
        previous.validate()?;
        self.revision = previous
            .revision
            .checked_add(1)
            .ok_or_else(|| invalid("Playback preferences revision exhausted"))?;
        Ok(self)
    }
}

/// Presentation preference only; OS reduced motion can override its effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionSpeed {
    #[default]
    Normal,
    Fast,
    VeryFast,
    Disabled,
}
impl MotionSpeed {
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Normal),
            1 => Some(Self::Fast),
            2 => Some(Self::VeryFast),
            3 => Some(Self::Disabled),
            _ => None,
        }
    }
    pub fn index(self) -> i32 {
        match self {
            Self::Normal => 0,
            Self::Fast => 1,
            Self::VeryFast => 2,
            Self::Disabled => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    pub volume_percent: u8,
    pub window: WindowGeometry,
    pub columns: [u16; 4],
    pub motion_speed: MotionSpeed,
    pub presentation: PresentationSettings,
    pub metadata: MetadataSettings,
    pub lyrics: LyricPreferences,
    pub audio: AudioSettings,
    pub playback: PlaybackPreferences,
    pub eq: crate::eq_contract::EqDocument,
}

/// Current presentation format. No pre-release legacy reader or migration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationSettings {
    pub artwork: ArtworkPreferences,
    pub thumbnails: crate::metadata::artwork::disk_cache::Preferences,
    pub workspace: WorkspaceSettings,
    pub fonts: FontSettings,
    pub sidebar_expanded: bool,
    pub close_behavior: WindowCloseBehavior,
    // Omission keeps the existing settings14 representation and its SQL mirror canonical.
    #[serde(default, skip_serializing_if = "ColorTheme::is_system")]
    pub color_theme: ColorTheme,
    #[serde(default, skip_serializing_if = "crate::library_fields::SearchFields::is_default")]
    pub search_fields: crate::library_fields::SearchFields,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorTheme {
    #[default]
    System,
    Light,
    Dark,
}

impl ColorTheme {
    fn is_system(&self) -> bool {
        *self == Self::System
    }

    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::System => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCloseBehavior { #[default] Tray, Exit }
impl PresentationSettings {
    pub fn validate(&self) -> io::Result<()> {
        self.workspace.validate()?;
        self.artwork.validate()?;
        self.thumbnails.validate()?;
        self.fonts.validate()
    }
}
/// Maximum sampled long edge of the current Artwork card, within shared budgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkPreferences {
    pub maximum_edge: u16,
}
impl Default for ArtworkPreferences {
    fn default() -> Self {
        Self { maximum_edge: 1024 }
    }
}
impl ArtworkPreferences {
    pub const MIN_EDGE: u16 = 128;
    pub const MAX_EDGE: u16 = 1024;
    pub fn validate(self) -> io::Result<()> {
        if !(Self::MIN_EDGE..=Self::MAX_EDGE).contains(&self.maximum_edge) {
            return Err(invalid("Artwork card edge must be 128–1024 pixels"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontSettings {
    pub large: u16,
    pub regular: u16,
    pub sidebar: u16,
    pub current_lyric: u16,
    pub other_lyrics: u16,
}
impl Default for FontSettings {
    fn default() -> Self {
        Self {
            large: 20,
            regular: 14,
            sidebar: 14,
            current_lyric: 22,
            other_lyrics: 18,
        }
    }
}
impl FontSettings {
    pub fn validate(&self) -> io::Result<()> {
        if [self.large, self.regular, self.sidebar]
            .iter()
            .any(|v| !(10..=40).contains(v))
            || [self.current_lyric, self.other_lyrics]
                .iter()
                .any(|v| !(12..=64).contains(v))
        {
            return Err(invalid(
                "Font sizes must be 10–40 (text/sidebar) or 12–64 (lyrics)",
            ));
        }
        if self.current_lyric <= self.other_lyrics {
            return Err(invalid("Current lyric size must exceed other lyric size"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LyricPreferences {
    pub active_opacity: u8,
    pub inactive_opacity: u8,
    pub follow_inactivity_seconds: u8,
}
impl Default for LyricPreferences {
    fn default() -> Self {
        Self {
            active_opacity: 100,
            inactive_opacity: 70,
            follow_inactivity_seconds: 5,
        }
    }
}
impl LyricPreferences {
    pub fn validate(self) -> io::Result<()> {
        if !(10..=100).contains(&self.active_opacity)
            || !(10..=100).contains(&self.inactive_opacity)
            || !(1..=30).contains(&self.follow_inactivity_seconds)
        {
            return Err(invalid(
                "Lyric opacity must be 10–100 and follow inactivity 1–30 seconds",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSettings {
    pub landscape_aspect: f64,
    pub landscape_width: u32,
    pub wide_aspect: f64,
    pub wide_width: u32,
    /// Old cumulative cuts, in documented key order; inactive cuts are retained.
    pub ratios: [f64; 13],
    /// Until either row cut is edited, the right column starts at the old shared cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_right_ratio: Option<f64>,
}
impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            landscape_aspect: 1.1,
            landscape_width: 1050,
            wide_aspect: 1.8,
            wide_width: 1350,
            ratios: [
                0.6, 0.45, 0.5, 0.35, 0.7, 0.6, 0.35, 0.35, 0.65, 0.6, 0.35, 0.65, 0.8,
            ],
            expanded_right_ratio: None,
        }
    }
}
impl WorkspaceSettings {
    pub fn validate(&self) -> io::Result<()> {
        if !self.landscape_aspect.is_finite()
            || !self.wide_aspect.is_finite()
            || !(0.5..=3.95).contains(&self.landscape_aspect)
            || !(1.2..=4.0).contains(&self.wide_aspect)
            || self.landscape_aspect >= self.wide_aspect
            || !(640..=2999).contains(&self.landscape_width)
            || !(1000..=3000).contains(&self.wide_width)
            || self.landscape_width >= self.wide_width
        {
            return Err(invalid(
                "Layout thresholds require increasing aspect ratios (Split 0.5–3.95; Single row 1.2–4) and widths (Split 640–2999; Single row 1000–3000)",
            ));
        }
        if self
            .ratios
            .iter()
            .chain(self.expanded_right_ratio.iter())
            .any(|v| !v.is_finite() || !(0.12..=0.88).contains(v))
            || self.ratios[6] > 0.48
            || self.ratios[4] - self.ratios[3] < 0.12 - 1e-9
            || self.ratios[8] - self.ratios[7] < 0.12 - 1e-9
            || self.ratios[11] - self.ratios[10] < 0.10 - 1e-9
            || self.ratios[12] - self.ratios[11] < 0.10 - 1e-9
        {
            return Err(invalid("Invalid workspace divider ratios or ordering"));
        }
        Ok(())
    }
    /// Old compares width with >=, Split aspect with >= and Single row with >.
    pub fn mode(&self, width: f64, height: f64) -> u8 {
        let height = height.max(330.0);
        if width >= self.wide_width as f64 && width > height * self.wide_aspect {
            2
        } else if width >= self.landscape_width as f64 && width >= height * self.landscape_aspect {
            1
        } else {
            0
        }
    }
    pub fn ratio_bounds(&self, index: usize) -> Option<(f64, f64)> {
        let r = self.ratios;
        Some(match index {
            3 => (0.12, r[4] - 0.12),
            4 => (r[3] + 0.12, 0.88),
            6 => (0.12, 0.48),
            7 => (0.12, r[8] - 0.12),
            8 => (r[7] + 0.12, 0.88),
            10 => (0.12, r[11] - 0.10),
            11 => (r[10] + 0.10, r[12] - 0.10),
            12 => (r[11] + 0.10, 0.88),
            0..=13 => (0.12, 0.88),
            _ => return None,
        })
    }
    pub fn set_ratio(&mut self, index: usize, value: f64) -> bool {
        let Some((low, high)) = self.ratio_bounds(index) else {
            return false;
        };
        if !value.is_finite() {
            return false;
        }
        let value = value.clamp(low, high);
        if index == 13 {
            self.expanded_right_ratio = Some(value);
        } else {
            if index == 9 && self.ratios[index] != value {
                self.expanded_right_ratio.get_or_insert(self.ratios[index]);
            }
            self.ratios[index] = value;
        }
        true
    }
}

/// Logical outer dimensions, unlike Slint's client dimensions. Position is not
/// persisted (Old stores size/state); native restore clamps to the current work area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}
impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 1000,
            height: 700,
            maximized: false,
        }
    }
}
pub fn default_columns() -> [u16; 4] {
    [126, 80, 80, 55]
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            volume_percent: 60,
            window: WindowGeometry::default(),
            columns: default_columns(),
            motion_speed: MotionSpeed::default(),
            presentation: PresentationSettings::default(),
            metadata: MetadataSettings::default(),
            lyrics: LyricPreferences::default(),
            audio: AudioSettings::default(),
            playback: PlaybackPreferences::default(),
            eq: crate::eq_contract::EqDocument::with_default_presets(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> io::Result<()> {
        self.validate_document()?;
        self.metadata.normalized()?;
        Ok(())
    }

    /// Serialization normalizes metadata aliases. Keep the retained candidate
    /// and semantic no-op comparison in that same representation.
    pub(crate) fn normalized(&self) -> io::Result<Self> {
        self.validate_document()?;
        Ok(Self {
            schema_version: self.schema_version,
            volume_percent: self.volume_percent,
            window: self.window,
            columns: self.columns,
            motion_speed: self.motion_speed,
            presentation: self.presentation,
            metadata: self.metadata.normalized()?,
            lyrics: self.lyrics,
            audio: self.audio,
            playback: self.playback,
            eq: self.eq.clone(),
        })
    }

    fn validate_document(&self) -> io::Result<()> {
        if self.schema_version != SETTINGS_SCHEMA_VERSION {
            return Err(invalid(
                "Unsupported settings schema version; settings were rejected",
            ));
        }
        if self.volume_percent > 100 {
            return Err(invalid("Settings volume must be between 0 and 100"));
        }
        // Pre-distribution current format only. Historical registry snapshots
        // retain their original representation; they are not settings readers.
        if self.metadata.registry.roles.information.is_none() {
            return Err(invalid("Current settings require complete Information roles; file preserved"));
        }
        if self.metadata.registry.delimiters.is_none()
            || self.metadata.registry.fields.iter().any(|f| f.split_values.is_none()) {
            return Err(invalid("Current settings require explicit delimiters and field splitting; file preserved"));
        }
        // Geometry is clamped on restore. Invalid column settings are rejected
        // and preserved rather than risking layout overflow.
        if self.columns.iter().any(|v| !(40..=2000).contains(v)) {
            return Err(invalid("Column widths must be between 40 and 2000"));
        }
        self.presentation.validate()?;
        self.lyrics.validate()?;
        self.audio.validate()?;
        self.playback.validate()?;
        self.eq.validate()?;
        Ok(())
    }
}

pub fn load_settings(paths: &AppPaths) -> io::Result<Settings> {
    let installation = InstallationGuard::acquire(paths)?;
    load_settings_owned(paths, &installation)
}

pub fn load_settings_owned(
    paths: &AppPaths,
    installation: &InstallationGuard,
) -> io::Result<Settings> {
    Ok(read_settings_owned(paths, installation)?.unwrap_or_default())
}

pub(crate) fn read_settings_owned(
    paths: &AppPaths,
    installation: &InstallationGuard,
) -> io::Result<Option<Settings>> {
    // Startup and other semantic-only readers do not retain a replacement basis.
    // Use the same bounded byte reader and strict parser without allocating an
    // Arc or scanning again for writer-only compatibility evidence.
    let mut bytes = Vec::new();
    read_raw_settings_owned(paths, installation, &mut bytes)?
        .map(parse_settings)
        .transpose()
}

/// Exact bounded bytes, shared by handles rather than cloned into recovery jobs.
#[derive(Debug)]
pub struct RawBytes(Vec<u8>);
impl RawBytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }
}
#[derive(Clone, Debug)]
pub enum RawSettingsBasis {
    Absent,
    Present(Arc<RawBytes>),
}
impl RawSettingsBasis {
    fn matches(&self, actual: Option<&[u8]>) -> bool {
        match (self, actual) {
            (Self::Absent, None) => true,
            (Self::Present(previous), Some(actual)) => previous.as_slice() == actual,
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsCompatibility {
    Canonical,
    MissingBypassFalse,
}
pub struct AdmittedSettingsDocument {
    pub semantic: Option<Settings>,
    pub raw_basis: RawSettingsBasis,
    pub compatibility: SettingsCompatibility,
}

fn read_raw_settings_owned<'a>(
    paths: &AppPaths,
    installation: &InstallationGuard,
    bytes: &'a mut Vec<u8>,
) -> io::Result<Option<&'a [u8]>> {
    if !installation.covers(paths) {
        return Err(invalid(
            "Installation ownership does not cover settings paths",
        ));
    }
    paths.validate_data_path(paths.settings_path())?;
    let mut file = match File::open(paths.settings_path()) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("Settings path is not a regular file"));
    }
    if metadata.len() > MAX_SETTINGS_BYTES as u64 {
        return Err(invalid("Settings file exceeds its byte limit"));
    }
    // Reserve the complete bound plus one overflow sentinel before reading; a
    // concurrently growing file cannot force read_to_end capacity expansion.
    if bytes.capacity() < MAX_SETTINGS_BYTES + 1 {
        bytes.try_reserve_exact(MAX_SETTINGS_BYTES + 1 - bytes.len())
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    }
    if bytes.capacity() != MAX_SETTINGS_BYTES + 1 {
        return Err(io::Error::from(io::ErrorKind::OutOfMemory));
    }
    bytes.resize(MAX_SETTINGS_BYTES + 1, 0);
    let mut used = 0;
    while used < bytes.len() {
        match file.read(&mut bytes[used..]) {
            Ok(0) => break,
            Ok(count) => used += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    if used > MAX_SETTINGS_BYTES {
        return Err(invalid("Settings file exceeds its byte limit"));
    }
    bytes.truncate(used);
    Ok(Some(bytes.as_slice()))
}

fn parse_settings(bytes: &[u8]) -> io::Result<Settings> {
    #[derive(Deserialize)]
    struct Version {
        schema_version: u32,
    }
    let version: Version = serde_json::from_slice(bytes)
        .map_err(|error| invalid(format!("Invalid settings JSON: {error}; file preserved")))?;
    if version.schema_version != SETTINGS_SCHEMA_VERSION {
        return Err(invalid(format!(
            "Unsupported settings schema version {} (current {}); file preserved",
            version.schema_version, SETTINGS_SCHEMA_VERSION
        )));
    }
    let settings: Settings = serde_json::from_slice(bytes).map_err(|error| {
        invalid(format!(
            "Invalid settings JSON: {error}; settings were not loaded"
        ))
    })?;
    // MetadataSettings::deserialize validates and normalizes the complete
    // registry through from_registry(). Re-normalizing it here would clone the
    // registry and bridge selectors only to discard the result. Document-level
    // checks still enforce current-only Information and splitting requirements.
    settings.validate_document()?;
    Ok(settings)
}

pub fn read_admitted_settings_owned(
    paths: &AppPaths,
    installation: &InstallationGuard,
) -> io::Result<AdmittedSettingsDocument> {
    let mut bytes = Vec::new();
    let Some(raw) = read_raw_settings_owned(paths, installation, &mut bytes)? else {
        return Ok(AdmittedSettingsDocument {
            semantic: None,
            raw_basis: RawSettingsBasis::Absent,
            compatibility: SettingsCompatibility::Canonical,
        });
    };
    let semantic = parse_settings(raw)?;
    // The full typed parse above rejects duplicates/null/unknown/missing fields.
    // This borrowed probe only records the one admitted compatibility case.
    #[derive(Deserialize)]
    struct Probe {
        eq: EqProbe,
    }
    #[derive(Deserialize)]
    struct EqProbe {
        processing_bypassed: Option<bool>,
    }
    // Avoid a JSON Value tree, which would collapse duplicate members. The typed
    // document already selected false only when the field was absent.
    let probe: Probe = serde_json::from_slice(raw).map_err(|error| invalid(error.to_string()))?;
    let compatibility = if probe.eq.processing_bypassed.is_some() {
        SettingsCompatibility::Canonical
    } else {
        SettingsCompatibility::MissingBypassFalse
    };
    Ok(AdmittedSettingsDocument {
        semantic: Some(semantic),
        raw_basis: RawSettingsBasis::Present(Arc::new(RawBytes(bytes))),
        compatibility,
    })
}

pub fn save_settings(paths: &AppPaths, settings: &Settings) -> io::Result<()> {
    let installation = InstallationGuard::acquire(paths)?;
    save_settings_owned(paths, settings, &installation)
}

pub fn save_settings_owned(
    paths: &AppPaths,
    settings: &Settings,
    installation: &InstallationGuard,
) -> io::Result<()> {
    save_settings_with(
        paths,
        settings,
        installation,
        |file, bytes| {
            file.write_all(bytes)?;
            file.sync_all()
        },
        replace_file,
    )
}

fn save_settings_with(
    paths: &AppPaths,
    settings: &Settings,
    installation: &InstallationGuard,
    write_and_sync: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    commit: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let normalized = settings.normalized()?;
    let settings = &normalized;
    // Do not turn an unsupported/corrupt file into an implicit reset. A future
    // explicit recovery workflow must obtain the owner's choice and preserve it.
    let existing = read_admitted_settings_owned(paths, installation)?;
    if existing.semantic.as_ref() == Some(settings) {
        // Keep every directory/destination guard even when no write is needed.
        // Preserve valid legacy bytes and allow an identical read-only file.
        validate_save_destination(paths)?;
        let mut scratch = Vec::new();
        if !existing
            .raw_basis
            .matches(read_raw_settings_owned(paths, installation, &mut scratch)?)
        {
            return Err(invalid(
                "Settings destination changed before unchanged-original acknowledgment",
            ));
        }
        return Ok(());
    }
    let bytes = serialized_settings(settings)?;
    let mut scratch = Vec::new();
    atomic_save(paths, &bytes, write_and_sync, |source, destination| {
        let actual = read_raw_settings_owned(paths, installation, &mut scratch)?;
        if !existing.raw_basis.matches(actual) {
            return Err(invalid(
                "Settings destination bytes changed before replacement; file preserved",
            ));
        }
        commit(source, destination)
    })
}

/// Admission applies to the complete encoded document, including escaping and
/// presentation/metadata/output fields. The serializer cannot grow past the cap.
pub fn serialized_settings(settings: &Settings) -> io::Result<Vec<u8>> {
    settings.validate()?;
    encoded::document(settings)
}

/// A write error or lost reply alone cannot establish whether replacement ran.
/// This outcome is storage-only; it never admits a live DSP descriptor.
#[derive(Debug)]
pub enum ConfirmedSave {
    Durable,
    Rejected(io::Error),
    Uncertain(io::Error),
}

/// One aggregate raw reservation per original complete-document attempt,
/// including its operation-local scratch. Arc aliases share candidate/previous
/// bytes; the sole writer serializes operations and retains no scratch between them.
pub const SETTINGS_RAW_CAPACITY_RESERVATION: usize = 3 * MAX_SETTINGS_BYTES + 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsReplacementPhase {
    Captured,
    NotAttempted,
    Attempted,
    Acknowledged,
}
pub struct SettingsDocumentBasis {
    pub previous: AdmittedSettingsDocument,
    candidate: Arc<RawBytes>,
    unchanged_original: bool,
    replacement_phase: SettingsReplacementPhase,
    pub byte_evidence: Option<crate::eq_contract::SettingsByteEvidence>,
}
impl SettingsDocumentBasis {
    /// Actual retained capacities. The separate operation-local scratch fits
    /// the unchanged aggregate reservation even with two maximum documents.
    pub fn raw_capacity(&self) -> usize {
        let previous = match &self.previous.raw_basis {
            RawSettingsBasis::Absent => 0,
            RawSettingsBasis::Present(bytes) => bytes.capacity(),
        };
        previous + self.candidate.capacity()
    }
    pub fn candidate_bytes(&self) -> &[u8] {
        self.candidate.as_slice()
    }
    pub fn unchanged_original(&self) -> bool {
        self.unchanged_original
    }
    pub fn replacement_acknowledged(&self) -> bool {
        self.replacement_phase == SettingsReplacementPhase::Acknowledged
    }
}
pub(crate) fn serialized_settings_shared(settings: &Settings) -> io::Result<Arc<RawBytes>> {
    Ok(Arc::new(RawBytes(serialized_settings(settings)?)))
}
pub(crate) fn prepare_settings_basis(
    paths: &AppPaths,
    installation: &InstallationGuard,
    settings: &Settings,
    candidate: Arc<RawBytes>,
) -> io::Result<SettingsDocumentBasis> {
    let previous = read_admitted_settings_owned(paths, installation)?;
    let unchanged_original = previous.semantic.as_ref() == Some(settings);
    let basis = SettingsDocumentBasis {
        previous,
        candidate,
        unchanged_original,
        replacement_phase: SettingsReplacementPhase::Captured,
        byte_evidence: None,
    };
    assert!(basis.raw_capacity() <= SETTINGS_RAW_CAPACITY_RESERVATION);
    Ok(basis)
}
/// Readback of the retained original attempt. Observed candidate state does not
/// establish which actor replaced the file, nor any live playback application.
pub(crate) fn resolve_settings_basis(
    paths: &AppPaths,
    installation: &InstallationGuard,
    settings: &Settings,
    basis: &mut SettingsDocumentBasis,
) -> ConfirmedSave {
    resolve_settings_basis_using(paths, installation, settings, basis, &mut Vec::new())
}

fn resolve_settings_basis_using(
    paths: &AppPaths,
    installation: &InstallationGuard,
    settings: &Settings,
    basis: &mut SettingsDocumentBasis,
    scratch: &mut Vec<u8>,
) -> ConfirmedSave {
    use crate::eq_contract::SettingsByteEvidence as Evidence;
    let actual = match read_raw_settings_owned(paths, installation, scratch) {
        Ok(actual) => actual,
        Err(error) => {
            basis.byte_evidence = Some(Evidence::UncertainReadFailure);
            return ConfirmedSave::Uncertain(error);
        }
    };
    if basis.unchanged_original {
        return if basis.previous.raw_basis.matches(actual) {
            basis.byte_evidence = Some(Evidence::DurableUnchangedOriginal);
            ConfirmedSave::Durable
        } else {
            basis.byte_evidence = Some(Evidence::UncertainExternalDocument);
            ConfirmedSave::Uncertain(invalid(
                "Unchanged original settings bytes were not observed",
            ))
        };
    }
    if let Some(actual) = actual {
        match parse_settings(actual) {
            Ok(parsed) if actual == basis.candidate.as_slice() && parsed == *settings => {
                basis.byte_evidence = Some(Evidence::DurableCandidateObserved);
                return ConfirmedSave::Durable;
            }
            Ok(_) => (),
            Err(error) => {
                basis.byte_evidence = Some(Evidence::UncertainReadFailure);
                return ConfirmedSave::Uncertain(error);
            }
        }
    }
    if basis.previous.raw_basis.matches(actual) {
        basis.byte_evidence = Some(Evidence::PreviousObserved);
        if basis.replacement_acknowledged() {
            ConfirmedSave::Uncertain(io::Error::other(
                "Previous settings bytes conflict with the original successful replacement acknowledgment; outcome remains unresolved",
            ))
        } else {
            ConfirmedSave::Rejected(io::Error::other(
                "Previous settings bytes observed; desired durable state was not observed",
            ))
        }
    } else {
        basis.byte_evidence = Some(Evidence::UncertainExternalDocument);
        ConfirmedSave::Uncertain(io::Error::other(
            "Settings bytes match neither the exact candidate nor original basis; external document preserved",
        ))
    }
}
pub(crate) fn save_settings_basis(
    paths: &AppPaths,
    installation: &InstallationGuard,
    settings: &Settings,
    basis: &mut SettingsDocumentBasis,
) -> ConfirmedSave {
    if basis.replacement_phase != SettingsReplacementPhase::Captured {
        return ConfirmedSave::Uncertain(io::Error::other(
            "Original settings replacement phase is already resolved or attempted; replacement replay refused",
        ));
    }
    let mut replacement_attempted = false;
    let mut scratch = Vec::new();
    let write = (|| {
        validate_save_destination(paths)?;
        if basis.unchanged_original {
            let actual = read_raw_settings_owned(paths, installation, &mut scratch)?;
            if !basis.previous.raw_basis.matches(actual) {
                return Err(invalid(
                    "Settings destination changed before unchanged-original acknowledgment",
                ));
            }
            return Ok(());
        }
        atomic_save(
            paths,
            basis.candidate.as_slice(),
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
            |source, destination| {
                let actual = read_raw_settings_owned(paths, installation, &mut scratch)?;
                if !basis.previous.raw_basis.matches(actual) {
                    return Err(invalid(
                        "Settings destination bytes changed before replacement; file preserved",
                    ));
                }
                replacement_attempted = true;
                basis.replacement_phase = SettingsReplacementPhase::Attempted;
                replace_file(source, destination)
            },
        )
    })();
    if !replacement_attempted {
        basis.replacement_phase = SettingsReplacementPhase::NotAttempted;
    } else if write.is_ok() {
        basis.replacement_phase = SettingsReplacementPhase::Acknowledged;
    }
    match resolve_settings_basis_using(paths, installation, settings, basis, &mut scratch) {
        ConfirmedSave::Rejected(_) => match write {
            Err(error) => ConfirmedSave::Rejected(error),
            Ok(()) => ConfirmedSave::Uncertain(io::Error::other(
                "Settings replacement acknowledgment conflicts with previous-byte observation",
            )),
        },
        // A failed pre-replacement guard is a definite refusal; a third document
        // after an attempted write remains uncertain and is never overwritten.
        ConfirmedSave::Uncertain(_) if !replacement_attempted && write.is_err() => {
            ConfirmedSave::Rejected(write.unwrap_err())
        }
        ConfirmedSave::Uncertain(error) => ConfirmedSave::Uncertain(match write {
            Err(write_error) => io::Error::other(format!(
                "Settings replacement reported: {write_error}; readback unresolved: {error}"
            )),
            Ok(()) => error,
        }),
        resolved => resolved,
    }
}

/// Canonical-byte readback utility for callers holding canonical documents.
/// Parsed values cannot recover an original raw basis. The sole writer resolves
/// uncertainty only through its original retained SettingsDocumentBasis.
#[cfg(test)]
pub(crate) fn resolve_settings_readback(
    paths: &AppPaths,
    installation: &InstallationGuard,
    candidate: &Settings,
    previous: Option<&Settings>,
) -> ConfirmedSave {
    // Compatibility helper for canonical callers. Production recovery must use
    // its retained SettingsDocumentBasis; parsed values cannot recover old bytes.
    let result = (|| {
        let candidate_bytes = serialized_settings(candidate)?;
        let previous_bytes = previous.map(serialized_settings).transpose()?;
        let mut scratch = Vec::new();
        let actual = read_raw_settings_owned(paths, installation, &mut scratch)?;
        if let Some(actual) = actual {
            let parsed = parse_settings(actual)?;
            if actual == candidate_bytes && parsed == *candidate {
                return Ok(ConfirmedSave::Durable);
            }
        }
        if actual == previous_bytes.as_deref() {
            return Ok(ConfirmedSave::Rejected(io::Error::other(
                "Previous canonical settings bytes observed",
            )));
        }
        Ok(ConfirmedSave::Uncertain(invalid(
            "Settings bytes differ from canonical candidate/previous; retained raw basis required",
        )))
    })();
    result.unwrap_or_else(ConfirmedSave::Uncertain)
}

/// One-shot storage confirmation. The retained writer instead keeps its original
/// SettingsDocumentBasis so a later read-only check can resolve reply loss.
pub fn save_settings_confirmed(
    paths: &AppPaths,
    settings: &Settings,
    installation: &InstallationGuard,
) -> ConfirmedSave {
    let normalized = match settings.normalized() {
        Ok(settings) => settings,
        Err(error) => return ConfirmedSave::Rejected(error),
    };
    let settings = &normalized;
    let mut basis = match serialized_settings_shared(settings)
        .and_then(|candidate| prepare_settings_basis(paths, installation, settings, candidate))
    {
        Ok(basis) => basis,
        Err(error) => return ConfirmedSave::Rejected(error),
    };
    save_settings_basis(paths, installation, settings, &mut basis)
}

fn validate_save_destination(paths: &AppPaths) -> io::Result<()> {
    paths.ensure_directories()?;
    paths.validate_data_path(paths.settings_path())?;
    if let Ok(metadata) = fs::symlink_metadata(paths.settings_path())
        && !metadata.is_file()
    {
        return Err(invalid("Settings path is not a regular file"));
    }
    Ok(())
}

fn atomic_save(
    paths: &AppPaths,
    bytes: &[u8],
    write_and_sync: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    commit: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    validate_save_destination(paths)?;
    let (mut file, mut staging) = create_staging(paths)?;
    let write_result = write_and_sync(&mut file, bytes);
    drop(file);
    write_result?;
    // Recheck pre-existing redirection immediately before the atomic commit.
    paths.validate_data_path(&staging.path)?;
    paths.validate_data_path(paths.settings_path())?;
    commit(&staging.path, paths.settings_path())?;
    staging.committed = true;
    Ok(())
}

struct StagingFile {
    path: PathBuf,
    committed: bool,
}
impl Drop for StagingFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_staging(paths: &AppPaths) -> io::Result<(File, StagingFile)> {
    for _ in 0..32 {
        let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = paths
            .data_dir()
            .join(format!(".settings-{}-{sequence}.tmp", std::process::id()));
        paths.validate_data_path(&path)?;
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => {
                return Ok((
                    file,
                    StagingFile {
                        path,
                        committed: false,
                    },
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No available app-local settings staging filename",
    ))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_metadata_aliases_confirm_durable_and_preserve_semantic_noop_bytes() {
        let sandbox = crate::test_support::Sandbox::new("settings-normalized-candidate");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let mut candidate = Settings::default();
        candidate.metadata.artist[0].key = "artist".into();
        candidate.metadata.artist[1].key = "TP1".into();
        let normalized = candidate.metadata.normalized().unwrap();
        assert_ne!(candidate.metadata, normalized);
        assert!(matches!(
            save_settings_confirmed(&sandbox.paths, &candidate, &installation),
            ConfirmedSave::Durable
        ));
        assert_eq!(load_settings_owned(&sandbox.paths, &installation).unwrap().metadata, normalized);

        // Valid noncanonical bytes must survive an alias-only edit as well.
        let original = serde_json::to_vec(&candidate).unwrap();
        fs::write(sandbox.paths.settings_path(), &original).unwrap();
        save_settings_with(
            &sandbox.paths, &candidate, &installation,
            |_, _| panic!("semantic no-op must not write a staging document"),
            |_, _| panic!("semantic no-op must not replace original bytes"),
        ).unwrap();
        assert!(matches!(
            save_settings_confirmed(&sandbox.paths, &candidate, &installation),
            ConfirmedSave::Durable
        ));
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), original);
    }

    #[test]
    fn global_bypass_advances_only_document_and_preserves_profiles() {
        use crate::eq_contract::*;
        let initial = EqDocument::default();
        let enabled = initial
            .apply_document_operation(&ProcessingDocumentOperation {
                token: OperationToken::new(1).unwrap(),
                base_document_revision: initial.revision,
                action: ProcessingDocumentAction::SetBypassed(true),
            })
            .unwrap();
        assert!(enabled.processing_bypassed);
        assert_eq!(enabled.revision.get(), initial.revision.get() + 1);
        assert_eq!(enabled.profiles, initial.profiles);
        assert_eq!(enabled.active_profile_id, initial.active_profile_id);
        assert_eq!(enabled.next_profile_id, initial.next_profile_id);
        assert_eq!(enabled.next_point_id, initial.next_point_id);
        assert_eq!(
            enabled
                .apply_document_action(&ProcessingDocumentAction::SetBypassed(true))
                .unwrap(),
            enabled
        );
        assert!(
            enabled
                .apply_document_operation(&ProcessingDocumentOperation {
                    token: OperationToken::new(2).unwrap(),
                    base_document_revision: initial.revision,
                    action: ProcessingDocumentAction::SetBypassed(false)
                })
                .is_err()
        );
        let restored = enabled
            .apply_document_action(&ProcessingDocumentAction::SetBypassed(false))
            .unwrap();
        assert!(!restored.processing_bypassed);
        assert_eq!(restored.profiles, initial.profiles);
    }

    #[test]
    fn bypass_compatibility_is_missing_only_and_load_preserves_exact_bytes() {
        use crate::eq_contract::SettingsByteEvidence;
        let sandbox = crate::test_support::Sandbox::new("bypass-missing-only");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        sandbox.paths.ensure_directories().unwrap();
        let original = Settings::default();
        assert!(!original.eq.processing_bypassed);
        let mut legacy = serde_json::to_value(&original).unwrap();
        legacy["eq"]
            .as_object_mut()
            .unwrap()
            .remove("processing_bypassed");
        let bytes = serde_json::to_vec(&legacy).unwrap();
        fs::write(sandbox.paths.settings_path(), &bytes).unwrap();
        let admitted = read_admitted_settings_owned(&sandbox.paths, &installation).unwrap();
        assert_eq!(admitted.semantic.as_ref(), Some(&original));
        assert_eq!(
            admitted.compatibility,
            SettingsCompatibility::MissingBypassFalse
        );
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
        let candidate = serialized_settings_shared(&original).unwrap();
        let mut basis =
            prepare_settings_basis(&sandbox.paths, &installation, &original, candidate).unwrap();
        assert!(basis.unchanged_original());
        assert_ne!(basis.candidate_bytes(), bytes);
        assert!(matches!(
            save_settings_basis(&sandbox.paths, &installation, &original, &mut basis),
            ConfirmedSave::Durable
        ));
        assert_eq!(
            basis.byte_evidence,
            Some(SettingsByteEvidence::DurableUnchangedOriginal)
        );
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), bytes);

        for bad in [
            serde_json::Value::Null,
            serde_json::json!(0),
            serde_json::json!("false"),
        ] {
            let mut invalid_document = legacy.clone();
            invalid_document["eq"]["processing_bypassed"] = bad;
            let invalid_bytes = serde_json::to_vec(&invalid_document).unwrap();
            fs::write(sandbox.paths.settings_path(), &invalid_bytes).unwrap();
            assert!(load_settings_owned(&sandbox.paths, &installation).is_err());
            assert!(save_settings_owned(&sandbox.paths, &original, &installation).is_err());
            assert_eq!(
                fs::read(sandbox.paths.settings_path()).unwrap(),
                invalid_bytes
            );
        }
        let canonical = String::from_utf8(serialized_settings(&original).unwrap()).unwrap();
        let duplicate = canonical.replace(
            "\"processing_bypassed\": false",
            "\"processing_bypassed\": false, \"processing_bypassed\": true",
        );
        fs::write(sandbox.paths.settings_path(), duplicate.as_bytes()).unwrap();
        assert!(load_settings_owned(&sandbox.paths, &installation).is_err());
        assert_eq!(
            fs::read(sandbox.paths.settings_path()).unwrap(),
            duplicate.as_bytes()
        );
        legacy["eq"].as_object_mut().unwrap().remove("revision");
        fs::write(
            sandbox.paths.settings_path(),
            serde_json::to_vec(&legacy).unwrap(),
        )
        .unwrap();
        assert!(load_settings_owned(&sandbox.paths, &installation).is_err());
    }

    #[test]
    fn raw_attempt_classifies_candidate_previous_and_semantically_equal_third_bytes() {
        use crate::eq_contract::SettingsByteEvidence;
        let sandbox = crate::test_support::Sandbox::new("exact-settings-basis");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let previous = Settings::default();
        save_settings_owned(&sandbox.paths, &previous, &installation).unwrap();
        let old = fs::read(sandbox.paths.settings_path()).unwrap();
        let mut candidate = previous.clone();
        candidate.eq.processing_bypassed = true;
        let serialized = serialized_settings_shared(&candidate).unwrap();
        let shared_address = Arc::as_ptr(&serialized);
        let mut basis = prepare_settings_basis(
            &sandbox.paths,
            &installation,
            &candidate,
            serialized.clone(),
        )
        .unwrap();
        assert_eq!(Arc::as_ptr(&basis.candidate), shared_address);
        assert_eq!(basis.candidate.capacity(), basis.candidate.as_slice().len());
        assert!(basis.raw_capacity() <= SETTINGS_RAW_CAPACITY_RESERVATION);
        assert!(!basis.unchanged_original());
        let retained_capacity = basis.raw_capacity();
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Rejected(_)
        ));
        assert_eq!(
            basis.byte_evidence,
            Some(SettingsByteEvidence::PreviousObserved)
        );
        fs::write(sandbox.paths.settings_path(), serialized.as_slice()).unwrap();
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Durable
        ));
        assert_eq!(
            basis.byte_evidence,
            Some(SettingsByteEvidence::DurableCandidateObserved)
        );
        let third = serde_json::to_vec(&candidate).unwrap();
        assert_ne!(third, serialized.as_slice());
        fs::write(sandbox.paths.settings_path(), &third).unwrap();
        for _ in 0..3 {
            assert!(matches!(
                resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
                ConfirmedSave::Uncertain(_)
            ));
            assert_eq!(
                basis.byte_evidence,
                Some(SettingsByteEvidence::UncertainExternalDocument)
            );
            assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), third);
            assert_eq!(basis.raw_capacity(), retained_capacity);
        }
        fs::write(sandbox.paths.settings_path(), &old).unwrap();
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Rejected(_)
        ));
        // Same previous semantics in different bytes cannot authorize replacement.
        let third_previous = serde_json::to_vec(&previous).unwrap();
        fs::write(sandbox.paths.settings_path(), &third_previous).unwrap();
        assert!(matches!(
            save_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Rejected(_)
        ));
        assert_eq!(
            fs::read(sandbox.paths.settings_path()).unwrap(),
            third_previous
        );
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Uncertain(_)
        ));
    }

    #[test]
    fn raw_attempt_absence_invalid_and_overflow_remain_distinct() {
        let sandbox = crate::test_support::Sandbox::new("settings-raw-absence");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let candidate = Settings::default();
        let mut basis = prepare_settings_basis(
            &sandbox.paths,
            &installation,
            &candidate,
            serialized_settings_shared(&candidate).unwrap(),
        )
        .unwrap();
        assert!(matches!(basis.previous.raw_basis, RawSettingsBasis::Absent));
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Rejected(_)
        ));
        sandbox.paths.ensure_directories().unwrap();
        for bytes in [b"null".to_vec(), vec![b' '; MAX_SETTINGS_BYTES + 1]] {
            fs::write(sandbox.paths.settings_path(), &bytes).unwrap();
            assert!(matches!(
                resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
                ConfirmedSave::Uncertain(_)
            ));
            assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
            assert!(basis.raw_capacity() <= SETTINGS_RAW_CAPACITY_RESERVATION);
        }
    }

    #[test]
    fn successful_replacement_phase_survives_readback_conflict_and_refuses_replay() {
        use crate::eq_contract::SettingsByteEvidence;
        let sandbox = crate::test_support::Sandbox::new("settings-ack-conflict");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let previous = Settings::default();
        save_settings_owned(&sandbox.paths, &previous, &installation).unwrap();
        let old = fs::read(sandbox.paths.settings_path()).unwrap();
        let mut candidate = previous;
        candidate.eq.processing_bypassed = true;
        let mut basis = prepare_settings_basis(
            &sandbox.paths,
            &installation,
            &candidate,
            serialized_settings_shared(&candidate).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            save_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Durable
        ));
        assert!(basis.replacement_acknowledged());
        let desired = fs::read(sandbox.paths.settings_path()).unwrap();
        fs::write(sandbox.paths.settings_path(), &old).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
                ConfirmedSave::Uncertain(_)
            ));
            assert_eq!(
                basis.byte_evidence,
                Some(SettingsByteEvidence::PreviousObserved)
            );
            assert!(basis.replacement_acknowledged());
            assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), old);
        }
        assert!(matches!(
            save_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Uncertain(_)
        ));
        assert_eq!(
            fs::read(sandbox.paths.settings_path()).unwrap(),
            old,
            "Same attempt cannot replay replacement"
        );
        fs::write(sandbox.paths.settings_path(), &desired).unwrap();
        assert!(matches!(
            resolve_settings_basis(&sandbox.paths, &installation, &candidate, &mut basis),
            ConfirmedSave::Durable
        ));
        assert_eq!(
            basis.byte_evidence,
            Some(SettingsByteEvidence::DurableCandidateObserved)
        );
    }

    #[test]
    fn collection_playback_preferences_current_roundtrip_and_strict_refusal() {
        let sandbox = crate::test_support::Sandbox::new("collection-preferences-format");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let mut document = load_settings_owned(&sandbox.paths, &installation).unwrap();
        assert_eq!(document.playback, PlaybackPreferences::default());
        assert!(!document.playback.launch_autoplay);
        assert_eq!(document.playback.repeat_mode, RepeatMode::Off);
        for mode in [RepeatMode::Off, RepeatMode::Queue, RepeatMode::One] {
            document.playback.repeat_mode = mode;
            document.playback.launch_autoplay = mode != RepeatMode::Off;
            save_settings_owned(&sandbox.paths, &document, &installation).unwrap();
            assert_eq!(
                load_settings_owned(&sandbox.paths, &installation).unwrap(),
                document
            );
        }
        let valid = serde_json::to_value(&document).unwrap();
        let mut invalid_documents = Vec::new();
        let mut previous = valid.clone();
        previous["schema_version"] = 5.into();
        previous.as_object_mut().unwrap().remove("playback");
        invalid_documents.push(previous);
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("playback");
        invalid_documents.push(missing);
        for field in ["revision", "repeat_mode", "launch_autoplay"] {
            let mut value = valid.clone();
            value["playback"].as_object_mut().unwrap().remove(field);
            invalid_documents.push(value);
        }
        for (field, bad) in [
            ("revision", serde_json::json!(0)),
            ("repeat_mode", serde_json::json!("all")),
            ("launch_autoplay", serde_json::json!(1)),
            ("extra", serde_json::json!(false)),
        ] {
            let mut value = valid.clone();
            value["playback"][field] = bad;
            invalid_documents.push(value);
        }
        for invalid_document in invalid_documents {
            let bytes = serde_json::to_vec(&invalid_document).unwrap();
            fs::write(sandbox.paths.settings_path(), &bytes).unwrap();
            assert!(load_settings_owned(&sandbox.paths, &installation).is_err());
            assert!(save_settings_owned(&sandbox.paths, &document, &installation).is_err());
            assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
        }
        assert!(
            PlaybackPreferences {
                revision: u64::MAX,
                ..PlaybackPreferences::default()
            }
            .saved_after(PlaybackPreferences {
                revision: u64::MAX,
                ..PlaybackPreferences::default()
            })
            .is_err()
        );
    }

    #[test]
    fn eq_settings_commit_error_after_replacement_and_denied_readback_are_distinct() {
        let sandbox = crate::test_support::Sandbox::new("eq-ambiguous-commit");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let previous = Settings::default();
        save_settings_owned(&sandbox.paths, &previous, &installation).unwrap();
        let candidate = Settings {
            volume_percent: 63,
            ..previous.clone()
        };
        let result = save_settings_with(
            &sandbox.paths,
            &candidate,
            &installation,
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
            |source, destination| {
                replace_file(source, destination)?;
                Err(io::Error::other("Injected lost commit acknowledgment"))
            },
        );
        assert!(result.is_err());
        assert!(matches!(
            resolve_settings_readback(&sandbox.paths, &installation, &candidate, Some(&previous)),
            ConfirmedSave::Durable
        ));
        let bytes = fs::read(sandbox.paths.settings_path()).unwrap();
        let changed = Settings {
            volume_percent: 64,
            ..candidate.clone()
        };
        let result = save_settings_with(
            &sandbox.paths,
            &changed,
            &installation,
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
            |_, _| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Injected denied replacement",
                ))
            },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
        assert!(matches!(
            resolve_settings_readback(&sandbox.paths, &installation, &changed, Some(&candidate)),
            ConfirmedSave::Rejected(_)
        ));
    }

    #[test]
    fn unchanged_current_settings_keep_bytes_without_writer_or_commit() {
        let sandbox = crate::test_support::Sandbox::new("settings-noop");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let legacy = serde_json::to_vec_pretty(&Settings::default()).unwrap();
        fs::write(sandbox.paths.settings_path(), &legacy).unwrap();
        let settings = Settings::default();
        let writes = std::cell::Cell::new(0);
        let commits = std::cell::Cell::new(0);
        save_settings_with(
            &sandbox.paths,
            &settings,
            &installation,
            |_, _| {
                writes.set(writes.get() + 1);
                Err(io::Error::other("unexpected write"))
            },
            |_, _| {
                commits.set(commits.get() + 1);
                Err(io::Error::other("unexpected commit"))
            },
        )
        .unwrap();
        assert_eq!((writes.get(), commits.get()), (0, 0));
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), legacy);
        assert_eq!(fs::read_dir(sandbox.paths.data_dir()).unwrap().count(), 4);
    }

    #[test]
    fn missing_default_and_changed_settings_call_writer_and_commit() {
        let sandbox = crate::test_support::Sandbox::new("settings-needed-write");
        let installation = InstallationGuard::acquire(&sandbox.paths).unwrap();
        let writes = std::cell::Cell::new(0);
        let commits = std::cell::Cell::new(0);
        for settings in [
            Settings::default(),
            Settings {
                volume_percent: 67,
                ..Settings::default()
            },
        ] {
            save_settings_with(
                &sandbox.paths,
                &settings,
                &installation,
                |file, bytes| {
                    writes.set(writes.get() + 1);
                    file.write_all(bytes)?;
                    file.sync_all()
                },
                |source, destination| {
                    commits.set(commits.get() + 1);
                    replace_file(source, destination)
                },
            )
            .unwrap();
            assert_eq!(
                load_settings_owned(&sandbox.paths, &installation).unwrap(),
                settings
            );
        }
        assert_eq!((writes.get(), commits.get()), (2, 2));
    }

    #[test]
    fn partial_write_and_commit_failure_preserve_old_bytes() {
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "settings-fault-{}-{}",
                std::process::id(),
                STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let executable = root.join("Kouphonic.exe");
        fs::write(&executable, b"test executable").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        paths.ensure_directories().unwrap();
        let old = b"existing bytes must survive";
        fs::write(paths.settings_path(), old).unwrap();
        let error = atomic_save(
            &paths,
            b"new data",
            |file, bytes| {
                file.write_all(&bytes[..3])?;
                Err(io::Error::other("Injected partial write"))
            },
            replace_file,
        )
        .unwrap_err();
        assert!(error.to_string().contains("Injected"));
        assert_eq!(fs::read(paths.settings_path()).unwrap(), old);
        let error = atomic_save(
            &paths,
            b"new data",
            |file, bytes| {
                file.write_all(bytes)?;
                Err(io::Error::other("Injected sync failure"))
            },
            replace_file,
        )
        .unwrap_err();
        assert!(error.to_string().contains("sync failure"));
        assert_eq!(fs::read(paths.settings_path()).unwrap(), old);
        let error = atomic_save(
            &paths,
            b"new data",
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
            |_, _| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Injected denied atomic commit",
                ))
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(paths.settings_path()).unwrap(), old);
        assert_eq!(
            fs::read_dir(paths.data_dir())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".settings-"))
                .count(),
            0
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod workspace_settings_tests {
    use super::*;
    #[test]
    fn workspace_settings_threshold_boundaries_and_invalid_pairs() {
        let p = WorkspaceSettings::default();
        assert_eq!(p.mode(1050.0, 1050.0 / 1.1), 1);
        assert_eq!(p.mode(1049.0, 500.0), 0);
        assert_eq!(p.mode(1050.0, 1000.0), 0);
        assert_eq!(p.mode(1350.0, 750.0), 1); // Wide comparison is strict.
        assert_eq!(p.mode(1350.0, 749.99), 2);
        assert_eq!(p.mode(1349.0, 500.0), 1);
        for bad in [f64::NAN, f64::INFINITY, 0.49, 3.96] {
            let mut s = p;
            s.landscape_aspect = bad;
            assert!(s.validate().is_err());
        }
        for bad in [0, 639, 3000, u32::MAX] {
            let mut s = p;
            s.landscape_width = bad;
            assert!(s.validate().is_err());
        }
        let mut s = p;
        s.wide_aspect = s.landscape_aspect;
        assert!(s.validate().is_err());
        s = p;
        s.wide_width = s.landscape_width;
        assert!(s.validate().is_err());
    }
    #[test]
    fn workspace_settings_all_splitters_clamp_order_and_round_trip() {
        for index in 0..14 {
            let mut s = Settings::default();
            assert!(s.presentation.workspace.set_ratio(index, -10.0));
            assert!(
                s.validate().is_ok(),
                "{index}: {:?}",
                s.presentation.workspace
            );
            assert!(s.presentation.workspace.set_ratio(index, 10.0));
            assert!(
                s.validate().is_ok(),
                "{index}: {:?}",
                s.presentation.workspace
            );
            let bytes = serde_json::to_vec(&s).unwrap();
            assert_eq!(serde_json::from_slice::<Settings>(&bytes).unwrap(), s);
            let previous = s.presentation.workspace;
            assert!(!s.presentation.workspace.set_ratio(index, f64::NAN));
            assert_eq!(s.presentation.workspace, previous);
        }
        for index in 0..13 {
            let mut s = Settings::default();
            s.presentation.workspace.ratios[index] = f64::INFINITY;
            assert!(s.validate().is_err());
        }
        let mut s = Settings::default();
        s.presentation.workspace.ratios[11] = 0.4;
        assert!(s.validate().is_err());
        s = Settings::default();
        s.presentation.workspace.expanded_right_ratio = Some(0.9);
        assert!(s.validate().is_err());
    }
    #[test]
    fn workspace_settings_fonts_ranges_and_exact_owner_defaults() {
        let p = PresentationSettings::default();
        assert_eq!(
            p.fonts,
            FontSettings {
                large: 20,
                regular: 14,
                sidebar: 14,
                current_lyric: 22,
                other_lyrics: 18
            }
        );
        assert_eq!(
            p.workspace.ratios,
            [
                0.6, 0.45, 0.5, 0.35, 0.7, 0.6, 0.35, 0.35, 0.65, 0.6, 0.35, 0.65, 0.8
            ]
        );
        for value in [10, 40] {
            let mut f = p.fonts;
            f.large = value;
            f.regular = value;
            f.sidebar = value;
            assert!(f.validate().is_ok());
        }
        // Both lyric ranges are inclusive, subject to strict current > other.
        for (current, other) in [(13, 12), (64, 63), (64, 12)] {
            let mut f = p.fonts;
            f.current_lyric = current;
            f.other_lyrics = other;
            assert!(f.validate().is_ok());
        }
        for value in [12, 29, 64] {
            let mut f = p.fonts;
            f.current_lyric = value;
            f.other_lyrics = value;
            assert!(f.validate().is_err());
        }
        let mut reversed = p.fonts;
        reversed.current_lyric = 12;
        reversed.other_lyrics = 64;
        assert!(reversed.validate().is_err());
        for value in [0, 9, 41, u16::MAX] {
            let mut f = p.fonts;
            f.regular = value;
            assert!(f.validate().is_err());
        }
        for value in [11, 65] {
            let mut f = p.fonts;
            f.current_lyric = value;
            f.other_lyrics = 12;
            assert!(f.validate().is_err());
            let mut f = p.fonts;
            f.current_lyric = 64;
            f.other_lyrics = value;
            assert!(f.validate().is_err());
        }
    }
}
