# Development checkpoint · 0.5.0-dev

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
