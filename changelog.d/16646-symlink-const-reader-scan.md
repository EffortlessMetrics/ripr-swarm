<!-- section: Fixed -->
- A tracked symlink that cannot carry Rust source no longer changes how
  `ripr check` classifies an unrelated changed constant. For example, a
  link to a text file, or a dangling link not named `*.rs`, used to make the
  finding `static_unknown` with no repair start. The constant's
  returned-value finding and its start are now kept. A link named `*.rs`, or
  a link to a directory, still makes the reader scan refuse, as before
  (#16646).
