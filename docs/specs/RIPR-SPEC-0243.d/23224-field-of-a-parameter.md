# RIPR-SPEC-0243 addendum: a field set on an object that is handed back

**Sibling rule for a parameter (#23224).** When an edit changes the value of
`o.limit = 3` and the function returns `o`, the field is read as the changed
field of a returned literal (rule 24, #14814): a check of `f(x).name` cannot
notice the edit and earns no credit, while one of `f(x).limit` or of the whole
object keeps it, also through a local (`const r = f(x)`).

The rule applies when

- `o` is a parameter, and every `return` of the function hands it back;
- the function uses `o` only through plain fields (`o.name`), and calls nothing
  on it, passes it to nothing and holds no other function;
- nothing else in the function spells the edited field, so no other field can
  take its value;
- neither the old nor the new value can write to anything (no call, no `=`);
- no related test spells `get`, `set`, `new`, `Proxy` or `defineProperty`,
  which could make setting one field move another;
- no value assertion of a related test reads the edited field on the object it
  handed over (`f(o); expect(o.limit).toBe(3)`): that notices the edit too.

In every other case the finding keeps the reading it had.
