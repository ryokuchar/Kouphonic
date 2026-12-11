# Metadata field implementation plan

## Scope

This proposal describes a pre-release change to be implemented after a separate implementation request.
The deliverable is a working pre-release change in the normal Library fields editor, import and maintenance flows, and the selected metadata used by Songs, related collection views, Details, and Information.
The proposal applies to the configurable-field reader and its consumers.
Preserve the behavior of the separate fixed-field reader and the independent lyrics, loudness, and playback paths.
Read the repository [agent instructions](../AGENTS.md), the [Library UI skill](../.agents/skills/kouphonic-library-ui/SKILL.md), and the current [Library and storage](domains/library-storage.md) and [Collections and UI](domains/collections-ui.md) contracts before editing.
The behavior specified below supersedes the old metadata behavior where it differs, while the repository invariants and the rest of the domain contracts continue to apply.
Inspect the existing entry points and fixtures, preserve existing workspace edits, and follow the implementation order through the [acceptance checks](#acceptance-checks).
Use the ordinary build and focused test workflow with generated media and isolated test storage.
Keep music and tags read-only, leave existing installation data in place, and keep all application state under the resolved executable installation root.
Distribution, publication, and real-device testing require separate authorization.

## Field types and editor

- Offer `Single text value`, `Multiple text values`, `Date`, and scalar `Number` in the editor.
  Replace the four track/disc-specific types with `Number` and retire the dedicated Genre type because MP4 genre mapping is a selector operation.
  The default Genre field uses `Multiple text values`.
- Keep the stable default field IDs, names, and application role assignments for Track Number, Total Tracks, Disc Number, Total Discs, and Genre.
- Preserve Title's fixed single-text type, visibility, and identity, and preserve the existing role assignment and Reset rules.
- Show `Split values using configured delimiters` as disabled and unchecked for `Number`, clear it on switching to Number, and require a saved Number definition to carry `false`.
- Revalidate candidate rows when the type changes, keep incompatible rows visible for correction in the draft, and accept Save once the entire definition is valid.
- Keep keyboard access, visible focus, and readable error feedback at supported scaling in the editor.
- Resolve candidates in the configured family order and then in candidate row order within each family.

### Candidate syntax

Keep the existing family-specific rules for native identities, including JSON string escaping, the existing bare-name editor shorthand where it already applies, exact ID3v2 TXXX descriptions, and exact MP4 freeform mean/name pairs.
A native text identity is a descriptive key, `TXXX:"Exact description"`, or `freeform:"com.apple.iTunes":"Exact name"`, subject to that family's existing admission rules.

| Syntax | Field types | Result |
|---|---|---|
| `"TRACKTOTAL"`, `TXXX:"Exact description"`, `freeform:"com.apple.iTunes":"Exact name"` | All applicable types | Native text with the field's usual selection and delimiter policy, or implicit component `0` for Number. |
| `0:"TRACKNUMBER"`, `1:"TRCK"`, `2:"FIELD"`, `0:TXXX:"Exact description"`, `0:freeform:"com.apple.iTunes":"Exact name"` | Number | A zero-based component of the chosen native text value. |
| `0:"trkn"`, `1:"disk"` | Number, MP4 only | Component `0` is the native number and component `1` is the native total for either atom; a plain quoted atom means component `0`. |
| `literal:"FIELD"`, `literal:TXXX:"Exact description"`, `literal:freeform:"com.apple.iTunes":"Exact name"` | Number, Single text value, Multiple text values | A whole native text value from any supported family, with the Number or text behavior below. |
| `literal:"gnre"` | Number, Single text value, Multiple text values, MP4 only | The raw unsigned genre code. |
| `genre:"gnre"` | Single text value, Multiple text values, MP4 only | The mapped genre name or its original decimal code. |

A component prefix accepts ASCII digits representing an index from 0 through 4096, inclusive.
The final index can address an empty component after 4096 separator bytes.
For MP4 `trkn` and `disk`, admit only indices 0 and 1.
Use explicit canonical indices in the saved selector and editor round trip, so `"TRCK"`, `0:"TRCK"`, and `00:"TRCK"` identify the same Number candidate within ID3v2.
Reject duplicates within a family after normalizing the native identity and operation.
An operation prefix takes a JSON-quoted key or a structured TXXX/freeform identity.
The existing bare-key shorthand applies to unprefixed ordinary text identities, including implicit component zero for Number.
Accept one operation prefix and reject combinations such as `0:literal:"FIELD"`, operations on unsupported identities, and the retired `pair-total:`, `number:`, and `total:` spellings.
Require JSON quoting when a native key itself begins with a reserved prefix.
In MP4, admit `gnre` only through `literal:` or `genre:` and admit `trkn` and `disk` only as Number components.
Keep the existing limits on selector lines, native identities, candidate count, and serialized settings size.
Update the popup help to show the supported combinations and distinguish component indices from the order of repeated native values.

### Fresh and Reset defaults

The numeric defaults below list candidates within each family in priority order.
Fresh settings and Reset use the existing default family order of Vorbis Comment, ID3v2, APEv2, MP4 / iTunes, and RIFF INFO.

| Field | Vorbis Comment | ID3v2 | APEv2 | MP4 / iTunes | RIFF INFO |
|---|---|---|---|---|---|
| Track Number | `0:"TRACKNUMBER"` | `0:"TRCK"` | `0:"TRACK"`, `0:"TRACKNUMBER"` | `0:"trkn"` | `0:"IPRT"`, `0:"ITRK"` |
| Total Tracks | `0:"TRACKTOTAL"`, `0:"TOTALTRACKS"`, `1:"TRACKNUMBER"` | `1:"TRCK"` | `0:"TRACKTOTAL"`, `0:"TOTALTRACKS"`, `1:"TRACK"`, `1:"TRACKNUMBER"` | `1:"trkn"` | `0:"IFRM"`, `1:"IPRT"`, `1:"ITRK"` |
| Disc Number | `0:"DISCNUMBER"` | `0:"TPOS"` | `0:"DISCNUMBER"`, `0:"DISC"` | `0:"disk"` | — |
| Total Discs | `0:"DISCTOTAL"`, `0:"TOTALDISCS"`, `1:"DISCNUMBER"` | `1:"TPOS"` | `0:"DISCTOTAL"`, `0:"TOTALDISCS"`, `1:"DISCNUMBER"`, `1:"DISC"` | `1:"disk"` | — |

The Genre defaults keep `"©gen"` ahead of `genre:"gnre"` within MP4 and retain their existing descriptive keys in the other families.
Plain ID3v2 `"TCON"` stays on the ordinary text path.
Reset restores the revised definitions under the existing stable-ID, role, and global-delimiter rules.

## Selection and extraction

### Number

1. Resolve each candidate to its native identity before choosing an occurrence.
   For a text identity, choose the first native value in file order containing a byte outside ASCII whitespace (space or ASCII 0x09–0x0D).
   Retain native value boundaries and provenance for repeated keys, list elements within a native record, and multiple MP4 `data` children.
   Keep the collector keyed by native identity so selectors for different components or operations can refer to the same decoded occurrence.
2. Check the entire selected text value for non-ASCII characters before extracting the requested component.
   For a positional read, split at every ASCII character outside digits, period, space (`U+0020`), `+`, and `-`, keeping empty components at every position.
   For a literal read of a text identity, use the complete value as the component.
3. Trim only `U+0020` from the ends of the chosen component.
   Accept at most one leading sign and one decimal point, with at least one digit overall.
   Internal whitespace, repeated signs, and multiple periods in that component are malformed.
   A component that becomes empty after trimming is absent.
   After the whole-value ASCII check, validate decimal syntax only for the requested component.
4. For structured MP4 `trkn` and `disk`, choose the first admitted `data` child in file order before inspecting its component.
   A native zero in either component means absent, including in a child where both components are zero.
   Each child retains its own occurrence identity, and both components of that child share it.
   For `literal:"gnre"`, take the first admitted code in file order and treat zero as a value.
5. A missing identity, blank value, absent index, or empty component advances to the next candidate in priority order.
   Once a candidate chooses an occurrence, any fallback advances to the next candidate row or family.
   Exhausting candidates through absence or emptiness yields a successful empty field.
6. A malformed requested component or non-ASCII numeric source stops resolution with a bounded diagnostic that identifies the field, candidate, occurrence, component where applicable, and reason.
   The selected-metadata attempt for that track fails as a whole under the current publication model, so a full read or scoped reread preserves the previous values and projections and keeps the work eligible for retry.
   Persist one bounded diagnostic with the latest admitted failed attempt under the existing source, job, and revision fences.
   Keep the diagnostic available in Details after restart, including on a newly imported track with no last-good snapshot, and count the attempt as a selected-metadata failure in import and maintenance progress.
   A later admitted attempt replaces the latest-attempt diagnostic according to its own outcome.
   Use the captured field ID, mapping revision, and reader identity to identify the failure even after a field is renamed or deleted.
   Use the existing incomplete or failed outcomes for carrier decode errors and admission limits.
   Carrier framing and decoding retain their existing validation even when a particular occurrence will be unused by resolution.
7. Normalize successful values by removing unnecessary leading integer zeroes, trailing fractional zeroes, a redundant decimal point, and a leading plus.
   Include the integer zero in fractions such as `0.5`, and represent all forms of signed zero as `0`.
   Preserve the exact value, including negatives and fractions, within the existing byte bounds.
   Resolve Track Number, Total Tracks, Disc Number, and Total Discs independently and remove their order and conflict diagnostics from the configurable-field pipeline.

| Source text | Component `0` | Component `1` | Component `2` |
|---|---|---|---|
| `05` | `5` | Empty | Empty |
| `/08` | Empty | `8` | Empty |
| `05/` | `5` | Empty | Empty |
| `05//08` | `5` | Empty | `8` |
| `09/08` | `9` | `8` | Empty |
| `5.5/8.5` | `5.5` | `8.5` | Empty |
| `-05/+08` | `-5` | `8` | Empty |
| `.5/5./5.0` | `0.5` | `5` | `5` |
| `-00.00/+0` | `0` | `0` | Empty |
| `5.5.5/8` | Invalid | `8` | Empty |
| `5,5` | `5` | `5` | Empty |
| `1e3` | `1` | `3` | Empty |
| `5 6/8` | Invalid | `8` | Empty |

The table shows candidate results before any fallback.
When a key occurs first as `/08` and later as `05/10`, component `0` of that candidate is empty and component `1` is `8`.
For Number, `literal:"FIELD"` accepts ` 005.50 ` as `5.5` and treats `05/08` as malformed.
A non-ASCII character anywhere in the chosen native value invalidates every Number selector that chooses it, including when the character occurs beyond the requested component.

### Text and MP4 genre codes

Ordinary text and Date selection keep Unicode, native order, the first winning candidate group, and the existing configured-delimiter behavior.
For an ordinary Single text value or Date candidate, select the first nonblank native value before delimiter splitting, which can still produce multiple selected fragments.
If every fragment of a winning ordinary candidate is empty after splitting, resolve the field as Complete-empty.
Keep the existing Date projections and text scalar-conflict diagnostics.
For text fields, each admitted native value selected by `literal:` or `genre:` yields one unsplit value.
Single text value takes the first such value, and Multiple text values keeps all such values in order, including duplicates.
A text literal keeps the decoded text and skips blank values under the ordinary text selection rule.

For MP4 `ilst` `gnre`, keep the existing admitted layout of data type zero, locale zero, and a two-byte unsigned big-endian payload.
Use the existing locked Lofty 0.25.4 public `lofty::id3::v1::GENRES` table by indexing it at `code - 1` for positive codes.
Use Lofty's MP4 reader as a reference for the one-based lookup convention and decode both payload bytes locally.
See the [pinned table](https://github.com/Serial-ATA/lofty-rs/blob/618731cee7aac784f5f08643bd5d8d005f3c01d6/lofty/src/id3/v1/constants.rs) and [MP4 lookup](https://github.com/Serial-ATA/lofty-rs/blob/618731cee7aac784f5f08643bd5d8d005f3c01d6/lofty/src/mp4/ilst/read.rs#L53-L74).
Display the base-10 code when the table has no entry, including code zero.
`literal:"gnre"` yields the base-10 code for either text type and the exact numeric value for Number.
A code outside the table is a successful value and wins at its candidate priority.

## Storage, display, and reload

- Store the normalized Number text as the selected value and persist its exact typed projection for configurable fields.
  Preserve every admitted digit in a canonical decimal representation and compare it exactly throughout storage and sorting.
  The current `selected_values.number` column and the legacy fixed-field reader use positive integers, so give the configurable decimal projection its own nullable storage representation and preserve the legacy integer path where still used.
  Validate both the representation and the saved value's agreement with its provenance and captured read basis at publication and on stored readback.
  Validate the stored sort key against the exact decimal projection during database admission.
- Generate a bounded SQLite BLOB sort key whose byte order agrees with exact signed decimal order, with equal values tied by the existing stable TrackId rule.
  Equal Numbers must encode to identical keys, including across different original spellings and sources.
  Keep missing values last and break equal Number ties by ascending TrackId in both sort directions.
  Derive the sort class from the stored last-good read basis while a type change is pending.
  Use the same stored projection for paging, selection ordering, and action capture.
- Preserve native family, identity, operation/index, and native occurrence in Details, including the parent occurrence plus value position where a native record carries a list.
  Retain the original decoded source text for a selected Number derived from text, the original binary component value for a selected MP4 number, and the original code for a selected MP4 genre value.
  Charge these and the new projection bytes through the existing parser, snapshot, SQL, sort-key, and UI retention limits.
  A value whose normalized form or provenance exceeds those limits produces an incomplete attempt.
- Use committed selected values in Songs, Details, and Information, including role assignments to text fields and last-good rows while rereads are pending.
  Information displays the selected value under the assigned role and retains its single-value pair layout, independent multi-value rows, and existing membership-backed links.
  Remove Information's numeric reparsing, companion comparisons, and warnings derived solely from assigning a text field to a number or total role.
  Search and sidebar grouping continue to use full stored selected text under their existing rules.
- Remove numeric-companion collection, diagnostics, and revision dependencies from the configurable field read bases.
  Capture each field's ordered candidates and operations, type, effective family order, and effective delimiter policy in its immutable read basis.
  Save uses the existing durable settings and SQL mirror acknowledgment and marks fields pending when their effective extraction basis changes.
  A family-order edit affects fields whose relative order of enabled families changes.
  Delimiter edits affect fields with splitting enabled and at least one ordinary text candidate that uses it, even if the latest winning candidate bypassed splitting.
  Keep delimiter order irrelevant to basis equality because longest matches at each position determine the result.
  Presentation and role-only edits do not schedule a metadata read.
- `Apply pending` captures the saved settings and affected scopes.
  Resolve only the captured field IDs for a scoped read, even when other fields share the same native identity.
  A current Complete result replaces the captured fields through the existing transactional publication path, including removal of prior values for fields that are Complete-empty.
  Partial, failing, cancelled, or stale attempts preserve last-good values and projections, and a scoped commit preserves unrelated values, projections, read bases, and receipts.
  Keep the current import, Force All, and Retry remaining behavior and their source, job, revision, and acknowledgment fences.
- Advance settings13 to settings14 and DB14 to DB15 as a coordinated change, and advance the configurable field reader identity with its changed extraction semantics.
  Validate existing settings before database recovery and validate the database version, schema invariants, and any active settings mirror on the protected admission path.
  For installations with SQLite sidecars, validate the recovered logical image and active mirror on the installation-local scratch copy before admitting SQLite writes on the original artifact set.
  On refusal, preserve the presence and bytes of the original settings, database, rollback journal, WAL, and SHM.
  Preserve the existing absent-storage and interrupted-first-initialization admission rules.
  Refuse old, foreign, malformed, and mixed formats without migration, backfill, or automatic reset.

## Implementation order

1. Update the [field registry](../src/library_fields.rs), [selector parser](../src/library_fields/selector.rs), and [field editor](../src/field_editor.slint) together with [draft validation](../src/ui/field_settings.rs) and the fresh/Reset defaults.
2. Update [scoped collection](../src/metadata/text/fields.rs), [carrier framing](../src/metadata/text/fields/carriers.rs), [decoding](../src/metadata/text/fields/decode.rs), and [resolution](../src/metadata/text/fields/resolve.rs).
   Carry numeric read errors from the [attempt model](../src/database/metadata/attempt.rs) through [import](../src/import.rs) and [maintenance refresh](../src/import/refresh.rs) to [Details and progress](../src/application/metadata.rs).
3. Coordinate [snapshot validation and sort keys](../src/library_fields/snapshot.rs), [SQLite publication](../src/database/fields.rs) and [stored readback](../src/database/fields/stored.rs) with [metadata storage and Details paging](../src/database/metadata.rs), [Information SQL](../src/database/information.rs), [Information rendering](../src/ui/information.rs), and [Details rendering](../src/ui_metadata.rs).
   Verify shared [table paging](../src/database/table_projection.rs) and [ordered selection capture](../src/database/collection_selection.rs) against the stored projection.
   Update [settings](../src/settings.rs), [database admission](../src/database.rs), and [sidecar recovery](../src/database/recovery.rs) in the same storage change.
4. At feature landing, update the [Library and storage](domains/library-storage.md) and [Collections and UI](domains/collections-ui.md) contracts to match the behavior verified below.

## Acceptance checks

| Boundary | Required cases |
|---|---|
| Editor and registry | Check the four type choices, keyboard access, disabled splitting for Number, exact TXXX/freeform round trips, and correction of incompatible rows after a type switch. Exercise prefixed and quoted keys, family/type rejection, index 4096, rejection of 4097 and overflowing indices, and duplicate implicit or explicit zero spellings. Verify stable IDs, roles, and default candidate order on fresh setup and Reset. |
| Native reader | Cover the component table, both literal modes, ASCII whitespace and non-ASCII anywhere in the chosen Number source, positional reads in all five tag families, and provenance across repeated keys and list positions. Verify that leading blanks allow occurrence selection and that an absent chosen component advances candidates while a malformed chosen component fails the read. Preserve scalar text fragmentation for ordinary selectors and check unsplit Unicode literals, duplicate list values, and delimiter-only winners. |
| MP4 | Exercise multiple children in one atom and across repeated atoms, a first zero or partially zero child followed by a nonzero child, independent number and total values, and unsupported layouts. Check `©gen` priority, mapped codes `1` → `Blues` and `18` → `Rock`, the last mapped code `192`, unmapped codes `0`, `193`, `257`, and `65535`, and raw-code literal reads as Number and text. |
| Storage and projections | Reopen a saved snapshot and check provenance, canonical decimal text, and rejection of inconsistent stored projections and sort keys. Compare SQLite order in both directions against exact decimal order across negatives, zero, close fractions, large magnitudes, equal values from distinct spellings, and missing values. Include page boundaries, selection capture, and mixed last-good sort classes after a type change. Exercise the canonical-text, provenance, and aggregate byte limits and the legacy fixed-field integer path. |
| Publication | Exercise first import and full or scoped reread with Complete-empty, malformed or non-ASCII failure, resource limits, partial reads, cancellation, and stale source or revision results. Check that Complete-empty clears only the captured values, failed attempts preserve selected rows and receipts, a persisted diagnostic is visible without a last-good snapshot, and Retry remaining can complete after the source is corrected. Verify that late stale results leave values, projections, and the current diagnostic intact. |
| Reload | Verify that changing a selector leaves its former companion's basis untouched and that family-order and delimiter edits affect only the expected bases. Check that role and layout edits schedule no read, saved changes survive restart without automatic media reads, and scoped and full reads agree for each field successfully resolved under the same basis. Exercise a scoped read sharing a native identity with an out-of-scope field that would fail numeric resolution. |
| Presentation | Confirm normalized Numbers and mapped genres in Songs, Details, and Information, readable provenance in Details, existing Information links and layout, and no comparison warning on independent track/disc role values. |
| Admission | Exercise fresh initialization, supported first-initialization recovery, both mixed-version combinations, and an old or invalid active mirror inside a DB15 image. Cover refusal with a rollback journal and with WAL/SHM, including logical incompatibility after scratch replay. Compare original artifact presence and bytes after each refusal and verify that a compatible recovery still reaches Ready. |

### Verification workflow

Use the supported Windows toolchain and output locations in the [development workflow](DEVELOPMENT.md).
Extend the existing generated fixtures for the acceptance cases and update expectations for the superseded behavior.
Inspect each target's prerequisites and side effects before running it.
Check the production binary and run the following focused integration targets from the repository root.

```powershell
.\dev\scripts\local-build.ps1 -Action check
.\dev\scripts\local-build.ps1 -Action test -Test field_foundation
.\dev\scripts\local-build.ps1 -Action test -Test field_editor_projection
.\dev\scripts\local-build.ps1 -Action test -Test field_ui_components
.\dev\scripts\local-build.ps1 -Action test -Test field_role_projection
.\dev\scripts\local-build.ps1 -Action test -Test information_card
.\dev\scripts\local-build.ps1 -Action test -Test storage_settings
```

Run the in-crate tests with targeted `cargo test --locked --lib <filter>` commands using the repository's development output locations.
Start with the current fixture modules `metadata::text::fields::tests`, `database::fields`, `database::information`, `database::table_projection`, and `import::refresh`, plus the affected startup and recovery tests.
Use the actual test paths after editing and confirm that the filters select the intended tests.

### Completion and handoff

Review the final changes against every acceptance row and the two updated domain contracts.
Resolve failures introduced by the change and rerun the affected checks.
Report the changed behavior, coordinated storage versions, and the exact checks and outcomes.
Identify any blocked or unverified acceptance case and its concrete reason so the remaining work can be resumed.
