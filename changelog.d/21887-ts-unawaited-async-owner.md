<!-- section: Fixed -->
- TypeScript preview no longer reads `exposed` from an assertion that compares
  the promise of an `async` function with a literal, such as
  `expect(load(50)).toBe("ok")`, and its suggested assertion now awaits the
  call: `expect(await load(50)).toBe(expected)` (#21887).
