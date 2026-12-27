<!-- section: Fixed -->
- Rust: a test check after `std::process::abort()`, `Result::Err(..)?` or `Option::None?` is no longer read as evidence, the same as after `process::exit(..)`, `Err(..)?` or `None?`; such a test reads `reachable_unrevealed` instead of `weakly_exposed` (#15005).
