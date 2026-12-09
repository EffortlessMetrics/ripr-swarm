<!-- section: Added -->
- `ripr check --format repo-exposure-json` and the `repo-exposure.json` that
  `ripr pilot` writes now have a published JSON Schema,
  `schemas/ripr/repo-exposure.schema.json`. It covers each run status with the
  limitation that names it and the refusal form, and ties each seam's
  `headline_eligible` to its grip class. A test validates real command output
  against the schema (#17458, #17932).
