<!-- section: Internal / CI -->
- `cargo xtask` prints the workspace release version for `--version`, `-V`,
  and `version`; lone command help/version meta-flags render help instead of
  executing command bodies, and the publish rehearsal commands refuse trailing
  input before touching release receipts (#16549, #16559, #16566).
