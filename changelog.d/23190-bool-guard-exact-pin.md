<!-- section: Fixed -->
- Rust: an exact test of a guarded `return` is credited when the function also takes a `bool`, or first refuses input with `Err("..".to_string())` (#23190).
- Rust: a changed branch value of a function with a `bool` parameter no longer reads `exposed` when both versions return the same value at every tested input (#23192).
