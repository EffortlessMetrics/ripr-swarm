<!-- section: Fixed -->
- TypeScript and JavaScript: a change in a helper that tests reach only through
  an exported function of the same module now reads `exposed` for an added
  statement when an exact assertion on that function differs once the statement,
  and the whole change, are taken back, and the whole test file holds only
  imports, registrations, declarations, calls of the module and `expect`
  statements. Anything else stays `static_unknown` (#20723).
