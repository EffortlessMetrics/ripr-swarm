<!-- section: Fixed -->
- Rust: the report on the whole repository now says that no test reaches a function when only functions that no test runs call it, as `ripr check` already does. It used to say a test might reach it (#21356).
