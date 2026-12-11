# Kouphonic local Slint core ownership extension

Based on the exact crates.io `i-slint-core` **1.18.1** package, repository
https://github.com/slint-ui/slint, commit
`372cf0ee5577c3dfec309a45e7b778ba4e81b734`, VCS path `internal/core`.
The root `[patch.crates-io]` selects this preferred modified source. The registry
cache is untouched. The upstream normalized Cargo manifest, original manifest,
VCS metadata, all copyright/SPDX headers, README and complete LICENSES directory
are preserved. Kouphonic uses the upstream GPL-3.0-only option; no new license
clearance or public distribution is claimed.

The exact original registry `.crate` is preserved in
`dev/research/sources/artwork-pool-slint-1.18.1/i-slint-core-1.18.1.crate`.
Its SHA-256 is `ed2ea15059d70bc31b1a8b1eb4c34f2c5df04cb7e53f36179b43c0261231d646`,
verified against the original root Cargo.lock registry checksum before wiring.
`dev/artifacts/artwork-pool-20261025-r1/UPSTREAM_IDENTITIES.json` records every
original registry source file. That packet also preserves both original edited
files and the minimal `slint-core-1.18.1-artwork.patch`.

The artwork ownership changes are in `sharedvector.rs` and `graphics/image.rs`.
They add the following APIs.

- `SharedPixelBuffer::try_make_mut_slice_unique(&mut self) -> Option<&mut [Pixel]>`.
- `SharedPixelBuffer::allocation_bytes(&self) -> Option<usize>`.
- `SharedPixelBuffer::allocation_bytes_for_size(width, height) -> Option<usize>`.

The first delegates to a crate-private SharedVector Acquire sole-owner check and
returns initialized mutable pixels without COW/allocation/refcount mutation.
Static or shared vectors refuse. No weak resurrection or external pixel pointer
is added. Exclusive mutable borrowing excludes cloning this handle during use;
any other safe owner keeps the atomic count above one. The last other owner's
SeqCst decrement supplies Release ordering paired with the Acquire load.
The mutable slice uses upstream data_ptr's full-allocation provenance.

The checked extent uses Layout::array + header Layout::extend, exactly matching
upstream's allocator/deallocator layout, including capacity/header/alignment gap.
It excludes allocator bookkeeping and OS retention. Static storage returns0.
The preallocation extent covers the exact-size `new`/`clone_from_slice` paths;
the artwork pool verifies the realized capacity extent equals that admission.
The existing constructors still have their upstream overflow/panic semantics;
Kouphonic checks dimensions/extent before calling them.

`textlayout/sharedparley.rs` also reads the text and link-color properties when retrieving a shaped layout so the caller retains its dependency on the live content after the cache entry is swept.

No renderer, ABI/layout, refcount operations, Send/Sync implementation, allocator,
C++/FFI seam, texture cache or notifier is changed. Reuse of pixel storage requires
retirement of all Slint Image/scene/model owners; this source seam does not prove
native process memory reclamation. Independent ownership review and final host
teardown/native gates are recorded in the handoff.
