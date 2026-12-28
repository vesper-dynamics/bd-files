# bd-files

<img align="right" src="assets/repo-mark.svg" width="96" height="96" alt="Baby Dragon file manager mark">

**Fast, native folder-first file browsing for Baby Dragon.** Familiar
file manager layout with independent tabs, optional split panes, a places rail,
instant fuzzy filtering and an optional bounded image/text preview (off by default).

[Architecture](docs/architecture.md) · [Verification](HANDOFF.md) · [Roadmap](ROADMAP.md)

Image and PDF activation explicitly launches [bd-viewer](https://github.com/vesper-dynamics/bd-viewer)
when available (including sibling development binaries), otherwise the configured system opener.

## Try it

Clone [bd-gui](https://github.com/vesper-dynamics/bd-gui) and its dependencies
and [bd-search](https://github.com/vesper-dynamics/bd-search) as siblings.
The [Baby Dragon map](https://github.com/vesper-dynamics/baby-dragon) lists
the complete checkout set.

```sh
cargo build --locked
./target/debug/bd-files
./target/debug/bd-files /path/to/folder
```

- **Ctrl+L** location, Enter to go; **Ctrl+F** filter. Fuzzy query uses bd-search.
- **Ctrl+T / Ctrl+W** new/close active tab. Split toggles a second independently
  navigable pane. Back/forward/up and refresh follow the active pane.
- Click a row to select; turn on Preview to read the selected file; double-click or Enter opens a folder or
  explicitly asks the system to open a regular file. Arrow keys move selection.
- **F2** rename. New folder, rename, copy a regular file to the other pane,
  move to the other pane and move to Trash require a separate review and Apply.
- Click column headings to sort; toggle hidden entries. Shared bd-theme changes
  repaint the application.

No recursive inventory, no automatic mutation, no permanent-delete button.
A name must be a single component. All destination collisions fail closed.
Source stamps are rechecked; move/rename use Linux no-replace semantics.
File copies use an exclusive temporary file and publish only when complete.
Trash uses the user's private Freedesktop home trash with recovery metadata;
cross-filesystem trash and moves fail without deleting the original.
Directory copying, multi-selection, bulk rename, archive extraction/creation,
drag-and-drop and integrated Trash restore are future work.

Previews read only the explicitly selected regular file, up to 32 KiB UTF-8 or
8 MiB of PNG/JPEG/WebP with bounded dimensions. Links and special files are
not followed by the preview. All directory and preview I/O runs away from
the UI thread; stale completions cannot replace newer tab state.

`./scripts/check` uses synthetic fixtures only. Optional `./scripts/visual-smoke`
opens a real private nested Wayland display and captures the synthetic example
to ignored `target/visual-smoke.png`. No host installation is performed.
