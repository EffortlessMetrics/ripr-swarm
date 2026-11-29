<!-- section: Internal / CI -->
- `cargo xtask` now answers `--version`, and known subcommands render help for
  `--help`/`-h` or a lone `--version`/`-V` instead of executing their bodies;
  in particular, `publish-dry-run --help` no longer clears publish receipts
  (#16549, #16559, #16566).
