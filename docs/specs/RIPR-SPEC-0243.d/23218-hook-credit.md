# RIPR-SPEC-0243 addendum: credit for a test whose code leads to the change

**Tests without a call ripr can relate (#23218).** When no test is related to
the changed function, ripr looks for a test file that uses something whose
code leads to it (#21293): a value that `beforeEach` computes, a function kept
in a table, a callback. That reading alone says nothing about what a test
notices, so it ends at `static_unknown`. Now ripr also runs both versions on
the checks of that file (#22921). When one holds on the changed version alone,
its test is related to the function as a caller's test is, and the finding
reads `exposed`. Every other answer keeps `static_unknown`.

**Tables of functions.** An array or object that a run reads and that holds
other arrays or objects may change inside, so nothing is settled by it. A
function in it is no such part: the file would have to write to the table to
replace it. A function that asks for `this` is one, since `table.turn()` can
write to the table.

**Two files for one import.** Runners differ in what they load for `./k.js`
when `k.ts` stands beside it, so a run that would grant credit does not follow
such an import.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/unseen_change.rs`:
  `ts_test_behind_a_caller`.
- `crates/ripr/src/analysis/language/typescript/version_run/values.rs`:
  `holds_a_changing_part`.
