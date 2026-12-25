<!-- section: Fixed -->
- Rust: `assert!(owner(..).is_some())` reads `exposed` when the function's whole
  new body is one constant that makes the assertion fail, such as `None`. The
  same holds for `is_none`, `is_ok`, `is_err` and `is_empty`, plain or negated,
  and for a body that is `true` or `false` under `assert!(owner(..))`. (#21084)
