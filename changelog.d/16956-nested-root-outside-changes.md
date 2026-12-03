<!-- section: Fixed -->
- `ripr check` run from a nested crate that is not a workspace member no longer tells you to "edit a tracked source file" when the repository has changes outside that root. The empty-diff next action (and a stderr note for non-human formats) names the changed files and the `ripr check --root <repository top level>` command that sees them (#16956).
