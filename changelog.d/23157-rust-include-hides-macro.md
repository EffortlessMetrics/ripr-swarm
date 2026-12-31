<!-- section: Fixed -->
- Rust: a test whose `assert_eq!` is a local or imported macro no longer reads `exposed` because its file also includes generated code with `include!(concat!(env!("OUT_DIR"), ..))`. (#23157)
