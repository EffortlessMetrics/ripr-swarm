# RIPR-SPEC-0243 addendum: a mock that ignores its arguments hides a changed argument

**Withdraw-on-proof rule (#22525).** When the edit lies inside the arguments of one
call `receiver.member(..)` and the related tests give `member` a value that does
not depend on its arguments, an exact assertion on the owner's result passes on
both versions. The finding reads `weakly_exposed` and names the argument check
that would see the change (`toHaveBeenCalledWith`).

All of this has to be read from the source, or the finding keeps its verdict:

- both versions of the line parse, the edit is inside the arguments of the same
  call on both, and the edited part holds no call, `new`, assignment, `await`,
  `yield`, function, spread, tagged template or optional chain, and no read
  through a value that may be missing;
- the receiver is a field the class does not build itself, a parameter, or an
  import, and no other receiver in the file has a call of that member;
- every test with a strong assertion has a mock of the member in reach (its body,
  its hooks, the top level, or a named function it calls): `spyOn`, `stub`,
  `vi.fn` in an object, or an assignment, with a fixed value or a function that
  reads none of its parameters;
- nothing else in that reach gives the member another value, and an owner the
  test builds is given the mocked object;
- no related test reads what the mock was called with.

A module mock (`vi.mock` with a factory) is outside this rule.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/mocked_call_argument.rs`
  reads both sides; `classifier.rs` withholds the observation when it answers.

## Test Mapping

- `crates/ripr/tests/typescript_mocked_call_argument.rs`
