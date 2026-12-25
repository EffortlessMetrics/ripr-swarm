<!-- section: Fixed -->
- A row under `Hidden:` in default `ripr check` output now prints its reason
  whole. Only a reason over 900 characters, which quotes a very long source
  expression, leaves out its middle. A weak, unrevealed or no-path gap row
  also names its test file, when ripr can name one that the selected finding
  does not (#20248).
