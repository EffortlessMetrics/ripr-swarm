<!-- section: Fixed -->
- A failed `ripr_refresh` with no earlier snapshot no longer offers a
  `verify` route that re-runs the base that just failed; the failure's
  `recovery` is the only next step (#17486).
