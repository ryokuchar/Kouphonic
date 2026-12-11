---
name: kouphonic-storage-recovery
description: Work on Kouphonic historical recovery.
---

# Historical Recovery procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
The historical archive is optional.
Resolve exact original key, generation and expected hash before any recovery; preserve old bytes and failures.
Restore only to a fresh project-local destination and report verified identity and limits.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Optional archive chooser

If the task actually requires historical recovery, first identify the exact original key, archive generation and expected member hash.
An original path may name multiple versions; keep generation namespaces distinct.
Determine whether the item is absent, held, failed or unsupported before extraction.
Restore a verified exact member into a fresh destination and retain its receipt; never overwrite an existing normal-path database.
Metadata-only status, index/list and a fresh full-image hash have different scopes.
Old indexes do not automatically include later append generations; bootstrap an archived index only when needed and verify its identity.
Recorded drive labels are optional provenance, not a dependency or acceptance for current work.
Use a fresh `local-private/fixture-maps/` destination for restored inputs and preserve the original private namespaces; see the [development layout](../../../docs/DEVELOPMENT.md#development-layout).
