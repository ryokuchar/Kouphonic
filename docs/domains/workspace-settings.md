# Workspace and Settings


| Area | Contract |
| --- | --- |
| Responsive modes | Both minimum effective width and aspect predicates must hold for Stacked → Split and Split → Single row. Width equality is allowed for both; Split permits aspect equality, while Single row requires strictly greater aspect. Defaults are 1.1/1050 and 1.8/1350. |
| Dividers | Preserve saved ratios, including inactive ones, across mode, artwork-focus and sidebar changes and launches. In the narrow expanded Artwork view, the two columns share a vertical divider and each column has its own horizontal divider. Seams remain keyboard accessible and geometrically ordered. |
| Movement | Normal, Fast, Very Fast and Disabled retain their persisted order; Windows reduced-motion overrides movement. No idle animation is implied. |
| First reveal | Restore sidebar and presentation and resolve final bounds before the first visible frame; center once during hidden startup, never by visible polling. |
| Settings | Library opens first, followed by Playback, Appearance, Layout, Application and About. Preserve category drafts, pending Save outcomes and session scroll positions across switches; reselecting the current category is a no-op. Validated presentation saves on exit, audio controls save each committed change, and metadata retains its separate explicit durable Save path. |
| Color theme | Appearance offers Follow Windows settings (default), Light and Dark. The app updates its surfaces, controls and native title bar immediately and saves the choice with the other presentation preferences. |
| Focus | Preserve visible focus and reveal clipped controls by the minimum bounded scroll; keyboard traversal reaches offscreen controls without forcing continuous scroll. |

Appearance uses one **Regular text and icons** size for regular interface text, sidebar labels and icons, the queue selector, and collection and song-table action icons.
Existing settings use the saved sidebar size for this control.
Text sizes apply out-of-range numeric input at the nearest allowed value when committed.
Current lyric remains larger than Other lyrics, with effective limits of 13–64 and 12–63 respectively.

Audio choices and checkboxes save on change.
Fixed rate saves on Enter or focus loss.
Settings save and apply outcomes appear in the top notification area, including deferred EQ and audio changes.
After an audio save, Apply now is available in its notification when the current track can restart at its playback position.
Dismiss hides the notification, and Play or Resume can apply the saved audio settings later.
Window-sized popups start 8 effective pixels below the live notification area and end 8 effective pixels above the window bottom, including over the playback controls.
Centered confirmations and recovery notices also stay below the live notification area.
The side gutters of window-sized popups are at least 36 effective pixels and dismiss the popup on click.
The shared popup components keep Close or Cancel and any confirmation action in a fixed footer, with a 12-effective-pixel gap between the body viewport and the actions.
The body scrolls vertically when its content exceeds the available height.
Confirmations and single-input dialogs fit the longest rendered line across the heading, explanation, target and any status text when it fits the width budget.
The budget keeps a readable measure at the configured text size, allows up to about two thirds of wider windows, and uses more of a narrow window when needed.
When a line must wrap, the dialog can choose a narrower candidate if the shaped text takes up the same height.
These dialogs accept Enter for the enabled confirmation action.
Other dialogs leave Enter to the focused control and use the available height.
Escape and a click that starts and ends outside the surface invoke the same dismissal path as the footer action.
Other content-based popups score a fixed set of width candidates inside logical-pixel bounds and available space.
The configured window-relative width, 30% by default, is one candidate alongside the fixed floor and widths derived from intrinsic content measurements.
The score charges for extra width and estimated wrapping, with a stronger penalty for primary content and a separate penalty for splitting words in key labels using the space that is actually available.
The longest measured prose line contributes up to a bound derived from the minimum popup width.
The intrinsic score tapers prose penalties near estimated wrap thresholds without reflowing the contents at each width.
Full-height popups using `ContentPopupFrame` can refine that intrinsic choice by measuring representative body text at up to four bounded widths.
Supply `wrap-text` for paragraphs or `wrap-line` and `wrap-count` for rows that share space with controls.
The score trades surface width against measured wrapped height, with less weight after three lines and a ceiling per text block.
The field editor starts at 520 effective pixels when space permits and uses its help paragraphs to choose any additional width.
The combined natural width of the footer actions sets a width floor, subject to the viewport bounds.
The shared Close and action footers use a side inset of 5% of the popup width, bounded by 8 and 20 effective pixels.
Each action gets enough space for its label when the two labels fit side by side, and the footer stacks them when they need the full row width.
License text adds a separate width penalty for breaking authored lines, weighted more heavily than ordinary prose wrapping.
The Equalizer and ReplayGain editor targets 960 effective pixels, can grow to 1120 for larger graph labels, and fits inside the available space on narrower windows.
Notification buttons stay visible and usable while these popups are open.
F6 switches keyboard focus between the popup and the notification area, and Tab traverses the notification controls within that area.
When the focused notification leaves the list, focus returns to the open popup.
Confirmations and recovery retain exclusive input.

Settings action buttons measure the displayed string using the rendered font, including pending labels.
Shared padding follows the shaped font's line metrics; nearby comparable actions may share their own measured maximum, never a global widest width.
Available width caps the result, with wrapping and greater height instead of smaller text.
Unbroken labels may wrap at character boundaries.
All six category labels share their source with their measurements.
Existing action, revision, pending-save and focus owners retain authority.

Publisher builds that supply a public repository URL show a GitHub button in About and delegate that URL to the user's Windows default browser.
Without that build setting, keyboard traversal goes directly from the About category to the license button.
Its OpenInNewWindow FontIcon (E8A7), accessible label, keyboard traversal and modal guards identify and fence that external action.
Shell refusal is visible on the About page; successful handoff is not proof that the browser loaded the page.

About's Kouphonic license button opens the exact compiled root LICENSE text in the same read-only modal, with keyboard traversal and focus return to that button.
The application is GPL-3.0-only.

About's compiled third-party source inventory is an intrinsic two-column table inside the existing Settings body scroll.
It has no independent table scroll.
Rows participate in Settings traversal and minimum focus reveal.
Activating a row captures its immutable compiled entry and opens read-only exact license and notice text in a modal, with one text viewport, keyboard trapping and focus return to the row.
The selected Windows graph, original license expressions, Slint GPL choice and notice provenance are recorded under assets/licenses.
The license modal uses the shared scoring policy with the license body as its measured content and a fixed Close button below its reading viewport.
Source line breaks are preserved and long lines wrap at the reading width cap.
Its backdrop and chrome consume wheel events, including text-scroll boundary events, while the license text retains its own scrolling.
Background controls receive explicit modal availability and action-entry guards; a disabled outer FocusScope alone is not an accessibility fence.
Cached disabled actions must not issue navigation, playback or settings intents.
Rejected disabled numeric edits restore the owner projection.
Notice rows publish focus only while eligible and retain their return origin; modal focus scopes continue servicing FocusOut during retirement so reopening has one active focus indicator.
Source notice coverage does not establish complete attribution, native source correspondence or distribution qualification.

Recovery notices block background pointer, wheel, keyboard and accessibility actions, including controls in already-open dialogs, and offer Dismiss, Escape and outside-click dismissal.
Dismissal hides only the notice; the original pending action, outcome and cleanup fences remain authoritative, and repeated publication of the same notice does not reopen it.
Recovery retains only a weak focus-return target and restores it when the control still belongs to a live window or popup and accepts focus.
If the target has retired, focus returns to the remaining dialog's entry point or the current page.

Popups covering the main window share a black backdrop with 8/15 opacity in both color themes, drawn only by the frontmost popup when they overlap.
Single-choice dropdowns match their button width and have no Close footer.
They open below the button if the list can fit there after scrolling the page, and may open above when it provides more reachable space.
The opening window and button heights and the rendered row height set the list's height budget for that opening.
Long choice labels wrap within the button width, and the list reveals a draggable scrollbar while hovered when choices extend beyond its visible area.
Wheel movement over the list scrolls its choices and can reveal the list at a clipped window edge when its own scroll reaches the boundary.
Choosing a row, pressing Enter or Escape, or clicking outside returns focus to the button.
Tab and Shift+Tab dismiss the list and continue focus traversal, and arrow keys keep the selected row in view.

App-owned modal, menu and selector openings use fixed final layout dimensions and opacity from zero to one.
Compact and anchored surfaces also use a bounded 12-effective-pixel settling offset.
The Normal/Fast/Very Fast/Disabled durations are 260/182/117/0 ms with cubic ease-out.
Opening a new popup instance starts motion.
Modal and menu dismissal retires input immediately while the surface fades, with motion matching the opening.
Reopening the same popup during its closing transition resumes from the current opacity and position.
Retired popup scroll areas preserve their painted position on each scrollable axis while yielding wheel input.
The fade uses the same speed setting as opening, and a speed change settles the current transition.
Windows reduced motion, hidden/minimized state, closing and teardown settle motion, with no idle animation poll.
OS preference is refreshed on requests and finite active ticks.
Windows-owned file dialogs, tray menus and the winit/muda native transport context menu retain OS presentation.
Tooltips retain toolkit behavior.
These policies do not establish measured resource savings or native UIA/DPI qualification.

Destructive confirmation dialogs place Cancel on the left and an action-specific red button on the right.
The buttons share the row width with a gap, and initial keyboard focus goes to Cancel.
Source and field confirmations and recovery notices open at the start of the message and keep their actions in a fixed row below the scrolling body.
Arrow keys, Page Up, Page Down, Home and End scroll these messages while focus stays on the action row.
Song context menus use the measured action labels for width and scroll the focused row into view when keyboard navigation reaches it.
Held Return or Space activates a confirmation at most once per press.

These are adopted behavior and source-inspected boundaries, not a claim of comprehensive native DPI, accessibility or device qualification.
The Library field editor disables background actions explicitly while preserving its own controls, including actions retained by accessibility clients before the editor opened.
See [workspace settings](../../src/settings.rs) and [Settings navigation](../../src/main_window.slint).
