<!-- section: Fixed -->
- For Rust, `repo-exposure-json` and `repo-exposure-md` now show `11` as
  the input in `over(/* ,10, */ "", 11)`. They mark `Fault::Bad(_, _)`
  as weak evidence for `Fault::Bad(')', "before")` because the wildcard
  leaves the message unchecked (#21770).
