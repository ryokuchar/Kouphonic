# Library and storage

Music and tags are read-only.
Registrations persist independently, including empty/offline sources; overlapping folder and file registrations contribute union membership and repeated imports are idempotent.
Removal changes membership, never music.
Shared tracks remain while any registration contributes membership; final membership loss removes the track and unreferenced metadata, and a later re-add receives a new TrackId.
A stale removal confirmation must not remove a replacement row.
Final loss of the playing source also requires playback stop/clear and acknowledgment; the SQL commit alone does not prove that work completed.
Preserve existing files on denied or incompatible database/settings admission; do not infer migration, reset or backfill.

SQL, import and metadata owners are in src/database, src/import*, src/metadata and src/worker.
Preserve stable identities, transaction and revision fences, bounded query and page admission, last-good metadata and provenance.
Search is literal substring with ASCII-only case folding; whitespace matters.
Source-inspected page admission reserves four 128-row slots, each with a 256 KiB aggregate reservation for row capacity and payload; retained owners remain charged.
Check actual source before changing numeric or selected-metadata policies.

## Admission and durable settings

Development storage admits DB15 and settings14 with configurable reader identity `kouphonic-fields/3;lofty/0.25.4`.
Absent settings receive defaults.
Older settings files, older active settings mirrors, foreign, malformed or mixed versions are refused visibly and preserved before writable recovery; no settings-file backward reader, migration, reset or backfill is implemented before the first official distribution.
Current settings require the complete Information role policy, an explicit presentation close behavior, the delimiter list, an explicit split-values choice for each field, the complete thumbnail-cache policy and the Artwork card maximum edge (128–1024 px, default 1024).
The optional presentation color theme defaults to Follow Windows settings when omitted, preserving the omitted representation in settings14 and SQL mirrors.
The optional presentation search field set defaults to the stable Title ID when omitted, preserves selections by stable ID, and falls back to Title when every selected field has been removed.
Normal explicit edits still use the complete-document durable-save and SQL mirror acknowledgments.

Artwork resolution changes retire the current pixel demands and apply to fresh stamped work immediately; persistence follows the existing presentation save on exit.
Aspect ratio and smaller original dimensions are preserved.
The setting is an upper limit: actual retained renderer owners can require lower sampling.
The decoded card buffer keeps its original 48-MiB job lease through publication or discard; its separate renderer copy shares the existing 8-MiB retained domain with table/cache owners.
This permits the full 1024 px edge when resources fit without increasing either bound.
The future settings compatibility framework remains; no older-schema admission is added.

Thumbnail admission can request one rare revision-only checkpoint on the existing SQL owner when denied/unreadable cache state cannot be durably marked dirty.
Its original acknowledged transaction advances existing `library_state.revision` before Ready, so old thumbnail revisions cannot revive after a cancelled refresh.
It changes no memberships, metadata snapshots, music or database schema.
A later cancellation cannot erase the successful durable receipt.
Runtime cleanup failure retains the normal original-worker termination path; double storage denial is reported as unresolved restart invalidation, without silently resetting storage.

For an installation with SQLite companions, recovery validates the logical image and its active settings mirror on an installation-local scratch copy before permitting native writes to the original artifact set.
A null Information policy, partial objects, wrong array shape, malformed, duplicate or unknown members reject; individual bindings may be null (Unselected).
The pre-existing EQ-document decoding behavior is unchanged; it does not admit an older settings schema.

One complete-document writer retains the exact previous bytes, candidate bytes and original attempt.
A semantic no-op preserves original bytes.
Exact candidate readback proves desired durable state, not replacement provenance; any third byte-different document remains uncertain even when semantically equal.
Retain the original attempt without replaying replacement.
Known durable state whose local acknowledgment or mirror is unresolved fences subsequent replacements and final save through original Close.
See [settings writer](../../src/application/settings_writer.rs).

## Fields, roles and lyrics

The icon picker offers fourteen explicit owner-authored SVGs from the shared `assets/icons` directory.
The editor selects the currently displayed icon, including the equivalent explicit icon for a legacy `default` value.
New fields start with Custom tag, and the initial Title uses All songs.
Changing only the icon is a presentation edit and keeps the extraction revision.


The initial set contains 13 fields, at most 33 fields can be active, and new field IDs increase monotonically from 14.
Trimmed display names are unique under Unicode 16 default case folding without normalization.
Title has fixed identity, first position, permanent visibility and cannot be deleted, but its name, icon and mappings are editable.
All other fields use the same editing, ordering, visibility, deletion and application-role rules, including the initial Lyrics row.
Optional Artist, Lyrics and eight Information roles reference stable active field IDs; deletion clears bindings atomically.
Same-name recreation and Reset do not resurrect null roles.
Reset restores definitions while preserving null and surviving default-ID bindings, custom-ID high-water and external-lyrics preference; removed custom bindings become null.
Fresh settings bind the default roles and enable external files.
Information roles are Album, Album Artist, Track Number, Total Tracks, Disc Number, Total Discs, Genre and Composer.
Historical role omission is a snapshot representation identity, not current-settings admission or permission to rewrite extraction history.

Lyrics uses the first nonblank selected-field value, then dedicated embedded fallback, then permitted same-folder exact-basename `.lrc`/`.txt` files.
Only Missing or Empty advances a tier; failed, partial, malformed, limited or nonblank ineligible input is diagnosed.
Unselected Lyrics disables loading and fallback; the external switch controls only external files.
Artist uses bounded ordered joining.
Role-only changes do not cause a bulk read; exact durable Save and SQL mirror acknowledgment activate policy under current action/document fences.
See [field registry](../../src/library_fields.rs).

Selected metadata is independent of decoder capability.
Selection uses the first nonblank priority group without merging lower groups.
The editor offers Single text value, Multiple text values, Date, and scalar Number.
Title always uses a single text value.
Track Number, Total Tracks, Disc Number and Total Discs start as independent Number fields, and Genre starts as Multiple text values.
Number selects the first native value containing a byte outside ASCII whitespace and reads its zero-based component or its whole literal value.
Component separators are ASCII characters outside digits, period, space and the two signs.
The parser preserves empty components and rejects a non-ASCII selected source or malformed requested decimal.
MP4 track and disc atoms select their first admitted data child and treat a zero component as absent.
MP4 genre selectors map unsigned codes through the pinned one-based genre table or return the raw decimal code through the literal operation.
Both operations retain unmapped codes as decimal strings, including zero.
A missing or empty component advances to the next candidate.
Successful Numbers retain canonical signed decimal text and an exact projection with an equivalent SQLite BLOB sort key.
Details retains the operation, native occurrence, list position when present and the original Number text or MP4 value.
MP4 native occurrence numbering is independent of the requested field scope, unselected payloads stay sparse, and opaque unselected items retain their existing skip behavior.
A failed Number read preserves the last-good snapshot and records one bounded latest-attempt diagnostic with the captured field ID, mapping revision and reader identity.
Details can show the diagnostic after restart even when the track has no last-good values.
Changing a field's type or selectors changes that field's read basis.
Family reordering affects fields with a changed relative order of enabled families.
Delimiter edits affect fields with enabled splitting and an ordinary text selector.
Application display roles can reference fields of any value type.
Configured literal delimiters then split the selected text independently within each native value; matching is left to right with the longest delimiter at the same position.
Native list boundaries, source occurrences and ordered duplicate values remain intact.
Admission rejects reordered native occurrences, repeated unsplit occurrences and scalar fragments taken from different native values.
ID3 values from one original read must agree on their envelope version; a later scoped read with its own receipt can retain an older version in unrelated last-good fields.
MP4 selections of the same data child retain one data type and, for the same component, one original code within that read; separate scoped receipts keep their own observations.
Number selectors that share an identity in one read must agree on their chosen occurrence and original source; stored fields with different read receipts remain independent during scoped rereads.
This checks source provenance and does not introduce number/total comparisons or companion revision dependencies.
Title is always unsplit.
Other text and Date defaults split except Lyrics, and new custom fields start unsplit.
Number, literal and genre selections bypass delimiter splitting.
Fresh global delimiters are semicolon (`;`), comma (`,`) and literal `ft.`.
Up to 16 exact nonblank delimiters are admitted, each at most 32 Unicode scalars and 128 UTF-8 bytes without controls.
Spaces in a delimiter are literal.
Matched fragments trim surrounding whitespace and omit empty results; a winning delimiter-only value does not fall through to another source.
An empty list disables extra splitting.
Complete snapshots and per-field bases capture the effective policy with delimiter order ignored.
Reset all fields restores field splitting defaults and preserves global delimiters.
Valid delimiter edits save on Enter or when leaving the input, and deletion saves after confirmation.
Each save changes one delimiter and preserves other drafts while the writer acknowledges the change.
Confirmed removal of a saved delimiter keeps the row visible until the durable acknowledgment; definite failures can be retried in Value delimiters.
Saved delimiter changes use the same pending metadata scopes as library field edits and can be applied from the notification.
Saving a disabled mapping preserves its last-good values and receipts until Apply pending, including after restart.
Configured Lyrics roles keep that committed last-good text while the disabled mapping is pending, and an acknowledged configuration-only Apply notifies the current covered role just like a media-backed replacement.
A successful empty media observation also remains Empty while a changed mapping is pending; a newly enabled field with no successful media observation remains Unavailable until read.
Apply pending can commit a ConfiguredEmpty basis without a media read; background group population reclaims inactive fields but does not apply active extraction edits.
Refresh all uses current saved settings and never resets them.
Preserve ordered values, winning native selectors and provenance; calendar diagnostics and exact decimal projections travel with the selected text.
Filename fallback is presentation, not a stored selected value.
The read-only Details view pages its field values and provenance rather than materializing an unbounded tag browser.
See [text resolver](../../src/metadata/text.rs) and [details presentation](../../src/ui/details_text.rs).

A current Complete metadata result may replace its selected snapshot, including a genuine empty result that clears prior values.
Partial, Failed, cancelled or stale results preserve the prior snapshot and projections; scoped rereads do not replace unrelated fields.
A scoped result that would exceed the stored snapshot limits when combined with retained fields leaves those fields intact and records a limit for that track.
Maintenance continues with later tracks and keeps the limited track eligible for retry.
See [field publication](../../src/database/fields.rs) and [metadata import](../../src/database/metadata.rs).

## Explicit maintenance

| Action | Scope and result |
| --- | --- |
| Add files or folders | Start importing the selected source immediately and show progress in the notification area. Committed tracks appear in Songs under the current query. |
| Remove source | Apply the confirmed removal immediately and show progress in the notification area. Shared tracks remain while another registration contributes membership. |
| Save | Save settings only; visual changes need no read. Metadata extraction changes wait for Apply pending. |
| Apply pending | Capture saved settings and affected registration and metadata scopes at click. Mapping-only changes do not enumerate; reconcile affected registrations and deduplicate required reads. |
| Force All | Reconcile all registrations and reread existing metadata, even without changes. |
| Retry remaining | Explicitly resume retained unsuccessful or unprocessed work whose captured bases still match, including when later settings reuse the same field ID. |

One maintenance owner shares import/removal admission.
Cancel requests retirement, not a duplicate job; completed commits survive.
Restart exposes pending work without automatic media reads.
Incomplete/offline enumeration cannot remove membership; failed or stale reads cannot overwrite last-good metadata.
See [maintenance owner](../../src/application/library_maintenance.rs).
