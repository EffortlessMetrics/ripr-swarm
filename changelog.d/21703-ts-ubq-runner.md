<!-- section: Fixed -->
- TypeScript: tests that import `test` and `assert` from `ubqtest` are read. Before, a change they check read as if no test called the function (node-lru-cache and minimatch use this runner). For a runner ripr does not read, such as Japa, the message now says so instead of blaming how the test is written, and the change reads unknown instead of untested (#21703).
