<!-- section: Internal / CI -->
- `cargo xtask` now answers `--version`, routes cataloged command `--help` and
  trailing `--version` requests to help instead of executing command bodies,
  rejects unrecognized arguments for the publish rehearsal commands, and
  classifies `publish-dry-run` as mutating its retained stage and publish
  receipt (#16549, #16559, #16566).
