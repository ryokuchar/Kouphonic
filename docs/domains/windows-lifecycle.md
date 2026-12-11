# Windows presence and lifecycle


Windows media buttons use one System Media Transport Controls session bound to the original player HWND.
The same session publishes the committed track's title and artist, plus a verified embedded cover at up to 128 pixels on its long edge.
Track or source changes clear the previous cover, and the original artwork worker serves a single current cover demand even in the tray.
A held table image can coexist with cover extraction when the shared scratch budget is free, and a refused cover waits for enough retained headroom before trying the same track again.
Each media information publication gets one retry on the existing lifecycle poll, independently of the playback controls.
Keyboard and headphone commands delivered to that session enter the existing explicit playback/queue command paths on the UI thread, including while hidden in the tray.
Each media request has a real transport receipt; Play/Pause do not reuse a toggle predecessor across navigation.
The current owner snapshot refreshes stoppable, playable and blocked state before dispatch, while newer pending tickets retain their projected intent.
Native callbacks publish only to a bounded 32-request FIFO serviced by the existing lifecycle poll.
Target changes retain order across the preceding receipt and queue/output transition.
Pause is read before that wait fence and can cancel held preparation; it supersedes older deferred Play requests while retaining Previous/Next order.
There are 32 fixed deferred slots in addition to the native FIFO; overflow rejects newer requests and is reported.
A later success in the same service batch cannot clear that rejection feedback.
A cancellation request does not imply driver completion or original-owner join, and no delivery deadline is implied.
Closing disables the session and retires its handler, and publication failures explicitly report cleanup failures as well.
Windows chooses the active media session.
Physical keyboard/headphone routing requires separate observation.

The tray icon remains registered while the app runs, including with a visible window.
Title-bar Close hides to tray by default without pausing or retiring application owners; Settings → Application can instead select Exit.
The original window applies the saved title-bar theme before reveal and updates it on theme selection.
Windows 11 supports explicit caption and text colors; older systems use Winit's native theme support.
Follow Windows settings restores the system caption colors.
Sidebar Exit and tray Exit always enter the existing composed shutdown path.
A hidden shutdown failure reveals the window and retains its original acknowledgment and join fences.
Tray registration failure keeps or restores an accessible window; Explorer restart uses a hidden top-level callback window and explicit re-registration.

Interactive launch acquires the installation file guard before any application window.
A competing launch requests activation through a bounded local activation-only pipe, authenticated by live executable, user and session identity.
Starting/Ready/Closing are protocol states, not ownership grants.
Restore precedes a single documented foreground request; Windows may refuse it, in which case finite taskbar attention is requested.
No permanent topmost or synthetic input is used.
The existing notification center receives the duplicate-launch warning without a transport command.

Opening uses finite owned-window scale/fade presentation after startup layout synchronization and on hidden-window restore.
Uninterrupted completion restores the original bounds/style before geometry sampling or close.
Native move, resize, snap, DPI and system geometry commands supersede opening: cancellation restores opacity/style and preserves the newer bounds, including during Drop.
The saved movement choice and Windows reduced-motion override apply, with no idle animation timer.
Native appearance, maximized/DPI behavior, Explorer recovery and uninterrupted physical playback require the combined Information-card/tray validation session; focused controls do not establish them.

Hidden and minimized windows suspend both artwork presentation lanes and clear their projected pixels without retiring the SQL scope or committed display target.
The original worker, pools and leases remain responsible for actual cancellation and renderer release.
The existing lifecycle poll sweeps late pixel releases even when Ready or sort gates defer content presentation.
Restore requests current demand under the existing authority.
This does not establish native framebuffer reclamation or measured resource savings.

On Windows, a nonzero native resize or exposure invalidates the full destination client region before requesting a frame.
Native minimize/restore can lose HWND pixels while the software backing buffer and item damage cache remain reusable; an ordinary redraw request alone cannot repair clean items.
This finite repair shares the existing weak, original-window event observer, propagates every event and adds no lifecycle poll or idle animation.
Zero-sized and unrelated events do not request this repair.
See [verification limits](../VERIFICATION.md) for the distinction between source inspection, software-pixel controls and native observations.

The native modal sizing timer continues servicing Slint timers on unchanged samples.
It republishes geometry and motion only for the first sample of each move/resize session, changed physical client bounds or changed scale.
A new session still retires pointer authority even at the previous session's size.

Close explicitly releases any retained startup cloak before progress/failure presentation, even when the native window is already mapped and reports visible.
A failed reveal retains the original guard for retry.
The main and tray HWNDs share a committed-session handler: a cancelled WM_ENDSESSION does nothing, while a committed end synchronously services the existing frontend/preparation close gates, joins the completed original Application thread and retires the activation service before returning to Windows.
Initialization without a registered drain refuses session admission.
OS forced termination and shutdown deadlines remain outside application authority.
Source review and focused coverage remain scoped to their original evidence; see [verification](../VERIFICATION.md).
