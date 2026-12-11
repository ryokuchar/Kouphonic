//! One bounded setup allocation; the same original Renderer still returns after join.
use super::{t, Result};

pub(super) struct RendererOwner(Box<[t::Renderer; 1]>);
impl RendererOwner {
    /// Keep raw transport return values out of the enclosing decoder frame.
    /// This is setup-only and runs after the same original row reservation.
    /// A failed allocation drops Writer/Renderer/Control before that row ends.
    #[inline(never)]
    pub(super) fn transport(
        decision: &super::policy::Decision,
        fence: t::Fence,
        slot_frames: usize,
        buffer_frames: usize,
    ) -> Result<(t::Writer, Self, super::Arc<t::Control>)> {
        #[cfg(all(windows, any(test, feature="ordinary-owner-verification")))]
        let _allocation_audit = crate::owner_oom_support::transport_scope();
        Ok(t::transport_map(decision, fence, slot_frames, buffer_frames, Self::new)?)
    }
    pub(super) fn new(renderer: t::Renderer) -> t::Result<Self> {
        #[cfg(all(windows, any(test, feature="ordinary-owner-verification")))]
        let _allocation_scope = crate::owner_oom_support::owner_scope(
            std::alloc::Layout::new::<[t::Renderer; 1]>());
        // Allocate off render, inside the original construction reservation.
        // Exact capacity also ensures into_boxed_slice needs no shrinking allocation.
        let mut storage = Vec::new();
        storage.try_reserve_exact(1).map_err(|_| t::Error::Capacity)?;
        if storage.capacity() != 1 {
            return Err(t::Error::Capacity);
        }
        storage.push(renderer);
        let storage: Box<[t::Renderer; 1]> = storage.into_boxed_slice()
            .try_into().map_err(|_| t::Error::Invariant)?;
        Ok(Self(storage))
    }
    #[cfg(feature="ordinary-owner-verification")]
    pub(super) fn allocation_identity(&self)->usize{self.0.as_ptr()as usize}
    // Legacy unit probes return the quiesced raw graph, off native service.
    #[cfg(test)]
    pub(super) fn into_inner(self) -> t::Renderer {
        let [renderer] = *self.0;
        renderer
    }
}
impl std::ops::Deref for RendererOwner {
    type Target = t::Renderer;
    fn deref(&self) -> &Self::Target { &self.0[0] }
}
impl std::ops::DerefMut for RendererOwner {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0[0] }
}
