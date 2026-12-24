<!-- section: Fixed -->
- A Rust test whose assertion shadows the changed function with a one-line
  `let` inside the macro argument, such as
  `assert_eq!({ let owner = |..| 7; owner(1) }, 7)`, no longer reads as
  exposed; it now reads like the same shadow written over two lines (#20192).
