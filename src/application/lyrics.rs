// GPL-3.0-only. One cancellable lyric source job; SQL stays on its original owner.
use super::*;
use crate::{
    lyrics::{
        Document,
        source::LoadedSource,
        state::{AckKind, Clock, Mode, PositionAck, Transport},
    },
    lyrics_contract::{CueAction, DocumentIdentity, MAX_RETAINED_BYTES},
    worker::lyrics_authority::{Cancellation, Client, Observation, Request},
};
use std::sync::atomic::AtomicUsize;
#[derive(Debug, Default)]
pub struct LyricBudget {
    used: AtomicUsize,
}
impl LyricBudget {
    pub fn reserve(self: &Arc<Self>, bytes: usize) -> Option<Arc<LyricLease>> {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|n| *n <= MAX_RETAINED_BYTES)
            })
            .ok()?;
        Some(Arc::new(LyricLease {
            budget: self.clone(),
            bytes,
        }))
    }
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
}
#[derive(Debug)]
pub struct LyricLease {
    budget: Arc<LyricBudget>,
    bytes: usize,
}
impl Drop for LyricLease {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}
pub struct LyricDocument {
    pub document: Arc<Document>,
    _source: LoadedSource,
    _lease: Arc<LyricLease>,
}
impl std::fmt::Debug for LyricDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LyricDocument")
            .field("rows", &self.document.rows.len())
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Debug)]
pub struct LyricPresentation {
    pub identity: Option<DocumentIdentity>,
    pub payload: Option<Arc<LyricDocument>>,
    pub loading: bool,
    pub qualified: bool,
    pub message: Arc<str>,
    pub transport: Option<Transport>,
    pub mode: Mode,
    pub clock: Option<Clock>,
    pub position_ack: Option<PositionAck>,
    pub actionable: bool,
    pub budget: Arc<LyricBudget>,
}
impl Default for LyricPresentation {
    fn default() -> Self {
        Self {
            identity: None,
            payload: None,
            loading: false,
            qualified: false,
            message: "No lyrics available.".into(),
            transport: None,
            mode: Mode::Running,
            clock: None,
            position_ack: None,
            actionable: false,
            budget: Arc::default(),
        }
    }
}
impl LyricPresentation {
    pub(super) fn clear(&mut self) {
        let budget = self.budget.clone();
        *self = Self {
            budget,
            ..Self::default()
        };
    }
}
struct Completion {
    identity: DocumentIdentity,
    revision: u64,
    payload: Option<Arc<LyricDocument>>,
    qualified: bool,
    absent: bool,
}
struct Job {
    identity: DocumentIdentity,
    cancel: Cancellation,
    owner: JoinHandle<Result<Completion, String>>,
}
#[derive(Default)]
pub(super) struct Runtime {
    job: Option<Job>,
    key: Option<(TrackId, u64, u64, u64)>,
    next: u64,
    wanted: bool,
    publication_revision: Option<u64>,
    last_reread: u64,
    // A consumed failed join has retired its resource, not completed normally.
    // Keep this independent of whichever document is currently presented.
    owner_failed: bool,
    pub(super) paused_position: Option<(u64, u64, u64)>,
    #[cfg(test)]
    pub(super) read_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    pub(super) publish_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    pub(super) panic_after_read: Arc<AtomicBool>,
}
impl Runtime {
    #[cfg(test)]
    pub(super) fn job_finished_for_test(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.owner.is_finished())
    }
    pub(super) fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.cancel();
        }
    }
    // Readiness permits the final original join; cancellation alone does not.
    pub(super) fn shutdown_ready(&self) -> bool {
        self.job.as_ref().is_none_or(|job| job.owner.is_finished())
    }
    pub(super) fn join(&mut self) -> bool {
        self.cancel();
        if self.job.take().is_some_and(|j| j.owner.join().is_err()) {
            self.owner_failed = true;
        }
        !self.owner_failed
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.join();
    }
}
fn load(
    client: Client,
    identity: DocumentIdentity,
    expected: (std::path::PathBuf, Vec<u8>, u64, i64),
    expected_roles: crate::library_fields::ApplicationTextRoles,
    #[cfg(test)] read_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)] publish_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)] panic_after_read: Arc<AtomicBool>,
    cancel: Cancellation,
    work: Arc<LyricLease>,
) -> Result<Completion, String> {
    let first = client
        .resolve(
            Request {
                request_id: identity.incarnation,
                document: identity,
                expected_metadata_revision: None,
            },
            &cancel,
        )
        .map_err(|e| e.to_string())?;
    let source = match first.observation() {
        Observation::Current(s)
            if s.path_key == expected.1
                && s.size == expected.2
                && s.mtime_ns == expected.3
                && s.path == expected.0 =>
        {
            s.clone()
        }
        _ => return Err("The consumed lyric source is unavailable or changed.".into()),
    };
    let metadata = first.metadata_revision;
    let roles = first.roles.clone().ok_or("Missing lyric role policy")?;
    if roles != expected_roles {
        return Err("Lyric settings changed before loading.".into());
    }
    let selected = first
        .selected_text
        .clone()
        .ok_or("Missing configured lyric data")?;
    let policy = first
        .policy_document
        .clone()
        .ok_or("Missing lyric document proof")?;
    drop(first);
    #[cfg(test)]
    read_gate.pass();
    #[cfg(test)]
    if panic_after_read.swap(false, Ordering::AcqRel) {
        panic!("Injected lyric source owner panic after its original read barrier");
    }
    if matches!(selected, crate::library_fields::RoleText::Unavailable) {
        return Err(
            "Configured lyrics are unavailable. Reread this field in Settings > Library.".into(),
        );
    }
    let mut loaded = crate::lyrics::source::load_selected(
        identity,
        &source,
        cancel.flag(),
        &selected,
        roles.same_folder_lyrics,
    )
    .map_err(|e| format!("Lyrics could not be read ({e:?})."))?;
    let qualified = loaded.selection.qualified_fallback();
    let absent = loaded.selection.definitive_absence();
    let final_reply = client
        .resolve(
            Request {
                request_id: identity.incarnation,
                document: identity,
                expected_metadata_revision: metadata,
            },
            &cancel,
        )
        .map_err(|e| e.to_string())?;
    if cancel.flag().load(Ordering::Acquire)
        || !matches!(final_reply.observation(),Observation::Current(s) if *s==source)
        || final_reply.roles.as_ref() != Some(&roles)
        || !final_reply.policy_document.as_ref().is_some_and(|current| {
            crate::database::fields::documents_compatible(&policy, current).unwrap_or(false)
        })
        || !loaded.observations_current()
    {
        return Err("Lyric source changed before publication.".into());
    }
    let revision = final_reply
        .database_generation
        .ok_or("Missing lyric membership receipt")?;
    drop(final_reply);
    #[cfg(test)]
    publish_gate.pass();
    let selected = loaded.selection.selected.take();
    let payload = if let Some(selected) = selected {
        let bytes = loaded
            .retained_capacity_bytes()
            .checked_add(selected.document.retained_capacity_bytes())
            .and_then(|n| n.checked_add(65536))
            .ok_or("Lyric capacity overflow")?;
        // Transfer the work reservation only after every temporary read/SQL owner has retired.
        if bytes > 4 * 1024 * 1024 {
            return Err("Lyric retained capacity exceeds its reservation".into());
        }
        let lease = work;
        Some(Arc::new(LyricDocument {
            document: Arc::new(selected.document),
            _source: loaded,
            _lease: lease,
        }))
    } else {
        None
    };
    Ok(Completion {
        identity,
        revision,
        payload,
        qualified,
        absent,
    })
}
impl Owner {
    pub(super) fn lyrics_tick(&mut self) {
        let source = self
            .selected_source
            .as_ref()
            .filter(|s| Some(s.0.anchor.id()) == self.view.playing);
        let playback = self.view.playback.as_ref();
        let policy = self.view.fields.registry.as_ref().map(|r| &r.roles);
        let reread = self.view.metadata.refresh;
        if reread.retired
            && reread.refreshed_track.is_some()
            && reread.refreshed_track == self.view.playing
            && reread.refreshed_lyrics_field.is_some()
            && reread.refreshed_lyrics_field == policy.and_then(|r| r.lyrics)
        {
            self.lyrics.last_reread = reread.request_id;
        }
        let reread = self.lyrics.last_reread;
        let enabled = policy.is_some_and(|r| r.lyrics.is_some());
        let policy_revision = policy.map_or(0, |r| r.revision);
        let key = self
            .view
            .playing
            .zip(playback)
            .filter(|(_, p)| {
                p.source_session != 0
                    && !matches!(p.state, DeviceState::Closed | DeviceState::Closing)
                    && source.is_some()
                    && self.view.library_failure.is_none()
                    && enabled
            })
            .map(|(id, p)| (id, p.source_session, reread, policy_revision));
        if self.lyrics.key != key {
            self.lyrics.cancel();
            self.lyrics.key = key;
            self.lyrics.wanted = key.is_some();
            self.lyrics.publication_revision = None;
            self.view.lyrics.clear();
            if let Some((track, session, _, _)) = key {
                if let Some(next) = self.lyrics.next.checked_add(1) {
                    self.lyrics.next = next;
                    self.view.lyrics.identity = Some(DocumentIdentity {
                        track,
                        source_session: session,
                        incarnation: next,
                    });
                    self.view.lyrics.loading = true;
                    self.view.lyrics.message = "Loading lyrics…".into();
                } else {
                    self.lyrics.wanted = false;
                    self.view.lyrics.message = "Lyric document identity exhausted.".into();
                }
            }
        }
        if !enabled {
            self.view.lyrics.message = if policy.is_some() {
                crate::library_fields::LYRICS_DISABLED
            } else {
                "Lyrics are waiting for saved library fields."
            }
            .into();
        }
        // Removal admission is not document loss. Keep accepted text and the
        // original result owner; unresolved removal still blocks publication.
        if !self.view.sources.removing && self
            .lyrics
            .job
            .as_ref()
            .is_some_and(|j| j.owner.is_finished())
        {
            let job = self.lyrics.job.take().unwrap();
            let current = Some(job.identity) == self.view.lyrics.identity
                && !job.cancel.flag().load(Ordering::Acquire);
            match job.owner.join() {
                Ok(Ok(done)) if current && Some(done.identity) == self.view.lyrics.identity => {
                    if done.revision == self.library.database_generation() {
                        self.view.lyrics.loading = false;
                        self.view.lyrics.qualified = done.qualified;
                        self.view.lyrics.message = if done.payload.is_some() {
                            ""
                        } else if done.absent {
                            "No lyrics available."
                        } else {
                            "Lyrics could not be read completely."
                        }
                        .into();
                        self.view.lyrics.payload = done.payload;
                        self.lyrics.publication_revision = Some(done.revision);
                    } else {
                        self.lyrics.wanted = true;
                    }
                }
                Ok(Err(message)) if current => {
                    self.view.lyrics.loading = false;
                    self.view.lyrics.message = bounded_error(&message);
                }
                Err(_) => {
                    self.lyrics.owner_failed = true;
                    if current {
                        self.view.lyrics.loading = false;
                        self.view.lyrics.message = "Lyric source owner failed.".into();
                    }
                }
                _ => {}
            }
        }
        if self.lyrics.wanted
            && self.lyrics.job.is_none()
            && !self.shared.closing.load(Ordering::Acquire)
            && !self.view.sources.removing
            && let (Some(identity), Some(source)) = (self.view.lyrics.identity, source)
            && let Some(work) = self.view.lyrics.budget.reserve(4 * 1024 * 1024)
        {
            let client = self.library.lyrics_authority();
            let expected = (
                source.0.path.clone(),
                source.0.path_key.clone(),
                source.0.file_bytes,
                source.0.modified_ns,
            );
            let cancel = Cancellation::default();
            let worker_cancel = cancel.clone();
            let expected_roles = policy.expect("Enabled lyric role has a policy").clone();
            #[cfg(test)]
            let read_gate = self.lyrics.read_gate.clone();
            #[cfg(test)]
            let publish_gate = self.lyrics.publish_gate.clone();
            #[cfg(test)]
            let panic_after_read = self.lyrics.panic_after_read.clone();
            match thread::Builder::new()
                .name("kouphonic-lyrics".into())
                .spawn(move || {
                    load(
                        client,
                        identity,
                        expected,
                        expected_roles,
                        #[cfg(test)]
                        read_gate,
                        #[cfg(test)]
                        publish_gate,
                        #[cfg(test)]
                        panic_after_read,
                        worker_cancel,
                        work,
                    )
                }) {
                Ok(owner) => {
                    self.lyrics.job = Some(Job { identity, cancel, owner });
                    self.lyrics.wanted = false;
                }
                Err(e) => {
                    self.view.lyrics.loading = false;
                    self.view.lyrics.message = bounded_error(&e.to_string());
                    self.lyrics.wanted = false;
                }
            }
        }
        if !enabled {
            self.view.lyrics.message = if policy.is_some() {
                crate::library_fields::LYRICS_DISABLED
            } else {
                "Lyrics are waiting for saved library fields."
            }
            .into();
        }
        let p = &mut self.view.lyrics;
        p.transport = None;
        p.clock = None;
        p.position_ack = None;
        p.actionable = false;
        if let (Some(identity), Some(device)) = (p.identity, self.view.playback.as_ref())
            && Some(identity.track) == self.view.playing
            && identity.source_session == device.source_session
            && device.generation != 0
        {
            let transport = Transport {
                document: identity,
                generation: device.generation,
                output_epoch: device.device_generation,
                // Rejected commands advance action, not the admitted transport.
                // Keep clocks and ACKs stable for this actual control generation.
                request_id: device.generation,
            };
            let paused = device.state == DeviceState::Paused
                && device.output_stop_acknowledged
                && device.worker_completed
                && device.preparation.is_none()
                && self.pending_seek.is_none();
            let seek_ack = self
                .lyrics
                .paused_position
                .filter(|(session, generation, _)| {
                    *session == device.source_session && *generation == device.generation
                });
            let kind = if seek_ack.is_some() {
                AckKind::PausedSeek
            } else {
                AckKind::Pause
            };
            // Ended retains its final consumed clock; it is not a pending seek.
            p.mode = if paused {
                Mode::Paused(kind)
            } else if matches!(
                device.state,
                DeviceState::Playing | DeviceState::Draining | DeviceState::Ended
            ) && self.pending_seek.is_none()
            {
                Mode::Running
            } else {
                Mode::PendingSeek
            };
            p.transport = Some(transport);
            if paused {
                p.position_ack = Some(PositionAck {
                    transport,
                    kind,
                    frames: seek_ack.map_or(device.played_position_frames, |(_, _, frame)| frame),
                    source_sample_rate: device.source_sample_rate,
                });
            }
            if device.clock_available
                && device.generation == device.device_generation
                && matches!(
                    device.state,
                    DeviceState::Playing | DeviceState::Draining | DeviceState::Ended
                )
            {
                p.clock = Some(Clock {
                    transport,
                    source_sample_rate: device.source_sample_rate,
                    played_position_frames: device.played_position_frames,
                    clock_available: true,
                });
            }
            // Final consumed follow is independent of whether Seek can run.
            p.actionable = seek_is_current(
                device,
                self.view.playing,
                identity.track,
                device.generation,
                identity.source_session,
                self.source.is_none() && self.navigation.is_none(),
            ) && !self.view.sources.removing
                && self.view.library_failure.is_none();
        }
    }
    pub(super) fn lyric_action_current(&self, action: CueAction) -> bool {
        let Some(identity) = self.view.lyrics.identity else {
            return false;
        };
        let Some(device) = &self.view.playback else {
            return false;
        };
        action.current(identity, device.generation)
            && seek_is_current(
                device,
                self.view.playing,
                identity.track,
                action.generation,
                identity.source_session,
                self.source.is_none() && self.navigation.is_none(),
            )
            && self.view.lyrics.actionable
            && self.view.lyrics.payload.as_ref().is_some_and(|p| {
                p.document.synchronized
                    && p.document
                        .cue(action.cue_id)
                        .is_some_and(|c| c.effective_ms == action.effective_ms)
            })
    }
}
