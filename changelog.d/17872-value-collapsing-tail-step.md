<!-- section: Fixed -->
- A changed Rust return expression no longer reads `exposed` through an exact assertion when the change sits inside a call that can give one value for both versions, such as `from_usize(current + 1).max(Some(9)).unwrap()`, `.min(..)`, `saturating_sub(..)` or `%`, and ripr cannot evaluate the function: the finding now reads `weakly_exposed` (#17872).
