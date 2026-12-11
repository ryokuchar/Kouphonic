# Collections and UI

Songs and playlist detail use leading checkbox and artwork controls followed by shared configured visible field projections.
Fixed title/artist/album/date columns are a legacy rendering branch.
Checkbox selection is distinct from focus and playback; header selection applies to the current filtered scope.
Queue and playlist operations require stable identities and current revision/intent stamps.
UI emits intents; destination staging, transport retirement, consumed cursor, durable commit and acknowledgment are distinct.

Startup is silent by default.
Preserve keyboard/focus, scaling, accessibility, readable contrast and Unicode; do not disable accessibility for speed.
Artwork work stays off UI/SQL/render threads, with bounded visible demand and real owner retirement.
Inspect src/collections, src/application, src/ui and Slint files for current detailed behavior.

## Navigation and field presentation

Field settings use stable identities; Title is always visible, while the other fields can be edited, ordered and displayed according to the [field contract](library-storage.md#fields-roles-and-lyrics).
Width preview changes header and body together; only a valid meaningful release submits one settings outcome.
Cancel, stale geometry or no-op does not save.
Current scope and revision stamps fence asynchronous rows and actions.

The legacy heading/grip adapter also uses the shared table's rendered extents and owner-projected widths.
Editing must retain those projections so a later owner update remains current for keyboard, pointer and accessibility actions.

Pause releases output while retaining consumed same-track progress for resume; internal Stop resets position.
For a successor, the Repeat decision cutoff is before its first successful processing/submission, not when the next track was merely prepared.
Preserve intent and consumed-cursor authority across navigation; a displayed or prepared successor is not proof of consumption.

## Collection actions

Queues are independent membership snapshots, not live playlist links.
There are up to 16 user queues plus the fixed-name Temporary Queue, which cannot be renamed or appended to.
Whole artwork/title cell actions target that row regardless of checks; bottom actions capture checked tracks in displayed order.
While a row Play is in progress, the track table remains interactive and retains at most the latest additional row Play, which can start after the earlier owner retires if the source scope and transport intent are still current.
Playlist bulk actions concatenate displayed playlist and stored member order, deduplicate globally, then apply one global shuffle if requested.
Open menus retain their captured authority; sorting a detail view does not reorder stored membership.
The destination picker preserves its two-column minimum and horizontal scrolling when the window is narrow.
Measured destination names can add up to 96 logical pixels beyond that minimum, and longer names elide in their rows.

| Action | Behavior |
| --- | --- |
| Row or checked Play/Shuffle Play | Prepare the order and atomically replace/select Temporary Queue; start its first member at zero with Playing intent. An empty result stops. |
| Central Play/Pause | Resume or pause the selected queue; library highlight cannot retarget an existing queue. With no active queue, the current selected track can take the row-play route. |
| Select another queue | Save the departing consumed cursor, restore destination member/position and carry the departing effective Playing/Paused/Stopped intent. Active selection is a no-op; switching away from Temporary removes it in the admitted transition. A stale uncommitted Select stops playback, retains the departing queue and requires fresh Select or Play intent. |
| Natural EOF | Off stops at the end; Queue wraps; One restarts the member. Empty stops and EOF is handled once. |
| Manual Previous/Next | Navigate adjacent members even with Repeat One; wrap only with Repeat Queue. |

## Table and selection ownership

Search and ordering are frozen in the query; selection, capture and actions carry the current scope, order and revision authority.
Songs, category track lists and playlist details share one saved set of search fields, with only Title selected initially.
Edits start a search after one second without input, and search field changes apply to the current text when the settings popup closes.
The popup lists saved Library fields in their configured order, retains at least one selection and links to Library fields settings.
Search controls and popup rows follow the regular text size, and the full-width Close button stays in a fixed footer while the choices scroll.
The search settings popup scores width candidates using the measured heading, field choices and Library fields link as primary content.
It compares the shaped instructions and field labels at a few candidate widths, allowing for both the checkbox inset and the minimum row height.
The heading and Library fields link also contribute their longest unbreakable segments, and long custom field names have a capped width contribution.
Its fixed floor is 300 effective pixels, with 30% of the window width scored as a candidate and the result capped at 480 effective pixels and the available space inside the window gutters.
Long field names have a bounded effect on the score, and the Library fields button keeps its natural width when space permits.
Sorting or navigation retires old row, pointer, keyboard and menu authority; returning to a previous view does not revive it.
SQL owns full-scope selection and capture, so bulk actions need not construct a whole-library list in the UI.
A header with unknown total is disabled even when other preparation can proceed.
A header action captures and validates its current checked state before inverting it once.
A pending overview selection suspends checkbox activation until its next owner projection.
Tab and Shift+Tab reveal each enabled overview footer action as it receives focus, including in a horizontally clipped footer.
See [selection](../../src/database/collection_selection.rs) and [query](../../src/query.rs).

The shared page budget includes retained and retiring owners, not just visible rows.
A count or rank without row payload is not authority to reuse a stale page.
Cancellation and close continue servicing original completion and reclaim paths while SQL is alive; they do not imply that a worker, renderer or captured action has retired.

## Information card and Details

The Information card follows the committed artwork/display target and that source observation, independently of row highlight.
Album and album artist precede the track/disc pairs, genre and ordered composer values.
The bottom Details button captures that displayed target; later highlights and playback targets do not retarget an open popup.
Source retirement or changed observations invalidate its reads.
Details retains bounded paging, native field provenance and the latest admitted Number failure diagnostic.
Details labels the applied value type from the stored read basis, so a pending type edit does not relabel last-good values as the new type.
Number sorting uses the exact decimal key from the last-good read basis across table paging and checked action capture.
Missing values sort last and equal Numbers use ascending TrackId in both directions.
The popup uses the shared bounds and transitions, keeps notification controls available, and restores focus to Details on dismissal.
Details starts at 440 effective pixels when space permits and can widen using a bounded sample of distinct long lines across the first admitted page.
Later pages keep that sample for the current opening, while the Close button stays fixed below the scrollable page.

Values link only when their actual configured source field is enabled in the saved sidebar.
Title retains its existing row actions.
SQL resolves full selected values and real category membership under current document, database and visit/projection authority; truncated text and catalog-page handles are not lookup authority.
Table cells preserve selected-value boundaries internally and expose bounded independent segments, joined visually with passive, normally colored comma-and-space separators.
Each non-Title value links independently only when its source field is enabled in the sidebar.
Information text values occupy separate aligned lines with one SVG beside the first value.
Number and total roles display committed selected values, including text from assigned fields and last-good values during a pending reread.
Multiple values occupy independent rows, and single values use the existing pair layout.
An independent multi-value track role does not change a single-valued disc pair's layout, and vice versa.
Independent Information rows bound to the same field share their selected-value model and retain the original field, ordinal, scope and projection lease.
The original four backend page reservations remain unchanged.
Rich UI segment models have an explicit per-page reservation and a shared 16-MiB ceiling, retaining charges through actual model release; this is an admission limit, not a process-memory measurement.


## Artwork card

See the separate [artwork contract](artwork.md).

## Workspace and Settings

See the separate [workspace and Settings contract](workspace-settings.md).

## Windows presence and activation

See the separate [Windows lifecycle contract](windows-lifecycle.md).
