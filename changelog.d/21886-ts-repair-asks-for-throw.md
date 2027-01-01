<!-- section: Fixed -->
- TypeScript: when an edit makes a limit throw, the suggested test checks the throw at that limit (`expect(() => load(50)).toThrow("too big")`) in the test's own assertion library. It used to ask for a return value, which such a call never gives (#21886).
