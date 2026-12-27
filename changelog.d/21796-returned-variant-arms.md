<!-- section: Fixed -->
- Rust: an `if`/`else` that returns enum variants on lines of their own, the layout rustfmt gives it, is now judged like one that returns numbers. Before, a changed condition or variant there read `propagation_unknown` whatever the tests checked (#21796).
- Rust: a changed `return` value or arm that is one variant, character, float or string now reads `exposed` when a test calls the function with literal arguments that lead to that line and compares the result with `assert_eq!` or `assert!(f(x) == value)` (#21796, part of #20467).
- Rust: `assert_eq!(f(2), Tier::Silver)` no longer reads `exposed` for a changed `return Tier::Bronze;` that the call never reaches. The shared enum name was taken for a check of that line (#21796).
