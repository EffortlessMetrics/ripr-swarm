<!-- section: Fixed -->

- `ripr reports ci-packet` applies the repository suppression policy to its check, review-comments, and SARIF steps via `--suppression-policy`, `RIPR_SUPPRESSION_POLICY`, or `[suppressions] path` in `ripr.toml`, records the choice in `target/ripr/reports/ci-packet-settings.json`, and the generated workflow documents the optional override variable (#21851).