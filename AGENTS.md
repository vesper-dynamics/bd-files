# Working on bd-files

Browse and manage files and archives.

Follow the [shared rules](../baby-dragon/AGENTS.md). [HANDOFF.md](HANDOFF.md) says what is true now.

**Start in** [docs/architecture.md](docs/architecture.md).

**Rules here**

- Catalog, navigation, mutation planning, trash and preview stay independent of the GPUI view.
- No automatic writes, no overwrites and no destructive fallback. Revalidate after review.
- Do not claim protection from hostile concurrent path replacement.
- No unsafe code outside the narrow `libarchive-ffi` adapter.
