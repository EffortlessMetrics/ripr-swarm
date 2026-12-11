<!-- section: Changed -->
- `ripr first-pr` (terminal and `start-here.md`) and the CI step summary now
  show a seam repair start as `ripr repair <id> --root <root>`, the same
  spelling `ripr check` prints, instead of the advanced
  `ripr agent repair --root <root> --seam-id <id> --phase before`. Both run the
  same before phase; JSON artifacts keep the advanced form (#17620).
