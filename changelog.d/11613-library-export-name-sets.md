<!-- section: Changed -->
- `ripr check` on large Rust workspaces spends less time deciding whether a
  library could export a second item with the tested name. It now reads each
  library's `const`/`static` names and `extern crate` names once instead of
  rescanning every library file for each name. On bevy a warm check of 10
  commits went from 10.6 s to 9.7 s (20.2 to 17.2 CPU seconds). Findings are
  unchanged (#11613).
