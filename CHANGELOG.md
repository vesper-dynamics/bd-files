# Changelog

## 0.5.0-dev

- Bind reviewed operation fields immutably; retain recoverable Trash metadata for long colliding names.

- Explicit image/PDF activation routes to bd-viewer when available; preserves system opener fallback.

- Preview is opt-in and off by default; disabling it releases preview contents.

- Shared native titlebar, drag region, window buttons and edge/corner resize grips.

- Initial native folder browser with tabs, split panes, history, fuzzy filter,
  bounded previews and shared live theme.
- Explicit reviewed mkdir, rename, copy/move and recoverable home Trash.
- No-overwrite, stale detection and synthetic core/GUI checks.

### Explicit desktop file services

- Registered MIME Open With picker, separate reviewed default change and direct
  Viewer action. Regular open honors the selected MIME default.
- Home Trash restoration with percent-decoded original paths, private directory
  validation, stale metadata/item/parent checks and no-replace rename.
- UDisks2 removable filesystems with reviewed mount/unmount and mounted-path
  browsing; unique service owner and refreshed identity/state before requests.
