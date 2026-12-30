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
- the value is not given under a condition or behind a `Proxy`, no test body
  brings the real methods back (`vi.restoreAllMocks()`, `sinon.restore()`), and a
  value for one call only (`mockReturnValueOnce`) meets one call of the owner;
- no related test may read what the mock was called with: a check whose name holds
  `called..With..` (`toHaveBeenCalledWith`, `calledOnceWithExactly`), the calls
  themselves, a snapshot of the mock, or a function call on its own line that is
  given the mock or its object.

A module mock (`vi.mock` with a factory) is outside this rule. So is a second call
of the owner that only a loop makes after `mockReturnValueOnce`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/mocked_call_argument.rs`
  reads both sides; `classifier.rs` withholds the observation when it answers.

## Test Mapping

- `crates/ripr/tests/typescript_mocked_call_argument.rs`
