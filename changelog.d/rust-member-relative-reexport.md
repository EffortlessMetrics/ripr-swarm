<!-- section: Fixed -->
- Rust: tests of a workspace member are credited when its crate root re-exports the function or type by a relative path (`mod file; pub use file::free;`). ripr took `file` for an outside crate and called such tests weak. (#22613)
