<!-- section: Fixed -->
- Human output: a TypeScript or JavaScript package whose root is the
  repository root now prints `typescript_package_root: .` and
  `typescript_workspace_root: .` in `--format human-full` evidence. The
  trailing-period trim used to eat the `.`, leaving an empty value with a
  trailing space (#18912).
