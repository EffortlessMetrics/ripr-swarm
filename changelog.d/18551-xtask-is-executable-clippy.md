<!-- section: Internal / CI -->
- `cargo xtask` no longer trips `clippy::needless_bool` on Windows: the
  external-subcommand lookup states the Unix permission-bit rule and the
  non-Unix regular-file rule as one expression per platform, so the local
  precommit can complete on a Windows host (#18551).
