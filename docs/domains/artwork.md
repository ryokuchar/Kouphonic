# Artwork

## Artwork card

The large card follows the committed/displayed application target and the same snapshot's labels and source provenance, not row highlight, checks or first audible consumption.
Pending, failed or cancelled transitions must not show one track's cover under another's labels.
Missing or rejected embedded art displays the Kouphonic icon and “No embedded artwork.” The adopted scope is embedded static artwork; folder, online and manual lookup and animated artwork are not adopted.
See [artwork session](../../src/ui/artwork_session.rs).

### Artwork admission and lifetime

Table and current-card requests share the artwork worker, core and budget while retaining independent consumer ownership.
SQL checks current membership and source authority before decoding and again before publication.
Cache hits and terminal results still require current demand and source validation; Busy or SQL failure is not evidence that artwork is absent.
A verified source pin remains alive through the final UI stamp check and publication or discard.
Original invalidation, cancellation and close keep tickets, buffers, renderer copies and worker ownership charged until actual retirement.
See [artwork core](../../src/metadata/artwork.rs) and [table worker](../../src/ui/table_artwork.rs).

Current source limits encoded input to 8 MiB, source dimensions to 4096 each and 4,000,000 pixels, thumbnail edge to 256 and the configurable card edge to 128–1024 px (default 1024).
One job reserves 48 MiB and the retained domain is bounded at 8 MiB; table visible demand is capped at 240.
These are admission/accounting bounds, not a whole-process memory measurement or a promise that 240 full-size thumbnails fit.
Carrier and decode guards reject malformed, unsupported or animated inputs; format recognition alone does not qualify every file.
See [decode guards](../../src/metadata/artwork/decode.rs) and [carrier framing](../../src/metadata/artwork/carriers.rs).

The card's decoded pixel buffer retains its original 48-MiB job reservation through publication or discard and never enters the core pixel LRU.
Its separate renderer copy, source observation and reuse ticket remain in the 8-MiB retained domain.
A 1024×1024 RGBA renderer copy therefore needs about 4 MiB plus its actual backing/owner charges, making the configured maximum attainable without raising either budget.
The still-owned job cannot admit another decoder.
Original held renderers remain charged; an actual refusal may select a smaller card sample, accounting for those owners and table/cache metadata.
Their real release retries the configured maximum without another user action.
Aspect ratio and the original source/publication fences remain authoritative.
During a visible track replacement, the card may keep one charged buffer for reuse after the previous image's last renderer owner releases it.
The next cover overwrites that buffer only after its source and dimensions are verified, and an incompatible buffer is released before requesting a new one.

### Persistent table thumbnails

The optional table cache uses `<installation>/data/cache/thumbnails` through the owner workers.
Admission completes on the original application owner before Ready and queued actions, then transfers the exclusively owned, charged Core to the artwork worker.
Settings → Library enables disk caching (default on), sets the maximum long edge (32–256 px, default 256), displays observed file-byte size and deletes cached thumbnails through an acknowledged worker action.
Preferences apply immediately and follow presentation save-on-exit.
Disabling persistence retains existing files and ordinary memory reuse.
Large-card demand remains independent and does not acquire a disk cache or a second budget.

Policy6 uses alpha-weighted area reduction in encoded color values, after orientation, without upscaling.
Native-size pixels remain exact; fully transparent reduced footprints have zero color contribution.
GIF samples its validated indexed canvas directly, including transparent margins.
Disk masters reduce to the current physical/memory-admitted table edge; the existing 48-MiB scratch and 8-MiB retained budgets still apply.
Cache metadata reserves 64 KiB plus its owner charge; an installation root above 512 encoded path bytes bypasses this optional cache visibly before acquiring new path copies.
Music/source path limits are unchanged.

Positive disk entries have bounded checked headers/pixel checksums and retain source object/size/mtime, library revision, maximum edge, namespace and policy.
Disk hits still require current SQL authority and verified source pins through publication.
No negative, Busy, cancelled or failed outcome persists.
A durable dirty session marker precedes cache use; changed artwork generations persist a new namespace before any successor disk entry becomes eligible, including an explicit refresh with unchanged observations.
Only after original application, import, artwork, image and renderer owners retire can the cache seal clean while retaining installation ownership.
If prior cache state cannot be proved absent or dirty and its dirty marker cannot be persisted, the existing SQL owner first acknowledges an increment of the existing durable library revision.
This excludes old entry revisions even if a later refresh cancels before a metadata commit; no DB schema or settings migration is added.
If both durable writes fail, bytes are preserved and restart invalidation is explicitly reported unresolved while normal extraction remains enabled.
Unclean sessions are conservatively invalidated on restart.
File identity/size/mtime cannot detect same-observation source edits made while the app is closed; no whole-source hashing is added to warm hits.

The provisional logical-file ceiling is 256 MiB, including reserved staging and state overhead, with at most 4096 entries, one pixel stage and one state stage.
There is no full-cache index or whole-library preload.
Ordinary writes update the single owner's counters; quota pressure permits one bounded inventory and at most 16 oldest-written evictions per image, then skips persistence if necessary.
Startup/size/deletion scans are bounded.
Deletion fences earlier work, validates current known headers before removal, and reports incomplete/unavailable results.
Denied, redirected, foreign, future-policy and unrecognized partial staging bytes are preserved; ordinary embedded extraction remains available.
These admission limits and one synthetic cold/warm timing are not process-resource measurements.

Artwork result readiness and presentation-reservation readiness also signal the existing coalesced, affine collection continuation.
Its finite 16-ms service defer services at most one image per consumer per turn; the existing lifecycle poll remains the fallback and retirement service.
No faster general polling or hidden-window presentation is added, and the defer is not a display deadline.

When persistence is enabled, file/folder additions capture their committed registration scope on the original import retirement path.
The original artwork worker fills disk masters without visible demand, including while hidden.
SQL uses the membership keyset and checks at most 32 track IDs per service opportunity to skip completed viewport checks before resolving the next source.
Current membership, revision, generation and source pins still fence extraction and the final disk write.
Disk-only work creates no UI tickets and does not evict the foreground memory LRU.
Foreground demand cooperatively cancels a background job and takes the next service boundary.
A still-owned card scratch reservation waits for actual completion release, without timed SQL retries.
Background jobs have an interruptible gap of at least 2 ms or their preceding elapsed work, whichever is greater.
This is pacing, not a measured CPU guarantee.
Quota pressure stops speculation without eviction.

Scope count never limits library admission.
The original SQL owner retains one FILE TEMP ledger row per registration, including completed obligations for replay.
The controller keeps one active grant under its existing 16-KiB image-domain reservation.
Ledger pages use the existing installation-local SQLite TEMP policy with a 64-KiB pager cache and shared 768-MiB workspace ceiling.
The 256-MiB pixel-cache ceiling is unchanged.
Indexed pending seeks and cursor acknowledgments service one scope at a time; later global namespace/revision invalidation replays earlier completed scopes.
Newly added scopes get the first opportunity and then share image turns.

Clear/disable advance a cohort fence, making earlier rows and in-flight receipts ineligible; later additions can generate under the successor cohort.
SQL prunes at most 32 obsolete registration rows and 32 obsolete viewport checks per service opportunity, including while pixel caching is disabled or unavailable.
Cleanup does not create an absent ledger, resolve membership or read media.
A late receipt from an obsolete cohort schedules another sweep; an epoch preserves that notification when it races an empty sweep.
Cleanup retains the original SQL owner, foreground priority, cancellation and interruptible pacing.
A SQL cleanup failure reports incomplete work and pauses retry until an explicit invalidation/settings/add event; it does not start an idle polling loop.
Clear's pixel acknowledgment does not imply that a held SQL owner or every cleanup batch has retired.
Disabling preserves pixel files, and re-enabling does not backfill.
Edge changes restart retained scopes; removal/re-add uses current registration and TrackId authority.
Optional ledger failure reports incomplete thumbnail bookkeeping without rejecting an import or rewriting its committed result.
Existing ledger obligations remain; receipts that could not be stored require retry after storage repair.
SQLite TEMP can retain freed pages until the original SQL owner closes.
Scope work remains session-only: shutdown cancels/joins the original work and closes its TEMP store; restart performs no automatic media reads.
The top notification counts track checks acknowledged in the current pass, including cache hits and tracks without usable artwork.
The table's final SQL source check acknowledges an in-scope disk master it has written or read, or a terminal artwork check at the shared cache edge, while the original verified source handle remains pinned even when display admission was refused.
Progress counts a TrackId once per pass across viewport checks and overlapping registrations.
The TEMP ledger shares verified viewport checks and verified background checks with pending overlapping registrations, so the background cursor can skip their media work.
An unavailable registration alias leaves other aliases eligible for a verified check.
During scrolling, artwork already published for rows that stay visible at the same scope, revisions and sampling edge is retained.
Cancel stops the current batch and keeps disk masters already written, with the notification waiting for any in-flight thumbnail work to retire.
The cancelled batch is discarded, while normal on-demand caching and later additions can still produce thumbnails.
DB14, settings, pixel format, dirty-marker/checkpoint policy and source-observation limits are unchanged.
