<!-- section: Fixed -->
- TypeScript and JavaScript: a test file that replaces a function through
  `require('../src/m')[key] = fake` or `replace('../src/m', { total: fake })`
  no longer reads `exposed` for that function (#22786).
