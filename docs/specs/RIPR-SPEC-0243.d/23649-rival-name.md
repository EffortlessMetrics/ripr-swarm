# RIPR-SPEC-0243 addendum: another function under the changed one's name

A test file may import the changed function as `mm` and give its own name,
`pick`, to another function. An assertion on `pick(3)` then says nothing about
the change and earns no credit (#23649). The name counts as another function
when a second import of the file leads to the owner and `pick` is

- an import from a module that declares its own function `pick` and loads no
  other file of the project, or from an external package, or
- one top-level function of the test file that uses nothing imported from the
  project.

In every other case, such as a barrel that hands the owner on, the name is read
as before. An assertion on `mm(..)` in the same test keeps its credit.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/rival_name.rs`
