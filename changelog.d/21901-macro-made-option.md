<!-- section: Fixed -->
- Rust: an exact check written through `.unwrap()` no longer earns `exposed` when a macro call in the function's file may have given `Option` or `Result` another meaning (`mk!(Option);` declaring a type of that name with its own `unwrap`). A macro call that never meets the name keeps the credit (#21901).
