# Pinned Vorbis codec repair

Upstream remains **symphonia-codec-vorbis 0.6.1**, MPL-2.0, published by Project
Symphonia. `original-files.json` binds the exact official registry archive and
every vendored file before modification. The retained `.crate` is the original
compressed source, not a replacement executable or application runtime. All
original source notices, LICENSE, README, manifests and VCS metadata remain.

`vorbis-0.6.1-kouphonic-r2.patch` is the complete source delta, including focused
MPL-2.0 regression additions. Only `src/lib.rs` and `src/residue.rs` change.
The modifications are offered under MPL-2.0 as their containing upstream files;
host code remains GPL-3.0-only. This records source/license provenance, not
distribution or corresponding-source acceptance.

Production corrections:

1. Apply inverse coupling in reverse encoded order, as Vorbis I section 4.3.5
   requires. The independently reviewed valid stereo counterexample proves the
   former order wrong without changing packets or trimming.
2. End type-0/1 classification slices at the current channel's partition end,
   preventing partial classword tails from overwriting an already assigned
   neighbouring channel used by later passes. Also bound the analogous type-2
   slice to its current partition count, isolating reused larger capacity.
3. Split the two-channel type-2 destination at the absolute second channel index
   and select the absolute first channel from the earlier slice. The former
   expression mistakenly applied the second absolute index to a suffix.
4. Treat an empty residue-channel set as a no-op during deinterleave, so a valid
   unused submap cannot reach a zero-stride chunk operation.

The latter two cases have both direct algorithm controls and independently decoded
setup-derived Ogg fixtures (unused submap and a residue pair at nonzero indices).
No FLAC, packet framing, entropy/codebook algorithm or SIMD implementation is
replaced. PCM, MP3 and Ogg demux dependencies stay at their existing identities.

The host uses a **direct path dependency and explicit Vorbis factory**. A registry
patch in this standalone manifest would be ignored when this crate becomes a
dependency of another workspace. The dedicated downstream-unification diagnostic
enables registry Vorbis concurrently and still verifies the repaired public path.
No root manifest patch is required or written here.

The [repair handoff](../../../docs/EVIDENCE_AND_FIXTURES.md)
owns source-bound observations, exact fixture/tool identities, tests, remaining
limits and independent rereview status. The original review HOLD and failed r1
PCM evidence are preserved.
