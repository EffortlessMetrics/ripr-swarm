<!-- section: Added -->
- `ripr check --format repo-seams-json` now has a published JSON Schema,
  `schemas/ripr/repo-seams.schema.json`, covering the inventory and its
  refusal form. Each seam kind fixes its discriminator and sink, and a test
  validates real command output against the schema (#17458, #17932).
