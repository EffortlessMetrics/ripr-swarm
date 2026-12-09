<!-- section: Fixed -->
- A command-line argument that is not valid UTF-8 (a legacy-encoded file name
  passed to `--diff`, `--root`, `--out` or `--base`, or a mangled command word)
  is refused as ordinary usage with exit 2, naming the argument and saying to
  pass UTF-8 arguments (rename the file or use a UTF-8 path). It used to panic with an "internal
  error (this is a bug)" report and a backtrace (#17735).
