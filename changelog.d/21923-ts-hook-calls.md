<!-- section: Fixed -->
- TypeScript/JavaScript: a changed function that a test file calls in `beforeEach`, `beforeAll` or a `describe` body, or as an argument there (`app.use(tag("x"))`), no longer reads `no_static_path`; the finding reads `static_unknown` and names the test file (#21923).
