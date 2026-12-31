<!-- section: Fixed -->
- Rust: the repo view that `ripr repair` and `ripr pilot` read no longer calls
  a value in a later `if` branch `strongly_gripped` when every test call
  returns at an earlier guard (`if price >= 100 { return 1; }` followed by
  `if price >= 50 { 2 } else { 3 }`, tested only with `cut(100)`). It reads
  `activation_unknown`. A call that reaches the branch keeps
  `strongly_gripped` (#22696).
