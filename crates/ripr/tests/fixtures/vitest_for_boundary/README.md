# Vitest whole-row boundary control

This fixture uses the three rows from #10757. Vitest 4.1.11 on Node
24.22.1 passed all three tests on the original owner. Applying
`change.patch` changes `score > 50` to `score >= 50`. The same Vitest
invocation then passed two tests and failed `tier 50` with
`AssertionError: expected 'gold' to be 'basic'`. The assertion points to
`tests/tier.test.ts:5`. The explicit tuple type preserves a numeric
`score` and string `expected` under TypeScript 5.9.3 strict checking.
Both owner versions type-check; only the edited owner fails the assertion.

Run in a temporary copy of this directory:

```sh
npm install --ignore-scripts
./node_modules/.bin/vitest run --maxWorkers 1 --reporter=json
git apply change.patch
./node_modules/.bin/vitest run --maxWorkers 1 --reporter=json
```

The integration test `vitest_for_projects_the_boundary_through_check_and_mcp`
uses the saved owner edit in an isolated Git repository. The default check
digest, check JSON, and the real MCP stdio list and detail all read the same
owner, source line and classification. Static projection checks require no
Vitest installation.
