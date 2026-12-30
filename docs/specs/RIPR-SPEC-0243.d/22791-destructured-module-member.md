# RIPR-SPEC-0243 addendum: an owner taken out of a member of its module

**Reach, direct relations (#22791).** A body-local `const { owner } =` binds the
owner from the owner's module itself: `ns` of `import * as ns`, or
`require("<owner module>")`. It also binds it from one member of that module
(`ns.api`, `ns["api"]`, `ns.make()`) when the owner's file writes that member
out as an object, or as a function that returns one, that holds under the
owner's name the owner or a function that uses it: `export const api = { owner }`,
`api.owner = owner`, `{ owner: (x) => owner(x) }`, `export default { owner }`.

Any other member may hold another function of that name
(`export const other = { owner: () => 2 }`), so the call is not linked to the
owner and its source counts as unresolved. The same holds for anything behind
one member (`ns.a.b`) and for a computed one (`ns[key]`). A member read that
goes on in the next line (`= ns` and then `.other`) reads the same way.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/module_objects.rs` reads what
  follows the module and which objects of a file hold its own functions;
  `destructure_reads_owner` in `related_tests.rs` decides the binding.
