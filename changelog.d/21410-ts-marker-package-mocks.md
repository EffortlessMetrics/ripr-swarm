<!-- section: Fixed -->
- TypeScript: a test that mocks `server-only` or `client-only` no longer makes `ripr check` say that a mock hides the changed code. Both packages export nothing. For other mocks, the next step no longer claims that the changed code itself is mocked (#21410).
