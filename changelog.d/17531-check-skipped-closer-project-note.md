<!-- section: Fixed -->
- `ripr check` run from inside a Python package or JavaScript workspace below a Cargo workspace (or below the Git top level) now prints a stderr note naming that project and the `--root` value that analyzes it, when the resolved root does not analyze that language. Before, the changed files were only reported as not analyzed (#17531).
