# Local Rubato patch identity and rationale

Base: official registry Rubato **0.16.2**, VCS
c20dfb7fa80fa43d0781312be67efe81f2607219, MIT, archive SHA-256
5258099699851CFD0082AEB645FEB9C084D9A5E1F1B8D5372086B989FC5E56A1.
Original archive/source are retained under the isolated Cargo home; the local
vendor directory is a distinct patched source identity, not an upstream release.
Original LICENSE.txt is byte-identical. The patch additions retain the MIT terms;
the host/harness retains the project's GPL-3.0-only license.

[vendor.patch](vendor.patch) and [patch-manifest.json](patch-manifest.json) bind
all original/patched files and nine changed/new source paths. Patch construction
reapplies every unified hunk in memory to exact originals and verifies the result.
The full vendored source is also retained, with its original notices. Rebuild
with the path dependency; replacing it with registry 0.16.2 loses these repairs.

## Narrow changes

1. Carry cutoff through f64 in sinc parameters/interpolator constructors and
   downsample multiplication. No intermediate f32 in the selected f64 processing
   path. Tap rounding uses integer ceil; admitted settings are unchanged.
2. Generate setup window/sinc values in f64. Compensated sum each phase and
   normalize it individually, then convert once into T. This fixes the measured
   global-normalizer phase/DC bias while keeping T PCM/state/SIMD/cubic arithmetic.
3. Add an optional exact fixed-grid scheduler to SincFixedIn's existing cubic
   branch, plus explicit reset/preflight and a position-limit error. Buffering,
   phase bank, scalar/SIMD dot products and cubic formula remain upstream code.
   No floating phase accumulation, variable ratio, custom kernel or general SRC
   rewrite. The original non-grid API is retained and is not the adopted path.

The scheduler decomposes j*src/out and q*src/out using checked integer quotient/
remainder arithmetic. It subtracts source anchor and consumed input as integers.
The reversed table shift -1/256 is applied in rational phase units; only the final
bounded cubic fraction becomes f64. Absolute positions never become f64, and
per-block rebasing cannot change phase. j*src fits u128 for u64 j and admitted
rates; common-denominator*256 is checked before allocation. Next ordinal and
input consumption use checked additions. Initial ordinal must match the source
anchor's output floor. Ratios cannot change while fixed-grid mode is active.

Ready output uses a conservative finite input-support guard and actual produced
counts. The wrapper enforces exact rational budgets, source-zero extension and
32-call maximum EOF drain, instead of interpreting API latency as content padding.
Anchors provide actual finite history and suppress early incomplete-history
samples. The separately checked absolute oracle catches consistent wrong restarts.

## Qualifications

Selected mode only: fixed rate, cubic, 256 phases, admitted 8–384 kHz/1–8 channels,
f32/f64. Scalar/SSE3/AVX-FMA DC and marker controls are observed on this host.
NEON cutoff signatures compile only on its target and remain unrun. Dynamic
ratios, FixedOut/FFT, invalid low-level generic parameters and other Rubato APIs
are not promoted. The wrapper supplies finite admitted rates/cutoff/taps.

The inherited upstream Rust 1.61 declaration is original metadata. This local
patch uses newer standard-library APIs (including integer div_ceil); no 1.61/MSRV
claim is made. Integration must retain the tested Rust 1.99 toolchain or separately
qualify its compiler. No public fork/release, dependency update or upstream claim.
