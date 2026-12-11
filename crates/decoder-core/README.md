# Decoder core: bounded Symphonia expansion

Profile, lease and seek contracts belong to [decoder/runtime](../../docs/domains/decoder-runtime.md).
This guide describes the local worker API and standalone backend boundaries.

## Content profiles

Symphonia is pinned to **0.6.1**, defaults disabled; explicitly enabled features: `wav`, `pcm`, `aiff`, `mp3`, `ogg`, plus a direct pinned path dependency on patched `symphonia-codec-vorbis` 0.6.1 (Kouphonic r2).
Umbrella `vorbis` is disabled; the private Vorbis factory explicitly constructs the patched codec, even if a downstream enables an unpatched registry Vorbis through feature unification.
[MPL-2.0 provenance and exact patch](provenance/README.md) remain with the source.
A private codec factory also restricts actual constructed codecs, even under future Cargo feature unification.

| Content | Current standalone admission |
| --- | --- |
| PCM/float RIFF WAV and RF64 | Existing r3 U8/S16/S24/S32, valid24-in32, F32/F64; positioned 1–8 channels and checked 8–384 kHz |
| AIFF / AIFC NONE or sowt | Signed PCM 8/16/24/32, mono/stereo, integral 8–384 kHz rates; NONE big-endian, sowt little-endian; one COMM before one SSND, checked physical counts; zero SSND block size |
| MPEG Layer III | MPEG-1/2/2.5 standard native rates, mono/stereo, CBR/VBR; Xing/Info with recognized LAME/Lavf/Lavc trim or absent/unknown trim. Free-format, CRC-protected frames, Layer I/II and VBRI excluded |
| Ogg Vorbis I | One serial, 1–8 conventional positioned channels, zero-origin retained timeline, 8–384 kHz, checked page CRC/sequence/continuation/EOS and granules; bounded headers/codebook expansion |
| Vorbis 3–8 channels | Admitted subject to exact profile, PCM, layout, trim, EOF and seek checks; physical speaker/acoustic qualification remains separate |
| Native FLAC | Unavailable in this crate under the unchanged revision-3 quarantine rule. The integrated provider can select the separately qualified exact optional FFmpeg path before output; missing/incompatible runtime keeps FLAC unavailable. |
| AAC / MP4 / other Ogg codecs | Excluded from this backend; no arbitrary-error fallback or optional loader is implemented |

Capability table revision is 5.
The native-FLAC rule retains revision 3 and its original reason/version.
Container availability is descriptive; open independently checks the exact profile against the pinned source.
Neither a forged probe nor an extension, runtime-present boolean or early successful packet grants admission.

## Worker API and precision

`AdmittedSource` remains the sole source entry; the real root bridge must pin the verified read-only handle and retire pending I/O before returning.
This crate exposes no filesystem/URL opener.
Cancellation is cooperative and makes no physical driver deadline guarantee.
Every operation is serial on the decode worker; Segment and source/stream/spec identities remain separate from device-consumed clocks.

- `read(segment, Output::I32/F32/F64)` preserves the original native-copy API.   Canonical integers are signed MSB-aligned I32, with padding masked exactly once. - `read_precision(segment, Precision::Adaptive/ForceF64, output)` validates the   destination before I/O. Adaptive chooses F64 for native F64 or >24 valid integer   bits, F32 otherwise. ForceF64 copies directly from decoder-native samples into   caller-owned F64, with no intermediate app-owned integer or F32 array. Original   `StreamSpec.native` and valid bits remain unchanged. Widened lossy F32 stays   explicitly native F32; no additional source precision is claimed. - `with_native(segment, capacity_frames, callback)` lends native F32/F64 planes   without copying into an app buffer. Its integer lane borrows canonical I32 from   an optional decoder-owned fixed 128 KiB scratch buffer. This makes the accepted   processing API usable immediately: processing selects its first F32/F64 scratch   from original native precision/policy and copies inside the callback. There is   no app-owned F32 stage under ForceF64. The direct precision-copy API does not   create that optional integer scratch. Higher-ranked callback lifetimes prevent   PCM from escaping or overlapping read/seek/drop. A returned consumer error must   retire the session, never replay its already advanced span.

Caller output is interleaved; native floating borrows are planar; native integer borrows are interleaved and already normalized.
Root integration must set processing organization accordingly and retain original source facts separately.
Use at most 512 frames per processing push, forward only the actual chunk prefix, and publish processing output only after the decoder operation and callback both succeeded.
Discard unpublished scratch/pipeline work on error, including cancellation after callback.
No SRC, gain, matrix or quantizer runs in decoder-core.

## Presentation, trim, seek and bounded work

Symphonia owns trims exactly once.
Known MP3 delay/padding are descriptive `Trim::DecoderOwned`; missing reliable metadata is `Unknown` and all decoded audio frames remain.
Vorbis uses `VorbisGranules`.
PCM has `NoDelayOrPadding`.
Never infer trim from silence or subtract it in common processing.
Declared and EOF-observed counts stay separate; absent MPEG duration stays unknown until actual EOF.

Pinned MP3 packet duration metadata includes raw frames despite populated trims; Ogg packet durations already exclude trim.
The adapter accounts for that difference and checks decoded retained counts, raw PTS + start trim and source-frame continuity.
It leaves original packet trim fields intact for the sole decoder trim operation.

New-format seeks retire the predecessor codec and demuxer before successor acquisition, replay from the verified origin, recreate demux/decoder history, and discard exactly to the requested source frame.
This preserves MPEG reservoir and Vorbis overlap state, including initial trim once.

The current [seek contract](../../docs/domains/decoder-runtime.md) uses progress slices plus separately checked cumulative work; positive decoded/consumed source-frame progress alone renews a slice.
Approximate success is never allowed; WAV/RF64 accurate seek retains its own checks.

Strict new framing rejects partial MP3 frames, missing Ogg EOS, malformed sequence/CRC/counts and inconsistent AIFF physical extents.
Losing complete MP3 frames without a reliable total cannot be authenticated and is not an integrity claim.
EOF/finalize is checked; fatal failures are sticky and never choose FFmpeg.

No whole-track PCM collection or duration-sized index exists in production.
Header work is at most 256 KiB, individual source requests 32 KiB, packets 4 MiB, caller output 4096 frames.
Ogg header packets are each at most 64 KiB, metadata comment count at most 4096, codebook dimensions at most 64, entries at most 65536 and summed expanded cells at most 262144.
Ogg pages are intrinsically at most 65307 bytes; AIFF COMM at most 256 bytes and chunks at most 4096.
These are inspected logical bounds, not measured whole-process memory/CPU/latency or arbitrary-driver guarantees.

## Focused verification

The standalone manifest declares `decoder_foundation`, `decoder_expansion` and `decoder_expansion_repair`.
Inspect each selected target, feature flags, fixture roots, expected identities and side effects before execution.
Use the [development guide](../../docs/DEVELOPMENT.md#tests-and-fixtures) for current commands and output locations.

Retained fixtures and independent PCM references are private inputs.
Follow [evidence and fixtures](../../docs/EVIDENCE_AND_FIXTURES.md) when mapping exact objects into a fresh output directory.
Archived runners and their results retain their original scope and do not establish a current full-suite pass.

SoundFile/libsndfile belongs to fixture/oracle tooling, not application runtime.
Preserve its separate provenance and licensing.
Native integration, physical playback, performance and distribution require their own checks; see [verification](../../docs/VERIFICATION.md).
