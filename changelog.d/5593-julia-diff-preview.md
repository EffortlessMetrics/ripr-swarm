<!-- section: Added -->
- Julia preview, in builds with the new non-default `lang-julia` feature and
  `[languages] enabled = ["julia"]`: `ripr check` on a diff reports, per method,
  a changed comparison whose equal case no test reaches, or a changed value that
  tests reach but only check for type, shape or finiteness. It suggests a call
  that lands on the boundary, follows loops and `include`s in `Test` suites, and
  says unknown when it cannot tell which method a call selects. It reads source
  only and never runs Julia. Repository mode and `agent repair` do not cover
  Julia (#5593).
- `ripr::domain::LanguageId` has a sixth variant, `Julia`, and `LanguageId::ALL`
  has six entries. Rust code that matches every variant needs a new arm.
  Existing wire values are unchanged (#5593).
