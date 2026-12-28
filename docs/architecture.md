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
