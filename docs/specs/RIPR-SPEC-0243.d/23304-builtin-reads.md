# RIPR-SPEC-0243 addendum: what replaces a built-in

**One file decides for the project (#23304).** Running both versions of a function
grants no credit when a file without tests of its own may replace a built-in:
any test may load it. Real projects read built-ins in ways that look alike, so
these replace nothing:

- `Object.assign(Object.create(..), value)` writes a new object. Any other
  object that a call gives, such as `Object.getPrototypeOf([])`, still counts.
- `Math[name]` that is called or read. A write, `delete` or a loop that binds
  it still counts.
- `keyof Math` and `keyof typeof Math`, which are types.
- A global that only a comment or a text names.
- Files below `.yarn`, which hold Yarn itself and its plugins.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/replaced_builtins.rs`:
  `may_replace_a_builtin`, `is_package_manager_file`.
- `crates/ripr/src/analysis/language/typescript/literal_eval.rs`:
  `may_replace_math`.
