# RIPR-SPEC-0243 addendum: exits before the changed line in other arms

**Earlier exits (#23209).** The rule that a first-level `if (c) return` keeps a
test from a later line also reads these, when every related test input
provably takes them:

- an `else { .. return }` arm, `else return x;`, and an
  `else if (c) { .. return }` arm: a call gets past them when an earlier
  condition holds or `c` does not;
- a clause `case 'a': .. return x;` of a first-level `switch (d)` on one name,
  entered only by its own literal label, when every label up to it is a
  literal and the clause has no `break`. It counts for a line after the
  `switch`; a line in a later clause is told by its own label;
- an exit after a statement that ends at its line break, in an arm that
  otherwise uses semicolons.

Not read, so the verdict stays: an arm or clause that a labeled `break` may
leave, a loop body (its count is not known), a `try` block (a statement
before the `return` may throw into the `catch`), several labels on one
clause, `default`, a clause in braces, and a `switch` without semicolons.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/guard_entry_guard/other_exits.rs`:
  `else_arm`, `other_statement`, `clause`, `last_piece`.
