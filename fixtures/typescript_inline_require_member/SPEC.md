# Fixture: typescript_inline_require_member

Spec: RIPR-SPEC-0243

Additional contract: #17557.

## Given

`hasLocalConfig(result)` returns `result !== null`, and the edit changes it to `result === null`. The Jest test calls `jest.resetModules()` in `beforeEach` and loads the module inside the test: `expect(require('../utils').hasLocalConfig(null)).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The inline `require('../utils')` reads like a file-level `const utils = require('../utils')` namespace binding, so the test relates to `hasLocalConfig` and the exact `toBe(false)` check makes the finding `exposed`, the same as the file-level spelling.

## Must Not

- Report `no_static_path` or "0 related tests" for a test that calls the owner through an inline `require('<literal>').member(...)`.
- Infer a runtime mutation result from static evidence.
