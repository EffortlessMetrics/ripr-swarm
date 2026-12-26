<!-- section: Fixed -->
- Rust: an exact check of `v` in `let Ok(v) = f() else { panic!() }`, in `match f() { Ok(v) => .., Err(e) => panic!(..) }` or in an `if let` whose `else` panics now counts like one of `f().unwrap()` (#21781).
