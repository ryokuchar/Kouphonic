# Generated baseline JPEG review controls

These six small redistributable test inputs retain the independent review's generated nonuniform 32x32 RGB JPEG controls (4:4:4, 4:2:2, 4:2:0) and their Pillow-decoded RGBA comparison bytes.
No private music, tags or third-party art.
They are authored test matrices under the project's GPL-3.0-only source terms.

Historical generator: `dev/diagnostics/artwork-independent-review-20261025-r1/generate.py`, Pillow 12.2.0; its source is retained as a private development input under its original namespace (see [evidence and fixtures](../../../../docs/EVIDENCE_AND_FIXTURES.md)).
Each input RGB pixel is `(x*7 % 256, y*7 % 256, (x+y)*3 % 256)`.
JPEG quality is 90, subsampling is 0/1/2; RGBA is Pillow's conversion of that encoded JPEG.
The complete JPEG bytes are extracted from that generator's FLAC carrier; the corresponding RGBA oracle is copied exactly.
Identities are in `dev/artifacts/artwork-review-fixes-20261025-r1/retained-review-fixture-hashes.json`.

Tests reconstruct zero/1/2/4/8/16/32/83-byte entropy cuts from these exact JPEGs and require Malformed.
The complete 4:2:0 control has 166 entropy bytes, matching the independently reproduced case.
Pillow is only the ordinary-image pixel comparison, not a strict entropy-validity oracle.
Truncation rejection comes from the declared MCU/data-unit completeness contract.
