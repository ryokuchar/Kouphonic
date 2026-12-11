//! Optional, installation-local thumbnail storage. One artwork worker owns all
//! I/O; this is never publication authority. Unknown storage is preserved.
use super::{ARTWORK_FORMAT_POLICY, SourceObservation};
use crate::storage::AppPaths;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub const DISK_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
/// Retained path/control/status allowance, separate from the 48MiB pixel job.
pub const METADATA_BYTES: usize = 64 * 1024;
const HEADER: usize = 192;
const STATE: usize = 160;
const MAX_PIXELS_BYTES: usize = 256 * 256 * 4;
const OVERHEAD: u64 = (2 * STATE + HEADER + MAX_PIXELS_BYTES) as u64;
const MAGIC: &[u8; 8] = b"KPTMB001";
const STATE_MAGIC: &[u8; 8] = b"KPTMS001";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub enabled: bool,
    pub maximum_edge: u16,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            maximum_edge: 256,
        }
    }
}
impl Preferences {
    pub fn validate(self) -> io::Result<()> {
        if !(32..=256).contains(&self.maximum_edge) {
            return Err(invalid("Thumbnail edge must be 32–256 pixels"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub bytes: Option<u64>,
    pub entries: usize,
    pub hits: u64,
    pub writes: u64,
    pub message: Option<String>,
    pub clear_completed: u64,
    pub clear_result: Option<Result<(), String>>,
}
#[derive(Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
/// Fixed metadata plus one directory entry at a time; no whole-cache index.
#[derive(Debug)]
pub struct Cache {
    paths: Option<AppPaths>,
    directory: PathBuf,
    database_key: Vec<u8>,
    epoch: u64,
    healthy: bool,
    generation: u64,
    preferences: Preferences,
    status: Status,
    reservation: Option<super::CopyReservation>,
    installation: Option<std::sync::Arc<crate::ownership::InstallationGuard>>,
    expected_state: Option<[u8; STATE]>,
    needs_checkpoint: bool,
}
impl Cache {
    /// Run off UI/SQL/render threads, with the installation guard still owned.
    pub fn open(paths: AppPaths, preferences: Preferences, generation: u64) -> Self {
        let paths = (paths.root().as_os_str().as_encoded_bytes().len() <= 512).then_some(paths);
        let directory = paths
            .as_ref()
            .map(|p| p.cache_dir().join("thumbnails"))
            .unwrap_or_default();
        let mut cache = Self {
            directory,
            paths,
            database_key: Vec::new(),
            epoch: 0,
            healthy: false,
            generation,
            preferences,
            status: Status::default(),
            reservation: None,
            installation: None,
            expected_state: None,
            needs_checkpoint: true,
        };
        if cache.paths.is_none() {
            cache.fail(invalid("Thumbnail installation path exceeds its bounded metadata allowance; disk cache bypassed"));
            return cache;
        }
        if let Err(e) = cache.admit() {
            cache.fail(e);
        }
        cache
    }
    pub fn unavailable(preferences: Preferences, generation: u64, message: &str) -> Self {
        let mut cache = Self {
            paths: None,
            directory: PathBuf::new(),
            database_key: Vec::new(),
            epoch: 0,
            healthy: false,
            generation,
            preferences,
            status: Status::default(),
            reservation: None,
            installation: None,
            expected_state: None,
            needs_checkpoint: true,
        };
        cache.fail(invalid(message));
        cache
    }
    fn admit(&mut self) -> io::Result<()> {
        self.preferences.validate()?;
        self.paths()?.validate_data_path(&self.directory)?;
        match fs::create_dir(&self.directory) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        self.paths()?.validate_data_path(&self.directory)?;
        if !fs::symlink_metadata(&self.directory)?.is_dir() {
            return Err(invalid("Thumbnail storage is not a directory; preserved"));
        }
        self.database_key = crate::import_source::identify(self.paths()?.database_path())?.path_key;
        if self.database_key.len() > 128 {
            return Err(invalid("Thumbnail database identity exceeds limit"));
        }
        let state_path = self.path("state.v1")?;
        let prior = match File::open(&state_path) {
            Ok(mut f) => {
                if f.metadata()?.len() != STATE as u64 {
                    return Err(invalid("Incompatible thumbnail state; preserved"));
                }
                let mut b = [0; STATE];
                f.read_exact(&mut b)?;
                if &b[..8] != STATE_MAGIC
                    || hash(&b[..152]) != u64_at(&b, 152)
                    || b[17] > 128
                    || b[16] > 1
                    || !(1..=ARTWORK_FORMAT_POLICY).contains(&b[18])
                    || b[19..24].iter().any(|v| *v != 0)
                    || b[24 + b[17] as usize..152].iter().any(|v| *v != 0)
                {
                    return Err(invalid("Invalid thumbnail state; preserved"));
                }
                Some(b)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        self.needs_checkpoint = prior.as_ref().is_some_and(|b| b[16] == 1);
        // Do not claim an existing directory when its ownership record is absent.
        if prior.is_none() && fs::read_dir(&self.directory)?.next().is_some() {
            return Err(invalid("Unrecognized thumbnail storage; preserved"));
        }
        self.epoch = prior.as_ref().map_or(1, |b| u64_at(b, 8));
        let reusable = prior.as_ref().is_some_and(|b| {
            b[16] == 1
                && b[18] == ARTWORK_FORMAT_POLICY
                && b[24..24 + b[17] as usize] == self.database_key
        });
        if prior.is_some() && !reusable {
            self.epoch = self
                .epoch
                .checked_add(1)
                .ok_or_else(|| invalid("Thumbnail epoch exhausted"))?;
        }
        self.expected_state = prior;
        // Inventory admission is read-only, before replacing any ownership state.
        self.scan(false, &AtomicBool::new(false))?;
        if self.status.bytes.unwrap_or(DISK_BYTES) > DISK_BYTES - OVERHEAD {
            return Err(invalid(
                "Thumbnail cache exceeds its admission limit; preserved",
            ));
        }
        // Durable dirty marker precedes every lookup, cleanup and successor write.
        self.persist_state(false)?;
        self.needs_checkpoint = false;
        self.healthy = true;
        self.scan(false, &AtomicBool::new(false))?;
        self.remove_staging()?;
        if !reusable && prior.is_some() {
            self.remove_entries(&AtomicBool::new(false))?;
        }
        self.scan(false, &AtomicBool::new(false))?;
        // A pre-existing over-budget cache is preserved and bypassed.
        if self.status.entries > MAX_ENTRIES
            || self.status.bytes.unwrap_or(DISK_BYTES) > DISK_BYTES - OVERHEAD
        {
            return Err(invalid(
                "Thumbnail cache exceeds its admission limit; preserved",
            ));
        }
        Ok(())
    }
    fn paths(&self) -> io::Result<&AppPaths> {
        self.paths
            .as_ref()
            .ok_or_else(|| invalid("Thumbnail cache paths were not admitted"))
    }
    fn path(&self, name: &str) -> io::Result<PathBuf> {
        let p = self.directory.join(name);
        self.paths()?.validate_data_path(&p)?;
        Ok(p)
    }
    fn persist_state(&mut self, clean: bool) -> io::Result<()> {
        let state_path = self.path("state.v1")?;
        match (&self.expected_state, File::open(&state_path)) {
            (None, Err(e)) if e.kind() == io::ErrorKind::NotFound => (),
            (Some(expected), Ok(mut file)) => {
                let mut actual = [0; STATE];
                if file.metadata()?.len() != STATE as u64 {
                    return Err(invalid("Thumbnail state changed; preserved"));
                }
                file.read_exact(&mut actual)?;
                if actual != *expected {
                    return Err(invalid("Thumbnail state changed; preserved"));
                }
            }
            (_, Err(e)) => return Err(e),
            (None, Ok(_)) => return Err(invalid("Thumbnail state appeared; preserved")),
        }
        let mut b = [0u8; STATE];
        b[..8].copy_from_slice(STATE_MAGIC);
        b[8..16].copy_from_slice(&self.epoch.to_le_bytes());
        b[16] = u8::from(clean);
        b[17] = self.database_key.len() as u8;
        b[18] = ARTWORK_FORMAT_POLICY;
        b[24..24 + self.database_key.len()].copy_from_slice(&self.database_key);
        let digest = hash(&b[..152]);
        b[152..].copy_from_slice(&digest.to_le_bytes());
        let stage = self.path("state.stage")?;
        // Only a validated ownership record permits removing its interrupted stage.
        if stage.exists() {
            self.validate_staging("state.stage")?;
            fs::remove_file(&stage)?;
        }
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)?;
        f.write_all(&b)?;
        f.sync_all()?;
        drop(f);
        crate::platform::replace_file(&stage, &state_path)?;
        self.expected_state = Some(b);
        Ok(())
    }
    fn fail(&mut self, e: io::Error) {
        self.healthy = false;
        self.status.bytes = None;
        self.status.message = Some(
            format!("Thumbnail cache unavailable: {e}")
                .chars()
                .take(1024)
                .collect(),
        );
    }
    pub fn status(&self) -> Status {
        self.status.clone()
    }
    pub fn needs_checkpoint(&self) -> bool {
        self.needs_checkpoint
    }
    pub fn checkpoint_result(&mut self, result: Result<(), std::sync::Arc<str>>) {
        self.needs_checkpoint = false; // retain one original attempt; never replay it
        let prior = self.status.message.take().unwrap_or_default();
        let suffix=match result {
            Ok(())=>" Old thumbnail revisions were durably invalidated on the SQL owner; normal artwork loading remains active.".to_string(),
            Err(error)=>format!(" Restart invalidation is unresolved because the independent SQL checkpoint also failed: {error}. Existing bytes were preserved; normal artwork loading remains active."),
        };
        self.status.message = Some(format!("{prior}{suffix}").chars().take(2048).collect());
    }
    pub fn retain_reservation(&mut self, reservation: super::CopyReservation) {
        self.reservation = Some(reservation);
    }
    pub fn retain_installation(
        &mut self,
        installation: std::sync::Arc<crate::ownership::InstallationGuard>,
    ) {
        self.installation = Some(installation);
    }
    pub fn preferences(&self) -> Preferences {
        self.preferences
    }
    pub fn namespace(&self) -> u64 { self.epoch }
    pub fn available(&self) -> bool {
        self.healthy && self.preferences.enabled
    }
    pub fn set_preferences(&mut self, value: Preferences, cancel: &AtomicBool) {
        if value == self.preferences {
            return;
        }
        if let Err(e) = value.validate() {
            self.fail(e);
            return;
        }
        // Changing edge changes the persisted namespace before any successor use.
        if value.maximum_edge != self.preferences.maximum_edge {
            self.advance(cancel);
        }
        self.preferences = value;
    }
    pub fn generation(&mut self, generation: u64, cancel: &AtomicBool) {
        if self.generation != generation {
            match self.try_advance(cancel) {
                Ok(()) => self.generation = generation,
                // The next live request or seal still owes this transition.
                Err(error) if error.kind() == io::ErrorKind::Interrupted
                    && cancel.load(Ordering::Acquire) => {}
                Err(error) => self.fail(error),
            }
        }
    }
    fn advance(&mut self, cancel: &AtomicBool) {
        if let Err(e) = self.try_advance(cancel) {
            self.fail(e);
        }
    }
    /// Live work records failures in Status; retirement must return the original
    /// I/O error because no later UI status projection will consume that record.
    fn try_advance(&mut self, cancel: &AtomicBool) -> io::Result<()> {
        if !self.healthy {
            return Ok(());
        }
        check_cancel(cancel)?;
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| invalid("Thumbnail epoch exhausted"))?;
        self.persist_state(false)?;
        self.remove_entries(cancel)?;
        self.scan(false, cancel)?;
        Ok(())
    }
    /// Serialized with every write on the original artwork worker. The durable
    /// epoch is advanced even for a partial deletion, and no old write can follow.
    pub fn clear(&mut self, serial: u64, cancel: &AtomicBool) {
        // An explicit retry may recover previously denied, recognized storage.
        // Admission still preserves foreign/future/over-limit bytes unchanged.
        if !self.healthy
            && self.paths.is_some()
            && let Err(e) = self.admit()
        {
            self.fail(e);
        }
        self.status.clear_result = Some(if self.healthy {
            self.advance(cancel);
            if self.healthy {
                self.status.message = None;
                Ok(())
            } else {
                Err(self.status.message.clone().unwrap_or_else(|| {
                    "Thumbnail deletion did not complete.".into()
                }))
            }
        } else {
            Err("Cached thumbnails were not deleted: storage is unavailable or unrecognized; existing files preserved.".into())
        });
        self.status.clear_completed = serial;
    }
    pub fn refresh_size(&mut self, cancel: &AtomicBool) {
        if !self.healthy {
            return;
        }
        if let Err(e) = self.scan(false, cancel) {
            self.status.bytes = None;
            self.fail(e);
        }
    }
    fn name(&self, source: &SourceObservation, edge: u32, revision: u64) -> String {
        let h = self.header(source, edge, revision, 0, 0, &[]);
        format!("e{:016x}-{:016x}.rgba", self.epoch, hash(&h[..176]))
    }
    fn header(
        &self,
        source: &SourceObservation,
        edge: u32,
        revision: u64,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> [u8; HEADER] {
        let mut b = [0; HEADER];
        b[..8].copy_from_slice(MAGIC);
        b[8] = ARTWORK_FORMAT_POLICY;
        b[9] = source.object_key.len() as u8;
        b[10..12].copy_from_slice(&(edge as u16).to_le_bytes());
        b[12..14].copy_from_slice(&(width as u16).to_le_bytes());
        b[14..16].copy_from_slice(&(height as u16).to_le_bytes());
        b[16..24].copy_from_slice(&self.epoch.to_le_bytes());
        b[24..32].copy_from_slice(&revision.to_le_bytes());
        b[32..40].copy_from_slice(&source.size.to_le_bytes());
        b[40..48].copy_from_slice(&source.mtime_ns.to_le_bytes());
        b[48..48 + source.object_key.len()].copy_from_slice(&source.object_key);
        b[176..184].copy_from_slice(&hash(pixels).to_le_bytes());
        let digest = hash(&b[..184]);
        b[184..].copy_from_slice(&digest.to_le_bytes());
        b
    }
    /// Caller reserves scratch before opening this entry. Maximum payload 256KiB.
    pub fn read(
        &mut self,
        source: &SourceObservation,
        edge: u32,
        revision: u64,
        cancel: &AtomicBool,
    ) -> Option<Pixels> {
        if !self.available() || source.object_key.len() > 128 {
            return None;
        }
        let result = (|| -> io::Result<Option<Pixels>> {
            check_cancel(cancel)?;
            let path = self.path(&self.name(source, edge, revision))?;
            let mut f = match File::open(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
            let n = f.metadata()?.len();
            if n < HEADER as u64 || n > (HEADER + MAX_PIXELS_BYTES) as u64 {
                return Err(invalid("Invalid thumbnail extent; preserved"));
            }
            let mut b = [0; HEADER];
            f.read_exact(&mut b)?;
            let width = u16::from_le_bytes([b[12], b[13]]) as u32;
            let height = u16::from_le_bytes([b[14], b[15]]) as u32;
            if width == 0
                || height == 0
                || width > edge
                || height > edge
                || u64::from(width) * u64::from(height) * 4 + HEADER as u64 != n
            {
                return Err(invalid("Invalid thumbnail dimensions; preserved"));
            }
            let mut expected = self.header(source, edge, revision, width, height, &[]);
            expected[176..].copy_from_slice(&b[176..]);
            if b != expected || hash(&b[..184]) != u64_at(&b, 184) {
                return Err(invalid("Thumbnail identity/integrity mismatch; preserved"));
            }
            let mut rgba = vec![0; (n - HEADER as u64) as usize];
            for chunk in rgba.chunks_mut(16 * 1024) {
                check_cancel(cancel)?;
                f.read_exact(chunk)?;
            }
            if hash(&rgba) != u64_at(&b, 176) {
                return Err(invalid("Thumbnail pixel checksum mismatch; preserved"));
            }
            check_cancel(cancel)?;
            Ok(Some(Pixels {
                width,
                height,
                rgba,
            }))
        })();
        match result {
            Ok(Some(p)) => {
                self.status.hits = self.status.hits.saturating_add(1);
                Some(p)
            }
            Ok(None) => None,
            Err(e) => {
                if e.kind() != io::ErrorKind::Interrupted {
                    self.fail(e);
                }
                None
            }
        }
    }
    pub fn write(
        &mut self,
        source: &SourceObservation,
        edge: u32,
        revision: u64,
        pixels: &Pixels,
        cancel: &AtomicBool,
    ) -> bool {
        self.write_inner(source, edge, revision, pixels, cancel, true)
    }
    /// Speculation must not displace foreground cache entries. This uses the
    /// same serialized staging owner and quota, without a pressure inventory.
    pub fn write_background(&mut self, source: &SourceObservation, edge: u32,
        revision: u64, pixels: &Pixels, cancel: &AtomicBool) -> bool {
        let n = (HEADER + pixels.rgba.len()) as u64;
        if !self.has_room(n) { return false; }
        self.write_inner(source, edge, revision, pixels, cancel, false)
    }
    pub fn background_room(&self) -> bool { self.has_room((HEADER + MAX_PIXELS_BYTES) as u64) }
    pub fn background_message(&mut self, message: String) { self.status.message = Some(message); }
    fn has_room(&self, bytes: u64) -> bool {
        self.available() && self.status.entries < MAX_ENTRIES
            && self.status.bytes.and_then(|n| n.checked_add(bytes))
                .is_some_and(|n| n <= DISK_BYTES - OVERHEAD)
    }
    fn write_inner(&mut self, source: &SourceObservation, edge: u32, revision: u64,
        pixels: &Pixels, cancel: &AtomicBool, evict: bool) -> bool {
        if !self.available() || source.object_key.len() > 128 {
            return false;
        }
        let result = (|| {
            check_cancel(cancel)?;
            if edge > 256
                || pixels.width == 0
                || pixels.height == 0
                || pixels.width > edge
                || pixels.height > edge
                || pixels.rgba.len() != pixels.width as usize * pixels.height as usize * 4
            {
                return Err(invalid("Invalid thumbnail write"));
            }
            let destination = self.path(&self.name(source, edge, revision))?;
            // A digest collision is a safe read miss, never replacement authority.
            if destination.exists() {
                return Ok(false);
            }
            let n = (HEADER + pixels.rgba.len()) as u64;
            if evict && (self.status.entries >= MAX_ENTRIES
                || self.status.bytes.unwrap_or(DISK_BYTES) + n > DISK_BYTES - OVERHEAD
            ) {
                // One inventory and at most sixteen validated removals per miss.
                // If that cannot make room, skip persistence for this image.
                for (name, _) in self.scan(true, cancel)? {
                    if self.status.entries < MAX_ENTRIES
                        && self.status.bytes.unwrap_or(DISK_BYTES) + n <= DISK_BYTES - OVERHEAD
                    {
                        break;
                    }
                    check_cancel(cancel)?;
                    let path = self.path(&name)?;
                    let bytes = self.validate_entry(&path)?;
                    fs::remove_file(path)?;
                    self.status.entries -= 1;
                    self.status.bytes = self.status.bytes.and_then(|b| b.checked_sub(bytes));
                }
            }
            if self.status.entries >= MAX_ENTRIES
                || self.status.bytes.unwrap_or(DISK_BYTES) + n > DISK_BYTES - OVERHEAD
            {
                return Ok(false);
            }
            let stage = self.path("entry.stage")?;
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stage)?;
            f.write_all(&self.header(
                source,
                edge,
                revision,
                pixels.width,
                pixels.height,
                &pixels.rgba,
            ))?;
            for chunk in pixels.rgba.chunks(16 * 1024) {
                check_cancel(cancel)?;
                f.write_all(chunk)?;
            }
            f.sync_all()?;
            drop(f);
            check_cancel(cancel)?;
            crate::platform::replace_file(&stage, &destination)?;
            self.status.writes = self.status.writes.saturating_add(1);
            self.status.entries += 1;
            self.status.bytes = self.status.bytes.and_then(|bytes| bytes.checked_add(n));
            Ok(true)
        })();
        match result {
            Ok(written) => written,
            Err(e) => {
                if e.kind() == io::ErrorKind::Interrupted {
                    let _ = self.remove_staging();
                } else {
                    self.fail(e);
                }
                false
            }
        }
    }
    fn remove_staging(&self) -> io::Result<()> {
        for name in ["state.stage", "entry.stage"] {
            let path = self.path(name)?;
            match self
                .validate_staging(name)
                .and_then(|_| fs::remove_file(path))
            {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    fn remove_entries(&mut self, cancel: &AtomicBool) -> io::Result<()> {
        let mut failure = None;
        for (i, entry) in fs::read_dir(&self.directory)?.enumerate() {
            check_cancel(cancel)?;
            if i >= MAX_ENTRIES + 3 {
                return Err(invalid(
                    "Thumbnail directory entry limit exceeded; remainder preserved",
                ));
            }
            let entry = entry?;
            if !is_entry(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            if let Err(e) = self
                .validate_entry(&path)
                .and_then(|_| fs::remove_file(&path))
            {
                failure = Some(e);
            }
        }
        self.remove_staging()?;
        // Even partial failure retains an honest actual-size observation.
        let scan = self.scan(false, cancel);
        if let Some(e) = failure {
            return Err(io::Error::new(
                e.kind(),
                format!("Thumbnail deletion incomplete: {e}"),
            ));
        }
        scan.map(|_| ())
            .map_err(|e| io::Error::new(e.kind(), format!("Thumbnail deletion incomplete: {e}")))
    }
    /// Only complete known staging headers establish ownership. An interrupted
    /// header too short to prove its format is preserved and caching is bypassed.
    fn validate_staging(&self, name: &str) -> io::Result<()> {
        let path = self.path(name)?;
        let mut file = File::open(path)?;
        let n = file.metadata()?.len();
        if name == "state.stage" {
            if n != STATE as u64 {
                return Err(invalid(
                    "Unrecognized partial thumbnail state stage; preserved",
                ));
            }
            let mut b = [0; STATE];
            file.read_exact(&mut b)?;
            if &b[..8] != STATE_MAGIC
                || hash(&b[..152]) != u64_at(&b, 152)
                || b[16] > 1
                || b[17] > 128
                || !(1..=ARTWORK_FORMAT_POLICY).contains(&b[18])
                || b[19..24].iter().any(|v| *v != 0)
                || b[24 + b[17] as usize..152].iter().any(|v| *v != 0)
            {
                return Err(invalid("Unrecognized thumbnail state stage; preserved"));
            }
        } else {
            if n < HEADER as u64 || n > (HEADER + MAX_PIXELS_BYTES) as u64 {
                return Err(invalid(
                    "Unrecognized partial thumbnail pixel stage; preserved",
                ));
            }
            let mut b = [0; HEADER];
            file.read_exact(&mut b)?;
            let edge = u16::from_le_bytes([b[10], b[11]]) as u64;
            let width = u16::from_le_bytes([b[12], b[13]]) as u64;
            let height = u16::from_le_bytes([b[14], b[15]]) as u64;
            if &b[..8] != MAGIC
                || hash(&b[..184]) != u64_at(&b, 184)
                || b[9] > 128
                || b[48 + b[9] as usize..176].iter().any(|v| *v != 0)
                || !(1..=ARTWORK_FORMAT_POLICY).contains(&b[8])
                || !(32..=256).contains(&edge)
                || width == 0
                || height == 0
                || width > edge
                || height > edge
                || n > HEADER as u64 + width * height * 4
            {
                return Err(invalid("Unrecognized thumbnail pixel stage; preserved"));
            }
        }
        Ok(())
    }
    // Filename shape is never deletion authority. Revalidate each candidate at
    // the mutation boundary; unknown formats/policies and redirected files stay.
    fn validate_entry(&self, path: &std::path::Path) -> io::Result<u64> {
        self.paths()?.validate_data_path(path)?;
        let mut file = File::open(path)?;
        let n = file.metadata()?.len();
        if n < HEADER as u64 || n > (HEADER + MAX_PIXELS_BYTES) as u64 {
            return Err(invalid("Unrecognized thumbnail extent; preserved"));
        }
        let mut header = [0; HEADER];
        file.read_exact(&mut header)?;
        if &header[..8] != MAGIC
            || !(1..=ARTWORK_FORMAT_POLICY).contains(&header[8])
            || header[9] > 128
            || header[48 + header[9] as usize..176].iter().any(|v| *v != 0)
            || hash(&header[..184]) != u64_at(&header, 184)
        {
            return Err(invalid(
                "Unrecognized thumbnail ownership/header; preserved",
            ));
        }
        let edge = u16::from_le_bytes([header[10], header[11]]);
        let width = u16::from_le_bytes([header[12], header[13]]) as u64;
        let height = u16::from_le_bytes([header[14], header[15]]) as u64;
        if !(32..=256).contains(&edge)
            || width == 0
            || height == 0
            || width > u64::from(edge)
            || height > u64::from(edge)
            || width * height * 4 + HEADER as u64 != n
        {
            return Err(invalid("Invalid thumbnail ownership extent; preserved"));
        }
        Ok(n)
    }
    /// One bounded directory walk, optionally retaining sixteen oldest-written
    /// candidates as short ASCII names. No recursive walk or whole-cache index.
    fn scan(&mut self, oldest: bool, cancel: &AtomicBool) -> io::Result<Vec<(String, u64)>> {
        let mut bytes = 0u64;
        let mut entries = 0;
        let mut candidates: Vec<(std::time::SystemTime, String, u64)> = Vec::new();
        for (i, entry) in fs::read_dir(&self.directory)?.enumerate() {
            check_cancel(cancel)?;
            if i >= MAX_ENTRIES + 3 {
                return Err(invalid(
                    "Thumbnail directory entry limit exceeded; preserved",
                ));
            }
            let entry = entry?;
            let path = entry.path();
            self.paths()?.validate_data_path(&path)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_entry(&name) && !matches!(&*name, "state.v1" | "state.stage" | "entry.stage") {
                return Err(invalid("Foreign thumbnail storage member; preserved"));
            }
            let meta = fs::symlink_metadata(&path)?;
            if !meta.is_file() {
                return Err(invalid(
                    "Thumbnail storage member is not a regular file; preserved",
                ));
            }
            if name == "state.stage" || name == "entry.stage" {
                self.validate_staging(&name)?;
            }
            if name == "state.v1" || name == "state.stage" {
                if meta.len() > STATE as u64 {
                    return Err(invalid(
                        "Thumbnail state/staging extent exceeds limit; preserved",
                    ));
                }
            } else if name == "entry.stage" {
                if meta.len() > (HEADER + MAX_PIXELS_BYTES) as u64 {
                    return Err(invalid(
                        "Thumbnail pixel staging extent exceeds limit; preserved",
                    ));
                }
            }
            bytes = bytes
                .checked_add(meta.len())
                .ok_or_else(|| invalid("Thumbnail size overflow"))?;
            if is_entry(&name) {
                self.validate_entry(&path)?;
                entries += 1;
                if entries > MAX_ENTRIES {
                    return Err(invalid("Thumbnail entry limit exceeded; preserved"));
                }
                if oldest {
                    let modified = meta.modified()?;
                    if candidates.len() < 16 {
                        candidates.push((modified, name.into_owned(), meta.len()));
                    } else if let Some((index, _)) =
                        candidates.iter().enumerate().max_by_key(|(_, v)| v.0)
                        && modified < candidates[index].0
                    {
                        candidates[index] = (modified, name.into_owned(), meta.len());
                    }
                }
            }
        }
        self.status.bytes = Some(bytes);
        self.status.entries = entries;
        candidates.sort_by_key(|v| v.0);
        Ok(candidates
            .into_iter()
            .map(|(_, name, bytes)| (name, bytes))
            .collect())
    }
    /// Only after application/import, artwork and renderer owners have retired.
    /// A changed generation prevents sealing even if no final demand was issued.
    pub fn seal(mut self, final_generation: u64) -> io::Result<()> {
        if !self.healthy {
            return Ok(());
        }
        if self.generation != final_generation {
            self.try_advance(&AtomicBool::new(false))?;
        }
        self.remove_staging()?;
        self.persist_state(true)
    }
}
fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        Ok(())
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn u64_at(b: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(b[offset..offset + 8].try_into().unwrap())
}
// Deterministic non-authenticating integrity checksum. Exact header identity is
// checked independently; a filename collision cannot publish another source.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn is_entry(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 39
        && b[0] == b'e'
        && b[17] == b'-'
        && &b[34..] == b".rgba"
        && b[1..17]
            .iter()
            .chain(&b[18..34])
            .all(|v| v.is_ascii_hexdigit())
}

#[cfg(test)]
#[path = "../../../dev/tests/thumbnail_disk_cache.rs"]
mod tests;
