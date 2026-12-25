<!-- section: Fixed -->
- Rust: an assertion on a value the test wrote itself (`let k = 7; assert_eq!(k, 7);`) no longer makes a changed boundary read `exposed` when the changed function's own result is hidden (#21140).
