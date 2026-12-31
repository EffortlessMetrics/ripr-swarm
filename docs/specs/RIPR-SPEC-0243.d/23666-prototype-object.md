# RIPR-SPEC-0243 addendum: the whole prototype in one object

`Ctor.prototype = { width() { .. }, size: make(width) }` at the top level of a
file gives the constructor function `Ctor` these members, and a caller chain
goes through each of them as it does for `Ctor.prototype.width = ..`. The same
holds for `Ctor.fn = Ctor.prototype = { .. }`. A test that uses the member makes
the finding `static_unknown`; it never gives credit. A member that the object
replaces is no longer followed to its old value. A `class` keeps its own
prototype, so the assignment is not read for one.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach.rs`
  (`replace_prototype`)
