<!-- section: Fixed -->
- TypeScript: the next step for a changed `throw` or rejection asks for an assertion on the exact error, such as `rejects.toThrow('<message>')`, instead of `toBe` / `toEqual`, which check a returned value. When a related test already checks an error, ripr says to look at that test first (#21337).
