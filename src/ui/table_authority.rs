//! Rebind one artwork worker to exact SQL scopes without replacing its budget.
use super::library_intent::table_artwork::{AuthorityResult, SourceAuthority, FillAuthority};
use kouphonic::{
    media_controls::CoverKey,
    metadata::artwork::{DemandStamp, DiskCheck, DisplayTarget, background::{Advance, Pass}},
    worker::{artwork_authority as sql, collections::selection::ScopeToken},
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct ScopeBinding(
    Arc<Mutex<Option<ScopeToken>>>,
    Arc<Mutex<Option<kouphonic::metadata::artwork::DisplayTarget>>>,
);
impl ScopeBinding {
    /// Retire the worker's previous demand before replacing this token.
    pub fn card(&self, target: Option<kouphonic::metadata::artwork::DisplayTarget>) {
        *self.1.lock().unwrap_or_else(|e| e.into_inner()) = target;
    }
    pub fn replace(&self, scope: Option<ScopeToken>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = scope;
    }
}
pub struct SqlAuthority {
    client: sql::Client,
    scope: ScopeBinding,
    serial: u64,
    generation: u64,
}
impl SqlAuthority {
    pub fn new(client: sql::Client) -> (Self, ScopeBinding) {
        let scope = ScopeBinding::default();
        (
            Self {
                client,
                scope: scope.clone(),
                serial: 0,
                generation: 0,
            },
            scope,
        )
    }
}
impl SourceAuthority for SqlAuthority {
    fn fill_control(&self) -> Option<Arc<kouphonic::metadata::artwork::background::Control>> {
        Some(self.client.fill_control())
    }
    fn fill_environment(&self) -> (u64, u64) { self.client.fill_environment() }
    fn resolve_fill(&mut self, token: kouphonic::metadata::artwork::background::Token,
        exact: Option<kouphonic::query::TrackId>, cancel: &sql::Cancellation) -> FillAuthority {
        let Some(serial) = self.serial.checked_add(1) else { return FillAuthority::Failed("Background thumbnail authority identity exhausted".into()); };
        self.serial = serial;
        let reply = match self.client.resolve_fill(serial, token, exact, cancel) {
            Ok(reply) => reply, Err(error) => return FillAuthority::Failed(error.to_string().chars().take(512).collect::<String>().into()),
        };
        match reply.observation() {
            _ if reply.fill_idle() => FillAuthority::Idle,
            _ if reply.fill_progress() => FillAuthority::Progress,
            sql::Observation::Current(source) => match reply.fill_track() {
                Some(track) => FillAuthority::Current(reply.fill_token().unwrap(), track, source.clone()), _ => FillAuthority::Failed("Background thumbnail reply lost its track identity".into()),
            },
            sql::Observation::Unavailable if reply.fill_track().is_none() => FillAuthority::End { token: reply.fill_token().unwrap(), registered: reply.fill_registered() },
            sql::Observation::Unavailable => FillAuthority::Skip(reply.fill_token().unwrap(), reply.fill_track().unwrap()),
            sql::Observation::Stale | sql::Observation::Cancelled | sql::Observation::Busy => FillAuthority::Stale,
            _ => FillAuthority::Failed("Background thumbnail SQL owner closed".into()),
        }
    }
    fn finish_fill(&mut self, token: kouphonic::metadata::artwork::background::Token,
        advance: Advance, cancel: &sql::Cancellation) -> Result<bool, Arc<str>> {
        self.serial = self.serial.checked_add(1).ok_or_else(|| Arc::<str>::from("Thumbnail receipt identity exhausted"))?;
        self.client.finish_fill(self.serial, token, advance, cancel)
            .map_err(|e| e.to_string().chars().take(512).collect::<String>().into())
    }
    fn checkpoint_cache(&mut self, cancel: &sql::Cancellation) -> Result<(), Arc<str>> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or_else(|| Arc::<str>::from("Artwork checkpoint identity exhausted"))?;
        self.client
            .checkpoint_cache_invalidation(self.serial, cancel)
            .map(|_| ())
            .map_err(|e| e.to_string().chars().take(512).collect::<String>().into())
    }
    fn generation(&mut self, value: u64) {
        self.generation = value;
    }
    fn resolve(&mut self, demand: DemandStamp, cancel: &sql::Cancellation) -> AuthorityResult {
        self.resolve_inner(demand, None, cancel)
    }
    fn resolve_media(
        &mut self,
        demand: DemandStamp,
        key: &CoverKey,
        cancel: &sql::Cancellation,
    ) -> AuthorityResult {
        if key.generation != self.generation || key.target.track != demand.track_id {
            return AuthorityResult::Stale;
        }
        self.resolve_source(demand, None, Some((*key.target).clone()), None, cancel)
    }
    fn resolve_checked(
        &mut self, demand: DemandStamp, pass: Pass, check: &DiskCheck,
        cancel: &sql::Cancellation,
    ) -> AuthorityResult {
        self.resolve_inner(demand, Some((pass, check)), cancel)
    }
}
impl SqlAuthority {
    fn resolve_inner(
        &mut self, demand: DemandStamp, checked: Option<(Pass, &DiskCheck)>,
        cancel: &sql::Cancellation,
    ) -> AuthorityResult {
        let card = (demand.table_scope == 0)
            .then(|| {
                self.scope
                    .1
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            })
            .flatten();
        let scope = *self.scope.0.lock().unwrap_or_else(|e| e.into_inner());
        if demand.table_scope == 0 && card.as_ref().is_none_or(|t| t.track != demand.track_id)
            || demand.table_scope != 0 && scope.is_none()
        {
            return AuthorityResult::Stale;
        }
        let scope = if card.is_some() { None } else { scope };
        self.resolve_source(demand, scope, card, checked, cancel)
    }

    fn resolve_source(
        &mut self,
        demand: DemandStamp,
        scope: Option<ScopeToken>,
        target: Option<DisplayTarget>,
        checked: Option<(Pass, &DiskCheck)>,
        cancel: &sql::Cancellation,
    ) -> AuthorityResult {
        let Some(serial) = self.serial.checked_add(1) else {
            return AuthorityResult::Error("Artwork request identity exhausted.".into());
        };
        self.serial = serial;
        let request = sql::Request {
            request_id: serial,
            scope,
            demand,
        };
        let result = if let Some((pass, check)) = checked {
            self.client.resolve_visible_checked(request, self.generation, pass, check, cancel)
        } else {
            self.client.resolve_at_generation(request, target, self.generation, cancel)
        };
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                return AuthorityResult::Error(
                    error
                        .to_string()
                        .chars()
                        .take(2048)
                        .collect::<String>()
                        .into(),
                );
            }
        };
        // The reply retains its source reservation through this bounded copy.
        // No Reply or its reservation escapes to Core or a UI callback.
        match reply.observation() {
            sql::Observation::Current(source) => AuthorityResult::Current(source.clone()),
            sql::Observation::Stale => AuthorityResult::Stale,
            sql::Observation::Unavailable => AuthorityResult::Unavailable,
            sql::Observation::Cancelled => AuthorityResult::Cancelled,
            sql::Observation::Closed => AuthorityResult::Closed,
            sql::Observation::Busy => AuthorityResult::Busy,
        }
    }
}
