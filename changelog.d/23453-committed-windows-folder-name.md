<!-- section: Fixed -->
- On Windows, `ripr check --committed` no longer reads uncommitted files when the repository folder is given by a short name or through a junction. An untracked source file could turn a commit's `no_static_path` finding into `exposed` (#23453).
