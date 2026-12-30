<!-- section: Fixed -->
- An aliased owner import (`use crate::owner as dt;`) no longer credits the
  owner when a `macro_rules!` defined in the test body emits a `use`, glob or
  `fn` that rebinds `dt` at its invocation (#19458).
