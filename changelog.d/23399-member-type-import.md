<!-- section: Fixed -->
- In a Rust workspace, a boundary such as `n > self.limit` in a method is credited when the test imports the type by name from its member package. Before, only the root package's name counted as the workspace's own. (#23399)
