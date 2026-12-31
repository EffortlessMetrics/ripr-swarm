# RIPR-SPEC-0243 addendum: a whole export under its own name

**Rule 19 (#23409).** `module.exports = parse; module.exports.parse = parse;`
and `parse.parse = parse;` hand the function out twice. `require("x")` and
`require("x").parse` are then the same function, so a test that calls either
one relates to it. This holds for a declared function and for a `const` one.

The file must write that property once, at its top level and with the bare name
as the value; the write may stand in a chain (`module.exports.default =
module.exports.parse = parse`). A named binding keeps meaning a property that is
not the owner when the property may hold something else:

- it is written a second time, anywhere in the file;
- `module.exports.parse = parse` stands before `module.exports = parse`, which
  throws that object away;
- the file assigns `module.exports` a second time;
- the file writes `exports[..]` or `parse[..]`, or hands either object to
  `Object.assign`, `defineProperty` or `defineProperties`;
- outside its write, the file names the property other than to call it (it can
  be the target of a destructuring), deletes it, sets `__proto__` on the
  function, or uses `Reflect`.

The file gate of rule 19 reads the text of a regular expression as blank:
`/\\u005f|module/` spells no name.

Not read: an inline `module.exports = function parse () {}` with
`module.exports.parse = module.exports`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/owners/own_name_export.rs` finds
  the write; `owners.rs` then leaves `commonjs_whole_function` off, and
  `related_tests/commonjs_reach.rs` keeps the whole-module binding.
