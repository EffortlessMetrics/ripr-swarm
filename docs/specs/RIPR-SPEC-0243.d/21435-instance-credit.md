# RIPR-SPEC-0243 addendum: credit for a test of an instance method

**Objects of a class (#21435, #21436).** The equality that holds on the changed
version alone (#22921) may observe a method of an object that the test makes.
Such an object holds nothing that code outside the reading can change:

- a field with a plain value is fine;
- a field with an array or an object of plain values is fine when the class
  keeps it to itself and the test file never names the field. The class keeps
  it when every `this.field` reads one part of it, goes through it (`for ..
  of`, a spread) or sets it anew. Returning it, handing it to other code and
  `this.field.sort()`, which gives the array itself, are no such use;
- a field that holds arrays or objects one level deeper grants nothing.

**The package's own command.** A test earns nothing from running both versions
when the nearest `test` script runs Vitest or Jest with other files or with a
config that ripr did not read, or when an unread runner config stands beside or
above the test: its setup may replace the code (#17986).

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/interpreter/classes.rs`:
  `hands_out`.
- `crates/ripr/src/analysis/language/typescript/version_run/test_scope.rs`:
  `reaches_nothing_inside`.
- `crates/ripr/src/analysis/language/typescript/version_run/test_command.rs`:
  `runs_as_read`.
