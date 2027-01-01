<!-- section: Fixed -->

Rust unit-struct receiver pins now resolve the bare name from the test module's imports and enclosing modules instead of refusing whenever any unrelated workspace file uses a foreign glob, `include!`, `#[path]`, or a name-taking `macro_rules!` matcher (#21449). A `let binding = Name` initializer after such an import now names the unit struct for inherent-receiver reach the same way as a bare path receiver. A relative `use sibling::Name` root no longer credits the workspace crate when a nearer module binding shadows that segment (#23697).
