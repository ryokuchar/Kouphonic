//! Cached bounded Information projection. Nested models retain original admission.
use super::{InformationRow, InformationValue, MainWindow};
use kouphonic::{
    application::ApplicationSnapshot,
    library_fields::{
        FieldId, FieldRegistry,
        information::{Information, ProjectionLease},
    },
};
use slint::{Model, ModelNotify, ModelRc, SharedString};
use std::sync::Arc;
struct Rows<T: Clone + 'static> {
    rows: Vec<T>,
    _lease: Arc<ProjectionLease>,
    notify: ModelNotify,
}
impl<T: Clone + 'static> Model for Rows<T> {
    type Data = T;
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_data(&self, i: usize) -> Option<T> {
        self.rows.get(i).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
fn model<T: Clone + 'static>(rows: Vec<T>, lease: &Arc<ProjectionLease>) -> ModelRc<T> {
    ModelRc::new(Rows {
        rows,
        _lease: lease.clone(),
        notify: ModelNotify::default(),
    })
}
fn values(
    info: &Information,
    registry: &FieldRegistry,
    role: usize,
    token: &SharedString,
) -> Vec<InformationValue> {
    let Some(field) = info.roles.fields[role] else {
        return vec![InformationValue {
            text: "—".into(),
            ..Default::default()
        }];
    };
    // Missing fields keep the empty placeholder without allocating credentials.
    let mut field_token: Option<SharedString> = None;
    let linked = field != FieldId::TITLE && registry.field(field).is_some_and(|f| f.sidebar);
    let mut values = info
        .values
        .iter()
        .filter(|v| v.field == field)
        .map(|v| {
            let field_token = field_token.get_or_insert_with(|| field.get().to_string().into());
            InformationValue {
                scope: token.clone(),
                text: SharedString::from(v.text.as_str()),
                field: field_token.clone(),
                ordinal: v.ordinal as i32,
                linked,
            }
        })
        .collect::<Vec<_>>();
    if values.is_empty() {
        values.push(InformationValue {
            text: "—".into(),
            ..Default::default()
        });
    }
    values
}
pub(super) fn project(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
) -> Option<Arc<Information>> {
    let Some(info) = current(snapshot) else {
        view.set_information_rows(ModelRc::default());
        view.set_playing_artist_values(ModelRc::default());
        return None;
    };
    let registry = snapshot.fields.registry.as_ref()?;
    let scope = content_token(snapshot, view.get_information_visit());
    let Some(lease) = info.admission.projection() else {
        view.set_information_rows(ModelRc::default());
        view.set_playing_artist_values(ModelRc::default());
        return None;
    };
    view.set_information_rows(rows_with_lease(info, registry, &scope, &lease));
    view.set_playing_artist_values(artist_values(info, registry, &scope, &lease));
    Some(info.clone())
}
pub(super) fn current(snapshot:&ApplicationSnapshot)->Option<&Arc<Information>> {
    snapshot.metadata.information.as_ref().filter(|info|snapshot.fields.semantic_ready()
        && snapshot.fields.registry.as_ref().is_some_and(|r|r.information_roles()==info.roles)
        && snapshot.artwork_target.as_ref().is_some_and(|t|t.track==info.track && t.database==info.database && t.source==info.source)
        && info.database==snapshot.database_generation)
}
pub(super) fn content_token(snapshot: &ApplicationSnapshot, visit: i32) -> String {
    let Some(target) = snapshot.artwork_target.as_ref() else {
        return String::new();
    };
    let revision = current(snapshot).map_or(0, |info| info.revision);
    format!("i:{}:{}:{revision}:{}:{visit}", target.incarnation, target.track.get(), target.database)
}

/// New actions still require the exact current document proof.
pub(super) fn token(snapshot: &ApplicationSnapshot, visit: i32) -> String {
    let Some(proof) = snapshot.fields.action_proof().filter(|_| snapshot.artwork_target.is_some()) else {
        return String::new();
    };
    format!("{}:{proof:?}", content_token(snapshot, visit))
}

#[cfg(test)]
pub(super) fn rows(
    info: &Information,
    registry: &FieldRegistry,
    token: &str,
) -> Option<ModelRc<InformationRow>> {
    let lease=info.admission.projection()?;
    Some(rows_with_lease(info,registry,token,&lease))
}
fn rows_with_lease(
    info:&Information, registry:&FieldRegistry, token:&str, lease:&Arc<ProjectionLease>,
) -> ModelRc<InformationRow> {
    let token = SharedString::from(token);
    let mut rows = Vec::with_capacity(5);
    // Several roles can bind the same field. Their text, ordinal credentials
    // and scope are identical, so retain one admitted value model per field.
    let mut cached: Vec<(Option<FieldId>, ModelRc<InformationValue>)> = Vec::with_capacity(8);
    let mut role_values = |role: usize| {
        let field = info.roles.fields[role];
        if let Some((_, values)) = cached.iter().find(|(id, _)| *id == field) {
            return values.clone();
        }
        let values = model(values(info, registry, role, &token), lease);
        cached.push((field, values.clone()));
        values
    };
    for role in [0, 1, 2, 6, 7] {
        if role == 2 {
            if info.roles.fields[2..6].iter().all(Option::is_none) {
                continue;
            }
            // Multiple numeric values have independent native origins. Do not
            // invent number/total pairs by zipping their selected ordinals.
            let multiple = [2..4, 4..6].map(|roles| roles.into_iter().any(|r|
                info.roles.fields[r].is_some_and(|id|
                    info.values.iter().filter(|v| v.field == id).count() > 1)));
            if multiple.iter().any(|multiple| *multiple) {
                for (pair, start) in [2, 4].into_iter().enumerate() {
                    if multiple[pair] {
                        for r in start..start + 2 {
                            if let Some(field) = info.roles.fields[r] {
                                let icon = registry.field(field).map_or(if r < 4 { 5 } else { 6 },
                                    |f| super::field_settings::effective_icon_index(f) as i32);
                                rows.push(InformationRow {kind: (8 + r) as i32, icon,
                                    values: role_values(r), ..Default::default()});
                            }
                        }
                    } else if info.roles.fields[start..start + 2].iter().any(Option::is_some) {
                        rows.push(pair_row(info, registry, &token, lease, pair == 0, pair == 1));
                    }
                }
                continue;
            }
            rows.push(pair_row(info, registry, &token, lease,
                info.roles.fields[2..4].iter().any(Option::is_some),
                info.roles.fields[4..6].iter().any(Option::is_some)));
        } else if let Some(field) = info.roles.fields[role] {
            let icon = registry
                .field(field)
                .map_or(0, |f| super::field_settings::effective_icon_index(f) as i32);
            rows.push(InformationRow {
                kind: role as i32,
                icon,
                values: role_values(role),
                ..Default::default()
            });
        }
    }
    model(rows, lease)
}

fn pair_row(
    info: &Information, registry: &FieldRegistry, token: &SharedString,
    lease: &Arc<ProjectionLease>, track: bool, disc: bool,
) -> InformationRow {
    let entries = (2..=5).map(|role| {
        if role < 4 && track || role >= 4 && disc {
            values(info, registry, role, token).remove(0)
        } else {
            InformationValue::default()
        }
    }).collect();
    let icon = |first: usize, second: usize, fallback: i32| {
        info.roles.fields[first].or(info.roles.fields[second])
            .and_then(|id| registry.field(id))
            .map_or(fallback, |f| super::field_settings::effective_icon_index(f) as i32)
    };
    InformationRow {
        track_icon: icon(2, 3, 5), disc_icon: icon(4, 5, 6), kind: 2, icon: 5,
        values: model(entries, lease), track, disc,
    }
}

// Dock and card borrow one bounded SQL snapshot and one projection reservation.
// Ordinals come from SQL; joined or truncated display labels never identify groups.
pub(super) fn artist_values(info:&Information,registry:&FieldRegistry,token:&str,lease:&Arc<ProjectionLease>) -> ModelRc<InformationValue> {
    let Some(field)=registry.roles.artist else {return ModelRc::default()};
    let linked=field!=FieldId::TITLE && registry.field(field).is_some_and(|f|f.sidebar);
    let mut remaining=48usize;
    let mut result=Vec::new();
    for value in info.values.iter().filter(|v|v.field==field) {
        if remaining==0 {break;}
        if !result.is_empty() {remaining=remaining.saturating_sub(2);}
        let text:String=value.text.chars().take(remaining).collect();
        remaining-=text.chars().count();
        if text.is_empty() {break;}
        result.push(InformationValue {text:text.into(),field:field.get().to_string().into(),ordinal:value.ordinal as i32,scope:token.into(),linked});
    }
    model(result,lease)
}
