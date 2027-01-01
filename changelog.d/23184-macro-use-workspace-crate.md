<!-- section: Fixed -->
- Rust: `#[macro_use] extern crate sibling;` of a package in the same repository no longer takes the credit from every test of the importing package. It still does when that package may export a macro with the assertion's name. (#23184)
