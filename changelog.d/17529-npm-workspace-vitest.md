<!-- section: Fixed -->
- A top-level Vitest test (outside `describe`) in a private npm workspace
  member can now use the root Vitest command. The command names the test
  relative to the workspace root. It is withheld when the member has a test
  runner, test configuration or test-running script of its own, when a root
  script runs tests any other way than plain Vitest, when a test
  configuration sits above the root, or when Vitest may skip the test or
  exclude its file (#17529).
