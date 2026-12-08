<!-- section: Changed -->
- `ripr context` caps a packet's `observed_values` at the same 32 values
  `ripr check --json` and SARIF show, and adds `observed_values_total` when
  values were dropped. The list collects values from every matched related
  test, not only the shown ones, so a same-file match over a large test
  module filled a 20 KB packet with 16 KB of unrelated literals that the
  agent loop's `next=ripr context` step then read in full (#17373).
