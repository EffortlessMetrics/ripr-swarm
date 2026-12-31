# RIPR-SPEC-0243 addendum: a changed constant is put into the assertion

**Withdraw-on-proof rule (#23101).** When an edit replaces one line of a `const`
at the top of a module and changes only plain literals (`export const KEYS =
{ A: 'x' }` to `'y'`, or `const LIMIT = 5`), both values are known. An exact
assertion that names the constant is worked out with the old and with the new
value, and earns no credit

- when both sides can be worked out, and the assertion passes on both versions
  (`expect(KEYS.A.length).toBe(1)`) or on neither (`expect(KEYS.A).toBe('zzz')`);
- when the asserted side has one value on both versions, and the expected side
  does not read the changed value;
- when both sides read the changed value and one of them cannot be worked out
  (`expect(KEYS.A).toBe({ ...KEYS }.A)`).

A name counts as the constant when it is imported from its module or from a
module that exports it again, under any local name, or read on a namespace
import of either. A local that the test gives one value is read through, up to three
deep. Strings, numbers, booleans, templates, arithmetic, comparisons,
conditionals, `.length` and the case and trim methods can be worked out.

An assertion whose two sides can be worked out, and which passes on one version
only, sees the change under any of these names (#23161). The finding keeps the
reading it had when

- the constant is no plain literal and no object of them, or the object holds a
  spread, a computed key, a method, an accessor or a key given twice;
- the edit adds, removes or renames a key, or changes a value that is no plain
  literal;
- the test declares a local with the name of the constant;
- the expected side does not read the constant and cannot be worked out.

Not read: a condition around the assertion that both values leave false, and a
local taken out of the constant by a pattern (`const { A } = KEYS`).
