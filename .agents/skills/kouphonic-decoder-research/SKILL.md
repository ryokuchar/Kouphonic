---
name: kouphonic-decoder-research
description: Work on Kouphonic decoder/runtime.
---

# Decoder/Runtime procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
Select profile before output; preserve source lease, native precision, sticky errors and read/seek/drain distinctions.
Bound work and retain resources until actual completion and original-owner join.
Use independent nonempty PCM/count/seek/EOF controls.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Implementation checks

Use the [profile table](../../../docs/domains/decoder-runtime.md#selection-and-support-scope) and inspect the precise backend before choosing tests.
Propagate explicit FFmpeg read errors, rather than turning them into EOF.
Retain packets across EAGAIN until the consumer accepts or retires them.
For replay seek, renew bounded slices only on positive consumed decoded-frame progress; check cumulative work separately.
Test nonempty independent PCM, counts, seek suffix and EOF plus corruption, cancellation and completion/owner retirement.
A component or candidate graph result is not application/device qualification.

## Native boundary

For FFmpeg work, read [the host guide](../../../native/optional-ffmpeg/README.md) and distinguish the compiled ordinary graph from test-only or candidate bindings.
Check original startup-thread ordering, the exact source and binary identities, ABI and dependency graph.
A native build, direct smoke, independent oracle or historical pass answers only its own scoped question; none alone grants ordinary runtime admission.
