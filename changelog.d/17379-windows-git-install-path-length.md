<!-- section: Fixed -->
- `cargo install --locked --git https://github.com/EffortlessMetrics/ripr-swarm ripr`
  no longer fails on a default Windows machine with `path too long`: the
  judged-panel evidence directories under `metrics/` use a 16-digit generation
  name instead of the full 64-digit digest, the four superseded generations
  were dropped from the tree, and `cargo xtask check-file-policy` refuses any
  repository path over 165 UTF-16 code units so the checkout fits under Windows'
  260-character limit (#17379).
