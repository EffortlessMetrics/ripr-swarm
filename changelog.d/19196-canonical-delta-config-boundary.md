<!-- section: Fixed -->
- `ripr pr-evidence --canonical-delta` no longer reads a `ripr.toml`, or the
  state of a Git repository, found above the temporary directory it copies the
  two revisions into. Both snapshots are bounded by the copied revision
  (#19196).
