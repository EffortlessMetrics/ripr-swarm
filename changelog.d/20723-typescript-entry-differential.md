<!-- section: Fixed -->
- TypeScript and JavaScript: a change in a helper that tests reach only through
  an exported function of the same module now reads `exposed` for an added
  statement when an exact assertion on that function differs once the statement,
  and the whole change, are taken back, and nothing in the test file may skip
  it. Anything outside a small evaluated subset stays `static_unknown` (#20723).
