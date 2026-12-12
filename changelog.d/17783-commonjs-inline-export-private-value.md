<!-- section: Fixed -->
- A private value in a CommonJS file, such as `var UNITS = /.../;`, that is
  read only by an inline export like `exports.parse = function (s) { ... }`
  now relates to the tests that call `parse` and reads `static_unknown`
  instead of `no_static_path`. `let` and `var` values are followed when the
  file never writes them again; reach through an export is never `exposed`
  on its own (#17783).
- `--format human-full` no longer prints `typescript_package_root: ` with a
  trailing space for a package at the repository root; it prints `.` as the
  JSON does (#17783).
