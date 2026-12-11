# Playback and output

WASAPI/COM objects belong to their original owner threads.
Negotiate and report actual endpoint, mode, format, valid bits and channel layout; do not silently substitute output or infer bit-perfect behavior.
Keep render work bounded and preallocated, without SQL, decoding, files, UI, heap growth, blocking control locks or synchronous logging.
Apply app gain without changing endpoint volume.

Consumed clocks, not decoded-ahead frames, define position.
Output acknowledgment, pending-I/O completion, decoder retirement and worker join are separate fences.
Preserve user intent on device loss; callbacks publish bounded flags and wake owners, which perform native work.
Do not fabricate driver deadlines or automatic safe retries.
Physical, acoustic and sustained results require their own scoped evidence.

Audio settings default to Shared mode.
Exclusive filters default to SourceFollow, Auto encoding and a retained 48,000 Hz fixed-rate value; precision defaults to Adaptive and LFE downmix is off.
Shared negotiation ignores the retained Exclusive filters.
A fixed-rate setting accepts an integer from 7,350 through 384,000 Hz; this is the current PCM/settings envelope, not a promise that an endpoint accepts every value.

## Selection and transport policy

Shared follows the actual Windows mix tuple.
Exclusive SourceFollow or strict Fixed rate and explicit encoding are negotiated without silently changing requested mode or rate.
Among complete supported tuples, preserve the best speaker mapping tier before favoring source rate.
Preserve exact known speaker roles; side and back are distinct.
Adopted positioned outputs extend through 18 known Windows roles; unknown positions, count guesses and undefined folds are refused.
Mapping stereo into a known larger layout preserves FL/FR and inserts zero in other channels, not synthesized upmix.
Conventional downmix follows its matrix and LFE policy.
These are policy requirements, not proof of physical or acoustic qualification.
See [selection implementation](../../src/playback/output_policy.rs).

Pause releases the output and retains consumed same-track position; internal Stop resets it.
A successor's Repeat policy is fixed before its first successful processing/submission.
Device loss preserves intent; do not silently resume on another endpoint.

Endpoint IDs remain opaque and Unicode-preserving.
Production query and output admission refuse empty IDs, embedded NUL, invalid native UTF-16 and IDs exceeding 4096 UTF-16 units.
Read-only enumeration admits at most 256 endpoints and 65,536 aggregate ID units, reserves the result vector fallibly and refuses the entire observation on failure rather than returning a truncated list.
These are application admission bounds, not Windows limits or a process-memory guarantee.

The notification owner resolves Default once and pins negotiation and opening to that exact endpoint.
Terminal callback reasons accumulate while one initial wake interrupts its owner; they are never cleared for that owner.
Setup observes the same notification fence between format probes and around initialization.
Explicit cancellation retains precedence at the control fence, actual native errors retain their identity, and callbacks do no COM work or waiting.
A blocked driver call remains non-preemptible; no native deadline is implied.

## Clock capture and output boundaries

In the controller, a coherent generation/position read is bounded to two attempts.
A display snapshot can retain the last coherent pair and mark the clock unavailable; that cached display value is not a final resume origin.
Continuation observes the matching output acknowledgment before capturing its clock.
If the clock is unavailable, retain the unresolved capture and request until progress; repeated Pause/Resume must not rebind it to the display cache.
Explicit Seek, Stop or replacement can supersede it.
See [controller](../../src/playback/controller.rs) and [clock controls](../../src/playback/clock_tests.rs).
No scheduling deadline follows from this bounded read.

A successful native write and a later consumed-clock observation answer different questions: the former accepts submitted content, while the latter advances position.
Submitted or padded frames alone do not prove consumption.
Output stop acknowledgment does not by itself complete source I/O or join its owner.

In the production facade, a validated same-source origin survives a Pause with no consumed content through its original task retirement receipt.
Resume uses that origin only after reusable source I/O, output-stop acknowledgment and original output-owner join; actual final consumption takes precedence, including movement during halt.
Explicit Seek and Stop retain precedence over that fallback.
A new output epoch has no available consumed clock until matching content is actually consumed.
Empty EOF telemetry may publish its validated position and duration, but cannot publish an available consumed clock while retirement is pending.
See [clock controls](../../src/playback/clock_tests.rs) and [verification limits](../VERIFICATION.md) for scoped checks.
