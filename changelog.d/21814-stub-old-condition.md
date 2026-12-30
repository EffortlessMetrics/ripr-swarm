<!-- section: Added -->
- `ripr agent stub --was CONDITION` names the condition a changed Rust
  comparison replaced, and the stub then suggests an input that tells the old
  code from the new. `10 <= value` changed to `11 <= value` suggested 11, which
  passes on both versions; with `--was '10 <= value'` it suggests 10. An added
  `if value < 0` guard takes `--was false` and suggests -1 instead of 0. Two
  conditions that always agree, or whose results never differ, are refused by
  name. Without `--was` the stub says that its input sits on the new limit
  (#21814).
