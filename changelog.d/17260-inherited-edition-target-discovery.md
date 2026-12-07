<!-- section: Fixed -->
- Target discovery resolves `edition.workspace = true` through the workspace's `[workspace.package]`
  edition, so an inherited-2015 package with an explicit `[[test]]` no longer counts an undeclared
  `tests/*.rs` file as a test target, and `ripr agent stub` proposes a new registered file instead (#17260).
