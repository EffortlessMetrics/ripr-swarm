<!-- section: Fixed -->
- `ripr check --format repo-exposure-json` and `agent-seam-packets-json` no longer carry a `repair_command` that `ripr agent repair` refuses for having no test path. To know that, both formats also run the default diff check, which adds about the time of one plain `ripr check` (#22168).
