<!-- section: Fixed -->
- TypeScript/JavaScript: a test that compares two results of the changed function for different inputs (`expect(f("A")).toBe(f("a"))`) keeps its credit when the comparison holds on the new version alone. ripr called it weak before, because a constant return value satisfies it too. (#23124)
