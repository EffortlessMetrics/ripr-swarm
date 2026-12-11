<!-- section: Fixed -->
- Running Vitest between `ripr agent repair --phase before` and `ripr continue`
  no longer ends a TypeScript repair attempt when Git ignores `node_modules`:
  its cache files under `node_modules/.vite` and `node_modules/.vitest-cache`
  are not counted as an edit. Other ignored output, and a `node_modules` that
  Git does not ignore, still end the attempt. (#17725)
