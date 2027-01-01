<!-- section: Fixed -->
- Rust: a changed `match` arm is no longer credited by a test at whose input the old and the new arm give the same number, as in `Some(a) => a * 2` from `a + 2` under `f(Some(2)) == 4` (#21959).
