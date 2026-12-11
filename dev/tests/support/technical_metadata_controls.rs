//! Deterministic controls over actual production import/SQLite code. Synthetic
//! fixtures only; the fixture probe is not optional-runtime qualification.
use crate::{
    database::{self, Database, import::ImportRow, metadata::TextAttempt},
    import::{ImportProgress, ImportStatus},
    import_source::{self, IdentifiedSource},
    metadata::{self, technical::*},
    ownership::InstallationGuard,
    query::TrackId,
    sqlite_vfs::LocalVfs,
    storage::AppPaths,
    worker::{Admission, LibraryError, LibraryWorker, SourceId, SourceKind},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Sandbox {
    root: PathBuf,
    paths: AppPaths,
}
impl Sandbox {
    fn new(label: &str) -> Self {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../..")
            .canonicalize()
            .unwrap();
        let base = workspace.join("dev/target/technical-metadata-fixtures");
        fs::create_dir_all(&base).unwrap();
        let root = base.join(format!(
            "{label}-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("Kouphonic-test.exe"),
            b"isolated technical metadata fixture",
        )
        .unwrap();
        let paths = AppPaths::from_executable(&root.join("Kouphonic-test.exe")).unwrap();
        paths.ensure_directories().unwrap();
        Self {
            root: root.canonicalize().unwrap(),
            paths,
        }
    }
    fn db(&self) -> Database {
        Database::open_owned_cancellable(
            self.paths.clone(),
            Arc::new(InstallationGuard::acquire(&self.paths).unwrap()),
            database::startup::StartupControl::new(Arc::new(AtomicBool::new(false))),
        )
        .unwrap()
    }
    fn raw<T>(&self, op: impl FnOnce(&Connection) -> T) -> T {
        let _installation = InstallationGuard::acquire(&self.paths).unwrap();
        let vfs = LocalVfs::register(self.paths.clone()).unwrap();
        let c = Connection::open_with_flags_and_vfs(
            self.paths.database_path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
            vfs.name(),
        )
        .unwrap();
        c.execute_batch(
            "PRAGMA temp_store=FILE; PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;",
        )
        .unwrap();
        let result = op(&c);
        c.close().unwrap();
        drop(vfs);
        result
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../dev/target/technical-metadata-fixtures")
            .canonicalize()
            .unwrap();
        assert!(self.root.starts_with(&expected) && self.root != expected);
        fs::remove_dir_all(&self.root).unwrap();
    }
}
fn wait(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(
            Instant::now() < end,
            "Fixture owner did not reach the observed boundary"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn finish(w: &LibraryWorker, id: u64) -> ImportProgress {
    wait(|| {
        let p = w.import_progress();
        p.request_id == id && p.retired
    });
    let p = w.import_progress();
    assert!(p.finished() && p.retired);
    p
}
fn stop(mut w: LibraryWorker) {
    w.request_shutdown();
    w.finish_shutdown().unwrap();
    assert_eq!(w.metrics().open_files, 0);
    assert_eq!(w.metrics().factory_filenames, 0);
}
fn chunk(id: &[u8; 4], b: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend((b.len() as u32).to_le_bytes());
    v.extend(b);
    if !b.len().is_multiple_of(2) {
        v.push(0)
    }
    v
}
fn wav(path: &Path, float: bool, title: &str) {
    let mut body = b"WAVE".to_vec();
    let mut fmt = Vec::new();
    fmt.extend((if float { 3u16 } else { 1u16 }).to_le_bytes());
    fmt.extend(2u16.to_le_bytes());
    fmt.extend(44100u32.to_le_bytes());
    let bits = if float { 32u16 } else { 16u16 };
    let align = bits / 8 * 2;
    fmt.extend((44100u32 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(bits.to_le_bytes());
    body.extend(chunk(b"fmt ", &fmt));
    if !title.is_empty() {
        let mut info = b"INFO".to_vec();
        let mut title = title.as_bytes().to_vec();
        title.push(0);
        info.extend(chunk(b"INAM", &title));
        body.extend(chunk(b"LIST", &info));
    }
    body.extend(chunk(b"data", &vec![0; usize::from(align) * 16]));
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    fs::write(path, bytes).unwrap();
}
struct FixtureSource {
    source: IdentifiedSource,
    file: File,
}
impl crate::decoder_core::AdmittedSource for FixtureSource {
    fn identity(&self) -> crate::decoder_core::SourceIdentity {
        crate::decoder_core::SourceIdentity {
            object_key: self.source.path_key.clone(),
            size: self.source.size,
            modification_ns: self.source.mtime_ns,
        }
    }
    fn byte_len(&self) -> u64 {
        self.source.size
    }
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &crate::decoder_core::Cancellation,
    ) -> io::Result<()> {
        cancel.check()?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(dst)?;
        cancel.check()
    }
}
struct HeaderProbe;
impl Probe for HeaderProbe {
    fn probe(&self, s: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        if cancel.load(Ordering::Acquire) {
            return Err(ProbeError::Canceled);
        }
        let source = FixtureSource {
            source: s.clone(),
            file: import_source::open_verified(s).map_err(|_| ProbeError::Io)?,
        };
        let p = crate::decoder_core::probe(Box::new(source), Default::default())
            .map_err(|_| ProbeError::Unsupported)?;
        if cancel.load(Ordering::Acquire) {
            return Err(ProbeError::Canceled);
        }
        Facts::from_symphonia(s, &p)
    }
}
struct ErrorProbe(ProbeError);
impl Probe for ErrorProbe {
    fn probe(&self, _: &IdentifiedSource, _: &AtomicBool) -> Result<Facts, ProbeError> {
        Err(self.0)
    }
}
fn stream() -> Stream {
    Stream {
        backend: Backend::Symphonia,
        container: Container::Wave,
        codec: Codec::Pcm,
        profile: 0,
        stream_id: 0,
        stream_index: 0,
        stream_count: 1,
        default_audio_count: 0,
        sample_rate: 44100,
        channel_mask: 3,
        native: Native::Integer {
            signed: true,
            container_bits: 16,
            valid_bits: 16,
        },
        total_kind: TotalKind::Exact,
        total_frames: Some(16),
        trim: Trim::None,
        timebase_num: 1,
        timebase_den: 44100,
        capability_revision: 5,
        spec_revision: 1,
    }
}
fn row(s: &IdentifiedSource, f: &Facts) -> ImportRow {
    ImportRow {
        path_key: s.path_key.clone(),
        original_path: s.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: f.stream.total_frames.map(|v| v as i64),
        sample_rate: Some(i64::from(f.stream.sample_rate)),
        channels: Some(i64::from(f.stream.channels())),
        file_bytes: Some(s.size as i64),
        modified_ns: Some(s.mtime_ns),
    }
}
fn attempt(s: &IdentifiedSource, f: Facts) -> TextAttempt {
    let mut a = TextAttempt::read(
        metadata::text::read_source(
            s,
            &metadata::text::Mapping::defaults(1).unwrap(),
            &AtomicBool::new(false),
        ),
        1,
    );
    a.technical = Some(f);
    a
}
fn counts(s: &Sandbox) -> (i64, i64, i64) {
    s.raw(|c| {
        (
            c.query_row("SELECT count(*) FROM tracks", [], |r| r.get(0))
                .unwrap(),
            c.query_row("SELECT count(*) FROM source_memberships", [], |r| r.get(0))
                .unwrap(),
            c.query_row("SELECT count(*) FROM track_technical", [], |r| r.get(0))
                .unwrap(),
        )
    })
}
fn id(s: &Sandbox) -> TrackId {
    s.raw(|c| {
        TrackId::new(
            c.query_row("SELECT id FROM tracks ORDER BY id LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap(),
        )
        .unwrap()
    })
}
fn snapshot(s: &Sandbox) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    for e in fs::read_dir(s.paths.data_dir()).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_file() {
            v.push((
                e.file_name().to_string_lossy().into_owned(),
                fs::read(e.path()).unwrap(),
            ))
        }
    }
    v.sort();
    v
}

pub fn facts_roundtrip() {
    let s = Sandbox::new("facts");
    let p = s.root.join("source-雪.bin");
    wav(&p, false, "Original");
    let source = import_source::identify(&p).unwrap();
    let mut f = Facts::new(&source, stream()).unwrap();
    let fingerprint = f.stream.fingerprint().unwrap();
    assert_eq!(Facts::decode(&f.encode().unwrap()).unwrap(), f);
    for change in 0..6 {
        let mut different = f.stream.clone();
        match change {
            0 => different.stream_id = 12345,
            1 => {
                different.stream_count = 2;
                different.stream_index = 1
            }
            2 => {
                different.native = Native::Integer {
                    signed: true,
                    container_bits: 32,
                    valid_bits: 24,
                }
            }
            3 => different.channel_mask = 63,
            4 => different.trim = Trim::Unavailable,
            _ => different.capability_revision += 1,
        };
        assert_ne!(different.fingerprint().unwrap(), fingerprint);
    }
    let db = s.db();
    let scan = db
        .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
        .unwrap();
    let first_row = row(&source, &f);
    let a = attempt(&source, f.clone());
    db.apply_text_batch(&[first_row], &[a], Some(scan), &AtomicBool::new(false))
        .unwrap();
    db.close().unwrap();
    let track = id(&s);
    let db = s.db();
    assert_eq!(db.technical_facts(track).unwrap(), Some(f.clone()));
    db.close().unwrap();
    for total in [None, Some(0), Some(5_000_000_000)] {
        f.stream.total_frames = total;
        f.stream.total_kind = if total.is_some() {
            TotalKind::Exact
        } else {
            TotalKind::Unknown
        };
        let db = s.db();
        db.apply_text_batch(
            &[row(&source, &f)],
            &[attempt(&source, f.clone())],
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            db.technical_facts(track)
                .unwrap()
                .unwrap()
                .stream
                .total_frames,
            total
        );
        db.close().unwrap();
        let persisted: Option<i64> = s.raw(|c| {
            c.query_row("SELECT duration_frames FROM tracks", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(persisted, total.map(|v| v as i64));
    }
    let mut bad = f.clone();
    bad.stream.total_frames = Some(0);
    bad.stream.total_kind = TotalKind::Unknown;
    assert!(bad.validate().is_err());
    assert!(Facts::decode(&vec![0; MAX_FACT_BYTES + 1]).is_err());
    s.raw(|c| {
        c.execute("UPDATE track_technical SET stream_fingerprint=x'01'", [])
            .unwrap();
    });
    let before = snapshot(&s);
    let result = LibraryWorker::start(s.paths.clone());
    assert!(result.is_err());
    assert_eq!(snapshot(&s), before);
}

pub fn content_additions() {
    assert!(!import_source::supported_extension(Path::new(
        "unqualified.aac"
    )));
    let s = Sandbox::new("content");
    let folder = s.root.join("music");
    fs::create_dir(&folder).unwrap();
    wav(&folder.join("integer.wav"), false, "Selected");
    wav(&folder.join("float.wave"), true, "Must remain unavailable");
    wav(&folder.join("ignored.bin"), false, "");
    let mut originals = Vec::new();
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap();
    for (source, name) in [
        (
            "dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2/mp3-cbr.mp3",
            "renamed.wav",
        ),
        (
            "dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2/aiff-sowt-24.aif",
            "aiff.aifc",
        ),
        (
            "dev/artifacts/decoder-symphonia-expansion-repair-20261018-r2/fixtures/stereo-unused-submap.ogg",
            "vorbis.oga",
        ),
    ] {
        let bytes = fs::read(workspace.join(source)).unwrap();
        assert!(!bytes.is_empty());
        fs::write(folder.join(name), &bytes).unwrap();
        originals.push((folder.join(name), bytes));
    }
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    let r = finish(
        &w,
        w.try_import_source(SourceKind::Folder, &folder).unwrap(),
    );
    assert_eq!(r.status, ImportStatus::Completed);
    assert_eq!(r.parsed, 5);
    assert_eq!(r.text_unavailable, 4);
    assert_eq!(r.errors, 0);
    let direct = s.root.join("without-extension");
    wav(&direct, false, "Direct");
    let r = finish(&w, w.try_import(&direct).unwrap());
    assert_eq!(r.status, ImportStatus::Completed);
    assert_eq!(r.parsed, 1);
    stop(w);
    assert_eq!(counts(&s), (6, 6, 6));
    s.raw(|c|{let count:i64=c.query_row("SELECT count(*) FROM track_metadata WHERE attempt_status=1 AND applied_mapping IS NULL",[],|r|r.get(0)).unwrap();assert_eq!(count,4);let titles:Vec<String>=c.prepare("SELECT title FROM tracks WHERE title<>'' ORDER BY title").unwrap().query_map([],|r|r.get(0)).unwrap().map(Result::unwrap).collect();assert_eq!(titles,["Direct","Selected"]);});
    for (p, b) in originals {
        assert_eq!(fs::read(p).unwrap(), b)
    }
}

pub fn failed_probe_preserves() {
    let s = Sandbox::new("last-good");
    let folder = s.root.join("music");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("a.wav");
    wav(&path, false, "Original");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    assert_eq!(
        finish(
            &w,
            w.try_import_source(SourceKind::Folder, &folder).unwrap()
        )
        .status,
        ImportStatus::Completed
    );
    stop(w);
    let track = id(&s);
    let old = s.raw(|c| {
        c.query_row("SELECT payload FROM track_technical", [], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .unwrap()
    });
    wav(&path, false, "Changed observation with unavailable runtime");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(ErrorProbe(ProbeError::RuntimeUnavailable)))
        .unwrap();
    let r = finish(&w, w.try_import_source(SourceKind::File, &path).unwrap());
    assert_eq!(r.status, ImportStatus::Incomplete);
    assert_eq!(r.committed, 0);
    assert_eq!(r.errors, 1);
    stop(w);
    assert_eq!(counts(&s), (1, 2, 1));
    assert_eq!(id(&s), track);
    s.raw(|c|{assert_eq!(c.query_row("SELECT title FROM tracks",[],|r|r.get::<_,String>(0)).unwrap(),"Original");assert_eq!(c.query_row("SELECT payload FROM track_technical",[],|r|r.get::<_,Vec<u8>>(0)).unwrap(),old);let seen:i64=c.query_row("SELECT count(*) FROM source_memberships m JOIN sources s ON s.id=m.source_id WHERE s.kind=1 AND m.scan_generation=s.active_generation AND m.pending_missing_generation=0",[],|r|r.get(0)).unwrap();assert_eq!(seen,1);});
    let unsupported = s.root.join("unknown.bin");
    fs::write(&unsupported, b"not audio").unwrap();
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(ErrorProbe(ProbeError::Unsupported)))
        .unwrap();
    let r = finish(
        &w,
        w.try_import_source(SourceKind::File, &unsupported).unwrap(),
    );
    assert_eq!(r.status, ImportStatus::Incomplete);
    stop(w);
    assert_eq!(counts(&s), (1, 2, 1));
    let source_ids: Vec<i64> = s.raw(|c| {
        c.prepare("SELECT id FROM sources ORDER BY id LIMIT 2")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    });
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    for (request, source_id) in source_ids.into_iter().enumerate() {
        w.try_remove_source(
            SourceId::new(source_id).unwrap(),
            Some(track),
            request as u64 + 20,
        )
        .unwrap();
        let mut reply = None;
        wait(|| {
            reply = w.poll_source_result();
            reply.is_some()
        });
        assert!(reply.unwrap().result.is_ok());
    }
    stop(w);
    assert_eq!(counts(&s), (0, 0, 0));
}

pub fn atomic_publication() {
    let s = Sandbox::new("atomic");
    let path = s.root.join("a.wav");
    wav(&path, false, "Original");
    let source = import_source::identify(&path).unwrap();
    let f = Facts::new(&source, stream()).unwrap();
    let db = s.db();
    let scan = db
        .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
        .unwrap();
    db.apply_text_batch(
        &[row(&source, &f)],
        &[attempt(&source, f.clone())],
        Some(scan),
        &AtomicBool::new(false),
    )
    .unwrap();
    db.close().unwrap();
    let before = snapshot(&s);
    let db = s.db();
    let canceled = AtomicBool::new(true);
    assert!(matches!(
        db.apply_text_batch(
            &[row(&source, &f)],
            &[attempt(&source, f.clone())],
            None,
            &canceled
        ),
        Err(LibraryError::ImportCancelled)
    ));
    db.close().unwrap();
    assert_eq!(snapshot(&s), before);
    let db = s.db();
    let bad_journal = s.paths.data_dir().join("library.db-journal");
    fs::create_dir(&bad_journal).unwrap();
    let mut changed = f.clone();
    changed.stream.total_frames = Some(99);
    let result = db.apply_text_batch(
        &[row(&source, &changed)],
        &[attempt(&source, changed)],
        None,
        &AtomicBool::new(false),
    );
    assert!(
        result.is_err(),
        "Journal denial must fail actual SQL publication"
    );
    db.close().unwrap();
    fs::remove_dir(&bad_journal).unwrap();
    assert_eq!(snapshot(&s), before);
    let db = s.db();
    let mut bad = f.clone();
    bad.stream.stream_index = 3;
    assert!(
        db.apply_text_batch(
            &[row(&source, &bad)],
            &[attempt(&source, bad)],
            None,
            &AtomicBool::new(false)
        )
        .is_err()
    );
    db.close().unwrap();
    assert_eq!(snapshot(&s), before);
}

pub fn old_database_preserved() {
    for companions in [false, true] {
        let s = Sandbox::new("old-schema");
        s.db().close().unwrap();
        s.raw(|c| {
            c.execute_batch("DROP TABLE track_technical").unwrap();
            c.pragma_update(None, "user_version", 6).unwrap()
        });
        if companions {
            fs::write(
                s.paths.data_dir().join("library.db-journal"),
                b"isolated incompatible journal",
            )
            .unwrap();
            fs::write(
                s.paths.data_dir().join("library.db-wal"),
                b"isolated incompatible WAL",
            )
            .unwrap();
            fs::write(
                s.paths.data_dir().join("library.db-shm"),
                b"isolated incompatible SHM",
            )
            .unwrap();
        }
        let before = snapshot(&s);
        assert!(LibraryWorker::start(s.paths.clone()).is_err());
        assert_eq!(snapshot(&s), before);
    }
}

struct GateState {
    entered: bool,
    canceled: bool,
    release: bool,
}
struct GateProbe {
    state: Mutex<GateState>,
    wake: Condvar,
}
impl Probe for GateProbe {
    fn probe(&self, _: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        let mut s = self.state.lock().unwrap();
        s.entered = true;
        self.wake.notify_all();
        while !s.release {
            if cancel.load(Ordering::Acquire) {
                s.canceled = true;
                self.wake.notify_all();
            }
            let (v, _) = self.wake.wait_timeout(s, Duration::from_millis(5)).unwrap();
            s = v;
        }
        assert!(s.canceled);
        Err(ProbeError::Canceled)
    }
}
pub fn cancellation_retirement() {
    let s = Sandbox::new("cancel");
    let p = s.root.join("a.wav");
    wav(&p, false, "Original");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    let gate = Arc::new(GateProbe {
        state: Mutex::new(GateState {
            entered: false,
            canceled: false,
            release: false,
        }),
        wake: Condvar::new(),
    });
    w.install_technical_probe(gate.clone()).unwrap();
    let request = w.try_import_source(SourceKind::File, &p).unwrap();
    wait(|| gate.state.lock().unwrap().entered);
    w.cancel_import();
    wait(|| gate.state.lock().unwrap().canceled);
    assert!(!w.import_progress().retired);
    assert!(matches!(
        w.try_remove_source(SourceId::new(1).unwrap(), None, 3),
        Err(Admission::ImportBusy)
    ));
    assert!(matches!(
        w.install_technical_probe(Arc::new(HeaderProbe)),
        Err(Admission::ImportBusy)
    ));
    assert!(matches!(w.try_import(&p), Err(Admission::ImportBusy)));
    {
        let mut state = gate.state.lock().unwrap();
        state.release = true;
        gate.wake.notify_all();
    }
    let r = finish(&w, request);
    assert_eq!(r.status, ImportStatus::Cancelled);
    assert_eq!(r.committed, 0);
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    assert_eq!(
        finish(&w, w.try_import(&p).unwrap()).status,
        ImportStatus::Completed
    );
    stop(w);
    assert_eq!(counts(&s), (1, 1, 1));
}

pub fn partial_text_and_explicit_refresh() {
    let s = Sandbox::new("partial-refresh");
    let p = s.root.join("source.wav");
    wav(&p, false, "Last good selected title");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    assert_eq!(
        finish(&w, w.try_import_source(SourceKind::File, &p).unwrap()).status,
        ImportStatus::Completed
    );
    stop(w);
    let track = id(&s);
    wav(&p, true, "Float text must not become Complete");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    let r = finish(&w, w.try_import_source(SourceKind::File, &p).unwrap());
    assert_eq!(r.status, ImportStatus::Completed);
    assert_eq!(r.text_unavailable, 1);
    assert_eq!(r.committed, 1);
    let refresh = w
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    let r = finish(&w, refresh);
    assert_eq!(r.status, ImportStatus::Incomplete);
    assert_eq!(r.processed, 1);
    assert_eq!(r.committed, 0);
    assert_eq!(r.text_unavailable, 1);
    assert_eq!(
        r.last_issue,
        crate::import::ImportIssue::SelectedTextUnavailable
    );
    stop(w);
    assert_eq!(counts(&s), (1, 1, 1));
    let db = s.db();
    assert_eq!(
        db.technical_facts(track).unwrap().unwrap().stream.native,
        Native::F32
    );
    db.close().unwrap();
    s.raw(|c|{let state:(String,i64,i64,i64)=c.query_row("SELECT t.title,m.applied_mapping,m.attempted_mapping,m.attempt_status FROM tracks t JOIN track_metadata m ON t.id=m.track_id",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();assert_eq!(state,("Last good selected title".into(),1,2,1));});
}
struct PrefixGate {
    calls: AtomicU64,
    gate: GateProbe,
}
impl Probe for PrefixGate {
    fn probe(&self, s: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        if self.calls.fetch_add(1, Ordering::AcqRel) == 34 {
            self.gate.probe(s, cancel)
        } else {
            HeaderProbe.probe(s, cancel)
        }
    }
}
pub fn canceled_scan_keeps_committed_prefix() {
    let s = Sandbox::new("prefix");
    let folder = s.root.join("music");
    fs::create_dir(&folder).unwrap();
    for n in 0..35 {
        wav(&folder.join(format!("source-{n:02}.wav")), false, "");
    }
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    let probe = Arc::new(PrefixGate {
        calls: AtomicU64::new(0),
        gate: GateProbe {
            state: Mutex::new(GateState {
                entered: false,
                canceled: false,
                release: false,
            }),
            wake: Condvar::new(),
        },
    });
    w.install_technical_probe(probe.clone()).unwrap();
    let request = w.try_import_source(SourceKind::Folder, &folder).unwrap();
    wait(|| probe.gate.state.lock().unwrap().entered);
    assert_eq!(w.import_progress().committed, 32);
    w.cancel_import();
    wait(|| probe.gate.state.lock().unwrap().canceled);
    assert!(!w.import_progress().retired);
    {
        let mut state = probe.gate.state.lock().unwrap();
        state.release = true;
        probe.gate.wake.notify_all();
    }
    let r = finish(&w, request);
    assert_eq!(r.status, ImportStatus::Cancelled);
    assert_eq!(r.committed, 32);
    assert!(!r.reconciliation_complete);
    stop(w);
    assert_eq!(counts(&s), (32, 32, 32));
}
