<!-- section: Fixed -->
- TypeScript: with an exported object of functions, `expect(api.sub(3, 2)).toBe(1)` no longer earns `exposed` for an edit inside `api.add` when the two members share nothing. A member that calls the changed one, reads what it writes, or uses the same helper keeps its credit (#20426).
