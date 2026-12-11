---
name: kouphonic-portable
description: Work on Kouphonic portable delivery.
---

# Portable Delivery procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
Bind exact compiler, source, native graph, configuration and notices to output.
Keep pristine delivery separate from consumed tests.
Use the [development layout](../../../docs/DEVELOPMENT.md#development-layout) for generated build state and fresh native candidates; never write through compatibility junctions into preserved inputs.
Reconstruction, relinking, clean-Windows and public release require separate evidence.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Build and evidence boundaries

Use the [local build/check routing](../../../docs/VERIFICATION.md#choosing-a-local-build-or-check) and inspect explicit Cargo targets, feature combinations and missing inputs before running a build.
Record the toolchain, flags, source and native graph identities and actual exit.
A portable-feature compile is not a staged distribution; keep a pristine deliverable separate from any consumed test copy and verify corresponding source, notices and clean-machine behavior independently when authorized.
