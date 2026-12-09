<!-- section: Fixed -->
- A multi-line `/* ... */` block comment (a JSDoc or license header) in a
  TypeScript module no longer turns an `exposed` `toBeInstanceOf` or `spyOn`
  finding into `weakly_exposed`: the literal-and-comment masker keeps the
  comment's line breaks, so line positions in the masked text match the source
  (#18312).
