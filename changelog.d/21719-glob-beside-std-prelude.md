<!-- section: Fixed -->
- Rust: one `format!` nested in another macro call, in a file with a glob import such as `use colored::*`, no longer makes exact assertions in other files read `static_unknown`. A glob import cannot replace `format!`, `vec!` or `println!` unless the crate is `no_std` (#21719).
