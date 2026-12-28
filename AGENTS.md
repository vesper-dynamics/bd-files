# Work on bd-files

Read [architecture](docs/architecture.md) and [HANDOFF.md](HANDOFF.md). Core
catalog, navigation, mutation planning, trash and preview are independent of
the native GPUI view. Keep modules bounded and synthetic fixtures small.
Never open actual personal files in tests. No unsafe, no automatic file writes,
no overwrites, no destructive fallback. Revalidate after a reviewed operation;
do not claim protection from hostile concurrent path replacements. Use
`./scripts/check` and optional private `./scripts/visual-smoke`. Review
staged changes and commit with Agent and Requested-by trailers.
