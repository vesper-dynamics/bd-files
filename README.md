# bd-files

<img align="right" src="assets/icons/hicolor/256x256/apps/org.babydragon.files.png" width="112" height="112" alt="Baby Dragon file manager mark">

**A native Linux file manager with built-in archive management for browsing, searching and organizing files without surprises.**

Part of [Baby Dragon](https://github.com/vesper-dynamics/baby-dragon), built in Rust using GPUI, shared suite components, and the system `libarchive` library.

**Status:** active development (0.5.0-dev). Everyday folder browsing, multi-selection, recursive copy/move, bulk rename, bookmarks, properties, and full built-in archive management work; physical removable-device testing and cross-volume Trash remain ongoing.

![Baby Dragon Files showing a synthetic project directory, with Places, Bookmarks, search, and archives](assets/screenshots/main.png)

*Actual application running in a private nested Wayland session, browsing a disposable synthetic directory.*

## Try it

Use the [Baby Dragon checkout map](https://github.com/vesper-dynamics/baby-dragon) to get compatible sibling checkouts of [bd-gui](https://github.com/vesper-dynamics/bd-gui), [bd-search](https://github.com/vesper-dynamics/bd-search) and their dependencies. Build on Linux using the pinned Rust toolchain. MIME integration uses GIO and GNU timeout; removable drives use UDisks2 if available.

```sh
cargo build --locked
./target/debug/bd-files
./target/debug/bd-files /path/to/folder
```

## Features

- **Navigation & views**: **Ctrl+L** location, **Ctrl+F** fuzzy filter (`bd-search`), **Ctrl+T / Ctrl+W** tabs, **Ctrl+H** hidden files, **Backspace / Alt+Up** up one folder, **Alt+Left / Alt+Right** history, click column headers to sort (Name, Size, Modified), optional **Split view** and **Preview** pane.
- **Multi-selection & clipboard**: single click, **Ctrl+Click** toggle, **Shift+Click** / **Shift+Up/Down** range select, **Ctrl+A** select all, **Ctrl+C / Ctrl+X / Ctrl+V** copy/cut/paste with explicit review and conflict policy (**Stop on conflict**, **Skip existing**, **Keep both** — never silent overwrites).
- **File & folder operations**: **Ctrl+N** new file, **Ctrl+Shift+N** new folder, **F2** rename (single item) or **Bulk rename** with live preview (Replace, Prefix, Suffix, Numbered) when 2+ items are selected, **Delete** move to Trash, **Alt+Enter** Properties, right-click context menus, pointer drag-and-drop onto folders/bookmarks/split panes, recursive directory copy, and same-volume move.
- **Built-in archive management (`libarchive`)**:
  - Open archives (`.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.bz2`, `.tar.zst`, `.7z`, `.rar`, `.cpio`, `.iso`, etc.) directly inside Files as a read-only virtual folder with navigation, fuzzy search, sorting, and multi-selection.
  - **Extract here** and **Extract to…** for the entire archive or selected virtual entries, with explicit conflict handling, live progress, and cancellation.
  - **Compress to archive…** creates `.zip` (with optional AES-256 password), `.tar`, `.tar.gz`, `.tar.xz`, `.tar.bz2`, `.tar.zst`, and `.7z`.
  - **Atomic archive updates**: add copied files or remove selected entries from writable archives via sibling temporary rewrite and atomic replace, preserving the original untouched on failure or cancellation.
  - **Encrypted archives & integrity testing**: interactive password prompt (never persisted) and read-only **Test archive integrity** without writing to disk.
- **Places & bookmarks**: standard user folders, custom persistent folder bookmarks (`$XDG_CONFIG_HOME/baby-dragon/files-bookmarks.txt`), **Trash** with recovery metadata & restore, and **Drives** (removable/USB filesystems via an already-running UDisks2).
- **Open With & Viewer**: **Open With…** lists registered MIME handlers with separate **Open once** and **Set default** review; **Open in Viewer** launches [bd-viewer](https://github.com/vesper-dynamics/bd-viewer) for images and PDFs.

![Browsing a tar.gz archive directly inside Baby Dragon Files as a virtual folder](assets/screenshots/archive-browse.png)

![Right-click context menu over an archive entry with file and archive actions](assets/screenshots/file-actions.png)

![Extract archive dialog with destination folder and conflict handling options](assets/screenshots/archive-dialog.png)

## File safety and limits

No automatic mutation, no silent overwrite, no permanent-delete button.
A name must be a single component. All destination collisions honor explicit
review (**Stop on conflict**, **Skip existing**, or **Keep both**).
Source stamps are rechecked; move/rename use Linux `renameat2(NOREPLACE)`.
File and recursive folder copies use exclusive temporary files and
`persist_noclobber`, never following symlinks or copying special files.
Archive inspection is strictly read-only, validates every entry path (rejecting
`..` traversal, absolute/backslash/drive paths, control characters, symlinks,
hardlinks, and special files), and caps expanded size (8 GiB) and entry counts
(100,000 entries). Archive passwords are held in memory only for the active
operation and are never persisted. Atomic archive updates write to a sibling
temporary file and replace only on full completion.
Cross-filesystem moves fail cleanly without deleting the original.
Per-volume Trash and physical removable-device verification remain future work.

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
