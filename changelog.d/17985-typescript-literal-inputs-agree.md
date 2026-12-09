<!-- section: Fixed -->
- `ripr check` no longer reads `exposed` for a changed TypeScript `return` expression when every asserted literal call gives the same value before and after the edit, for `&&` against `||` on boolean rows and for a dropped or swapped `toLowerCase`, `toUpperCase`, `trim`, `trimStart` or `trimEnd` call (#17985).
