<!-- section: Fixed -->
- Rust: `assert_eq!({ cut(6) }, 3);` and `assert_eq!({ let y = 6; cut(y) },
  3);` now read like `assert_eq!(cut(6), 3);`. A block operand counts when it
  holds only `let name = <integer, bool or char literal>;` statements and
  ends in one call of the changed function whose arguments use nothing but
  those names and literals. A block that reads a name bound outside it,
  holds a `use`, a `mut` binding or any other statement, or ends in more
  than the one call keeps the old reading, and so does a call where the old
  and new code return the same value. A block bound by `let` first, and a
  call inside a closure over an array, are not read yet (#20287).
