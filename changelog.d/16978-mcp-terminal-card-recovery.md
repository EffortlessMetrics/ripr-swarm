<!-- section: Fixed -->
- `ripr_get_repair_card` on a Python, TypeScript or other item that can never
  bind a seam now routes to reading the gap and writing the test by hand, the
  same route `ripr_prepare_repair` gives, instead of telling an agent to
  re-list ids and retry forever; an id the current snapshot does not hold keeps the re-list recovery (#16978).
