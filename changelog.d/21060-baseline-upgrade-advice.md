<!-- section: Fixed -->
- After an upgrade, `ripr baseline diff` no longer suggests
  `--migrate-legacy-identities` for a baseline entry it cannot migrate, such as
  one of several gaps on the same line. It says what to do instead.
  `ripr baseline update` prints its warnings, and rerunning it no longer adds
  the same warnings to the baseline file again (#21060).
