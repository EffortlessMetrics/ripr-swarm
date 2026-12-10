<!-- section: Fixed -->
- `ripr check` run from a superproject no longer gives a bare "nothing to
  check" when the only edits are inside a submodule. An empty Git-backed
  result now names the checked-out submodules on stderr, says ripr does not
  look inside them, and points at running `ripr check` from inside the
  submodule. ripr still never examines a submodule's working tree, so the
  note appears whether or not the submodule has edits (#17816).
