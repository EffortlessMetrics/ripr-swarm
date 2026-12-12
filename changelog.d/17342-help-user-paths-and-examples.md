<!-- section: Changed -->
- Help no longer points at files that exist only in the ripr repository.
  `ripr doctor --help` dropped "this repo's `cargo xtask first-pr` wrapper",
  and `ripr help reports kani` links the binding example on GitHub instead of
  a `docs/verification/` path that is not in your repository. The
  `ripr continue` and `ripr start-here` examples no longer contain bracketed
  text that ripr refused as an unknown argument; they are now
  `ripr continue --root .` and
  `ripr start-here --root . --base BASE --head HEAD` (#17342).
