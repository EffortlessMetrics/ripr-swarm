<!-- section: Fixed -->
- A top-level Vitest test (outside `describe`) in a private npm workspace
  member can now use the root Vitest command when the member has no runner,
  configuration or test-running script of its own. The command names the test
  relative to the workspace root (#17529).
