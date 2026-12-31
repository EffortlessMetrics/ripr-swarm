# RIPR-SPEC-0243 addendum: built-ins with a near twin

**Extends the values "Running both versions" can compute (#23393).** Two
built-ins that agree on most inputs hide an edit from a test on such an input.
The reader now knows, each with the value JavaScript gives:

- `JSON.stringify` with an indent, and `JSON.parse` of a text;
- `toPrecision`, `parseInt` of a hexadecimal text, and the locale forms of the
  case methods for a text without the letters a Turkish host changes;
- `BigInt` of a whole number or of digits;
- `$1` in a replacement text, and a replacement function that gets the groups;
- `Object.fromEntries`, `findLast`, `findLastIndex`, `name in object`, and
  `for (const name in object)`.

It tries inputs on which such twins differ: `"0x10"` for `parseInt`,
`1234.5` for `toFixed` and `toPrecision`, `-0` for
`Object.is`, `"$&"` for `replace`, and the values near a written `bigint`.

**Another order.** Where both versions return the same members or entries in
another order alone, an equality of whole values passes on both. The finding is
`weakly_exposed` and says that the order is what differs. A check that sees
the order (`[...set]`, `Object.keys(..)`) keeps its credit.

A call that hosts may answer apart, or that throws, still ends the reading,
and the finding keeps its class. So do edits that no input tells apart, such as
`toLowerCase` and `toLocaleLowerCase` of a text without an `I`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/json.rs`:
  `stringified`, `parsed`.
- `crates/ripr/src/analysis/language/typescript/version_run/builtins.rs`:
  `to_precision`, `expanded`.
- `crates/ripr/src/analysis/language/typescript/version_run.rs`:
  `separating_call`, `Separation`.
