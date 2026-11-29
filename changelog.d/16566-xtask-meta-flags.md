<!-- section: Internal / CI -->
- `cargo xtask` prints the workspace release version for `--version`, `-V`,
  or `version`; lone help/version meta-flags on a known subcommand render
  catalog help instead of entering the command body, while `commands`,
  `publish-dry-run`, and `publish-precheck` reject trailing input before
  touching reports or publish receipts (#16549, #16559, #16566).
