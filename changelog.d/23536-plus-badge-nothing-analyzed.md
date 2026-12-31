<!-- section: Fixed -->
- The repo `ripr+` badge now reads `limited`, not a green `0 actionable`, on a
  Python-only, TypeScript-only or JavaScript-only root, an empty root, and a
  Rust root where a file did not parse and no seam was found. It gives the same
  reason as the `ripr` badge and lists the skipped languages in
  `preview_skipped`. (#23536)
