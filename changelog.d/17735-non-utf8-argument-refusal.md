<!-- section: Fixed -->
- A command-line argument that is not valid UTF-8 (a legacy-encoded file name
  passed to `--diff`, `--root` or `--out`) is refused as ordinary usage with
  exit 2, naming the argument and a next step. It used to crash with an
  "internal error (this is a bug)" report and a backtrace (#17735).
