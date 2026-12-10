<!-- section: Docs -->
- The static limits page and RIPR-SPEC-0356 say that ripr's `test = false`
  rules model a plain `cargo test --workspace`, and name the explicit
  selections (such as `--lib`, `--examples` or `--benches`) that run
  targets ripr treats as not run (#17280).
