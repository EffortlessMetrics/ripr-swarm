<!-- section: Fixed -->
- TypeScript repair guidance treats a type-only `import type X = require(...)` or `import type X = A.B` as erased, so a call argument naming it no longer gets a repair packet (#16708).
