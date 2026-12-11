---
name: kouphonic-wasapi
description: Work on Kouphonic playback/output.
---

# Playback/Output procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
Keep COM ownership on the correct thread, negotiate actual formats and preserve consumed clocks.
Render is preallocated and bounded.
Distinguish output ACK, I/O completion and joins; device loss preserves intent.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Review and checks

For transport changes, trace the matching output acknowledgment, coherent consumed-clock capture and original owner join separately.
An unavailable clock keeps the capture pending; a display cache is not a resume fence.
Check explicit seek/stop precedence, pause/resume and device loss with focused controls.
For format changes, inspect actual tuple, speaker roles and final packing; do not turn a synthetic or one-endpoint observation into a general device claim.
