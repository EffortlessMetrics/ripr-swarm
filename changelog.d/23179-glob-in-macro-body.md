<!-- section: Fixed -->
- Rust: a glob import inside a macro (`use num::*;` in the body of a `macro_rules!`) no longer makes every `assert_eq!` of its package unreadable. rustc refuses such an assertion when a glob offers another one, so it is the standard macro. (#23179)
