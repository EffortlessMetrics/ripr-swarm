<!-- section: Fixed -->
- Rust: a test that imports a type through a second workspace crate that re-exports it (`pub use base::Plan;` in `facade`, `use facade::Plan;` in the test) now gets credit for the type's methods. (#22730)
