<!-- section: Internal / CI -->
- The staged `ripr` lint of local `cargo xtask precommit` reads two more
  forms of the lib-test area setting, so it runs again on hosts under
  24 GiB instead of falling back to the whole-unit lint: an area gate joined
  with a default feature, and a file that stays in the unit with lints
  relaxed while its area is skipped. A pass that skips such an area no
  longer counts as having judged that file (#14201).
