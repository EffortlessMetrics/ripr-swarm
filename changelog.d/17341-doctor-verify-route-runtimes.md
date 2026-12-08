<!-- section: Fixed -->
- `ripr doctor` no longer fails, exits 3 or says "no check command can run"
  when `node` or `python3` is missing: `ripr check` never starts a language
  runtime, so the probe is a `~` advisory that says only the printed verify
  command needs it, and JSON reports it as `required: false`. On a
  `src/`-layout Python project its pytest line also names the editable
  install the verify command needs (#17341).
