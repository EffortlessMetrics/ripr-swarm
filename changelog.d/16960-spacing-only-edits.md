<!-- section: Fixed -->
- Rust: an edit that only changes spacing between tokens, such as `&mut*value`
  to `&mut *value`, is no longer checked as changed behavior. Spacing inside a
  macro ripr does not know still counts, because that macro may read it. When
  `ripr check` falls back to the last commit and that commit has nothing to
  analyze, it now says so in one message (#16960).
