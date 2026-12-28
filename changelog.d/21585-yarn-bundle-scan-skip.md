<!-- section: Changed -->
- TypeScript diff analysis skips content scans of unchanged Yarn Berry
  committed package-manager bundles under `.yarn/releases/` and
  `.yarn/plugins/` when the diff does not touch them and no test imports
  them; the run limitations name the omitted files (#21585).