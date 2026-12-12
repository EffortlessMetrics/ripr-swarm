<!-- section: Internal / CI -->
- `cargo deny check bans` now fails when a new crate is built at two
  versions. The 17 duplicates on the current graph (the sha2 0.10/0.11
  stack, syn 2/3, thiserror 1/2 and others) are recorded in `deny.toml`
  `[bans] skip`, each with the crate that holds the older copy, and the
  security workflow pins cargo-deny 0.20.2 so a tool release cannot change
  the result on its own. The sha2 0.11 move stays deferred until after the
  0.11 cut (#17933).
