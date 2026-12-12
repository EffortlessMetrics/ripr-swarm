<!-- section: Fixed -->
- TypeScript: a nested `tsconfig.json` whose `paths` target climbs to a
  sibling directory (`tests/tsconfig.json` mapping `"pkg": ["../src/mod.ts"]`)
  now resolves as `tsc` resolves it. Projects with that layout, such as
  radashi, no longer read `no_static_path` for every change. A target that
  climbs above the workspace root, or a `..` taken from the import specifier,
  still resolves to nothing (#18068).
