<!-- section: Fixed -->
- TypeScript/JavaScript: `t.test(...)` and `t.it(...)`, with `t` bound to `require('node:test')` or `import t from 'node:test'`, now register a test like `t(...)`. A function they test no longer reads `no_static_path`. `.skip`, `.todo`, a rebound `t` and a `t` from another module keep their earlier reading (#20187).
