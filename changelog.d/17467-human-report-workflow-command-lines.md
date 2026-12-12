<!-- section: Security -->
- Human reports (`ripr check`, `--format human-full`, `ripr explain`) and
  stderr notices no longer print a line of repository text that a CI runner
  reads as a GitHub Actions workflow command. A multi-line string literal in a
  changed expression could put `::error ...::` or `::stop-commands::` on its
  own report line and forge annotations or silence later ones; such a line now
  shows its first `:` as `\u{3a}` (#17467).
