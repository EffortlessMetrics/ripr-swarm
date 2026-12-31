# RIPR-SPEC-0243 addendum: credit for a test of a caller

**Callers of the changed function (#21401).** A test that reaches the changed
function only through its callers (a same-module entry, a chain of them, or an
export of another module) used to end at `static_unknown` or `weakly_exposed`,
because ripr could not tell what the callers do with the result. When the
equality of such a test holds on the changed version alone (#22921), the
callers' code ran as well, and the finding reads `exposed`. This is the one
exception to "never `exposed`" in the rules for module entries. A caller that
hides the change, a caller that ripr cannot run to its end, and a test whose
values say nothing keep the earlier reading.

**Settings under a second name.** An array or an object that a run reads and
that another file can import may differ when the test runs, so nothing is
settled by it. This also holds when the file exports it under another name:
`export const options = settings`, `export const all = [settings]`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier.rs`: `noticed_by`
  before the module-entry reading.
- `crates/ripr/src/analysis/language/typescript/version_run/facts.rs`:
  `hands_out`.
