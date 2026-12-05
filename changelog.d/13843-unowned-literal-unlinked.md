<!-- section: Fixed -->
- A Rust copy edit of string-literal text outside every function no longer
  links the same-file or name-token tests that never reach it, and a one-line
  table row such as `C { id: "init", w: 1 },` is withheld on both diff sides
  instead of leaving the old-text finding as `weakly_exposed` (#13843).
