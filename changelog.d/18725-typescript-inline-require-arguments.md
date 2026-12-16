<!-- section: Fixed -->
- TypeScript and JavaScript tests that reference the CommonJS wrapper’s `arguments` no longer get credit for inline `require('./module').fn()` calls. A write through that object can replace the loader before the test runs (#18725).
