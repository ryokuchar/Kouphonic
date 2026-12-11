# Relocation contract

This page records durable relocation requirements; dated migration chronology and machine-specific logs remain private.
The project root is relocatable, and ordinary development must not depend on the removed source location or an older external archive.
Build entry points resolve the root from their own location and place generated state below ignored `local-private/`; public scripts and harness source remain below `dev/`.
See the [development layout](DEVELOPMENT.md#development-layout) for each output category and optional private inputs.
Application storage independently resolves the executable installation root and must never fall back to the working directory or user/system storage.

## What must survive

Preserve current source, patched dependencies, assets, licenses, exact Cargo target names, lockfile and native admission identities.
Keep private evidence and larger test inputs in explicitly ignored development storage with original bytes, namespaces, hashes, failed results and provenance intact.
Historical paths in sealed records identify the original run and should not be rewritten as if a new run occurred.
Previously recorded results retain their exact scope after copying; they do not establish a new build, device observation or acceptance of a changed image.

## Private inputs and compatibility paths

`local-private/preserved/` retains original evidence and input namespaces; fresh builds, checks, fixture mappings and native candidates have separate output directories.
The optional [connection script](../dev/scripts/connect-private-inputs.ps1) creates ignored junctions for retained inputs within the destination root.
Rerun it after moving the root and verify that each target stays within the new root.
Preserve existing non-junction directories and unavailable inputs rather than inventing replacements.
`dev/target` is a compatibility view of preserved historical products and must not receive new build output.

An archival copy of active application data is not a coherent final state transfer.
If live state must be transferred, obtain the original owner's completed shutdown or an independently validated consistent backup before retiring its storage.
A timed-out, partial or zero-byte backup remains a failed attempt.

## Integration checks

Verify the ordinary named locked build from the destination root with its actual toolchain and outputs.
Check document/source links, script-relative paths, ignored private storage and absence of unwanted assets or personal media.
Review test and diagnostic inputs separately; a build does not close fixture or broad-suite gaps.
Do not bypass compiled native graph/source bindings to make relocation appear successful.
Do not infer public-release, clean-machine, license or device qualification from successful copying.
See [development](DEVELOPMENT.md), [evidence and fixtures](EVIDENCE_AND_FIXTURES.md), and [verification](VERIFICATION.md).
