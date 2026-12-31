# RIPR-SPEC-0243 addendum: methods of a stream class that Node calls

**Caller reach (#23681).** In `class Up extends Transform`, no code of the project
calls `_transform`; Node does, for whoever writes to an `Up`. The walk back from
a changed function to its tests (#21293) therefore goes from such a method to
the class itself, as from its constructor: a test that makes an `Up`, or uses
code that does, is named and the finding reads `static_unknown`. The rule
relates no test, credits no oracle and offers no repair.

It holds for a class that extends `Readable`, `Writable`, `Duplex`, `Transform`,
`PassThrough` or `Stream`, by that name or as a member (`stream.Transform`), and
for `_construct`, `_read`, `_write`, `_writev`, `_transform`, `_flush`, `_final`
and `_destroy`. A method with another name, and a class that extends a class of
the project which extends a stream, are followed by name as before. A file that
puts something else in the place of the method keeps `no_static_path`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach.rs`
  (`declared_class`).
