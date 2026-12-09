<!-- section: Internal / CI -->
- The schema validator behind `cargo xtask check-verification-contracts` and
  the schema-producer sweep now enforces `minProperties` and
  `dependentRequired`. Before this change it skipped both keywords, so a
  committed capture that broke either rule still passed (#17458).
