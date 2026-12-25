<!-- section: Fixed -->
- Rust: a comment that ends a changed return line (`Some(4) // note`, `Some(4) /* note */`) is no longer read as part of the returned expression, so an exact check on that value earns the credit the uncommented line earns instead of `weakly_exposed`. Mutation tools mark every replaced body this way (#20419).
