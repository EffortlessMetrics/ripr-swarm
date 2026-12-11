<!-- section: Fixed -->
- `ripr agent brief --base/--diff/--files` analyzes only the seams its working set can select instead of the whole repository, so it no longer drops changed files past the 10,000-seam limit and runs much faster on large Rust workspaces (tokio 39 s to 3 s, bevy 81 s to 30 s) (#17504).
