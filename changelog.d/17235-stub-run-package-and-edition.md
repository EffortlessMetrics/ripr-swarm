<!-- section: Fixed -->
- `ripr agent stub` now adds `-p <package>` to its printed run command when
  the root package is left out of its workspace's `default-members`. Before,
  Cargo looked for the test in the default members. A new 2015-edition
  integration stub now reads its edition through an explicit
  `package.workspace` pointer, the same way test-target registration does
  (#17235).
