<!-- section: Fixed -->
- Rust: a test no longer counts as noticing a changed function when the same diff turned its call to that function. With `pub use self::tw::scale;` rewritten to `pub use self::rates::scale;`, a dropped `#[path]` or a `[lib] path` that now names another file, the test ran other code before, so its result says nothing about the edit (#22119).
