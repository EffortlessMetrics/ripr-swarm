<!-- section: Fixed -->
- Rust: in an integration test, `use self::..` or `use crate::..` that
  imports the changed function's name from an inline module of that test
  file is no longer read as importing the library function, so its
  assertions no longer count as separating inputs for it. A module that only
  `pub use`s the library function keeps the credit (#19892, #19932).
