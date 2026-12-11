# Exact-grid invariant calculation supplement

2026-11-09. Rubato 0.16.2 and these local scheduler additions retain MIT terms.
The existing registry archive, original vendor.patch, patch-manifest.json and
PATCH.md are historical provenance and remain unchanged. The current rate
envelope already differs from that original patch as described in ../README.md.
This supplement records a further, separate source identity; it does not
relabel the historical source or extend historical native qualification.

Only `vendor/rubato-0.16.2/src/fixed_grid.rs` changes production behavior here.
The grid's admitted denominator D is divisible by both the reduced source-phase
denominator d and output rate o. Previously, each coordinates call computed
`a = remainder * (D/o)` and `b = q_rem * (D/d)`. Setup now stores D/o and b in
place of q_rem and d. Since q_rem < d, b < D, so this setup product cannot
overflow. Existing checked D*256 admission and all error priorities remain.
The numerator, integer index/phase, remainder cast to f64 and final division
are unchanged. The two u128 replacements preserve grid storage and do not add
an allocation, buffer, owner, CPU feature or resource charge.

`grid-invariants-20261109.patch` applies to the exact pre-change grid retained in
`dev/validation/src-grid-invariants-20261109/before/fixed_grid.rs`.
`grid-invariants-20261109.json` binds the pre-change/current source and supplement.
The GPL-3.0-only verification harness is retained under that same development
evidence directory, together with original/final executables, actual exits,
synthetic output/accounting comparisons and matched Release timings.

This is an invariant calculation optimization. History movement, partial-chunk
copying, input/output capacity, finite checks, filter bank and SIMD/cubic dot
products, rational budgets, seek anchoring and EOF zero extension are unchanged.
No measured whole-player CPU, memory, scheduling, device or acoustic claim follows.
