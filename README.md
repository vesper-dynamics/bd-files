# bd-files

<img align="right" src="assets/icons/hicolor/256x256/apps/org.babydragon.files.png" width="112" height="112" alt="Baby Dragon file manager mark">

**A native Linux file manager for browsing, searching and organizing files without surprises.**

Part of [Baby Dragon](https://github.com/vesper-dynamics/baby-dragon), built in Rust using GPUI and shared suite components.

**Status:** active development (0.5.0-dev). Core browsing and reviewed file operations work; physical removable-device testing and additional file operations are ongoing.

![Baby Dragon Files showing a synthetic project directory, with Places, search and file actions](assets/screenshots/main.png)

*Actual application running in a private nested Wayland session, browsing a disposable synthetic directory.*

## Try it

Use the [Baby Dragon checkout map](https://github.com/vesper-dynamics/baby-dragon) to get compatible sibling checkouts of [bd-gui](https://github.com/vesper-dynamics/bd-gui), [bd-search](https://github.com/vesper-dynamics/bd-search) and their dependencies. Build on Linux using the pinned Rust toolchain. MIME integration uses GIO and GNU timeout; removable drives use UDisks2 if available.

```sh
cargo build --locked
./target/debug/bd-files
./target/debug/bd-files /path/to/folder
```

## Features

- **Ctrl+L** location, Enter to go; **Ctrl+F** filter. Fuzzy query uses bd-search.
- **Ctrl+T / Ctrl+W** new/close active tab. Split toggles a second independently
  navigable pane. Back/forward/up and refresh follow the active pane.
- Click a row to select; turn on Preview to read the selected file; double-click or Enter opens a folder or
  explicitly asks the system to open a regular file. Arrow keys move selection.
- **F2** rename. New folder, rename, copy a regular file to the other pane,
  move to the other pane and move to Trash require a separate review and Apply.
- **Open With…** shows registered MIME handlers and the current default. Choose
  **Open once** or separately **Set default**, then review the exact app and
  file/MIME type and Apply. GIO updates only the selected user MIME association.
- **Trash** lists recoverable entries in the private Freedesktop home Trash.
  Review a restore to its original location and Apply. The destination must
  still exist as a real parent directory and the filename must be unused. No
  directory creation, overwrite, permanent deletion, or automatic fallback.
- **Drives** lists removable/USB filesystems from an already-running UDisks2.
  Browse mounted paths or explicitly review Mount/Unmount. UDisks2 controls
  mount location and authorization; no force-unmount, eject, format, service
  startup, or automatic mount. Refresh by reopening Drives.
- Click column headings to sort; toggle hidden entries. Shared bd-theme changes
  repaint the application.

Regular file activation honors the configured MIME default. For images and PDFs, the separate **Viewer** button explicitly starts [bd-viewer](https://github.com/vesper-dynamics/bd-viewer) if available (including sibling development binaries); Viewer is also the fallback when no MIME default exists.

## File safety and limits

No recursive inventory, no automatic mutation, no permanent-delete button.
A name must be a single component. All destination collisions fail closed.
Source stamps are rechecked; move/rename use Linux no-replace semantics.
File copies use an exclusive temporary file and publish only when complete.
Trash uses the user's private Freedesktop home trash with recovery metadata;
cross-filesystem trash and moves fail without deleting the original.
Directory copying, multi-selection, bulk rename, archive extraction/creation,
drag-and-drop, per-volume Trash, and physical device testing are future work.

Previews read only the explicitly selected regular file, up to 32 KiB UTF-8 or
8 MiB of PNG/JPEG/WebP with bounded dimensions. Links and special files are
not followed by the preview. All directory and preview I/O runs away from
the UI thread; stale completions cannot replace newer tab state.

`./scripts/check` uses synthetic fixtures only. Optional `./scripts/visual-smoke`
opens a real private nested Wayland display and captures the synthetic example
to ignored `target/visual-smoke.png`. No host installation is performed.

## Optional desktop services

GIO (the `gio` command with GNU `timeout`) and the desktop MIME database are
used for association lookup, application launch, and explicit default changes.
The picker currently resolves flat desktop-file IDs in XDG application folders;
unresolved nested IDs and symlinked desktop files are omitted from the picker.
Default launch is delegated to GIO and continues to honor those associations.
UDisks2 access uses the system D-Bus only when Drives is opened; absence or
policy denial is shown instead of invoking privileged commands. Non-removable
system filesystems are not offered. Tests use a disposable D-Bus mock, synthetic
XDG MIME and Trash fixtures, and headless review/cancel screens. No real storage
device, user defaults, or system service configuration is modified in tests.

[Architecture](docs/architecture.md) · [Handoff](HANDOFF.md) · [Roadmap](ROADMAP.md) · [Repository mark](assets/repo-mark.svg)

### A quieter default
Navigation, location, filter and New folder share one unified header at ordinary window widths.
More exposes selected-file actions, split, preview, hidden files and transfer controls; Places contains Trash and Drives. A single tab does not show a redundant folder-tab bar.
The folder contents remain the main surface. All reviewed mutations and
keyboard shortcuts continue to use the existing guard paths.
