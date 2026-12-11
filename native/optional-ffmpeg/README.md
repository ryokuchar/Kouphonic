# Optional FFmpeg backend (ABI 2)

The [decoder contract](../../docs/domains/decoder-runtime.md) summarizes the existing native profiles and their limits.
Current-source policy 1112 preserves the prior profile predicate with the approved release graph.
See [native source and configuration](../../docs/NATIVE_SOURCE_PROVENANCE.md) for the selected DLLs and rebuild inputs.
See [evidence and fixtures](../../docs/EVIDENCE_AND_FIXTURES.md) for the recorded identities of private integration checks and retained oracles.
[Verification](../../docs/VERIFICATION.md) and [relocation](../../docs/MIGRATION.md) distinguish retained tuple identities from candidate builds and tests.
A successful build or a codec mask does not qualify every admitted profile.

The ABI exposes opaque handles, scalar facts and caller-owned PCM; native layouts, enums and allocation ownership do not cross it.
The host explicitly loads the trusted local graph and checks origins, hashes and private dependencies before adapter entry, pinning references through teardown.
[Approved set](host/src/approved-set.json), [source set](host/src/source-set.json) and [current-source policy](../../src/decoder_provider/ffmpeg/playback_profile_1112.rs) bind exact identities.
Arbitrary DLL/header replacement and PATH/CWD substitution are unsupported.
Failed admission requires process restart.
Unavailable optional runtime leaves independent qualified routes available.

Read, decode, seek, drain and close remain serial on the decoder owner; cancellation may run concurrently.
The source is an admitted read-only callback, not a path reopen or external process.
Retain pending I/O buffers and source/native ownership through actual completion and original-owner join.
Seek uses indexed preroll or bounded origin replay; only positive decoded-frame progress renews work slices.
A sticky failure cannot switch backend or publish an advanced private cursor.
Opus header gain and trim apply once; AAC edit and FLAC integrity facts are not inferred from generic duration.

For candidate reconstruction and synthetic smoke use [development instructions](../../docs/DEVELOPMENT.md); they do not grant runtime or distribution approval.
See [decoder skill](../../.agents/skills/kouphonic-decoder-research/SKILL.md) and [licensing](../../docs/LICENSE_AND_DISTRIBUTION.md).

## Startup and trust boundary

The host gate must run on the original main startup thread before COM, UI or third-party workers and while other loaders are serialized.
It assumes a trusted installation; graph validation is not hostile-injection containment.
Private paths must be plain, without reparse redirection.
The gate checks the compiled manifest's architecture, image identities, imports and private graph before adapter entry; the OS dependency classification is an explicit audited list, not a blanket system-DLL exemption.
See [host gate](host/src/lib.rs) and [Windows implementation](host/src/windows.rs).

`backend-verification` and other verification features select diagnostic authority and must not be confused with ordinary startup.
A separately bound candidate graph, direct FFmpeg smoke or passing adapter build does not replace the compiled ordinary approved set.
Preserve its source and binary identities and report each gate separately.
