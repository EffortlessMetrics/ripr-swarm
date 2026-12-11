<!-- section: Fixed -->
- `ripr check`: the warning about a skipped closer `ripr.toml` now names the
  directory that holds that file as the `--root` recovery (`..` or `../..`
  from below it) instead of always `--root .`, and says that tests outside
  that root are then not read. From a deeper directory `--root .` loaded the
  file but broke its root-relative patterns (#17530).
