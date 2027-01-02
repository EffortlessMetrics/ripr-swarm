<!-- section: Fixed -->
- Rust: a path-qualified call such as `demo::step(10)` or `crate::step(10)` keeps its credit when a test binds a local of the same name, with `let`, `for`, a closure or a match pattern. A local cannot shadow a path (#3727).
- Rust: a closure or loop pattern in a test attribute no longer stops the analysis, and a pattern scope that has ended no longer hides a later `let` initializer or helper call of the same name (#3727).
