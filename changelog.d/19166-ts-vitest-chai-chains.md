<!-- section: Fixed -->
- TypeScript preview: a chai-style chain on Vitest's `expect` (`expect(f(1)).to.equal(3)`, `to.deep.equal`, `to.eql`) is read as the assertion it is. It was read as no assertion, so the finding said `weakly_exposed` and advised adding the `toBe` check that already existed (#19166).
