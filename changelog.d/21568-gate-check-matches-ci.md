<!-- section: Fixed -->
- `ripr gate check` now runs `ripr check` first, as the generated CI does, so
  an incomplete analysis (a changed file that does not parse, or one in a
  language that is not enabled) is a `config_error` locally too instead of a
  `pass` or `advisory`; the message says it is not a gate configuration mistake
  and names each limitation with its next step (#21568).
