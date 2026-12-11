//! Preserve the existing Unicode-scalar prefix without materializing full text.
//! Called on setup/worker error paths, never the render owner. A Display
//! implementation's independent allocations retain their own ownership.
use std::fmt::{self, Write};

const SCALARS: usize = 512;
pub(super) const BYTES: usize = SCALARS * 4;

struct Prefix<'a> {
    bytes: &'a mut [u8; BYTES],
    used: usize,
    remaining: usize,
}
impl Write for Prefix<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for (at, scalar) in text.char_indices() {
            if self.remaining == 0 {
                return Err(fmt::Error);
            }
            let width = scalar.len_utf8();
            self.bytes[self.used..self.used + width]
                .copy_from_slice(&text.as_bytes()[at..at + width]);
            self.used += width;
            self.remaining -= 1;
        }
        if self.remaining == 0 {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

pub(super) fn bounded(text: impl fmt::Display) -> String {
    let mut bytes = [0u8; BYTES];
    let used = {
        let mut prefix = Prefix {
            bytes: &mut bytes,
            used: 0,
            remaining: SCALARS,
        };
        // fmt::Error here is the intentional stop at the same original prefix.
        let _ = fmt::write(&mut prefix, format_args!("{text}"));
        prefix.used
    };
    // Only complete scalars copied from valid str slices enter the buffer.
    // A refused diagnostic must not abort or replace the original typed fault.
    // Empty detail is allocation-free. Complete Unicode scalars remain intact.
    #[cfg(feature="native-owner-hooks")]
    if super::ffmpeg::native_final::continuation::watch_diagnostic(&bytes[..used]){crate::native_owner_allocation::diagnostic_free_witness::arm(used);}
    let mut detail=String::new();
    let reserved={
        #[cfg(feature="native-owner-hooks")]
        let _request=(used!=0).then(||crate::native_owner_allocation::diagnostic_request(
            std::alloc::Layout::array::<u8>(used).expect("Bounded diagnostic extent"),
            super::ffmpeg::native_final::continuation::diagnostic_null(&bytes[..used])));
        detail.try_reserve_exact(used)
    };
    if reserved.is_ok(){detail.push_str(std::str::from_utf8(&bytes[..used]).expect("Diagnostic prefix remains UTF-8"));}
    detail
}
