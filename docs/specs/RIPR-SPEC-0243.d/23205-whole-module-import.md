# RIPR-SPEC-0243 addendum: whole-module imports in a run of both versions

**`import * as sizes` (#23205).** When ripr runs both versions of a change on
what a test writes (#22921), `sizes.total` is the export `total` of that
module, also through a barrel (`export * from "./m"`). The callers of the
changed function are found this way too (#21401).

ripr does not follow the name when a file does more with it than read its
members: a file that passes `sizes` to a function or writes through it may
change what a test sees. Neither does it follow a member named by a computed
key or a module used as a value.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/modules.rs`:
  `link_from`.
- `crates/ripr/src/analysis/language/typescript/version_run/interpreter.rs`:
  `Binding::Module`, `whole_module`.
