//! Test-only allocation identities. Weak observations do not retain curve payloads.
use super::*;
use std::collections::BTreeMap;
use std::sync::Weak;

#[derive(Clone, Debug)]
pub(crate) struct CurveRecord {
    pub id: usize,
    pub vertices_id: usize,
    pub len: usize,
    pub capacity: usize,
    pub vertex_limit: usize,
    pub weak: Weak<Curve>,
}
impl CurveRecord {
    fn observe(curve: &Arc<Curve>, vertex_limit: usize) -> Self {
        Self {
            id: Arc::as_ptr(curve) as usize,
            vertices_id: curve.vertices.as_ptr() as usize,
            len: curve.vertices.len(),
            capacity: curve.vertices.capacity(),
            vertex_limit,
            weak: Arc::downgrade(curve),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CurveSnapshot {
    pub bands_len: usize,
    pub bands_capacity: usize,
    pub curves: Vec<CurveRecord>,
}
impl CurveSnapshot {
    /// Only vertex backing capacity, excluding headers, keys and native storage.
    pub fn unique_vertex_capacity_bytes<'a>(
        snapshots: impl IntoIterator<Item = &'a Self>,
    ) -> usize {
        let mut unique = BTreeMap::new();
        for snapshot in snapshots {
            for record in &snapshot.curves {
                if record.capacity != 0 {
                    unique.entry(record.vertices_id).or_insert(record.capacity);
                }
            }
        }
        unique.values().sum::<usize>() * std::mem::size_of::<Vertex>()
    }
}
impl Cache {
    pub(crate) fn resource_snapshot(&self) -> CurveSnapshot {
        let curves = self
            .bands
            .iter()
            .map(|band| (&band.curve, BAND_VERTICES))
            .chain(
                [&self.composite, &self.active, &self.disabled_flat]
                    .into_iter()
                    .flatten()
                    .map(|entry| (&entry.curve, COMPOSITE_VERTICES)),
            );
        CurveSnapshot {
            bands_len: self.bands.len(),
            bands_capacity: self.bands.capacity(),
            curves: curves
                .map(|(curve, limit)| CurveRecord::observe(curve, limit))
                .collect(),
        }
    }
}
impl ResultView {
    pub(crate) fn resource_snapshot(&self) -> CurveSnapshot {
        let curves = std::iter::once((&self.composite, COMPOSITE_VERTICES))
            .chain(self.bands.iter().map(|(_, curve)| (curve, BAND_VERTICES)))
            .chain(self.actual.iter().map(|curve| (curve, COMPOSITE_VERTICES)))
            .chain(
                self.disabled_flat
                    .iter()
                    .map(|curve| (curve, COMPOSITE_VERTICES)),
            );
        CurveSnapshot {
            bands_len: self.bands.len(),
            bands_capacity: self.bands.capacity(),
            curves: curves
                .map(|(curve, limit)| CurveRecord::observe(curve, limit))
                .collect(),
        }
    }
}
