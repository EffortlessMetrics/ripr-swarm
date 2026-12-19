<!-- section: Fixed -->

- Rust no longer reads an exact `assert_eq!` on a function returning `list.split(..).map(String::from).collect()` as only partly checked when the edit is in the receiver of the `map` (#19471).
