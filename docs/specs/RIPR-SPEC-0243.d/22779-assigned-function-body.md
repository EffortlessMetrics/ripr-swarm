# RIPR-SPEC-0243 addendum: a line inside an assigned function writes no field

It belongs to the changed-line shapes of [RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**A changed line inside a function that is written as an assignment reads as
the same line of a declared function (#22779).** The assigned value may be a
function expression or an arrow with a block body (`exports.f = function (n) {`,
`exports.f = (n) => {`, `module.exports = function (n) {`), also at the end of a
chain of plain `=`. The assignment used to give every body line without a shape
of its own the field-construction shape, so any exact assertion on the result
counted as an observer:

```js
exports.up = function (n) {
  const w = n * 2;          // changed to n * 3
  return n > 100 ? w : 0;
};

expect(up(7)).toBe(0);      // passes on both versions
```

This line now reads `weakly_exposed`, as it does in `function up(n) {`. An exact
assertion whose input tells the versions apart still reads `exposed`, from the
comparison of both versions. The comparison follows the function under a name
that code cannot spell, and gives no answer when anything else in the file could
give the export another value: a second write of it at any depth, a computed
member, `Object.assign(exports, ..)`, an alias of `exports` or `module`, or a
`this` outside every `function`. An assignment inside the body (`this.total = n`)
keeps the field-construction shape on its own lines, and an arrow whose body is
one expression keeps it as before.

## Tests

- `crates/ripr/tests/typescript_assigned_function_body.rs::a_line_inside_an_assigned_function_reads_as_in_a_declared_one`
- `crates/ripr/tests/typescript_assigned_function_body.rs::an_assigned_function_is_credited_only_while_it_is_the_export`
- `crates/ripr/tests/typescript_assigned_function_body.rs::a_same_result_earns_no_credit_however_the_function_is_written`
