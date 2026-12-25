<!-- section: Fixed -->
- Rust match-arm selection no longer reads a CamelCase path segment as a type
  when the workspace declares a module of that name. With
  `pub mod Kind { pub const Beta: crate::Kind = crate::Kind::Alpha; }` in
  `src/ns.rs` and `use crate::ns::Kind::*;` above the tests, `pick(Beta)`
  passes the constant, takes the `Alpha` arm and never runs a changed
  `Kind::Beta` arm, which now reads below `exposed`. The same holds for
  `mod Consts`, for `use crate::other as Stuff; use Stuff::*;`, for an input
  written `ns::Kind::Beta`, and for an arm of the owner that such a module's
  constant names. A parent module that invokes a macro another workspace file
  defines is also not read as binding the variant when that macro may expand to
  a `const`, a `static` or a `use`, under its own name or a new one
  (`use crate::d as define;`). An arm written as a path to a constant
  (`ns::Zed =>`, or an associated `Kind::Zed =>`) is no longer ruled out as
  another variant (#20056).
