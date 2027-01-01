<!-- section: Fixed -->
- Rust: a test that calls a changed function through a second workspace crate that re-exports it (`pub use base::f;` in `facade`, `use facade::f;` in the test) is now credited. (#22716)
