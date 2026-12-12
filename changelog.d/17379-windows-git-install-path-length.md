<!-- section: Fixed -->
- `cargo install --locked --git https://github.com/EffortlessMetrics/ripr-swarm ripr`
  no longer fails on a default Windows machine with `path too long`: every
  path in the repository now fits a default Windows checkout without
  `core.longpaths` (#17379).
