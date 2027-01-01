<!-- section: Fixed -->
- A Rust test that gets a type of the same name from another crate's glob import (`use dep::prelude::*;`), or `Type::new` from a trait while the type's own `new` is private, no longer counts as a check of the workspace's type. (#21579)
