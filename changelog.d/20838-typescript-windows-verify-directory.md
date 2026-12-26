<!-- section: Fixed -->
- On Windows, the verify command for a nested TypeScript or JavaScript package
  names the directory to run it from, as on Linux and macOS: `cwd` and
  `verify_cwd` in JSON and SARIF, and `(cd -- <dir> && ...)` in human output.
  It used to print a package-relative command with no directory (#20838).
