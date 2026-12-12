<!-- section: Fixed -->
- TypeScript preview now recognizes boolean checks saved in test-local constants, such as `const ok = get(x) > 0` followed by `expect(ok).toBe(true)`. A test that only checks presence, a threshold or a predicate can now read `weakly_exposed` through common wrappers, singleton containers and `Promise.resolve`. A separate exact assertion still counts (#19028).
