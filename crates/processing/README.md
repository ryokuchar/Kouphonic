# Typed conversion and EQ core

Integer and float ingress selects storage/scalar shape outside the sample loops, with complete padding/finite validation before any destination write.
Equal-rate floating owners omit the unused SRC transpose bank; their scratch accounting follows actual storage.
Each such owner removes 512 * output channels * scalar bytes, while rate-changing banks and core reservations retain their prior shape.
Use [evidence and fixture guidance](../../docs/EVIDENCE_AND_FIXTURES.md) to select and interpret retained precision, refusal, allocation and scoped synthetic timing records.

GPL-3.0-only under the repository [LICENSE](../../LICENSE).
This production crate, re-exported as `kouphonic::processing`, contains worker conversion, borrowed final packing and the separate `eq` numerical core.
It owns no decoder, native loader, endpoint, thread, queue, settings or database.
Application and typed transport integrate these components; this crate alone cannot grant runtime admission.

The [processing domain](../../docs/domains/processing.md) owns current product behavior, startup/live scope and qualifications.
This guide owns the local conversion/packing API contract.
The [DSP skill](../../.agents/skills/kouphonic-dsp/SKILL.md) routes reusable publication, numerical and qualification procedures.

## Plan and input admission

`Plan::new(ConversionConfig)` validates source facts, exact output tuple inputs, typed precision/representation, matrix, phase, slot and complete native-period admission before `Pipeline::new` allocates worker storage.
Output tuple support and initialization must already be established by the output owner.
This module does not enumerate/probe tuples or silently substitute another format.

`Pipeline::push(Input)` accepts at most 512 presentation frames in borrowed planar/interleaved `SuppliedSamples` storage. `Input.spec.native` retains original decoder precision; `Input.samples` describes the actual supplied storage.
I32 is native normalized left-aligned integer PCM; F32 is native f32; F64 is native f64 or already normalized/materialized f64 from native f32/integer when the validated plan selects F64. `NativeSamples` re-exports the `SuppliedSamples` enum, including variant imports such as `use NativeSamples::{F32, F64, I32}`.
F64 never narrows into an F32 plan or enters an exact-I32 plan.

The f64 copy does not normalize integer provenance a second time.
The caller must have materialized directly to f64 without an app-owned f32 staging copy; native labels alone cannot prove that ownership history.
Native borrowed routes remain available.
No ordinary matrix/SRC/master gain may have run upstream.
Mandatory backend trim/header gain remains backend-owned and applies once.
Its validated source spec, exact next source frame and complete identity must match.

Precision selection/copy precedes semantic matrix, then typed identity/SRC.
Unity speaker placement copies bits instead of summing signed zero; folded matrices use the accepted core.
Equal-rate floating input copies the mapped interleaved span directly into owned pending storage, avoiding the planar identity round trip.
Pipeline retains rational counts, backpressure and EOF checks; equal-rate seek has no preroll.
SRC filter/math and nonidentity processing are unchanged.

No intermediate clamp.
A pending result must be completely published before another push or EOF call; `Busy` consumes nothing.
Zero returned content means buffering, never EOF.

## Publish to fixed slots

`publish(&mut BlockPool, &SlotToken)` splits returned SRC content to fixed slots.
It returns exact block metadata only after complete publication.
The caller owns the pool and every token; the pipeline stores/drops none.
Supply the same-layout, same-rate pool, slots no larger than configured `slot_frames`, and this plan's exact representation/valid bits.
Wrong scalar types fail before publication.
The existing pool hides unpublished I32 valid bits: a wrong valid-bit slot that passes pool validation is immediately recycled before return, with pending content/cursor preserved.
Do not queue a token unless `publish` returns metadata.
Prepared PCM views provide checked range copies into caller-owned storage.

## Render packing and resource charges

`PackPlan::{pack,pack_range}` is the borrowed render boundary.
It checks current owner identity, representation, active mask, rational mapping, phase and spans.
Provide current master gain/mute on every submission.
Strict integer-prepared blocks re-evaluate gain/mute/ramp eligibility; lost bypass uses the accepted precision-appropriate scalar packer immediately.
Force-f64 never selects I32/f32 prepared storage or narrows until final encoding.
A ramp flag disables strict bypass but does not implement a ramp; the integrating scalar/ramp owner supplies actual current gain at its bounded submission granularity.
Current output-only gain admission and once-only application belong to the processing domain.

`pack` requires a complete block no larger than the admitted native period. `pack_range` handles block suffixes/native boundaries and adjacent A/B segments.
It copies only the requested frame range into the prefix of caller-owned typed scratch, then packs that range of at most one admitted native period.
Scratch must match the prepared scalar type and hold at least `frames * channels` samples.
Empty ranges through the published end are valid; invalid ranges fail before copying.
No borrowed pool data escapes and no render allocation is added.

For existing caller compatibility, `Resources.staging.prepared_bytes` still reserves the greater of complete native-period prepared storage and one complete slot, <=1 MiB.
Reserve the separate native byte staging <=512 KiB.
A future output owner may reuse that typed scratch across calls, but mixed-precision handoff must explicitly reserve matching f32/f64/I32 destinations with an aggregate accounting plan.
No bytes are packed ahead using stale gain.
Failed packing must not submit/advance the ledger.

Worker PCM scratch (including accepted SRC scratch) <=8 MiB and filter state <=16 MiB are admitted separately. `Resources` exposes these source-derived capacity bounds, pool and staging charges.
They are not whole-process memory measurements.
The caller must add decoder buffers/native allocations, encoded windows, rings/control/ledger metadata and retained presentation/source facts to its process admission.
Native period admission never truncates a real period. `pool_plan()` provides the homogeneous default eight-slot plan under 2 MiB and 500 ms; P5h instead supplies one separately admitted mixed-representation `pcm::PoolPlan` sharing those same eight slots.
Never allocate a successor pool.

## Worker lifetime and cancellation

Every pipeline operation, setup, reconfiguration, cancel, reset and destructor is worker-only.
Pack methods use borrowed plans/blocks/tokens and allocate/free nothing.
The integrating render queue must return owned tokens by move through a fixed retirement lane to the worker, including all stale/rejected/canceled entries.
It must retain/reclaim at most the admitted pool capacity, not drop overflow or final tokens on render.
Before shutdown: output stop ACK, close render access, return every in-flight token and join its original owners, then destroy tokens, pool and processor on worker.
A pool brand can outlive its pool via a token; its final token drop can free memory.
This crate implements no queue or cross-thread retirement protocol.
The [typed transport](../../src/playback/typed_transport.rs) owns integration; a conversion API result alone is no evidence of completed render retirement.

Cancel/fatal error hides all pending output and is sticky.
Cancel preserves a previous primary error.
Pool/backpressure and refused reset admission preserve pending content.
Cancel does not recall published/device PCM: the output owner must advance its current epoch and acknowledge stop before reuse.
Passing an old queued identity as "current" violates the packing contract.
Reconfiguration uses new validated plan/worker ownership and a new owner-issued epoch, never mutation of a live plan or reuse of its old queue facts.

## Seek, EOF and timeline mapping

For seek, call `seek_plan(K)` and honor its exact returned `source_anchor` and preroll bound.
After output stop ACK, reset with a new epoch; decoder seek/discard must establish that exact anchor and supply every real source frame from there.
Decode-to-K alone is insufficient.
Charge target-anchor PCM work plus decoder encoded/coarse seek/time/readiness work externally; the 128 MiB accepted PCM work limit is not resident storage.
Explicit seek/Resume uses q=0; a carried-phase processor returns `PhaseResetRequiresSetup` and must be retired/reconstructed with q=0 off render.
This preserves the accepted immutable-phase API.

At actual decoder EOF after drain/trim/finalize success only, call `finish_after_verified_eof` repeatedly, publishing every returned extent before the next call.
Actual observed endpoint must match the known exact total when present.
The accepted 32-call SRC drain/zero extension and final rational budget remain unchanged. `completion()` becomes available only when final content is published; its `frames` is the absolute segment output endpoint (including the seek-suppressed prefix), not the number of newly emitted suffix frames.
It is ProducedEnd evidence, never device ConsumedEnd.
Carry `next` to the next serial segment only under P5h admission after old scratch/decoder retirement.

Nonidentity metadata records output ordinal j and initial q with exact `t=(j-q)*source/output`, `source_frames_per_output_frame=source/output` and `presentation=[max(0,floor(t(j))),max(0,floor(t(j+n))))`.
This interval is a floor-based content envelope; it is not a decoded-ahead cursor or independent rounding policy.
Identity preserves sample j directly and records mapping phase zero, while the count ledger carries its unchanged q.
A block can legitimately have a zero-width source envelope when upsampling.
Preserve ordinal/rational facts for P5h consumed clocks, including negative nominal source time at the first nonzero-phase output (the visible floor envelope clamps at zero).

## EQ integration and evidence

The conversion configuration's `ordinary_eq=true` flag still refuses setup; it does not select the separately implemented [EQ numerical core](src/eq/mod.rs).
Production EQ follows SRC through the Application/compiler and typed render DSP owners, with matching precision, native LFE/inserted planes excluded and reset/boundary tails discarded.
The private [Application admission](../../src/application/eq/admission.rs) joins actual conversion/source/output facts, numerical/cost/resource witnesses and current ownership.
Startup and live purposes have different bounded scopes; the domain table owns their current qualifications.
The EQ core itself owns no Saved persistence, live transaction or successful-write Applied acknowledgment.

Use the [processing domain](../../docs/domains/processing.md#integration-and-numerical-boundaries) for current integration and [evidence handling](../../docs/EVIDENCE_AND_FIXTURES.md) for retained component checks.
Supplied storage and original native precision remain separate facts; decoder and transport consumption ownership remain separate.

## Processing facts and ownership

The component provides numerical and conversion APIs; Application, transport and render owners must independently admit actual runtime facts.
Component or historical native results do not qualify a changed integration.

`ConversionFacts` remains private-created by an actual `Pipeline`; general precision, active/EQ masks, arithmetic quantum and integer-bridge requirement are available without the historical stereo/rate-pair helper whitelist.
Original native packing and actual prepared representation remain distinct.
Actual F32, F64 and I32 composition buffer lengths are audited against Resources.

`Plan::for_processing` selects floating storage directly in the policy's selected precision.
It does not implement the legacy `ordinary_eq` flag.
A strict integer Pipeline can prepare a worker-owned `FloatBridge` while both original and replacement resources remain charged. `apply_float_bridge` validates the complete unchanged configuration, converts pending mapped canonical integer samples once directly to the selected precision, and returns `WorkerConversionCut` at the next unpublished exact output ordinal.
Already published integer slots retain their bytes/type.
Identity SRC is the only strict-integer route, so this exchange does not reset an existing SRC engine, phase or source position.
The caller supplies common source-observation/intent/incarnation serials and original worker lifetime.
A completed/retired source cannot be reopened merely to force this cut.

`publication_pool_plan` caps worker publication at min(configured slots,512).
Construct that actual pool before using `publication_facts`; its returned frames, actual boxed payload and conservative aligned reservation describe the real allocation.
Pool/scratch/bridge/native/descriptor owners are distinct and must remain charged until actual release. `pcm::SoftwarePcmLayout` describes the API R2 eight movable + one aggregate + eight publication equation; T selects q and owns the complete TransportPlan, transaction staging and coverage proof.

`eq::scalar` resolves no metadata and owns no filter bank or cache.
A prepared `ScalarPlan` accepts a caller-qualified resolved gain, actual typed matrix basis, rate/precision and input basis.
Suppression is recomputed with EQ contribution zero.
Held/ramping kernels use the existing exponent-separated native scale and interpolation primitives, check actual finite inputs/products, preserve native rounding/subnormals, zero inserted planes and process at most256frames per call.
The small plan retains layout/activity, gain and scale rather than another matrix coefficient array. `ScalarTarget::project_precision` projects a held native scale to a successor mantissa lattice without a PCM conversion.
The caller applies host gain once, either through ScalarOnly or Filtered placement; backend header gain remains decoder-owned and master remains a separate final scalar.

PCM/matrix/SRC/filter storage and activity masks now share the eighteen known positioned-role ceiling and u32 masks.
Unknown/discrete bits and undefined new role folds refuse.
Exact known-role permutation/zero insertion is available; this grants no new decoder source profile.
Native LFE receives host gain without peaking filters, and inactive planes retain no audible state.
Actual typed matrix coefficients and histories remain independent per plane.

`CompiledDsp::filter_work` reports bounded section/multiply/add counts and actual state/descriptor sizes, excluding scalar/validation/SRC/packing/native work.
It provides no measured timing or scheduler permission. `FadeSwapPlan` provides two numerical output fade legs, each ceil(rate*20/1000) frames; R owns the prepared state swap, actual-state reversal, transaction receipts and off-render returns. `DspError::filter_numerical_limit` names only deterministic coefficient/pole/ certificate preparation limits.
Transient cache pressure, allocation errors and actual PCM/state/runtime failures cannot use that classification for fallback.

All integrating owner, stack/capture and aggregate resource admissions must charge current layouts; this guide does not relax their policy.
Exact layout observations and synthetic controls remain scoped to their recorded source and toolchain.

The matrix basis stores sorted nonzero row/column/native-coefficient-bit terms, with an explicit eighteen-term ceiling.
Adopted exact maps use at most one term per source role; legacy stereo folds use at most two per each of nine known legacy roles, and mono folds at most nine.
Additional-role folds are still undefined/refused.
This preserves exact equality without storing324dense entries and restores the existing ConversionFacts<2KiB check; it is not a hash-based qualification shortcut.
The actual MatrixBasis layout is416bytes on tested x64.

`DspCompiler::prepare_filter` returns closed P-owned `FilterPreparationOutcome`: Ready, TransientBlocked(CertificateOwnerRetirement), FilterInfeasible with a private-created exact-request numerical proof, or Failed.
The proof binds the filter specs, source/matrix/SRC basis, precision/rate/horizon and gain/peak/ suppression inputs and can be matched against the current request.
Invalid requests, canceled work and generic failures cannot acquire such a proof.
A maps it to shared display classifications only after complete pre-submit/current-owner admission.
Cache pressure registers against a real owner-retirement producer; there is no fabricated sequence, timer retry or permanent numerical fallback.

`prepare_filter` observes cancellation before entry and again after compilation before returning Ready, numerical FilterInfeasible or cache TransientBlocked.
Observed cancellation wins those classifications as Failed(Canceled); a generic compiler Failed cause retains its original error.
This changes no public API and provides no cancellation deadline or replacement for later owner/intent fences.

## EQ parameters and compatibility

Direct filter compilation validates matching peaks before coefficient design or certificate-cache mutation, including when every cache entry is pinned.
It also observes cancellation for empty profiles and before returning a completed bank.
The preparation wrapper retains its original parameter/error priority.

State compatibility compares borrowed descriptor facts and exact coefficient bits, with a shared section-presence mask replacing individual optional-bit tags.
Filter arithmetic, scale placement, histories, source/gain provenance and owner retirement remain unchanged.
Current x64 observations supersede the older key-dependent layout observations above: StateKey1904bytes, DspState20352bytes, GainTarget1960bytes, GainRampPlan2008bytes and GuardTargets3936bytes.
Each retained key saves248bytes; descriptor3896bytes and ramp logical scratch20352bytes are unchanged.
Existing integrating size/associated-byte accounting follows these actual layouts; no resource budget or admission gate is relaxed.

Retained synthetic correctness/allocation and finite Release timing results follow the [evidence and fixture rules](../../docs/EVIDENCE_AND_FIXTURES.md).
They do not establish whole-player CPU, process-memory, physical-device or runtime qualification.

## Prepared bridge facts for two-phase live admission

`FloatBridge::conversion_facts(&self) -> Result<ConversionFacts>` observes the actual constructed replacement owner before the original worker applies it.
Installed Pipeline and prepared bridge use one private actual-owner audit: exact representation/selected precision, matrix source/target, actual SRC config/phase/ admission and owned composition buffers/pool reservations must match.
The bridge also checks that its replacement configuration still matches its captured origin.
This method borrows immutable state and creates no converter, PCM advance, watermark, published slot, current-owner permit or representation/source ID.

T can retain the bridge, reserve a fresh representation incarnation with the same source-binding serial and give A these actual future facts for candidate preparation.
Charge the old owner plus bridge inline/replacement resources and any separately reserved publication/Arc/descriptor owners.
Fact values contain no allocation lease: copying them or retaining an Arc does not retain the bridge's buffers or prove current source/intent currency.
Original T ownership and actual retirement remain necessary.

Only T/R's agreed transaction barrier and sole producer may subsequently apply the bridge, establish real W, publish the reserved-ID cutover before new typed slots and acknowledge actual writes.
Prepared facts neither freeze W nor reinterpret old queued I32.
The helper is a numerical/component seam and does not complete those downstream runtime handshakes.

## Filtered source gain projection and retained-bank setup

`CompiledDsp::project_source_gain(&GainTarget)` projects the actual P-produced effective global host scale onto B's native mantissa lattice and B's fixed certified interior/post placement.
The method takes a borrowed GainTarget; its Rust signature is `(&self, actual: &GainTarget) -> DspResult<GainTarget>`.
It checks the descriptor/certificate/horizon/native scale shape and derives input exponent with checked subtraction.
It performs no dB/log round trip, gain/tag/ suppression re-resolution, PCM normalization or history transfer, and leaves B's requested/effective gain record and normal target unchanged.
The effective host scale runs once inside Filtered; temporary fade and final master remain separate.
Current actual input/state still requires ordinary DspState checks on every window.

Prepare a B normal-to-normal gain ramp template off render with the existing prepare_gain_ramp.
Project the actual held/ramping old source target at the real boundary and reanchor the template. `GainRampPlan::reanchor_from_with_frames` validates the new-keyed anchor and uses a caller-reserved NonZeroU32 physical frame duration; the existing reanchor_from retains its original total.
Both are bounded fixed-layout operations with no allocation or certificate rebuild.
R's nominal source-ramp policy and T/R's phase/transaction reservations remain authoritative.

Default certificate capacity remains96.
The explicit setup constructor `DspCompiler::with_retained_banks(budget,banks)` supports1..=6retained full32band owners, reserving all32*banks certificate cells before streaming.
Use cache_bytes_for_retained_banks for the complete compiler-inline/certificate/Arc/ Vec budget, and configured_cache_bytes/certificate_capacity for actual selected capacity.
The design-metadata ring stays96entries.
Pins from descriptors or retained views cannot be evicted; a full configured cache stays transient until real return.

The tested x64 full charges are35416bytes for four banks and49240bytes for six; compiler inline is7768bytes.
Legacy/default CACHE_BYTES is28424bytes, capacity96, with8addedbytes charging its configured-limit field.
New full setup charges already include all inline state; do not add old CACHE_BYTES/INLINE_BYTES a second time.
A/R/T must adopt and charge the actual selected six-owner schedule before claiming its handoff eligibility.
P does not raise another owner's resource ceiling, create a native permit, reinterpret cache pressure as FilterInfeasible, or claim measured whole-process memory/work/timing from these layouts.

### Checked actual-scale transfer between processing modes

`CompiledDsp::project_scalar_gain(&ScalarTarget)` and `ScalarPlan::project_filter_gain(&GainTarget)` project an actual held/ramping effective global host scale onto the destination native precision.
The filtered destination derives its own certified input/interior/post placement and state key. `ScalarPlan::project_source_gain(&ScalarTarget)` is the checked scalar-to-scalar equivalent; the existing unchecked `ScalarTarget::project_precision` remains available for already checked P-produced targets.
No dB/log conversion, static target substitution, source/header normalization, suppression recomputation, history transfer or PCM operation occurs.
Destination requested/effective gain metadata, suppression and final ramp endpoint remain unchanged.

For an authenticated genuinely dry predecessor, `ScalarPlan::unity_target()` and `CompiledDsp::unity_gain_target()` return checked native unity anchors for those real destination plans.
They do not make bypass audible or authorize a mode change.
Reanchor the existing prepared destination scalar/filtered ramp using the actual anchor and the render owner's reserved physical duration.
A dry destination stays dry; processing/bypass intent transitions retain the ordinary fade/CAS/native-write transaction.
Only exact-compatible history may transfer under the separate existing state rules.

These APIs return `DspResult`, reject malformed native scales and retain typed precision/placement/certificate/overflow errors.
Native mantissa[1,2] (including rounded2) and exponent[-32768,32768] are preserved separately; they never first materialize an overflowing/underflowing scalar.
Actual PCM/state window checks remain mandatory, and runtime faults cannot select ScalarOnly fallback.
No new allocation, cache entry, retained owner, layout field or resource charge is added; the explicit finite six-bank compiler setup is unchanged.
Component controls exercise the mode crossings, native references, split/interrupted ramps, real 18-role/LFE content,32-band distributed scales, signed zero/subnormals and typed refusals.
Their evidence does not establish root/native/performance acceptance.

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

### Unsigned subbyte source precision

IntegerSpec accepts unsigned container8 with declared valid1..8, for Left and Right alignment.
It masks the declared bits after alignment, subtracts the declared midpoint2^(valid-1), and left-normalizes once to canonical signed I32.
Low padding in Left alignment and high padding in Right alignment are discarded.
Unsigned8 remains identical; wider unsigned containers remain rejected.
Signed normalization and all previous rate/7350Hz changes remain unchanged.

NativeI32 supplied to processing is already canonical signed-left storage; no unsigned bias or raw-byte normalization occurs a second time.
Stored8/validN unsigned/alignment provenance remains in NativeSample::Integer.
Adaptive keeps these exactly representable normalized levels in F32; ForceF64 materializes directly into F64.
Existing gain/mute, clipping, nearest/even packing and integer bypass checks stay in force.
All existing integer output encodings are at least 16bits, so unity subbyte output is exact upconversion.
No dither/noise, new packing format, owner, resource cap or new sample representation is introduced.
Decoder and ordinary-provider admission/joins remain their original owners' obligations.
