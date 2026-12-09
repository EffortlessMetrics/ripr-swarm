<!-- section: Fixed -->
- A TypeScript `node:assert` / `expect` exact assertion on a lossy projection of the owner call (`assert.strictEqual(score(1) > 0, true)`, `Math.sign(score(1))`, `String(score(1)).length`) no longer reads `exposed`; only the owner value itself, behind `await`, parentheses, `!` or `as T`, earns exact credit (#18185).
