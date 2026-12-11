# Future handoff validator contract, v1

[validate_handoff.py](../dev/scripts/quality/validate_handoff.py) is a read-only, bounded admission check.
It neither executes a producer nor proves semantic review, authenticity, measurements or whole-product acceptance.
Caller review fixes the expected identities and manifest SHA-256; independently observe the producer's actual exit.
Historical evidence is not retroactively admitted.

## Exact JSON shape

UTF-8 JSON has no duplicate keys, nonfinite values, unknown or missing fields. `schema` is integer 1; integers are not booleans.
IDs match `[A-Za-z0-9][A-Za-z0-9_.-]{0,95}`; hashes are lowercase SHA-256 of exact bytes.
An expectation is `{"status":"passed","qualifications":[],"check_ids":["contents"]}`.
Status is `passed` with no qualifications or `qualified` with at least one qualification, each exactly `id`, `scope`, `disposition`, `reason`, all nonempty bounded text and unique IDs.
Check IDs are distinct and nonempty.

Manifest fields are exactly `schema`, `campaign`, `attempt`, `receipt`, `files`, `packet_expectations`.
Receipt declaration has `path`, `sha256`, `bytes`, `expect`.
Each file has `id`, `role`, `path`, `sha256`, `bytes`; roles include at least one each of `source`, `deliverable`, `packet`. `receipt` is a reserved file ID.
Packet expectations have exactly `file_id`, `expect` and match the packet ID set.
IDs, canonical paths and physical files are distinct.

Each packet has exactly `schema`, `kind`, `campaign`, `attempt`, `id`, `status`, `exit_code`, `checks`, `failures`, `qualifications`; `kind` is `packet`.
Checks are objects with exactly `id` and boolean `passed`; their distinct IDs exactly match the expectation and each is true.
Failures contains exactly `initial_mismatches`, `input_mismatches`, `source_errors`, `prior_drift`, `broken_links`, all empty arrays.
Receipt uses the same fields with `kind` and `id` equal to `receipt`, plus `files` equal to the manifest file array in order.
Status and qualifications exactly match their expectations; all identities match caller campaign/attempt.
Recorded and independently observed producer exits must be zero.
Failed or contradictory records reject, even after restoration.

## Bounds and operation

JSON is at most 1 MiB and depth 32; files and other arrays at most 128 each, text at most 1,024 UTF-8 bytes, each file 512 MiB and total reads 1 GiB including manifest and receipt.
Paths are root-relative forward-slash paths: absolute, drive, UNC, device, ADS, dot/empty components, backslashes, invalid Windows names, trailing dots/spaces, case-fold collisions, symlinks and reparse points including root ancestors reject.
Size, hash and identity/time/size around reads are checked; these do not lock against hostile concurrent replacement.
Keep the package quiescent.

Review source/deliverable/packet contents and expectations first; serialize listed files, then receipt, then manifest.
Run with actual values:

```powershell
python -B dev/scripts/quality/validate_handoff.py --root <fresh-package> --manifest manifest.json --manifest-sha256 <reviewed-sha256> --campaign <campaign-id> --attempt <fresh-attempt-id> --producer-exit-code <observed-exit>
```

Retain stdout and actual validator exit in a fresh attempt.
Require a well-formed result and actual exit 0: `HANDOFF_ADMITTED` or `HANDOFF_ADMITTED_QUALIFIED` reports admitted identities and qualifications. `HANDOFF_CHECK_FAILED`, malformed/missing output, nonzero exit or invocation failure rejects; failed attempts remain evidence.
Qualifications remain scoped and require caller judgment.
Unlisted files confer no evidence; this tool writes and cleans up nothing.
For validator changes, the scoped synthetic regression is `python -B -m unittest discover -s dev/scripts/quality -p test_validate_handoff.py -v`; it is not admission of a real package.
