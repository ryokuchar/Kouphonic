# Decoder runtime

Select content/profile from the verified read-only source before output.
Recognition, backend open and processing eligibility are distinct; never bypass corruption, I/O, cancellation or limits by switching backend.
Preserve native precision and valid bits separately from normalized storage.
Borrowed PCM expires before read, seek or retirement.

Keep source handles, pending I/O buffers and native resources alive through actual completion and original-owner join; cancellation alone does not complete I/O.
Bound reads, encoded windows, native scratch and no-output work.
Seek fences old PCM and reconstructs from the source cursor; distinguish EOF/drain, cancellation and fatal errors.
The approved graph and source-set JSON in native/optional-ffmpeg/host/src bind exact native identities.
Verify the claimed profile with nonempty independent PCM/count/seek/EOF evidence; prior results cover only their recorded images and inputs.

## Selection and support scope

The following is source-inspected application admission, not universal file, output or physical qualification.
Structural checks, bounds and the complete approved graph/source identity still apply.
Current-source [policy1112](../../src/decoder_provider/ffmpeg/playback_profile_1112.rs) binds the approved native graph and preserved profile limits to the current application sources.
[Policy1047](../../src/decoder_provider/ffmpeg/playback_profile_1047.rs) retains its recorded source identities.
[Policy1046](../../src/decoder_provider/ffmpeg/playback_profile_1046.rs), [policy1045](../../src/decoder_provider/ffmpeg/playback_profile_1045.rs), [policy1044](../../src/decoder_provider/ffmpeg/playback_profile_1044.rs), [policy1043](../../src/decoder_provider/ffmpeg/playback_profile_1043.rs), [policy1042](../../src/decoder_provider/ffmpeg/playback_profile_1042.rs), [policy1041](../../src/decoder_provider/ffmpeg/playback_profile_1041.rs) and [policy1040](../../src/decoder_provider/ffmpeg/playback_profile_1040.rs) retain their recorded source identities.
Historical bindings such as [policy1039](../../src/decoder_provider/ffmpeg/playback_profile_1039.rs), [policy1038](../../src/decoder_provider/ffmpeg/playback_profile_1038.rs), [policy1037](../../src/decoder_provider/ffmpeg/playback_profile_1037.rs), [policy1036](../../src/decoder_provider/ffmpeg/playback_profile_1036.rs), [policy1035](../../src/decoder_provider/ffmpeg/playback_profile_1035.rs), [policy1034](../../src/decoder_provider/ffmpeg/playback_profile_1034.rs), [policy1033](../../src/decoder_provider/ffmpeg/playback_profile_1033.rs), [policy1032](../../src/decoder_provider/ffmpeg/playback_profile_1032.rs), [policy1031](../../src/decoder_provider/ffmpeg/playback_profile_1031.rs), [policy1027](../../src/decoder_provider/ffmpeg/playback_profile_1027.rs), [policy1026](../../src/decoder_provider/ffmpeg/playback_profile_1026.rs) and [policy1012](../../src/decoder_provider/ffmpeg/playback_profile_1012.rs) retain their recorded source identities.
Retained integration checks and Opus oracle limits remain scoped to their exact private evidence identities; see [verification](../VERIFICATION.md).
See also [adapter admission](../../native/optional-ffmpeg/adapter/src/admission.rs).

| Content | Current admission summary |
| --- | --- |
| WAV/RF64, Symphonia | Integer U8/S16/S24/S32 including valid24-in32, Float32/64; positioned 1–8 channels, 8–384 kHz. |
| AIFF/AIFC, Symphonia | NONE/sowt PCM8/16/24/32, mono/stereo, integral 8–384 kHz. |
| MP3, Symphonia | MPEG-1/2/2.5 Layer III standard rates, mono/stereo; free format, CRC frames, Layer I/II and VBRI excluded. |
| Ogg Vorbis, Symphonia | Single stream, positioned 1–8 channels; bounded structure and integrity checks. |
| Native FLAC, FFmpeg | Integer 4–32 valid bits, conventional 1–8 channels, 7.35–384 kHz, structural and integer MD5 states. |
| MP4 AAC-LC, FFmpeg | Checked ASC configurations 1–7/11/12/14 and positions 1–8; MP4 PCE refused; only checked edits or unknown trim. |
| MP4 ALAC, FFmpeg | Integer 16/20/24/32, canonical layouts 1–8, 8–384 kHz; only checked zero-origin edit or none; compressed residual33 refused. |
| Raw or ID3-enveloped ADTS AAC-LC, FFmpeg | Checked MPEG-2/4 framing, indexed 7.35–96 kHz, mono/stereo or checked front PCE; protected single-block CRC rules apply; trim/total unavailable. |
| Ogg Opus, FFmpeg | Single stream, compatible versions 0–15; family0 mono/stereo or family1 conventional 1–8 outputs with checked mapping, page and allocation bounds. Float32/48 kHz, mandatory gain and trim once. |
| WavPack, FFmpeg | Single-file lossless integer 8/16/24/32 or Float32, known semantic layouts up to 18 channels; hybrid/correction/DSD excluded. |

Native PCM-WAV in the optional adapter is diagnostic only.
Chained/unsupported structures, unknown layouts and unsupported edits remain refused.
Historical qualification does not establish all admitted combinations.

## Lifecycle review points

Read, seek, drain and close are serialized on the decoder owner; cancellation can be concurrent but is only a request.
Retain a packet across native `EAGAIN` until accepted or retired, propagate explicit read errors instead of reporting EOF, and keep fatal errors sticky.
A seek stages and validates its replacement before publication; stale PCM and private cursor progress must not leak across its fence.
Bounded origin replay renews a work slice only on positive decoded-frame progress, with a separate cumulative limit.
See the [native host guide](../../native/optional-ffmpeg/README.md) and [decoder skill](../../.agents/skills/kouphonic-decoder-research/SKILL.md).

For an unknown total, distinguish original source facts from a count actually observed at EOF on that source incarnation.
A seek or a generic duration must not invent a complete count.
This is a lifecycle rule, not a claim that every unknown-total format, seek or UI duration is qualified.
