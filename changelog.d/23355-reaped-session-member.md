<!-- section: Internal / CI -->
- Tests: xtask session cleanup treats a process that is reaped while its `/proc/<pid>/stat` is read as gone, instead of failing with `invalid session identity` (#23355).
