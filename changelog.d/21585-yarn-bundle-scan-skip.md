<!-- section: Changed -->
- TypeScript diff analysis skips owner and test extraction on unchanged Yarn
  Berry committed package-manager `.cjs` bundles under `.yarn/releases/` and
  `.yarn/plugins/` when the diff does not touch them and no workspace source
  imports them (including via small `.yarn/` CommonJS bridge files), while still
  reading those files for bounded importer-graph facts;   only generated `@yarnpkg/*` distributions above the size floor with the
  expected runtime shape are eligible, runner-included tests and reachable
  bundles stay in scope, and the run limitations name skipped bundles (#21585).