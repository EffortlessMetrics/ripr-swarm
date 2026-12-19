<!-- section: Fixed -->
- Rust: writing the expected value first, as in `assert_eq!(7, f())`, no
  longer turns a finding into a false `exposed`. A pin that fails on both the
  old and new code, and a call that takes the other branch of a tuple-field
  guard, now read the same in either operand order (#18248).
