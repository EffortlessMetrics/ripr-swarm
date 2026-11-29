<!-- section: Internal / CI -->
- `cargo xtask` now answers `--version`, routes cataloged command `--help` and
  trailing `--version` requests to help instead of executing command bodies, and
  rejects unrecognized arguments for the publish rehearsal commands (#16549,
  #16559, #16566).
