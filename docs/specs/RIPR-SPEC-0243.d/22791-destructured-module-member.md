# RIPR-SPEC-0243 addendum: an owner taken out of a member of its module

**Reach, direct relations (#22791).** A body-local `const { owner } =` binds the
owner from the owner's module (`ns` of `import * as ns`, or
`require("<owner module>")`) and from a member of that module (`ns.api`,
`ns["api"]`, `ns.a.api`, `ns.make()`).

A member does not bind it when the owner's file writes an object of that name,
or a function that returns one, and holds something else there under the owner's
name: a literal, or a function that does not lead to the owner
(`export const other = { owner: () => 2 }`). The call is then not linked to the
owner and its source counts as unresolved.

Everything else binds as before: an object that holds the owner or a function
that uses it (`{ owner }`, `{ owner: (x) => owner(x) }`, `api.owner = owner`),
two objects of one name of which one holds it, a spread behind the key, and
whatever the file does not write out (`{ ...base }`, `wrap({ owner })`,
`ns[key]`). A member read that goes on in the next line (`= ns` and then
`.other`) reads the same way.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/module_objects.rs` reads which
  member an initializer names and what the objects of a file hold;
  `destructure_reads_owner` in `related_tests.rs` decides the binding.
