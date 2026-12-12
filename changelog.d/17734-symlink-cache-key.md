<!-- section: Fixed -->
- Adding, removing or retargeting a symlink in a Rust workspace now gives the
  same result as a run with an empty cache. Before, a warm cache could replay
  the result from before the link changed: for example a `#[test]` in a file
  no Cargo target compiles stayed credited, or stayed uncredited, after a
  link elsewhere in the workspace came or went. Workspaces without symlinks
  keep their cache entries (#17734).
