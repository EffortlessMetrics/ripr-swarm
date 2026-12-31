<!-- section: Fixed -->
- TypeScript and JavaScript: a change in a helper that tests reach only through
  an exported function of the same module now reads `exposed` when an exact
  assertion on that function gives a different result once the changed line is
  taken back. The module is evaluated under a small fail-closed subset, and the
  finding names the test and both values. The same assertion must also differ on
  the old module as a whole, and the whole test file may hold only imports,
  registrations, declarations, calls of the module and `expect` or `assert`
  statements. Anything else keeps the `static_unknown` reading (#20723).
