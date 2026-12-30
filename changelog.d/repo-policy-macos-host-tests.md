<!-- section: Internal / CI -->
- `repo-policy` no longer compiles four Linux-runner or non-APFS tests on macOS hosts, where they failed for host reasons: a non-UTF-8 file name, bash 3.2 and a missing `timeout` command (#20779).
