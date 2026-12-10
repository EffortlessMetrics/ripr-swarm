<!-- section: Docs -->
- Help, the `help --json` catalog and the docs now say what `ripr diff`,
  `ripr evidence-health`, `ripr pr-comments`, `ripr rerun`, `ripr pilot
  --timeout-ms` and the smallest `ripr gate evaluate` run actually do: `diff`
  reads committed history only and its `md`/`markdown` formats are plain-text
  aliases, `evidence-health` runs a fresh workspace analysis, `pr-comments`
  never posts, a relative `--changed-test` is root-relative, and an empty
  `[languages] enabled` list turns every adapter off (#17765).
