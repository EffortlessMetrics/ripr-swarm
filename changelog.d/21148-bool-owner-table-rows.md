<!-- section: Fixed -->
- A Rust function returning `bool` that a test checks only at inputs where the old and new versions agree (a table of rows, a `for` over inputs, or `assert!(f(11) == false)`) now reads `weakly_exposed` instead of `exposed`. One input where the versions differ keeps the credit (#21148).
