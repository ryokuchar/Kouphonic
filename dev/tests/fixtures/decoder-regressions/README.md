# Standalone decoder regression inputs

These small synthetic fixtures are part of the source tree and require no fixture archive for the D07, D08, D51, D59 or D67 unit tests.
D51 generates its AIFC and mathematical PCM in the test and needs no files here.
The tests read the inputs locally and do not invoke FFmpeg.
`SHA256SUMS.tsv` records the byte length, SHA-256 and path of each asset, and `dev/scripts/check-decoder-closure.py --public-only` verifies the inventory and the 1 MiB per-file budget.

## MP3

D07 uses twelve new synthetic sine-wave encodes made with libmp3lame and decoded independently with FFmpeg's `mp3float` decoder.
The packed first frames in `mp3-tags/tags.bin` contain the authored VBRI, Xing and Info metadata, and the TSV files select a header, a shared encoded audio payload and a slice of the independent full PCM.
The metadata case composition preserves the encoder's audio frames.

D08 reuses the existing synthetic LAME CRC corpus bytes from `crc-witness-isolated-r1/fixtures/`, including the free-format refusal control used by the CRC known-answer suite.
The known-answer suite still refers to the same bitstreams.
The new independent PCM was decoded from the audio frames with FFmpeg `mp3float` and, for the protected metadata cases, sliced with the recorded encoder delay and tail.
The expected samples come from the decoded audio frames because whole-file MP3 demuxing can interpret the historical tag differently.
The PCM here is newly generated and carries no claim of byte identity to the missing historical reference export.

To regenerate the MP3 data in a fresh private output directory, run `python -B dev/scripts/generate-decoder-mp3-regressions.py --output local-private/fixture-maps/mp3-regeneration --crc-corpus dev/tests/fixtures/decoder-regressions/mp3-crc`.
The reference executable was FFmpeg 8.1.1, SHA-256 `09948d4cdd0650da6ff5a87577469f2a218dc2615ae379f8f734d24c49de0f73`.

`review-unknown.mp3` is the retained 18,808-byte CC0 synthetic witness from the decoder application review, with the original Info frame removed before that review.
The application test verifies that the consumed EOF establishes a total of 34,560 frames without a duration declaration at import.

## Vorbis

The Vorbis baseline is the retained stereo Ogg witness from the R4 continuation fixtures, SHA-256 `e653281151bbec163f691b83760ff392436ee3bdd5fd778b85ded31c0b49ddae`.
The retained full-length independent libsndfile PCM is `vorbis/baseline.f64`, SHA-256 `f2c6c24b5aca35620c13cc2dd4f89180cc117e46a83d50024466ac402f31e394`.
The setup-only fixtures and independent book table remain byte-identical to the retained closure inputs.
`vorbis/cases.tsv` locates those fixtures relative to this directory.

D59 adds unreferenced codebooks to the baseline setup to cover counts 63, 64, 65, 255 and 256.
D67 uses two equal-length versions of the 63-book fixture that differ in the dimensions of the added books.
The generator compares the audio pages byte-for-byte and checks that FFmpeg's independent PCM is identical across variants and agrees with the retained oracle over the interval FFmpeg exposes.
The Rust tests use the full retained PCM including the final overlap.

To regenerate the Ogg variants, run `python -B dev/scripts/generate-decoder-vorbis-regressions.py --baseline dev/tests/fixtures/decoder-regressions/vorbis/baseline.ogg --reference dev/tests/fixtures/decoder-regressions/vorbis/baseline.f64 --output local-private/fixture-maps/vorbis-regeneration`.
The historical count witnesses and original setup pair have separate identities and provenance.

Project-authored fixture recipes and new synthetic data are GPL-3.0-only.
The retained synthetic files preserve their original project-fixture provenance.
