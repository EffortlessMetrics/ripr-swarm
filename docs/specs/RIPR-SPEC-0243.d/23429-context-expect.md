# RIPR-SPEC-0243 addendum: checks through Vitest's test context

**Assertions (#23429).** `it("fee", (t) => { t.expect(fee(110)).toBe(100); })`
is read as `expect(fee(110)).toBe(100)`. `t` is the plain first parameter of a
test registered through `it` or `test` of `vitest`, also with `.only`,
`.concurrent`, `.sequential` or `.fails`, and with options.

The check is left as written when `t` is a row of `it.each`, is bound again,
assigned or written to, or may skip the test (`t.skip()`), and when the file
binds `expect` to anything but the import of `vitest`. Such a check earns no
exact credit.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/context_expect.rs` writes the
  plain form.
- `crates/ripr/src/analysis/language/typescript/zone_callbacks.rs`,
  `unwrapped_callbacks`, runs it before the tests are read.
