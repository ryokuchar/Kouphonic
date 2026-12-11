# License and distribution

Kouphonic is GPL-3.0-only; see [LICENSE](../LICENSE) and the Cargo metadata.
Preserve patched dependency source, upstream identities, notices, configurations and licenses.
Patched Slint uses its GPL option; modified Symphonia components retain MPL-2.0 obligations.
Native FFmpeg and libopus licenses and notices remain in their source trees.
Upstream FFmpeg 8.0.3 retains its LGPL-2.1-or-later expression and other original per-file terms, while embedded Kouphonic additions declare GPL-3.0-only and are compiled through unconditional native object rules and direct includes.
The patched combined native work is selected under GPL-3.0-only; the notice inventory preserves the upstream terms and separately records this project/combined-work accounting.
Captured upstream configure flags or an LGPL runtime license string do not override the project additions or establish LGPL-only terms for the patched combination.
A source-only successor must review and reconcile its complete source/configuration/runtime license reporting without changing original ownership or silently enabling additional codec code.
This source-inspected accounting does not establish native binary/source correspondence, a recipient rebuild/relink route, CRT clearance or legal release compliance.
Owner-authored visual assets do not grant redistribution rights to system fonts, SDKs or unrelated legacy code.

## Compiled notices

Settings → About uses a compiled third-party source notice inventory and a read-only viewer.
The selected standard Windows Cargo graph excludes development/build edges and proc-macro subtrees; generated Slint widget templates are accounted for separately.
The application lifecycle's `source-set.json` binds the optional native graph's source inventory, while source notices remain distinct from verified native binary/source correspondence.
Original license expressions, the selected Slint GPL option, exact text hashes and pinned upstream retrieval provenance are preserved.
See the [notice inventory](../assets/licenses/README.md).
Ship its readable texts together with the [distribution supplement](../assets/licenses/distribution/README.md), including Unicode case-folding data and the final Rust toolchain's library notices.

`build.rs` rejects stale Cargo/native inventory bindings.
When dependencies change, review the new locked graph, source notices and exact text before updating the binding snapshots; do not regenerate merely to suppress a mismatch.
Dependency presence does not prove linker retention, and a compiled notice viewer does not complete attribution.

## Distribution requirements

Distribution requires complete dependency, component-internal and asset attribution, standard-library/CRT review, native binary/source/configuration correspondence, corresponding-source reconstruction and relinking/replacement.
Verify clean-Windows packaging and public-release qualification with separate review and evidence.
A local build, native candidate reconstruction, source migration or historical package assembly does not establish compliance with these requirements.
Review private information and ignored large objects before any future publication.
Review the terms for the selected Visual Studio edition, MSVC toolset, Windows SDK and any redistributed Microsoft object code using the [Visual Studio Community 2026 license terms](https://visualstudio.microsoft.com/license-terms/vs2026-ga-community/) and the [Microsoft redistributable list](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution).
Use the [publication guide](PUBLICATION.md) to pair the runtime ZIP and corresponding-source archive and verify the staged source and runtime payloads.
No push, upload or publication is authorized by these instructions.
See [portable delivery](domains/portable-delivery.md) for runtime placement and build constraints.
