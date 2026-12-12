<!-- section: Fixed -->
- `ripr check --diff` on a Rust project that is not inside a Git repository
  (a copied starter example, an extracted archive) no longer says "could not
  validate the prerequisites for the repair start; inspect the current
  workspace and rerun `ripr check`", which a rerun could never satisfy. It
  now says the root is not inside a Git repository and names the route:
  commit the project without the change (`git init`, then commit), make the
  change, then run `ripr check` without `--diff` (#17728).
