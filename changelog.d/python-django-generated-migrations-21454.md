<!-- section: Fixed -->
- Python: `ripr check` no longer reports each line of a migration that Django's
  `makemigrations` wrote. The file is named as skipped, like other generated
  files. A migration that holds a hand-written function, `RunPython` or `RunSQL`
  before or after the change is still analyzed (#21454).
