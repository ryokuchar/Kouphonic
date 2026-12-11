//! Current-only profile validation and transactional edits. No device/DSP work.
use crate::eq_contract::*;
use std::io;

pub fn validated_name(name: &str) -> io::Result<ProfileName> {
    ProfileName::new(name).map_err(error)
}
fn error(message: impl std::fmt::Display) -> io::Error {
    super::invalid(message.to_string())
}
fn advance(value: u64, what: &str) -> io::Result<u64> {
    value
        .checked_add(1)
        .ok_or_else(|| error(format!("{what} exhausted")))
}
impl EqDocument {
    pub(super) fn with_default_presets() -> Self {
        // Each control point is (frequency in Hz, gain in dB, Q).
        const PRESETS: [(&str, &[(f64, f64, f64)]); 5] = [
            ("Bass Boost", &[(70.0, 4.0, 0.8), (180.0, 2.0, 0.9)]),
            ("Bass Cut", &[(65.0, -4.5, 0.8), (160.0, -2.0, 0.9)]),
            (
                "Vocal Presence",
                &[(220.0, -2.5, 0.9), (1800.0, 2.0, 0.9), (3500.0, 2.5, 1.15)],
            ),
            (
                "Warm",
                &[(130.0, 2.5, 0.8), (2700.0, -1.5, 0.9), (7200.0, -2.5, 0.85)],
            ),
            (
                "Treble Boost",
                &[(2300.0, 1.0, 0.9), (5400.0, 2.0, 1.0), (10500.0, 3.0, 0.9)],
            ),
        ];

        let mut document = Self::default();
        let mut profiles = document.profiles.into_vec();
        let mut next_profile_id = document.next_profile_id.get();
        let mut next_point_id = document.next_point_id.get();
        for (name, curve) in PRESETS {
            let mut profile = EqProfile::flat(
                ProfileId::new(next_profile_id).unwrap(),
                ProfileName::new(name).expect("valid preset name"),
            );
            next_profile_id += 1;
            profile.enabled = true;
            let points = curve
                .iter()
                .map(|&(frequency, gain, q)| {
                    let id = PointId::new(next_point_id).unwrap();
                    next_point_id += 1;
                    EqPoint {
                        id,
                        frequency_hz: FrequencyHz::new(frequency).expect("valid preset frequency"),
                        gain_db: PointGainDb::new(gain).expect("valid preset gain"),
                        q: QualityFactor::new(q).expect("valid preset Q"),
                    }
                })
                .collect();
            profile.points = BoundedVec::new(points).expect("preset point limit");
            profiles.push(profile);
        }
        document.profiles = BoundedVec::new(profiles).expect("preset profile limit");
        document.next_profile_id = ProfileId::new(next_profile_id).unwrap();
        document.next_point_id = PointId::new(next_point_id).unwrap();
        document
    }

    /// A global processing switch advances only the document revision. Every
    /// profile, profile revision, point and allocation counter remains intact.
    pub fn apply_document_action(&self, action: &ProcessingDocumentAction) -> io::Result<Self> {
        match action {
            ProcessingDocumentAction::Profile(action) => self.apply_action(action),
            ProcessingDocumentAction::SetBypassed(bypassed) => {
                self.validate()?;
                if self.processing_bypassed == *bypassed {
                    return Ok(self.clone());
                }
                let mut candidate = self.clone();
                candidate.processing_bypassed = *bypassed;
                candidate.revision =
                    DocumentRevision::new(advance(self.revision.get(), "EQ document revision")?)
                        .map_err(error)?;
                candidate.validate_successor(self)?;
                Ok(candidate)
            }
        }
    }
    pub fn apply_document_operation(
        &self,
        operation: &ProcessingDocumentOperation,
    ) -> io::Result<Self> {
        if operation.base_document_revision != self.revision {
            return Err(error(
                "Saved processing document changed; reload before committing",
            ));
        }
        self.apply_document_action(&operation.action)
    }
    pub fn validate(&self) -> io::Result<()> {
        let profiles = self.profiles.as_slice();
        if profiles.is_empty() || profiles.len() > MAX_PROFILES {
            return Err(error("EQ requires 1–8 profiles"));
        }
        if !profiles.iter().any(|p| p.id == self.active_profile_id) {
            return Err(error("Active EQ profile does not exist"));
        }
        // The document has at most 256 points. Validation needs no heap owner;
        // preserve the same cross-profile duplicate check in bounded scratch.
        let mut point_ids = [0_u64; MAX_PROFILES * MAX_POINTS];
        let mut point_count = 0;
        for (index, profile) in profiles.iter().enumerate() {
            if profile.id >= self.next_profile_id || profile.revision.get() > self.revision.get() {
                return Err(error("Invalid EQ profile ID/revision"));
            }
            if validated_name(profile.name.as_str())? != profile.name
                || profiles[..index]
                    .iter()
                    .any(|p| p.name == profile.name || p.id == profile.id)
            {
                return Err(error("EQ profile names and IDs must be unique"));
            }
            PreampDb::new(profile.preamp_applied_db.get()).map_err(error)?;
            PreampDb::new(profile.preamp_without_db.get()).map_err(error)?;
            let mut previous_frequency = 0.0;
            for point in profile.points.as_slice() {
                if point.id >= self.next_point_id
                    || point_ids[..point_count].contains(&point.id.get())
                {
                    return Err(error(
                        "EQ point IDs must be unique and below the next checked ID",
                    ));
                }
                point_ids[point_count] = point.id.get();
                point_count += 1;
                FrequencyHz::new(point.frequency_hz.get()).map_err(error)?;
                PointGainDb::new(point.gain_db.get()).map_err(error)?;
                QualityFactor::new(point.q.get()).map_err(error)?;
                if point.frequency_hz.get() < previous_frequency {
                    return Err(error("EQ points require stable ascending frequency order"));
                }
                previous_frequency = point.frequency_hz.get();
            }
        }
        Ok(())
    }
    pub fn active_profile(&self) -> io::Result<&EqProfile> {
        self.profiles
            .as_slice()
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .ok_or_else(|| error("Active EQ profile does not exist"))
    }
    /// Admission across one or several coalesced actions. Persisted allocation
    /// counters cannot move backwards or resurrect an already retired identity.
    pub fn validate_successor(&self, previous: &Self) -> io::Result<()> {
        previous.validate()?;
        self.validate()?;
        if self == previous {
            return Ok(());
        }
        if self.revision <= previous.revision
            || self.next_profile_id < previous.next_profile_id
            || self.next_point_id < previous.next_point_id
        {
            return Err(error(
                "EQ revisions and allocation counters must advance monotonically",
            ));
        }
        for profile in self.profiles.as_slice() {
            let old = previous
                .profiles
                .as_slice()
                .iter()
                .find(|old| old.id == profile.id);
            if let Some(old) = old {
                if profile.revision < old.revision
                    || (profile != old && profile.revision <= old.revision)
                {
                    return Err(error("Changed EQ profile revision must advance"));
                }
            } else if profile.id < previous.next_profile_id {
                return Err(error("Retired EQ profile IDs cannot be reused"));
            }
            for point in profile.points.as_slice() {
                if point.id < previous.next_point_id
                    && !old.is_some_and(|old| {
                        old.points.as_slice().iter().any(|old| old.id == point.id)
                    })
                {
                    return Err(error(
                        "Retired EQ point IDs cannot be reused or moved between profiles",
                    ));
                }
            }
        }
        Ok(())
    }
    pub fn available_name(&self) -> ProfileName {
        // At most eight occupied names: this finite range always has a gap.
        (1..=MAX_PROFILES + 1)
            .map(|n| ProfileName::new(&format!("Profile {n}")).unwrap())
            .find(|name| !self.profiles.as_slice().iter().any(|p| &p.name == name))
            .unwrap()
    }
    /// Transactional candidate only. Caller owns token deduplication, the shared
    /// four-operation reservation and durable-first admission. A no-op consumes
    /// no revision, even at revision exhaustion. Stale operations never rebase.
    pub fn apply_operation(&self, operation: &ProfileOperation) -> io::Result<Self> {
        if operation.base_document_revision != self.revision {
            return Err(error("Saved EQ document changed; reload before committing"));
        }
        self.apply_action(&operation.action)
    }
    pub fn apply_action(&self, action: &ProfileAction) -> io::Result<Self> {
        self.validate()?;
        let mut candidate = self.clone();
        // Mutate only the private candidate, reusing its already cloned owners.
        // The borrowed saved document remains intact on every failure path.
        let mut profiles = std::mem::take(&mut candidate.profiles).into_vec();
        let mut changed_profile = None;
        match action {
            ProfileAction::New | ProfileAction::NewNamed { .. } => {
                if profiles.len() == MAX_PROFILES {
                    return Err(error("At most eight EQ profiles are allowed"));
                }
                let id = candidate.next_profile_id;
                candidate.next_profile_id =
                    ProfileId::new(advance(id.get(), "EQ profile ID")?).map_err(error)?;
                let name = match action {
                    ProfileAction::NewNamed { name } => name.clone(),
                    _ => self.available_name(),
                };
                profiles.push(EqProfile::flat(id, name));
                candidate.active_profile_id = id;
            }
            ProfileAction::Duplicate { profile, name } => {
                if profiles.len() == MAX_PROFILES {
                    return Err(error("At most eight EQ profiles are allowed"));
                }
                let mut copied = find(&profiles, *profile)?.clone();
                copied.id = candidate.next_profile_id;
                candidate.next_profile_id =
                    ProfileId::new(advance(copied.id.get(), "EQ profile ID")?).map_err(error)?;
                copied.revision = ProfileRevision::new(1).unwrap();
                copied.name = name.clone();
                let mut points = copied.points.into_vec();
                for point in &mut points {
                    point.id = candidate.next_point_id;
                    candidate.next_point_id =
                        PointId::new(advance(point.id.get(), "EQ point ID")?).map_err(error)?;
                }
                copied.points = BoundedVec::new(points).map_err(error)?;
                candidate.active_profile_id = copied.id;
                profiles.push(copied);
            }
            ProfileAction::Delete { profile } => {
                if profiles.len() == 1 {
                    return Err(error("The last EQ profile cannot be deleted"));
                }
                let index = profiles
                    .iter()
                    .position(|p| p.id == *profile)
                    .ok_or_else(|| error("EQ profile no longer exists"))?;
                profiles.remove(index);
                if candidate.active_profile_id == *profile {
                    candidate.active_profile_id = profiles[0].id;
                }
            }
            ProfileAction::Select { profile } => {
                find(&profiles, *profile)?;
                candidate.active_profile_id = *profile;
            }
            _ => {
                let id = match action {
                    ProfileAction::Rename { profile, .. }
                    | ProfileAction::AddPoint { profile }
                    | ProfileAction::DeletePoint { profile, .. }
                    | ProfileAction::SetPoint { profile, .. }
                    | ProfileAction::SetEqEnabled { profile, .. }
                    | ProfileAction::SetReplayGainMode { profile, .. }
                    | ProfileAction::SetTargetLoudness { profile, .. }
                    | ProfileAction::SetPreamp { profile, .. }
                    | ProfileAction::SetSuppression { profile, .. } => *profile,
                    _ => unreachable!(),
                };
                let profile = profiles
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| error("EQ profile no longer exists"))?;
                changed_profile = Some(id);
                match action {
                    ProfileAction::Rename { name, .. } => profile.name = name.clone(),
                    ProfileAction::SetEqEnabled { enabled, .. } => profile.enabled = *enabled,
                    ProfileAction::SetReplayGainMode { mode, .. } => profile.rg_mode = *mode,
                    ProfileAction::SetTargetLoudness { target, .. } => {
                        profile.target_loudness = *target
                    }
                    ProfileAction::SetPreamp { branch, value, .. } => {
                        let saved = match branch {
                            PreampBranch::Applied => &mut profile.preamp_applied_db,
                            PreampBranch::WithoutGain => &mut profile.preamp_without_db,
                        };
                        // Equal scalars retain their saved representation: signed
                        // zero must not change bits/bytes without a revision.
                        if *saved != *value {
                            *saved = *value;
                        }
                    }
                    ProfileAction::SetSuppression { enabled, .. } => {
                        profile.suppress_boosts = *enabled
                    }
                    _ => {
                        let mut points = std::mem::take(&mut profile.points).into_vec();
                        match action {
                            ProfileAction::AddPoint { .. } => {
                                if points.len() == MAX_POINTS {
                                    return Err(error("At most 32 EQ points are allowed"));
                                }
                                let id = candidate.next_point_id;
                                candidate.next_point_id =
                                    PointId::new(advance(id.get(), "EQ point ID")?)
                                        .map_err(error)?;
                                points.push(EqPoint {
                                    id,
                                    frequency_hz: FrequencyHz::new(1000.0).unwrap(),
                                    gain_db: PointGainDb::new(0.0).unwrap(),
                                    q: QualityFactor::new(1.0).unwrap(),
                                });
                            }
                            ProfileAction::DeletePoint { point, .. } => {
                                let index = points
                                    .iter()
                                    .position(|p| p.id == *point)
                                    .ok_or_else(|| error("EQ point no longer exists"))?;
                                points.remove(index);
                            }
                            ProfileAction::SetPoint {
                                point,
                                field,
                                value,
                                ..
                            } => {
                                let point = points
                                    .iter_mut()
                                    .find(|p| p.id == *point)
                                    .ok_or_else(|| error("EQ point no longer exists"))?;
                                match field {
                                    PointField::Frequency => {
                                        point.frequency_hz =
                                            FrequencyHz::new(*value).map_err(error)?
                                    }
                                    PointField::Gain => {
                                        let value = PointGainDb::new(*value).map_err(error)?;
                                        if point.gain_db != value {
                                            point.gain_db = value;
                                        }
                                    }
                                    PointField::Q => {
                                        point.q = QualityFactor::new(*value).map_err(error)?
                                    }
                                }
                            }
                            _ => unreachable!(),
                        }
                        // Stable sorting preserves previous equal-frequency order.
                        points
                            .sort_by(|a, b| a.frequency_hz.get().total_cmp(&b.frequency_hz.get()));
                        profile.points = BoundedVec::new(points).map_err(error)?;
                    }
                }
            }
        }
        candidate.profiles = BoundedVec::new(profiles).map_err(error)?;
        if &candidate == self {
            return Ok(candidate);
        }
        candidate.revision =
            DocumentRevision::new(advance(self.revision.get(), "EQ document revision")?)
                .map_err(error)?;
        if let Some(id) = changed_profile {
            let revision = advance(
                find(self.profiles.as_slice(), id)?.revision.get(),
                "EQ profile revision",
            )?;
            let mut profiles = candidate.profiles.into_vec();
            profiles.iter_mut().find(|p| p.id == id).unwrap().revision =
                ProfileRevision::new(revision).map_err(error)?;
            candidate.profiles = BoundedVec::new(profiles).map_err(error)?;
        }
        candidate.validate()?;
        Ok(candidate)
    }
}
fn find(profiles: &[EqProfile], id: ProfileId) -> io::Result<&EqProfile> {
    profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| error("EQ profile no longer exists"))
}
/// Structural actions require ordered durable completion; only ordinary setting
/// edits may replace the coordinator's latest not-yet-submitted complete candidate.
pub fn is_structural(action: &ProfileAction) -> bool {
    matches!(
        action,
        ProfileAction::New
            | ProfileAction::NewNamed { .. }
            | ProfileAction::Rename { .. }
            | ProfileAction::Duplicate { .. }
            | ProfileAction::Delete { .. }
            | ProfileAction::Select { .. }
            | ProfileAction::AddPoint { .. }
            | ProfileAction::DeletePoint { .. }
    )
}

/// A single not-yet-submitted complete EQ candidate, owned by the coordinator.
/// Tokens must already occupy the coordinator's aggregate four-operation ledger;
/// this buffer never allocates a token or grants independent writer capacity.
#[derive(Clone, Debug)]
pub struct BufferedEqWrite {
    pub token: OperationToken,
    pub document: EqDocument,
    pub structural: bool,
}
#[derive(Default)]
pub struct EqWriteBuffer {
    pending: Option<BufferedEqWrite>,
}
impl EqWriteBuffer {
    pub fn pending(&self) -> Option<&BufferedEqWrite> {
        self.pending.as_ref()
    }
    pub fn take(&mut self) -> Option<BufferedEqWrite> {
        self.pending.take()
    }
    /// `desired` includes any earlier accepted active write. Structural actions
    /// must wait until all preceding writes resolve; ordinary edits may replace
    /// only this buffer's unsent ordinary candidate. Return the superseded token
    /// immediately so its caller receives a terminal status and releases its
    /// aggregate reservation. No-op returns `(false, None)` without buffering.
    pub fn stage(
        &mut self,
        desired: &EqDocument,
        operation: &ProfileOperation,
        aggregate_reservations: &[OperationToken],
        active_write: Option<bool>,
    ) -> io::Result<(bool, Option<OperationToken>)> {
        self.stage_candidate(
            desired,
            operation.token,
            is_structural(&operation.action),
            aggregate_reservations,
            active_write,
            |base| base.apply_operation(operation),
        )
    }
    pub fn stage_document(
        &mut self,
        desired: &EqDocument,
        operation: &ProcessingDocumentOperation,
        aggregate_reservations: &[OperationToken],
        active_write: Option<bool>,
    ) -> io::Result<(bool, Option<OperationToken>)> {
        let structural = match &operation.action {
            ProcessingDocumentAction::Profile(action) => is_structural(action),
            ProcessingDocumentAction::SetBypassed(_) => false,
        };
        self.stage_candidate(
            desired,
            operation.token,
            structural,
            aggregate_reservations,
            active_write,
            |base| base.apply_document_operation(operation),
        )
    }
    fn stage_candidate(
        &mut self,
        desired: &EqDocument,
        token: OperationToken,
        structural: bool,
        aggregate_reservations: &[OperationToken],
        active_write: Option<bool>,
        apply: impl FnOnce(&EqDocument) -> io::Result<EqDocument>,
    ) -> io::Result<(bool, Option<OperationToken>)> {
        if aggregate_reservations.len() > MAX_OUTSTANDING_OPERATIONS
            || !aggregate_reservations.contains(&token)
            || self
                .pending
                .as_ref()
                .is_some_and(|pending| !aggregate_reservations.contains(&pending.token))
            || aggregate_reservations
                .iter()
                .enumerate()
                .any(|(index, token)| aggregate_reservations[..index].contains(token))
        {
            return Err(error(
                "EQ operation requires one existing aggregate reservation within the four-operation limit",
            ));
        }
        if active_write == Some(true)
            || self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.structural)
            || (structural && (active_write.is_some() || self.pending.is_some()))
        {
            return Err(error(
                "Structural EQ actions wait for ordered durable completion",
            ));
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.token == token)
        {
            return Err(error("EQ operation token is already buffered"));
        }
        let base = self
            .pending
            .as_ref()
            .map(|pending| &pending.document)
            .unwrap_or(desired);
        let document = apply(base)?;
        if &document == base {
            return Ok((false, None));
        }
        let superseded = self
            .pending
            .replace(BufferedEqWrite {
                token,
                document,
                structural,
            })
            .map(|pending| pending.token);
        Ok((true, superseded))
    }
}

#[cfg(test)]
#[path = "../../dev/tests/eq_settings.rs"]
mod tests;
