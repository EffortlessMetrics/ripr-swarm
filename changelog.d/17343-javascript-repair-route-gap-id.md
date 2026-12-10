<!-- section: Fixed -->
- JavaScript (`.js`, `.mjs`, `.cjs`, `.jsx`): `ripr check --format json` now states the same `canonical_gap_id` on a ready preview finding that its repair route already uses, so the `check` -> `ripr agent repair` -> `ripr continue` route completes with a receipt instead of `continue` stopping with "none carries a canonical gap id" (#17343).
