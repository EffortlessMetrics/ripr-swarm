<!-- section: Fixed -->
- Rust `--format repo-exposure-json` now follows one immutable `let` binding
  when deciding whether a `||`-guarded boundary test passes the boundary
  value, matching `ripr check` (`let p = 100; cut(p, true)` on
  `flag || price >= 100`) (#21168).