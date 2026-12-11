# Agent entry point

The current user request defines authorization; past plans, logs and accepted checks do not authorize new work.
Read only the relevant contract and local skill from the table below.
Use the [documentation index](docs/README.md) when the task crosses domains.

## Invariants

Music and tags are read-only.
Keep settings, databases, journals, caches, logs and application temporary data under the resolved executable installation root; never silently fall back to AppData, registry, CWD, music folders or system temp.
Preserve denied or incompatible storage, user edits, original ownership, failed results and evidence identities.
Preserve Unicode, English project-authored UI and records, keyboard access, visible focus and scaling.
Prioritize data integrity and correct playback before measured resource use; implementation language does not establish resource savings.
Cancellation is a request: retain resources through actual completion and original-owner retirement/join.
Do not change OS audio settings, close unrelated apps, upload personal audio, push or publish without explicit authorization.

## Task routing

| Task | Read | Local skill |
| --- | --- | --- |
| Library, SQLite, settings, fields, metadata, lyrics | [Library/storage](docs/domains/library-storage.md) | [kouphonic-library-ui](.agents/skills/kouphonic-library-ui/SKILL.md) |
| Collections, queues, selection, Information card | [Collections/UI](docs/domains/collections-ui.md) | [kouphonic-library-ui](.agents/skills/kouphonic-library-ui/SKILL.md) |
| Artwork, thumbnails, image budgets | [Artwork](docs/domains/artwork.md) | [kouphonic-library-ui](.agents/skills/kouphonic-library-ui/SKILL.md) |
| Settings presentation, focus, notice dialogs | [Workspace/Settings](docs/domains/workspace-settings.md) | [kouphonic-library-ui](.agents/skills/kouphonic-library-ui/SKILL.md) |
| Tray, activation, window and media-command lifecycle | [Windows lifecycle](docs/domains/windows-lifecycle.md) | [kouphonic-library-ui](.agents/skills/kouphonic-library-ui/SKILL.md) |
| Decoder profiles, source I/O, native host | [Decoder/runtime](docs/domains/decoder-runtime.md) | [kouphonic-decoder-research](.agents/skills/kouphonic-decoder-research/SKILL.md) |
| WASAPI, endpoints, negotiation, consumed clocks | [Playback/output](docs/domains/playback-output.md) | [kouphonic-wasapi](.agents/skills/kouphonic-wasapi/SKILL.md) |
| EQ, ReplayGain, precision and conversion | [Processing](docs/domains/processing.md) | [kouphonic-dsp](.agents/skills/kouphonic-dsp/SKILL.md) |
| Resource measurement | [Verification](docs/VERIFICATION.md#resource-measurement) and affected contract | [kouphonic-performance](.agents/skills/kouphonic-performance/SKILL.md) |
| Portable build, staging and distribution | [Portable delivery](docs/domains/portable-delivery.md), [licensing](docs/LICENSE_AND_DISTRIBUTION.md) | [kouphonic-portable](.agents/skills/kouphonic-portable/SKILL.md) |
| Checks and evidence handoffs | [Verification](docs/VERIFICATION.md), [validator contract](docs/QUALITY_HANDOFF_CONTRACT.md) | [kouphonic-verification](.agents/skills/kouphonic-verification/SKILL.md) |
| Historical recovery | [Evidence and fixtures](docs/EVIDENCE_AND_FIXTURES.md) | [kouphonic-storage-recovery](.agents/skills/kouphonic-storage-recovery/SKILL.md) |

Use [development](docs/DEVELOPMENT.md) for build prerequisites and explicit Cargo targets.
Keep public development scripts and harness source under `dev/`, generated state under ignored `local-private/`, and declared Cargo target names unchanged.
Use [development](docs/DEVELOPMENT.md#development-layout) for build, verification, fixture and native-candidate output locations.
Ignored compatibility junctions are private inputs, not new output destinations.
Private history is optional reference, never a normal development dependency or new acceptance.
Keep one sentence on a single physical line in Markdown prose; do not add arbitrary line-width wrapping.
