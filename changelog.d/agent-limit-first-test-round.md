<!-- section: Changed -->
- `ripr check --format agent` gives an unknown-class finding one bounded round
  of work. While ripr sees no test added by the diff that calls the changed
  function directly, a
  `static_unknown`, `infection_unknown` or `propagation_unknown` finding with
  no named static limit is listed as an `unconfirmed_gaps=` row under an
  `open=` line asking for one exact test of the changed line, where it used
  to end in `stop=` (or in `verify=complete_with_limits` on the strength of
  older tests) with no test written. Once the diff adds an exact test that
  calls the function, the record reads `verify=complete_with_limits` even
  when older related-test rows were packed away, and the terminal line says
  the rows are analyzer limits to report. Classes, stages and exit codes are
  unchanged (#20302).
