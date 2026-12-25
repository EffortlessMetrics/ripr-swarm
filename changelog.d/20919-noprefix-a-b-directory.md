<!-- section: Fixed -->
- `ripr check --diff` keeps a real top-level `a/` or `b/` directory in a patch written without side prefixes (`git diff --no-prefix`), instead of reporting the change on a same-named file outside it (#20919).
