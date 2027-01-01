<!-- section: Fixed -->
- Rust: a test that reaches a changed function through two or more re-exports (`pub use outer::f;`, and in `outer` `pub use inner::f;`) is now credited, as it is through one. (#22700)
