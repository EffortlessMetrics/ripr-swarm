<!-- section: Fixed -->
- When `languages.enabled` is set, a `[languages.rust]`,
  `[languages.python]`, `[languages.typescript]` or `[typescript]` section
  for a language it does not list has no effect. `ripr config validate`,
  `ripr check` and `ripr doctor` now print a warning that names the section
  and the repair instead of accepting it without a word (#17526).
