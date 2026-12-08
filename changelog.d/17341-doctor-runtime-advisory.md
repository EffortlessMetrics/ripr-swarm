<!-- section: Fixed -->
- `ripr doctor` no longer fails, or says that no check can run, when
  `python3` or `node` is missing. `ripr check` parses Python and TypeScript
  itself and never runs either interpreter, so a container or sandbox without
  them gets the same findings. Doctor now reports a missing language runtime
  as an advisory `~` line that says check runs without it and names the
  install route for the verify commands ripr prints, keeps exit 0, and still
  recommends `ripr check`. Every `runtime_probes[]` entry in `--json` is now
  `required: false` (#17341, #17615).
