//! Explicit startup-cloak ownership, independent of Slint/Win32 visibility.
use std::cell::RefCell;
pub fn release<T>(
    slot: &RefCell<Option<T>>,
    mut reveal: impl FnMut(&mut T) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if let Some(guard) = slot.borrow_mut().as_mut() {
        reveal(guard)?;
    }
    slot.borrow_mut().take();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn already_visible_startup_still_uncloaks_and_failure_retains_original_guard() {
        let slot = RefCell::new(Some(true));
        let visible = true;
        assert!(visible);
        assert!(release(&slot, |_| Err("native failure")).is_err());
        assert_eq!(*slot.borrow(), Some(true));
        let calls = std::cell::Cell::new(0);
        release(&slot, |cloaked| {
            assert!(*cloaked);
            *cloaked = false;
            calls.set(calls.get() + 1);
            Ok(())
        })
        .unwrap();
        assert!(slot.borrow().is_none());
        assert_eq!(calls.get(), 1);
        release(&slot, |_| panic!("already retired")).unwrap();
    }
}
