<!-- section: Fixed -->
- Rust: a changed return value no longer reads `exposed` when the only test passes a constant it imports from the function's own file (`assert_eq!(cut(LOW), 0)`) and passes on the old version too (#21596).
