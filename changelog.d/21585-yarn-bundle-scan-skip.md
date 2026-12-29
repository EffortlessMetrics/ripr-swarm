<!-- section: Changed -->
- TypeScript diff analysis skips owner and test extraction on unchanged Yarn
  Berry committed package-manager `.cjs` bundles under `.yarn/releases/` and
  `.yarn/plugins/` when the diff does not touch them and no workspace source
  imports them, while still reading those files for bounded importer-graph
  facts; the run limitations name the skipped bundles (#21585).