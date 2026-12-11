<!-- section: Fixed -->
- `ripr doctor` now names a project with a `package.json` and only
  JavaScript source as `javascript (preview)` rather than TypeScript, and the
  `first-pr` preflight calls it a JavaScript project. `ripr init` now enables
  the JavaScript/TypeScript adapter for JavaScript source with no
  `package.json` (for example a `node:test` tree) when the root is not a
  Cargo or Python project, so `init` and `doctor` agree (#17787).
