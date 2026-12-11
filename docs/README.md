# Documentation

Start with [development](DEVELOPMENT.md) for build instructions and the domain contracts below for behavior and boundaries.
Choose the page for the work at hand; dated logs and machine-specific recovery instructions are not part of the public documentation.

## For users and contributors

| Question | Page |
| --- | --- |
| Where can I download the portable player? | [GitHub Releases](https://github.com/ryokuchar/Kouphonic/releases/latest) |
| What does the project aim to preserve? | [Product requirements](REQUIREMENTS.md) |
| How is it organized? | [Architecture](DESIGN.md) |
| How do I build or choose a test? | [Development](DEVELOPMENT.md) |
| What does a passing check establish? | [Verification](VERIFICATION.md) |
| How are private evidence and test inputs handled? | [Evidence and fixtures](EVIDENCE_AND_FIXTURES.md) |
| What is needed before distribution? | [License and distribution](LICENSE_AND_DISTRIBUTION.md), [portable delivery](domains/portable-delivery.md) |
| What goes in the public repository and release? | [Publication guide](PUBLICATION.md) |
| How do I audit or rebuild the distributed source? | [Recipient rebuild guide](RECIPIENT_REBUILD.md) |
| What must survive relocation? | [Relocation contract](MIGRATION.md) |

## Domain contracts

| Area | Contract |
| --- | --- |
| Membership, SQLite, durable settings, metadata fields and lyrics | [Library/storage](domains/library-storage.md) |
| Collections, queues, table authority and Information/Details | [Collections/UI](domains/collections-ui.md) |
| Embedded artwork, table thumbnails and cache lifecycle | [Artwork](domains/artwork.md) |
| Responsive layout, Settings, focus and notice dialogs | [Workspace/Settings](domains/workspace-settings.md) |
| Tray, activation, media commands and window shutdown | [Windows lifecycle](domains/windows-lifecycle.md) |
| Source/profile selection and native decoder ownership | [Decoder/runtime](domains/decoder-runtime.md) |
| WASAPI negotiation, endpoint lifecycle and consumed clocks | [Playback/output](domains/playback-output.md) |
| EQ, ReplayGain, gain provenance and conversion | [Processing](domains/processing.md) |

These pages describe adopted behavior and review boundaries, with source links for details.
They do not qualify every supported combination or replace exact run identities.
Agents use [AGENTS.md](../AGENTS.md) to select the relevant local skill; evidence producers use the [handoff validator contract](QUALITY_HANDOFF_CONTRACT.md) when applicable.
