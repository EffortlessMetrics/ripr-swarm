<!-- section: Fixed -->
- TypeScript/JavaScript: a changed module constant no longer reads `exposed` because of an assertion that passes on both values, such as `expect(KEYS.A.length).toBe(1)`, a comparison of the constant with itself through a local or a second import, or a check that drops the changed letter case or blank (#23101).
