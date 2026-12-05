<!-- section: Internal / CI -->
- The release harness's owned Cargo configuration spells `build.build-dir` as
  its `--target-dir` operand, so a qualified install no longer waits on its own
  artifact-directory lock on Windows, and an owned deadline reports the
  deadline, the measured time and the child's last stderr line (#17052).
