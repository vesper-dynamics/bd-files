# Boundaries

- catalog.rs scans one requested directory and retains raw OS paths and metadata.
  Links are not recursively traversed. Hard cap 200,000 entries; unreadable rows
  are counted. Name filtering and sorting do not read files.
- navigation.rs owns independent tab history, selected path, fuzzy query and
  generation. A completion must match the requesting tab and generation.
- preview.rs opens only an explicitly selected regular file with no-follow and
  nonblocking flags, verifies the source stamp, and limits text/image reads.
  Image headers must describe bounded dimensions. No SVG scripts or link preview.
- operations.rs builds a read-only Plan; check the source and destination, then
  Apply once. Same-filesystem rename/move uses renameat2 no-replace, copy uses
  an exclusive temporary file and persist_noclobber. Source data is never
  overwritten. Cross-filesystem moves fail instead of copy-then-delete.
- trash.rs writes recovery metadata only on Apply and then renames to a unique
  home Trash file. Failure cleans only newly created metadata. No recursive
  delete or cross-device fallback. Home trash is owned and private.
- view/mod.rs owns background tasks, active pane, preview generation and a
  ModalScope. The render module owns shared widgets and virtualized rows.
  Host application launch requires a deliberate Open action.

This is a local single-user utility, not a filesystem security sandbox. Linux
path lookup and directory renames cannot be made a complete transaction by
metadata checks alone; a hostile concurrent process can race path resolution.
Do not run file operations on untrusted concurrently mutated trees.

- `trash_restore.rs` parses bounded home Trash recovery records, decodes raw
  Unix paths, rejects invalid paths and symlinked destination parents, binds
  source/metadata/directory identities and uses directory-relative no-replace
  rename. It deletes recovery metadata only after restoration; an incomplete
  cleanup is reported rather than trying to reverse a successful restore.
- `associations.rs` uses explicit GIO MIME lookup, snapshots file and selected
  desktop-file identities and rechecks the MIME default before opening once or
  changing the selected MIME's default. Desktop commands are delegated to GIO
  without shell interpolation. Default opening and Viewer are separate actions.
- `drives.rs` enumerates an existing UDisks2 owner on system D-Bus without
  activation; accepts only removable/USB non-system filesystems, rechecks
  unique bus identity/owner and block/drive/mount data on Apply, never forces
  unmount or executes privileged shell commands.
- `view/extensions.rs` and `view/render_extensions.rs` own the service
  dialogs, asynchronous enumeration, stale dialog generations, and reviewed
  commands.
- `libarchive-ffi/` is a narrow, audited path crate wrapping only the required
  system `libarchive` C reader/writer symbols over already-opened file
  descriptors (`O_NOFOLLOW | O_CLOEXEC`), preserving `unsafe_code = "forbid"`
  in `bd-files`.
- `archive.rs` owns read-only archive inspection, virtual directory projection,
  path/link/special-file validation, bounded extraction (8 GiB / 100k entries),
  multi-format archive creation (ZIP, TAR, TAR+Gzip/XZ/Bzip2/Zstd, 7z),
  in-memory password handling, integrity testing, and reviewed atomic rewrites.
- `operations.rs` adds `Effect::CreateFile`, multi-item recursive `BatchPlan`
  with explicit `ConflictMode`, previewed `BulkRenamePlan`, and bounded
  `Properties` inspection.
- `bookmarks.rs` manages bounded cooperative Places bookmarks under
  `$XDG_CONFIG_HOME/baby-dragon/files-bookmarks.txt` without creating files on
  read.
- `view/archives.rs`, `view/actions.rs`, and `view/render_dialogs.rs` keep
  archive workflows, clipboard/bulk-rename/properties actions, and context
  menus modular and off the UI thread.
