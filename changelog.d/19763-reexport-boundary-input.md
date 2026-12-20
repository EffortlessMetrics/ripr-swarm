<!-- section: Fixed -->
- Rust: a strong pin that calls the changed associated function through a module that re-exports its type (`crate::r::C::check(10)` with `pub use super::a::C;` in `r`) reads `exposed` again when another module has a same-named type, instead of `weakly_exposed` (#19763).
