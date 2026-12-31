<!-- section: Fixed -->
- One `assert_eq!` or `format!` inside a `tokio::select!` no longer stops the
  credit of every other assertion in the crate, whichever tokio 1.x the
  lockfile holds. Before, only a crate locked to tokio 1.54.1 was read; any
  other version read `static_unknown` (#20595).
