<!-- section: Fixed -->
- A multi-line `/* ... */` block comment (a JSDoc or license header) in a
  TypeScript module no longer turns an `exposed` `toBeInstanceOf` or `spyOn`
  finding into `weakly_exposed`: the literal-and-comment masker keeps the
  comment's line breaks, so line positions in the masked text match the source
  (#18312).
- The same masker fix means line-based consumers in general now see a
  multi-line comment correctly, not only the `toBeInstanceOf` and `spyOn`
  credit paths, and the instance-class module reader treats a `//` comment in
  a CRLF module like an LF one (#18312).
