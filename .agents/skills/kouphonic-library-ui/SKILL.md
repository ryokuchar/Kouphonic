---
name: kouphonic-library-ui
description: Work on Kouphonic library/storage or collections/UI.
---

# Library/Storage Or Collections/Ui procedure

Read AGENTS.md, the documentation index and the affected domain contract.
The current task determines authorization.
Keep music read-only, persistent state installation-local, SQL on its worker and bounded data charged through actual release.
Preserve stable IDs, revision/intent stamps, commit and acknowledgment fences, accessibility and owner joins.

Inspect source and exact prerequisites before work.
Use focused verification and report measured, source-inspected, unverified and deferred results separately.
Historical workflows and acceptance do not authorize new builds, device tests or releases.

## Conditional checks

- For SQLite admission, inspect [database](../../../src/database.rs) and [VFS](../../../src/sqlite_vfs.rs): identify and validate existing DB/settings before writable pragmas or recovery. Preserve denied/incompatible bytes. Keep `sqlite3_create_filename` storage alive until SQLite releases it; verify the real ownership and shutdown path.
- For artwork, reserve bounded work before acquisition, revalidate cache hits against current SQL/source/edge/incarnation, and pin the source through publication. Busy is not absent. Keep tickets and image ownership charged until actual worker and renderer retirement; test stale completions, invalidation and close.
- For source removal, exercise overlapping registrations, stale confirmation, final membership loss and the separate playback acknowledgment; cancellation must leave bytes and membership unchanged.
- For metadata, distinguish Complete-empty from partial, failed, cancelled and stale outcomes. Check scoped rereads, provenance and typed warnings without replacing unrelated last-good values.
- For table actions, check scope/query/revision retirement, header unknown-total behavior, capture order and actual cleanup across navigation and close.
- For settings, fields or maintenance, follow the [storage contract](../../../docs/domains/library-storage.md); for tables, focus and navigation follow [collections/UI](../../../docs/domains/collections-ui.md). Exercise actual outcome and acknowledgment fences, including cancellation and unchanged bytes.
