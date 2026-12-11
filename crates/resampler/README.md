# Production SRC source adoption

The host wrapper is GPL-3.0-only under the repository [LICENSE](../../LICENSE). `src/lib.rs` is the production facade over the retained wrapper in `src/accepted.rs`: it selects the adjusted fixed-input cubic/256-phase rational grid; equal rates use the direct identity path.
The `qualification` feature is required and enabled by default to compile that source.
It grants no additional public candidate mode. `admit` supplies preallocation capacity admission; composition verifies predicted against actual SRC admission.

## Source and provenance

The retained original vendor patch describes the r3 tree, which was the unchanged r2 patched candidate.
The current tree additionally includes the 7350 Hz rate-envelope extension below and the [grid invariant supplement](provenance/GRID_INVARIANTS.md).
Rubato and the local patch additions are MIT licensed; retain `vendor/rubato-0.16.2/LICENSE.txt`.
The vendor's inherited Rust 1.61 metadata is not a supported MSRV claim for this patch.
Tested tooling is Rust/Cargo 1.99 x64 Windows MSVC; other CPU/compiler modes remain unqualified.

`provenance/` retains the official 0.16.2 registry archive, exact nine-file `vendor.patch`, original/patched hash manifest, and unchanged patch rationale `PATCH.md`.
Archive SHA-256: `5258099699851CFD0082AEB645FEB9C084D9A5E1F1B8D5372086B989FC5E56A1`.
Patch SHA-256: `FFC44AAF1D19AF9DC03696D14A7ED4D7767C40E3A6EEDFB59BE143C1110DD5BA`.
The original upstream commit is `c20dfb7fa80fa43d0781312be67efe81f2607219`.
Do not replace the path dependency with unpatched registry Rubato 0.16.2.
This durable placement has no runtime/build dependency on `dev/research`.

The exact-grid scheduler computes its common-denominator output scale and scaled source-phase remainder once at setup/reset.
These replace two existing u128 fields, preserving the 112-byte x64 grid, admission checks, coordinate bits, floating conversion order and all buffer/filter/seek/drain behavior.
This removes two invariant integer divisions and one multiplication from each coordinate call.
Use [evidence and fixture guidance](../../docs/EVIDENCE_AND_FIXTURES.md) to select and interpret retained numerical, SRC and scoped Release timing records.

## Evidence and delivery limits

Retained component results follow the [evidence and fixture rules](../../docs/EVIDENCE_AND_FIXTURES.md); they do not establish distribution clearance.
Preserve source, patch, notices and corresponding host source in future source and package inventories.
Review [license and distribution](../../docs/LICENSE_AND_DISTRIBUTION.md) separately.

### Finite rate-envelope extension (7350 Hz)

The current numerical PCM/conversion/SRC/EQ envelope is every integer rate in 7350..=384000 Hz, conditional on the existing checked phase, actual allocation, resource, native arithmetic and per-filter stability/certificate checks.
PCM exports MIN_SAMPLE_RATE, MAX_SAMPLE_RATE and sample_rate_supported; SRC exports matching constants.
AAC7350 is an existing codec-supported rate, so the previous 8k floor was an avoidable shared implementation restriction.
Decoder/source and actual native output qualification remain separate.
Bands at or above the actual output Nyquist remain inactive, preserving their configuration.

The local Rubato fixed_grid.rs rate predicate is extended identically; no upstream resampling algorithm, dependency version or license changed.
Exact rational arithmetic remains checked, adjusted taps remain capped at4096, SRC scratch/filter caps remain8/16MiB and all PCM/aggregate resource screens remain.
At the new worst ratio384000/7350, a constructed18-role F64 SRC reports 3,928,032scratch bytes for upsampling, and9,652,656filter-state bytes for downsampling (separate owners; not process RAM or root admission).

The outside7350..384000 region is unvalidated current implementation scope, not a hardware/acoustic impossibility.
Further positive-rate expansion requires a real supported source/output contract plus bounded ratio/filter-quality/resource proof, not guard deletion.
The current extension keeps the prior384k ceiling.
