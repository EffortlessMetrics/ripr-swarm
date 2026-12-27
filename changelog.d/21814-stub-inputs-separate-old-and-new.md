<!-- section: Fixed -->
- The test input `ripr check` and `ripr agent stub` suggest for a changed Rust
  condition now tells the old code from the new. `10 <= value` changed to
  `11 <= value` suggested 11, which passes on both versions; it now suggests
  10. An added `if value < 0` guard suggests -1 instead of 0. The stub command
  takes the old condition as `--was CONDITION`, and `ripr check` prints it when
  the input depends on it; without `--was` the stub command still writes the
  new limit. When more than the condition changed in the
  function, `ripr check` names no input. A change between two conditions that
  always agree, or whose results never differ, is refused by name (#21814).
