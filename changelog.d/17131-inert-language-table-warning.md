<!-- section: Changed -->
- `ripr config validate`, `ripr check` and `ripr doctor` now warn when
  `ripr.toml` configures `[languages.python]`, `[languages.typescript]` or
  `[typescript]` while an explicit `[languages].enabled` leaves that language
  out. The table used to validate cleanly and then have no effect. The warning
  names the table and the language to add, or says to remove the table.
