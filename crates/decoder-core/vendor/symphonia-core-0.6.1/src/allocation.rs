// Symphonia
// This Source Code Form is subject to the Mozilla Public License, v. 2.0.
//! Explicit fallible constructor hooks. An observer is accounting, not a codec
//! profile permission, source identity or process-global singleton.
use crate::errors::{Error, Result};
use std::alloc::Layout;
pub trait AllocationObserver {
    fn request(&mut self, layout: Layout) -> Result<()>;
    fn work(&mut self, visits: u64) -> Result<()>;
    fn allocation_failure(&mut self, _layout: Layout) -> Error {
        Error::LimitError("fallible allocation")
    }
}
pub struct Unobserved;
impl AllocationObserver for Unobserved {
    fn request(&mut self, _: Layout) -> Result<()> {
        Ok(())
    }
    fn work(&mut self, _: u64) -> Result<()> {
        Ok(())
    }
}
pub fn vector<T>(n: usize, o: &mut dyn AllocationObserver) -> Result<Vec<T>> {
    let layout = Layout::array::<T>(n).map_err(|_| Error::LimitError("allocation extent"))?;
    if layout.size() != 0 {
        o.request(layout)?;
    }
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|_| o.allocation_failure(layout))?;
    if std::mem::size_of::<T>() != 0 && v.capacity() != n {
        return Err(Error::LimitError("unexpected vector capacity"));
    }
    Ok(v)
}
pub fn filled<T: Copy>(n: usize, value: T, o: &mut dyn AllocationObserver) -> Result<Vec<T>> {
    let mut v = vector(n, o)?;
    while v.len() < n {
        let end = (v.len() + 256).min(n);
        o.work((end - v.len()) as u64)?;
        v.resize(end, value);
    }
    Ok(v)
}
