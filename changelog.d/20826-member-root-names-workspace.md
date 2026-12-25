<!-- section: Fixed -->
- `ripr check --root <package>` inside a larger Cargo workspace no longer says
  that there are no Rust tests or asks for a first one. It says that only this
  package was read and names the workspace to pass as `--root` (#20826).
