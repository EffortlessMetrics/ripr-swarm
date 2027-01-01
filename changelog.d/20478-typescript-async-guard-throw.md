<!-- section: Fixed -->
- TypeScript preview: a test that checks the error of an `async` function (`await expect(load(-1)).rejects.toThrow("..")`) now counts when the `throw` stands on the line of its `if`, as it did in braces (#20478).
