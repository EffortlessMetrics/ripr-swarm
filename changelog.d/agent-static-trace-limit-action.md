<!-- section: Fixed -->
- `ripr check --format agent` and `ripr explain --format agent` now carry the
  same limitation-specific next step as the human surfaces when an
  `infection_unknown` names an unresolved Rust helper path, instead of advising
  a co-located test for a limitation tests cannot close. (#17221)
