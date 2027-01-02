<!-- section: Fixed -->
- Rust: `ripr check` no longer slows down with the square of the number of brace groups in one long macro assertion. A test with 1,500 struct literals in an `assert_eq!` takes 1.3 s instead of 6.6 s (debug build), with the same output (#23486).
