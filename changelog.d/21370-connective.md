<!-- section: Fixed -->
- Rust: `&&` changed to `||` no longer reads `exposed` from
  `assert!(!f(0, false))`, whose input makes both operands false, nor `||` changed
  to `&&` from an input that makes both true: both versions give the same answer
  there. A test where exactly one operand is true keeps its credit (#21370).
