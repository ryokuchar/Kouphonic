# Third-party source notices

`catalog.json` records the standard Windows normal dependency graph, generated Slint widgets and the application lifecycle's `source-set.json` native graph.
The locked Cargo tree excludes development/build edges and proc-macro subtrees.
The compiler entry accounts for GPL widget templates generated into the app.
Dependency presence is not proof of linker retention.
Optional native source notices do not establish complete correspondence to the admitted DLL graph.
The FFmpeg row preserves its upstream LGPL-2.1-or-later expression and separately records GPL-3.0-only for the patched combined native work containing Kouphonic GPL project additions.
`native-source-notices.json` binds 54 exact GPL project notice ranges in 43 files and the unconditional avutil/avformat object rules; `native-combined-NOTICE.txt` explains the selection without rewriting upstream ownership or per-file terms.
Stock `CONFIG_GPL=0` or an LGPL `FFMPEG_LICENSE` string does not account for these unconditional additions and must not be used as an LGPL-only classification of the patched combination.

`text/` contains exact UTF-8 inputs indexed by SHA-256.
Original expressions, selected Slint GPL options, package checksums, available VCS revisions, source paths and exact-revision upstream URLs are preserved in the catalog.
SQLite's upstream disclaimer is separate from its MIT Rust wrapper.
Opus's complete COPYING, including patent references, is preserved.
License options are not silently rewritten to a single permissive grant.
Slint source copyright headers are retained alongside the selected GPL terms.

The UI lazily creates summary rows on the first About visit and materializes only the selected entry's text.
It does no runtime filesystem/network discovery.
The table has intrinsic height within the Settings scroll; the modal alone has a separate text viewport.
Changing category preserves its original page offset.

To verify the published inventory, extract the corresponding-source ZIP and follow the [recipient notice audit](../../docs/RECIPIENT_REBUILD.md#audit-the-distributed-notices).
The maintainer tools `dev/scripts/check-notice-inventory.py` and `dev/scripts/assemble-notices.py` use retained private inputs, including the original `windows-runtime-tree.txt` receipt.
`supplemental-notices.json` records reviewed, exact source-line ranges for component-internal notices omitted by top-level license-file discovery.
Each range pins the complete source file and selected text hashes; the checker also compares these bytes with the locked crate archive and binds the compiled rows to their ordered notice texts.
Original package expressions remain unchanged; the native FFmpeg combined-work selection is recorded separately from the upstream expression.
The checker also verifies native project source/build bindings and refuses loss of upstream LGPL, project GPL or recorded native project notice texts.
Run `python -B dev/tests/native_notice_accounting.py` for the native misclassification regression controls.
See [evidence and fixtures](../../docs/EVIDENCE_AND_FIXTURES.md) for private audit records, exact identities and qualification boundaries.
When dependencies change, first collect a new locked Windows graph, review all license expressions and notice sources, preserve the prior evidence, then update the three `binding-*` snapshots.
Do not regenerate merely to silence a mismatch.

Distribution review must cover component-internal third-party notices, standard-library/CRT attribution, full native binary/source/configuration correspondence, corresponding source/relinking and clean-machine/public-distribution qualification.
The [distribution supplement](distribution/README.md) supplies the Unicode case-folding notices and the Rust 1.99.0 library notice files for the release payload.
The About inventory does not establish compliance with these requirements.
System fonts and owner-authored project icons are not reclassified as bundled external OSS.
