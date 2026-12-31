# RIPR-SPEC-0243 addendum: a named value worked out from the result

**Running both versions (#22898).** A reading withdraws credit only when it
judged every use of the owner in the test code. A name that holds the result is
followed to its own uses. The same holds for a name whose initializer does more
with the result (`f(x).join()`, `JSON.stringify(f(x))`, `[f(x)]`), and for a
second name made from the first, when both versions read that initializer to the
end: what it does with the result is then in the value of the name.

A use of such a name outside the assertions the reading judged keeps the credit
(`check(text)`). So does an owner call inside a function that the initializer
only writes (`const run = () => f(x).join()`), and one that stands beside other
names in one declaration.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/owner_mentions.rs`:
  `Known::holder`.
- `crates/ripr/src/analysis/language/typescript/version_run.rs` hands over the
  initializers that both versions read.
