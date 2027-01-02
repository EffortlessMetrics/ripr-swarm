<!-- section: Internal / CI -->
- The staged `ripr` lint of local `cargo xtask precommit` reads two more
  forms of the lib-test area setting, so it runs again on hosts under
  24 GiB instead of falling back to the whole-unit lint: an area gate joined
  with a default feature, and a file that stays in the unit with lints
  relaxed while its area is skipped. No pass skips such an area, so its
  tests are linted in every pass (#14201).
