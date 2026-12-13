<!-- section: Fixed -->
- `ripr check` no longer refuses a change that only flips a file mode. A
  staged `chmod +x src/lib.rs` used to exit 2 with "analysis could not
  complete", which blocked the commit in the pre-commit hook. It is now a
  complete empty scope that exits 0 and still says nothing was analyzed. A
  changed binary file is still refused. A valid deletion-only or empty
  `--diff` input no longer prints "if the diff file is not a valid unified
  diff"; an empty `--diff` file or stdin now says it was empty and that
  nothing was analyzed (#17359).
