<!-- section: Security -->
- A partial clone's on-demand fetch of a missing object during a ripr Git
  call can no longer run a program that the repository's own configuration
  names: only the `https`, `http` and `ssh` transports are allowed (unless
  you set `GIT_ALLOW_PROTOCOL` yourself), and a repository-defined
  `core.sshCommand`, `core.askPass` or credential helper is reset to your own
  system or global value (for `core.sshCommand`, to your exported `GIT_SSH`
  when you have no configured value). A `file://` partial clone no longer fetches during
  ripr calls and gets the existing partial-clone message (#17489).
