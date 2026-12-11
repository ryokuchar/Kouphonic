---
name: kouphonic-dsp
description: Work on Kouphonic processing.
---

# Processing procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
Separate Saved, admitted, submitted and Applied; authenticate full source/output/precision identity and separate startup, live and master admission.
Apply normalization and header gain once; retain old audio on refusal.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Review and checks

Trace native precision and supplied representation through matrix, rate conversion, EQ and final packing.
Check once-only header/source/master gain, headroom and successful-write publication with independent numerical controls appropriate to the change.
Distinguish conversion's `ordinary_eq` flag from the separately integrated EQ core.
Check failure and Busy paths against the existing admitted owner, and retain all owners through their real retirement.
