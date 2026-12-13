<!-- section: Fixed -->
- `ripr reports ci-packet` refuses a non-regular file or a file over 256 MiB
  at `GITHUB_EVENT_PATH` before any step runs. `ripr agent receipt` now
  applies the configuration loader's regular-file and 2 MiB limits to
  `ripr.toml`. Both commands exit with code 2 when the file is a named
  pipe with no writer (#19236, #19238).
