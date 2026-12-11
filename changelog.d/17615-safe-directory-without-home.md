<!-- section: Fixed -->
- When Git refuses a repository that another user owns and `HOME` is unset or
  not a directory (common in containers and agent sandboxes), ripr no longer
  suggests `git config --global --add safe.directory`, which fails there with
  "could not lock config file". It names the per-run form instead:
  `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0=<repo>`
  before the ripr command (#17615).
