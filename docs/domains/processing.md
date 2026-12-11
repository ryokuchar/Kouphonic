# Processing

Peaking EQ profiles hold 0–32 points, 20–20,000 Hz, −24 to +24 dB and Q 0.1–20.
Points at or above the current Nyquist frequency remain stored but inactive.
Stable profile IDs and revisions do not redefine source identity or reset playback position.

ReplayGain uses captured tags without audio analysis, tag writes, hidden scans or playback-time metadata rereads.
Modes are Track, Album, Track fallback Album, Album fallback Track and Disabled; new profiles default to Track fallback Album.
The target defaults to −18 LUFS, with −23 available; separate preamps apply with and without eligible gain.
New profiles default to 0 dB with eligible gain and −10 dB without eligible gain; saved profiles retain their explicit values.
For Opus, within the selected scope R128 precedes classic ReplayGain before scope fallback.
R128 uses a −23 LUFS baseline and classic tags −18.
Mandatory decoder header gain applies once even when ReplayGain is disabled; host correction does not reapply it.
R128 peak is unknown; classic peak headroom requires matching association and, for Opus, a known header-adjusted basis.
Best-effort boost suppression is not a limiter.

The Equalizer uses the shared popup bounds below the notification area and extends over the playback controls.
The EQ controls scroll above a fixed footer that keeps Close equalizer visible.
In the profile dialog, the description and notices scroll above the fixed action buttons.
The editor and profile dialog use the [shared popup transitions](workspace-settings.md).

The global Disable EQ and ReplayGain processing control defaults unchecked.
Bypass preserves profile configuration but bypasses host EQ, ReplayGain/R128, both preamps and suppression.
Mandatory header gain, required conversion and final player gain/mute remain active.
EQ skips LFE and inserted planes; source scalar applies to content LFE.

Saved intent, admitted intent, prepared/submitted state and successful-write Applied are distinct.
A durable save can remain deferred while admitted audio continues.
When the current track can restart at its consumed position, a deferred live edit offers **Apply now** in the notification.
That explicit restart captures the saved EQ revision for startup qualification with the session's active output preferences.
An interrupted restart keeps the saved edit and its notification reports the interruption after original output retirement.
Definite refusal preserves admitted audio and requires a fresh explicit attempt; transient Busy can retain the latest bounded explicit Pending desire until a real progress wake.
Play after Stop/EOF, explicit replay or manual replacement may capture Saved for a new source.
Pause/Resume, seek, same-source recovery, automatic successor/restart, compiler retry and rebuffer retain admitted intent; they cannot capture unrelated deferred Saved.
Every new output still needs admission.
Applied identifies content accepted by a successful native write, not a preference, preparation or timer.

Preserve native precision and source/header gain provenance; widening F32 does not add native precision.
Startup, live transition, source exchange and master output have separate admission purposes and lifetime keys.
A refused candidate must not displace admitted audio.
Retire resources on their original owner after actual completion.
These adopted behaviors do not establish complete qualification across codecs, profiles, devices or output tuples.
See src/application/eq, src/eq_contract and crates/processing for current implementation.

## Integration and numerical boundaries

The [processing crate guide](../../crates/processing/README.md) describes typed conversion and borrowed packing; the separate [EQ core](../../crates/processing/src/eq/mod.rs), [application coordinator](../../src/application/eq) and [typed render owner](../../src/playback/typed_transport/dsp.rs) integrate profile processing.
In particular, the conversion configuration's `ordinary_eq` refusal does not mean the separate EQ engine is absent.
A crate constructor or supported codec name alone is not runtime admission.

Native source precision and supplied storage are separate facts.
Select precision before semantic matrix and rate conversion; normalized integer data must not be normalized twice.
ForceF64 requires direct F64 materialization, not an F32 intermediate.
Preserve finite headroom through processing, with final gain and clipping/quantization at packing.
The older [conversion path](../../src/playback/conversion.rs) likewise preserves finite F32 headroom until final packing; it cannot establish full native PCM32 precision.
Already submitted device samples cannot be retroactively changed by a gain edit.

A native write is the acceptance transaction for its content spans.
Packing, padding, preparation or a preference change alone cannot publish Applied; failed packing or writing must not advance the accepted ledger.
Return borrowed pool tokens and destroy worker-owned resources on their original owners only after output access is fenced and all in-flight work has returned.
