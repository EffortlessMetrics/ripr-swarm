# RIPR-SPEC-0243 addendum: a second exported name is the function itself

**Behavior (#21415).** After `export const h = f`, with or without a type on
the constant, a test that imports `h` from the module of `f` and calls it is a
related test of `f`, as it already was for `export { f as h }` and through
another file that forwards the name. `f` must be declared once at the top of the
module and never assigned.

Each rule that reads the tested inputs of `f` reads the calls of `h` as well. A
boundary tested only through `h` therefore keeps `exposed`, and a call of `h`
beside the boundary does not earn it.

A test that replaces the name does not relate through it: a local of that name,
a mocked module, or `vi.spyOn(module, 'h')` with a value of its own.

**Not followed.** `const h = f; export { h }`, a chain `const g = f; export
const h = g`, and `m.h(..)` on `import * as m`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/related_tests.rs`:
  `resolve_to_owner` follows the constant, and `reexport_owner_call_locals`
  finds the locals of the test.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_owner_call_names` hands them to each rule.
