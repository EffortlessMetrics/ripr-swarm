<!-- section: Internal / CI -->
- Added a crate-internal Go package selector that picks the literal package directories of one module from a bounded worktree. It has no production caller, so `ripr` output is unchanged (#6403).
