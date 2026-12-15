<!-- section: Fixed -->
- Rust: an edited error value built inside a closure or `async` block that the function only stores (`let _retry = || ..`, `let fut = async { .. }`) no longer reads `exposed` just because a test pins the same variant from the function's own `return Err(..)`. Its propagation now reads unknown, because the function may never run that body (#18694).
