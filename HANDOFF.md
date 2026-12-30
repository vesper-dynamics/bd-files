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

## Daily-driver file manager & built-in libarchive management
Built incrementally on `bd-files` while keeping `unsafe_code = "forbid"` in the main crate:
- Narrow FFI adapter (`libarchive-ffi/`) wrapping installed system `libarchive` 3.8.12 over caller-opened `O_NOFOLLOW | O_CLOEXEC` file descriptors.
- Safe archive engine (`src/archive.rs`): read-only inspection, virtual directory browsing directly in tabs, path traversal / absolute / link / special-file rejection, 8 GiB / 100k entry bounds, `Extract Here` & `Extract To` with `ConflictMode` (`Fail`, `Skip`, `KeepBoth`), archive creation (ZIP with optional AES-256 encryption, TAR, TAR.GZ, TAR.XZ, TAR.BZ2, TAR.ZST, 7z), reviewed atomic add/remove rewrites, interactive never-persisted password prompts, and read-only integrity testing with live progress & cancellation.
- Daily-driver file workflows (`src/navigation.rs`, `src/operations.rs`, `src/bookmarks.rs`, `src/view/{actions,archives,render_dialogs}.rs`): multi-selection (`Ctrl`/`Shift`/`Ctrl+A`), internal clipboard (`Ctrl+C`/`X`/`V`), drag-and-drop transfer review, recursive directory copy/move with conflict handling, New File (`Ctrl+N`), smart `F2` rename / live-preview Bulk Rename, Properties (`Alt+Enter`), Places custom bookmarks, right-click context menus, live bottom progress bar + Cancel, and archive MIME associations in `assets/org.babydragon.files.desktop`.

Verified with `./scripts/check` (20 tests across `lib`, `archive.rs`, `associations.rs`, `core.rs`, `daily_driver.rs`; Clippy `-D warnings`; rustdoc `-D warnings`; headless file + services checks; `desktop-file-validate`) and isolated nested Wayland `./scripts/visual-smoke` (capturing fresh 1280 × 800 PNGs for clean browsing, live virtual archive browsing, right-click actions, and Extract archive dialog).

Unverified / open items recorded honestly:
- Physical removable-device mounting/unmounting, polkit authorization, and real hardware drag-and-drop / keyboard accessibility.
- RAR extraction was not exercised with a proprietary RAR fixture in tests (libarchive read support is enabled via `archive_read_support_format_all`).
- Per-volume Trash on external mounts remains future work.
