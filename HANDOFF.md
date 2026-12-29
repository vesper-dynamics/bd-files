# Development checkpoint · 0.5.0-dev

## 2026-12-28 · Audit tightening

Reviewed plans now expose read-only source/effect/destination views; callers cannot retarget an approved operation. Long Trash basenames reserve recovery metadata suffix space and collision digits while retaining the exact original path. Synthetic collision and 255-byte basename tests cover both recoverable copies.

Explicit regular PNG/JPEG/WebP/GIF/PDF activation routes to bd-viewer on PATH
or the sibling development build. No shell command, no automatic launch from
preview. Unsupported file types and missing viewer retain system opening.

Window chrome correction: use the shared draggable titlebar, double-click
maximize, minimize/maximize/close controls and client resize grips. Headless
and isolated Wayland render passed with frame controls visible; physical
pointer dragging and resizing remain a manual workstation test.

Initial GPUI folder browser: tabs, dual panes, history, fuzzy filtering, hidden
toggle, name/size sort, UTF-8 and bounded image previews, reviewed file/folder
creation, single-item rename, regular-file copy, same-volume move and home
Trash. Local synthetic fixtures verify stale navigation, independent data,
collision and source-change rejection, preview limits, and trash recovery
metadata. Native headless window and real nested Wayland mapping with screenshot
passed; corrected row column alignment after visually inspecting the capture.
No actual user file has been opened, modified or moved in tests. Physical
pointer/keyboard, large folder workloads, filesystem-specific edge cases,
recursive copy, bulk rename, archive and cross-volume operations remain work.

## Desktop service development

`./scripts/check` verifies an actual private mock D-Bus UDisks2 service with
mount/unmount request accounting and rejected stale UUID, an isolated GIO MIME
database with explicit default change, changed desktop-file rejection and
literal filename launch, and synthetic Trash collision/stale metadata/restore.
The application headless entry point renders Open With and Trash review
surfaces and cancels without changes. Physical removable-device mounting,
polkit authorization and input-level GUI interaction remain unverified. Optional
runtime services: GIO, GNU timeout, UDisks2. No host service activation,
mount/unmount, association change or user file mutation was tested.

## Everyday file browser
The default now has one navigation/location/filter row, New tab, New folder,
and More. Open/rename/Trash are contextual only when an item is selected.
Split, preview, hidden files, Open With and transfer actions remain reachable
from an anchored More menu; Trash and drives also live in Places. The
repeated location, developer shortcut list and empty developer status footer
are gone. The active split pane retains a restrained focus edge.
Strict tests and private headless guarded Open With/Trash review and native
Wayland render passed. No real files or live system services were changed.

Unified Files header: normal-width navigation, location, filter, New folder,
More and window controls fit the same 42px row with a dedicated draggable
spacer. A compact-width fallback retains navigation in a scrolled row.
Single-tab browsing hides redundant folder-tab/path chrome; selected
file operations appear in More rather than introducing another toolbar.
Strict headless and native synthetic folder renders passed.

The secondary-action menu now uses the shared three-line Menu icon,
with a More actions tooltip and accessible label. Native render checks passed.
