<!-- section: Fixed -->
- `ripr baseline create --from` refuses a gate decision whose status is
  `config_error` (for example `gate check --mode calibrated-gate` without
  `--baseline`) instead of writing an empty, valid-looking baseline (#17767).
