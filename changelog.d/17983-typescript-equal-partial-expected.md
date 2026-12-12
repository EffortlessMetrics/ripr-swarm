<!-- section: Fixed -->
- TypeScript: `toEqual` / `toStrictEqual` whose expected literal holds an asymmetric matcher (`level: expect.any(Number)`) or spreads the value under test (`{ ...got, name: "bo" }`) no longer reads `exposed` for a change to a field the literal does not pin; a field it writes as a plain literal keeps its credit (#17983).
