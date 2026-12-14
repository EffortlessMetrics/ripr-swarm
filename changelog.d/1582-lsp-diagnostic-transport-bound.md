<!-- section: Fixed -->
- LSP: the diagnostic byte budget is a hard transport bound again. A single
  diagnostic larger than the 64 KiB budget is omitted with an in-band
  disclosure instead of being served as an "exception", and the complete
  per-document payload — selected items, preview-withheld marker, omission
  disclosure and pull-only markers — is re-bounded before transport. An
  unavailable budget serves a bounded per-document subset plus one typed
  `delivery_unavailable` diagnostic instead of an unfiltered
  complete-looking set (#1582).
- LSP: hover evidence is capped at 16 KiB of serialized JSON and a code-lens
  response at 50 finding lenses per file. Over-bound hover detail is
  truncated with a visible disclosure, and excess lenses add one disclosure
  lens naming the omitted count and `ripr/listActionableItems` (#1582).
