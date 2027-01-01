# RIPR-SPEC-0106: Error-Seam unwrap_err / expect_err Variant Binding

Status: accepted

Owner: product / swarm

Created: 2026-06-14

Linked issues:

- #1168
- #18694 (an error built in a closure or `async` block, Part C closure payloads)
- #6695 (`ok_or(Variant)?` propagation, Part C)
- #18691 (shared enum qualifier observes no family, Part B)
- #21698 (type arguments and discarded elements compare nothing, Part B)
- #23363 (grouped literals, struct field reads and literal lengths, Part B)
- #6904 (ReturnExpr enclosure: skip closure / async / nested-fn returns)
- #18664 (`Err(..)` payload shape independent of the error type's name)
- #20645 (exact error pin on the guard that returns it, Part H)

Linked PRs:

- #6786
- #18690

Support-tier impact:

- Honesty fix for Rust primary-language output: `error_path` seams backed by a
  `let err = f().unwrap_err(); assert_eq!(err, MyError::Variant)` pattern now
  correctly report `exposed` with a `strong` discriminator instead of
  `weakly_exposed`. Grip may only RISE when the assertion structurally pins the
  changed seam's exact variant. Sibling-variant, generic-error, and
  unprovable-variant assertions remain `weakly_gripped` (fail-closed).
  Claim boundaries and tier labels remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, or LSP servers.
- New `pub(crate)` functions `unwrap_err_bound_variables`,
  `is_unwrap_err_bound_error_assertion`, `contains_named_enum_variant` in
  `crates/ripr/src/analysis/extract/oracles/patterns.rs` and
  `crates/ripr/src/analysis/extract/oracles/scan.rs`.
- New `pub(in crate::analysis)` re-exports in
  `crates/ripr/src/analysis/classify/mod.rs` for `enum_variant_values` and
  `exact_error_variant`.
- `assertion_matches_probe_detail` in `classify/reveal.rs` gains an
  `error_path_variant: Option<&str>` parameter; all callers updated.
- `discriminate_evidence` in `test_grip_evidence.rs` delegates to new
  `oracle_discriminates_seam` (variant-aware) instead of plain
  `oracle_kind_matches_seam`.
- No `schema_version` bump. The `exposed` / `strong` shape is an existing
  valid output contract.
- Register this spec in `policy/doc-artifacts.toml` and `docs/specs/README.md`.

## Problem

For an `ErrorVariant` seam, the common test pattern is:

```rust
let err = f(-1).unwrap_err();
assert_eq!(err, MyError::Variant);
```

Before this PR, the `assert_eq!(err, MyError::Variant)` assertion was lexed as
`OracleKind::ExactValue` (not `ExactErrorVariant`) because the line does not
contain `Err(`. This caused:

- `error_path` seams to report `weakly_exposed` even when the test structurally
  pins the exact error variant — a false-weak rating.
- The seam to show a misleading "missing discriminator" warning when the
  discriminator is actually present.

### The defect root

`is_exact_error_variant_assertion` in `patterns.rs` required `Err(` in the
assertion line. A `unwrap_err()` binding eliminates the `Err(` wrapper:

```rust
// asserted directly (ExactErrorVariant via Err( — old path works):
assert_eq!(result, Err(MyError::Variant));

// asserted via binding (ExactValue erroneously — this PR fixes):
let err = result.unwrap_err();
assert_eq!(err, MyError::Variant);
```

## Behavior

### Part A — Recognition (both paths)

Before classifying assertions in a test body, perform a pre-pass to collect
`unwrap_err_bound_variables`: variables bound as
`let <var> [: <type>] = <expr>.unwrap_err()` or
`let <var> [: <type>] = <expr>.expect_err("…")`.

When an assertion references one of these bound variables AND contains a named
enum-variant token (`SomePath::Variant` with uppercase last component), upgrade
the oracle from `ExactValue` to `ExactErrorVariant` / `Strong`. This upgrade
applies in BOTH the lexical path (`extract_assertions` in `scan.rs`) and the
rust-analyzer path (`extract_parser_oracles` in `ra.rs`).

The same upgrade applies to the inline spelling (#12266): an equality assertion
whose one operand is the `<expr>.unwrap_err()` or `.expect_err("…")` result
itself, and whose other operand names a specific error (an enum-variant token,
an error-constructor call or a fixed payload), is `ExactErrorVariant` /
`Strong`. `assert_eq!(f(-1).unwrap_err(), MyError::Negative)` pins what
`let err = f(-1).unwrap_err(); assert_eq!(err, MyError::Negative)` pins.
Negative assertions, an opaque expected value, an unwrapped `Ok` read and a
method call on the error (`.unwrap_err().kind()`) are not upgraded.

A call bound first reads the same way (#20742): after `let actual = f(-1);`,
`assert_eq!(actual.unwrap_err(), MyError::Negative)` is upgraded when `actual`
is bound once, without `mut`, to a call's own result. A `Result` the test builds
with `Err(..)` or `Ok(..)`, a second binding of the name, and an adapter that can
replace the error are not upgraded.

An `Err(..)` constructor that is an argument of a value-supplying adapter
(`or`, `or_else`, `and`, `and_then`, `ok_or`, `ok_or_else`, `unwrap_or`,
`unwrap_or_else`, `map_err`, `map_or`, `map_or_else`, as a method or a `Result::`
path, grouped or not) never makes an assertion `ExactErrorVariant` (#12359). The
test wrote that error itself, so the assertion passes whatever the owner
returns. `Err(..)` compared directly, inside `Some(..)`, or matched with
`matches!` keeps its reading.

FAIL-CLOSED rule: when the binding is present but the assertion does NOT
contain a named enum-variant token (e.g. `assert!(err.to_string().contains(…))`),
do NOT upgrade. The classification stays at its original kind.

### Part B — Variant binding (over-credit guard, both paths)

For `ErrorPath` probes, an `ExactErrorVariant` assertion only credits the seam
when it pins the probe's SPECIFIC variant token. A sibling-variant assertion
(`CalcError::Negative`) must NOT credit a `CalcError::TooLarge` seam, even
though both share the `CalcError` qualifier token.

Implementation:

- **Diff-mode** (`classify/reveal.rs`): `error_path_variant_path` extracts the
  probe's required error path; its post-`::` uppercase component is the
  variant token. In
  `assertion_matches_probe_detail`, when the probe family is `ErrorPath` and the
  assertion kind is `ExactErrorVariant` and `error_path_variant` is `Some`, the
  match is restricted to assertions whose text contains the specific variant
  token. Without a parseable variant, fall through to the standard match.

- **Repo-exposure** (`test_grip_evidence.rs`): `oracle_discriminates_seam`
  replaces the plain `oracle_kind_matches_seam` call for grip grading.
  For `ErrorVariant` seams, it additionally calls
  `error_variant_oracle_matches_seam_variant`, which parses both the
  `RequiredDiscriminator::ErrorVariant { variant }` on the seam and the
  oracle assertion text and rejects a mismatch.

#### The shared enum qualifier observes no family (#18691)

An assertion that names the changed error's enum only through sibling
variants (`Err(PayError::Other)` against a changed `Err(PayError::Code(8))`),
whether a `matches!` pattern or an exact `assert_eq!`, shares only the enum
qualifier with the changed line. That qualifier is not counted as a token
observation for the `return_value` or any other family's row, as it already
was not for `error_path`. Other shared tokens and effect literals still count.
Before, the qualifier counted when it was longer than two characters (the
token extractor's floor), so `PayError` read `weakly_exposed` where `E` read
`reachable_unrevealed`.

#### Type arguments and discarded elements compare nothing (#21698)

The enum and variant are read from what an assertion compares. Before that
reading, on an error path or a changed `Err(..)` construction, two spellings are
removed: the type arguments of a std constructor or container
(`Ok::<u64, Error>(3)`, `Result::<u64, Error>::Ok(3)`, `None::<Error>`,
`collect::<Result<_, Error>>()`, `size_of::<Error>()`), and the elements a
literal tuple or array projection discards (`(3, Error::Empty).0`). An
`assert_eq!(level("abc"), Ok::<_, Error>(3))` then reads as the same assertion
written `Ok(3)`: the expected value is `Ok`, so it cannot observe which `Err`
variant the changed line returns.

Type arguments of an `Err(..)` or `Some(..)` construction are kept
(`Err::<u64, _>(want)`), since the compared value there is, or may hold, the
error. Type arguments of other names are kept too (`"x".parse::<Error>()`
picks the compared value's type), as are braced const arguments.

Nothing is removed unless the spelling is certain. A `<..>` without `::` counts
only when it touches a type name that no non-std path qualifies and reads as a
list of types, so `Kind::Vec < k && .. && k > Kind::Box` stays whole. A
projection is split by the parser, so the comma in `<W as C<A, B>>::f()` does
not move an element.

A tuple projection reads the same through parentheses that only group its
literal (`((3, Error::Empty,)).0`), and an array index through an integer
type suffix written right after its digits (`[a, b][1usize]`). Two more spellings discard what they name
(#23363): a struct literal read for one field keeps only that field's value
(`P { n: 3, _e: Error::Empty }.n` reads as `3`), and an array or `vec![..]`
literal read by `.len()` or `.is_empty()` compares how many elements it has,
never one of them (`[Error::Empty].len()` reads as `1`).

These stand aside, and keep their earlier reading, when the spelling is not
that plain: a struct field that a `..base` supplies or that is spelled as a raw
name (`.r#type`), a struct path with type arguments, a struct literal or a
counted or indexed array literal inside its own parentheses or block
(`(P { .. }).n`, `([a]).len()`, `([a, b])[0]`), a repeat (`[x; n].len()`), and a length taken through a slice
or an iterator. A type argument of a function the test or crate defines
(`three::<Error>()`) is kept too: its spelling does not say whether the result
holds the error.

### Part C — `ok_or(Variant)?` returns the variant from the owner (#6695)

A changed statement `let d = helper(c).ok_or(Type::Variant)?;` (or
`.ok_or_else(|| Type::Variant)?`) returns `Err(Type::Variant)` from the
owner when the helper yields `None`. The changed error's identity is that
variant, exactly as for `return Err(Type::Variant)`:

- `text::question_mark_error_variant` reads the variant only when the
  line holds exactly one `.ok_or(`/`.ok_or_else(` call at delimiter depth
  zero, its `?` directly follows the call and ends the statement, no `|`
  sits at depth zero before it, and the argument is one qualified variant
  path (upper-case final segment, optional single payload) — for
  `ok_or_else`, the body of a parameterless `||` thunk. Every other shape
  (a call or `.into()` argument, a bare imported variant name, a second
  conversion on the line, `?.field`, a closure head) reads `None`.
- The ErrorPath flow sink becomes `Result::Err(Type::Variant)` only when
  `flow::question_mark_returns_from_owner` confirms, over the masked
  owner body, that the line is the changed expression and that no
  enclosing delimiter between the owner's body brace and the line opens
  a closure (`|`), an `async`/`try`/`move`/`gen` block, a nested item
  (`fn`/`impl`/`mod`/..), a macro body (`!`), or a call argument list —
  in each of those the `?` returns from something other than the owner.
  The probe line's own statement head (the text since the last `{`, `}`
  or `;`) must pass the same plain-head test, so a braceless closure head
  on the previous line (`let f = |c|` with the `?` body below) also
  refuses. `plain_block_head` rejects any head containing `!`, so a block
  opened after a macro call on the same head fails closed too. The scan
  masks comments, strings and char literals (`'}'`), keeping lifetimes
  and labels as code.
- The sink also requires the owner's declared return type to be
  `Result<_, E>` with `E` textually equal to the variant's enum path after
  dropping one leading `crate::` or `self::` (`other::E::Bad` does not match
  an owner returning `E`). `?` converts the error through `From` when the
  owner returns another error type, so a converting owner, a
  `Result<T>`/`io::Result<T>` alias, an aliased or imported spelling of
  `E`, a `fn`-level generic parameter named `E`, or an unparsed signature
  gets no exact sink. A generic parameter declared on an enclosing `impl`
  is not visible to this lexical check.
- A line the strict `ok_or?` reader parses completes its witness only
  through that owner-checked sink. When flow refuses the sink (closure,
  converting owner, mismatched enum path), the fallback error-text sink it
  emits instead does not complete through the generic identity rule.
- The propagation witness takes the owner-checked `ok_or?` sink as an
  established edge only when the line constructs no literal `Err(..)`:
  a line with both forms gets the ordinary, unchecked error text sink and
  the ordinary edge rule.
- With that sink, the propagation witness edge is established and
  complete (the `||` thunk is the argument's own constant, not an opaque
  path), so an exact `Err(Type::Variant)` pin on the owner call can read
  `exposed`.
- Part B applies to the same variant in both modes through one identity
  owner, `text::changed_error_variant` (`exact_error_variant`, falling
  back to `question_mark_error_variant`). Diff mode: reveal's
  `error_path_variant_path` reads it, so a test pinning a sibling variant
  (`Err(Type::Other)`) does not confirm the line. When the line holds
  both a literal `Err(..)` and a terminal `ok_or(..)?` naming different
  variants, the identity is opaque (`None`); so is a line that spells
  `.ok_or` beside an `Err(..)` and names any other qualified variant
  (`Err(E::V).or_else(|_| x.ok_or(E::W))?`). Repo mode does not yet apply
  the owner error-type check (#6915). Repo mode builds `ErrorPath`
  seams only from `return` and tail expressions (and calls)
  (`syntax/ra.rs`); `has_error_path_text` recognises a return/tail
  `x.ok_or(Type::Variant)?` through the same reader (so a short enum such
  as `E::Bad` is covered), and a `let d = ..?;` statement is not a repo
  seam:
  `seam_inventory::required_discriminator_for` stores the variant as the
  `ErrorVariant` seam's identity, and
  `guarded_result_oracle_matches_seam_variant` compares a return-value
  seam's guarded pins against it, so a sibling pin does not discriminate
  those seams either.
- Repo and diff `ErrorPath` shapes from `ReturnExpr`
  (`syntax/ra.rs` `extract_parser_probe_shapes`) skip a `return` whose
  nearest enclosing fn-like ancestor inside the owner body is a closure,
  nested `fn`, or `async` block (#6904). Those returns leave that body,
  not the owner. The same ancestor filter already skips those enclosures
  for `direct_calls`. `ReturnValue` shapes are unchanged. A
  `return Err(V)` inside a closure may still leave an `Err(V)` CallExpr
  shape; `#6914` twins already drop the `return` wrapper in inventory.
  That CallExpr path is not this claim.
- Part B's sibling gate covers every assertion kind, not only
  `ExactErrorVariant`: an assertion that spells the changed error's enum
  only through sibling variant paths (an `exact_value`
  `assert!(matches!(e, Type::Other))` inside a match arm) shares just the
  enum qualifier with the changed line. It does not match an `error_path`
  probe and confirms no variant-carrying family
  (`reveal::names_only_sibling_variants`, PR #6786 review).
  Limits: the gate needs a qualified changed path (`Type::Variant`); a
  changed error spelled through an alias, `Self::Variant`, or a
  glob-imported bare variant has no enum qualifier and falls through to
  the earlier behaviour. An alternation such as
  `matches!(e, Type::A | Type::Changed)` names the changed variant and
  counts as naming it.

On an `.ok_or_else(|| Type::Variant)?` line the probe extractor also
emits a `predicate` probe, because it reads the parameterless closure head
`||` as a logical-OR operator. That probe predates this part. It keeps
reading `infection_unknown` ("no literal boundary was visible"), which is
a non-actionable unknown, not a gap, and this part does not change it.

Part B also covers the turbofish constructor: `exact_error_variant`
reads `Err::<T, E>(Type::Variant)` and `Result::Err::<T, E>(..)` like
`Err(Type::Variant)`, and the witness compares error identities with
either turbofish removed (nested generics balanced). Before,
that spelling carried no variant, so a sibling-variant pin from another
test of the same owner could confirm it and read `exposed`.

A related honesty fix: the witness's opaque-path check names an FFI
boundary only for an `ffi` identifier word (`std::ffi::CStr`, `ffi_call`),
not for the letters `ffi` inside a word, which refused every witness for
variants such as `PayError::Insufficient` (#6673).

Repo-seam grading applies the same rule to a `return_value` seam whose changed
expression is a plain `Err(Type::Variant)` construction (#11111): an exact
error-variant pin naming that same variant (with the same string-payload guard)
discriminates the return-value seam as it does the same-span error-variant seam,
so `ripr repair` no longer reports "missing evidence" for a change `ripr check`
reads as exposed. A sibling-variant pin, an `.ok_or(..)?` line and a success
payload are not credited, and the shared `oracle_kind_matches_seam_kind` is
unchanged. The effect can only move a seam toward gripped, which removes
repair candidates and never adds one.

#### Part C closure payloads — an error built in a closure or `async` block (#18694)

An `error_path` change whose error construction sits inside a closure or
`async` block of the owner builds that body's value, not the owner's. The
owner may never run the body (an uncalled `let _retry = || { .. }`), and
when it does the value leaves through the body's caller. #6904 already skips
a one-line `return Err(..)` there; the payload line of a `return Err(..)` that
rustfmt split over several lines, a tail `Err(..)` of an inline closure and
an `Ok(Err(..))` payload reached the error sink anyway, so an exact pin on
the owner's own `return Err(E::Code(8))` credited the unrelated change.

The innermost function-like node (`fn`, closure, `async` block) that the
bounded parser finds around the changed expression decides. A closure or
`async` block that is not a call argument gives the probe an unknown sink, so
propagation reads `unknown` and the finding `propagation_unknown`. A nested
`fn` keeps its existing reading. A closure or `async` block handed straight to
a call (`.map_err(|_| E::X)?`, `.ok_or_else(|| ..)`, `spawn(async { .. })`)
keeps the existing reading, because which calls run their argument is not
resolved; that is a known limit, not a credit rule. An owner body the parser
refuses keeps the existing reading. Fixture:
`err_uncalled_closure_payload_control` in the evidence-promotion honesty
corpus.

### Part D — a pin of the removed variant on the changed arm (#12110)

An `error_path` change that replaces one error variant with another on a whole
match arm (`_ => Err(E::Unknown),` becomes `_ => Err(E::Blank),`) is also seen
by an exact assertion that pins the *removed* variant, because the pin fails
once the arm yields the new one. It confirms the change only when all of these
hold: the paired old text names a different variant; the arm is one readable
line of an owner `match` that is the owner's tail expression (a `let r = match ..;`
read later may remap the error); the assertion is an exact error-variant check
(including an admitted local `assert_matches!`) naming the removed variant;
and the owner call it compares passes an input the arm selector reads as
selecting the changed arm (RIPR-SPEC-0229). A pin through an input that selects
another arm, a test that only shares the file, and a payload-carrying change
that needs the owner-return pin stay as before. The removed variant is read
from the compared operands, not a diagnostic message argument; a test that
shadows the owner with a local callable never confirms; and a credited pin
clears the new variant's obsolete missing-discriminator fact.

### Part E — a success-payload assertion on the failure seam (#12757)

The mirror of the error-pin rule above. A seam whose changed expression
constructs the failure arm of the owner's return (`Err(..)`, or `None`) is
reached only by a call that takes that exit. An exact assertion that unwraps or
compares the success payload (`f(1).unwrap()`, `.expect(..)`, `Ok(..)`,
`Some(..)`, `assert_ok_eq!`, `assert_some_eq!`) passes only when its call took
the success exit, so it cannot notice the failure arm changing: it is published
as no oracle on that seam, and it keeps its credit on the success seam
(`Ok(n)`, `Some(..)`). A pin that names the failure arm (`Err(..)`, `None`,
`unwrap_err`, `expect_err`) keeps its grade. An assertion that turns the
failure into a value (`unwrap_or*`, `ok()`, `map_err`) is read as before.
The rule is text-only over the masked assertion and can only withhold credit,
which removes repair candidates' false strong grips and never adds one.
Fixture: `ok-assertion-failure-seam` in the evidence-promotion honesty corpus.

### Part F — the `Err(..)` payload is read whatever its type is named (#18664)

A call that is the only argument of an `Err(..)` construction (`Err(E::Code(8))`,
`Result::Err(..)`, `Err::<T, E>(..)`) gets its own `error_path` probe shape,
read from the parsed call rather than its text. Before, only a payload whose
text contained `Error::` got that shape, so a multi-line
`return Err(\n    E::Code(8),\n);` payload edit was judged on the raw line
(`E::Code(8),`, plus an extra `return_value` row) when the enum was named `E`,
`Oops` or `Failure`, and on the payload call when it was named `PayError`. The
same source now classifies the same way under every name: an exact pin that
goes red on the edit reads `exposed`, and `is_err()` or a sibling-variant pin
stays below it. The argument of an `Ok(..)` payload, of a two-argument call,
of a callee merely ending in `Err` (`MyErr(..)`) and of another enum's `Err`
variant (`Outcome::Err(..)`) gets no payload shape of its own.

### Part G — a pin of the removed variant at a swapped exit (#18663)

An `error_path` change that swaps one error variant of an enum for another at
an exit (`return Err(PayError::Other);` becomes `return Err(PayError::Code(8));`)
is also seen by an exact assertion that pins the *removed* variant of the same
enum: `assert_eq!(pay(0), Err(PayError::Other))`,
`assert!(matches!(pay(0), Err(PayError::Other)))` and
`assert_eq!(pay(0).unwrap_err(), PayError::Other)` pass on the old owner and
fail on the new one. Part B bound only the new variant, so such a pin read as a
sibling pin. It now reads like a pin of the new variant when all of these hold:

- the paired old line is itself an exact construction (read by the same
  `changed_error_variant` owner) with the same enum qualifier and a different
  variant, and the changed line is the owner's only changed line (one replaced
  line, nothing else added or removed inside it);
- both names are positively declared variants: the owner's own file declares
  exactly one `enum <Qualifier>` and no other item, import, glob import or
  item macro that may rebind that name (the `declared_enum_variants` reading),
  both the removed and the new name are variants of that enum, and the file
  holds no `const` of either name (an associated const aliasing a variant is
  not a different variant). An enum declared in another file earns no credit;
- both lines are exactly one `return Err(..);` statement (no `?`, no block);
- the changed line is the first and only statement of an `if <parameter> <op>
  <integer>` block (the same readable guard as RIPR-SPEC-0263: an immutable
  integer parameter against an integer literal or a resolved integer `const`)
  and that `if` is the first statement of the owner's body: between the body's
  opening `{` and the `if` there is only whitespace and comments (masked text),
  however the lines break. Any earlier statement, even a harmless `let`, means
  no credit (deliberate narrowing: such a statement could rebind the input or
  panic, abort or return before the guard);
- the owner is a free or inherent function whose name
  no other indexed function shares, in a workspace the index read completely;
- every owner call in the pinning test is a readable direct call whose integer
  literal argument makes the guard true: with
  the guard as the owner's first statement, such an input runs the changed
  line first and returns its value, so the pin that passes on the old owner
  (`Err(PayError::Other)`) fails on the new one (`Err(PayError::Code(8))`);
- the pinning test holds no inequality or negation naming the removed variant
  (`assert_ne!`, `!matches!`, `assert!(!..)` over `Enum::Removed`);
- the assertion is an exact error-variant oracle, one operand of which is
  exactly the bare owner call (optionally followed by `.unwrap_err()`) and the
  other of which spells the removed variant as `Enum::Variant` without an
  or-pattern or guard, with no foreign import, same-named function in the
  test's package or local shadow;
- the expected operand is the variant and nothing else (`Err(E::Code(8))`,
  not `Err(E::Code(8)).or(Ok(1))`);
- the pin's payload cannot disagree with the removed exit's: a unit pin of a
  unit exit, or, when the removed payload is spelled from integer literals
  only, a wildcard-only payload (`Code(_)`, `Code(..)`) or that payload itself
  (`Code(8)` for a removed `Code(8)`). A different value, a name or an expression may
  fail on the old exit too and is not read, and neither is a payload that
  holds a string, a char or a comment;
- the test's body is exactly that one `assert!` or `assert_eq!` statement and
  nothing else, since any other statement (a second assertion, a `panic!`, an
  `unwrap()`, a helper call) may fail on the old owner too, and no indexed
  function is named `Err` or `Ok`.

Known limits, each needing a test that already fails on the old owner or an
equality the diff itself rewrites: a guard bound read from a `const` that the
same diff changes, and a hand-written `PartialEq` the same diff makes always
true, are not detected.

Unknown or undecidable is no credit. An opaque guard (`if flag`, `if a == 0 &&
b`), an input that misses the guard, a guard that is not the owner's first
statement and a variant name that is not a declared variant are not credited, even when the owner's other routes (a callee, a `const`, a
type alias, an `impl From`, a macro, a fn item passed by name) may yield the
removed variant: the credit does not search for the removed variant elsewhere;
it needs the input to reach the changed line as the owner's first action. A pin of any third
variant, a negative assertion naming the removed variant (`assert_ne!`,
`!matches!`: it passes on the new owner), an old line of another enum or that
is not an exact construction, a payload-only edit of one variant, and a pin
whose owner call is only a piece of a larger expression stay below `exposed`
exactly as before. A credited pin clears the new variant's obsolete
missing-discriminator fact (as Part D). The guarded `match` form and repo mode
(which reads only the current source and has no old text) are unchanged. The same line's `return_value` finding reads the same pin under the same
conditions, so the swap reads `exposed` on every finding of the line, as a
pin of the new variant does (#20036).

### Part H — a guard that returns the pinned error (#20645)

In repo mode a `predicate_boundary` seam accepts value assertions only, so an
exact error pin never graded one. A guard whose arm only returns an error
(`if grams > 30_000 { return Err(QuoteError::TooHeavy); }`) could then not be
closed by the boundary test the repair asks for. An `ExactErrorVariant`
assertion now discriminates such a seam, and shows that the change reaches the
returned value, when all of these hold:

- the changed comparison is the whole condition of exactly one `if` in the
  owner, outside any loop, closure or `async` block;
- one arm of that `if` only returns `Err(Type::Variant ..)` or `Err` of a plain
  string literal, by `return` or as the owner's tail;
- the assertion names that variant with the same string payload, or that
  message, and offers no alternative (`Err(E::V) | Ok(_)`);
- the owner cannot return the same error without the guard: every other exit is
  a written-out `Ok(..)` or an `Err` of another variant or message, with no `?`
  and no macro; or the variant is declared once in the workspace, the guard is
  its only construction outside a test's own body, and nothing the owner may
  call leads back to it. Names are followed through every workspace function and
  macro that carries them, whatever the number of calls, so a trait method or a
  function passed as a value counts;
- when another type has a method of the owner's name, every call of that name in
  the test is on a value the test built as the owner's type, or is spelled
  `Type::name(..)` with that type.

FAIL-CLOSED rule: a constant or a constructor function in place of the variant,
a macro that names it, a renamed import, a `#[from]` or other generating
attribute on it, a derive on its enum that may build it (`Deserialize`,
`EnumString`), a closure or a fake in test code that builds it, or a file naming
it that does not parse refuses the pin. The
seam's kind rule is unchanged, and the asserted call must still use the boundary
input (the same-test pairing). Diff mode is unchanged.

### Part I — an error built in a conversion closure (#21938)

In `.map_err(|e| Error::Io(code(e)))?` the changed text is a bare
`Error::Io(..)`, with no `Err(..)` or `?` for Part B's variant reader. An
assertion that pins `Error::VecLength(..)` then shared the enum's name with the
change and confirmed it. Diff mode refuses that assertion as an observation of
the probe. The refusal needs every one of these; otherwise the reading is the
one the assertion has without this part.

1. The changed line builds `E::V` as the value of a `map_err` or `ok_or_else`
   closure, and that error leaves the owner unchanged: `?`, `return` or the
   body's tail, outside any closure, `async` or `try` block.
2. That line is the owner's only change, its old text differs only inside the
   constructor, and the old constructor spells an `E::` variant.
3. Exactly one `enum E` is indexed, it declares both versions' variants, and
   the owner returns `Result<_, E>`, written out or through one alias.
4. The assertion is `assert_eq!` or `assert!(matches!(..))` whose pinned value
   is another declared variant, bare or in `Err(..)` / `Some(..)`. It names
   neither version's variant and quotes no debug rendering of it (`"Io(0)"`).
5. The compared result cannot be the owner's error converted into that
   variant: it is a call of a function that mentions the owner nowhere below
   it, or a call by the owner's name that either no other same-named function
   converts (every call is handed on by `?` or as the tail), or that is made on
   a type that does not involve the owner's type.

Known limits. These still read `exposed` on a test that passes on both
versions:

- a second enum of the same name anywhere in the index (item 3 refuses);
- a pin made on another type whose name involves the owner's type, where some
  same-named function converts the error (item 5 refuses);
- a changed payload under an unchanged variant, pinned by a pattern that
  ignores the payload (`matches!(r, Err(E::Io(_)))`).

These are not read at all, and keep the earlier reading:

- `Self::V` constructors, closures other than `map_err` and `ok_or_else`, and
  an owner with a second changed line;
- a function of the owner's name that a macro generates is not seen by item 5,
  and a hand-written `PartialEq` that equates two variants is not read.

A test that the relation stage ties to the owner by name only cannot confirm a
probe. Where such a test alone pins the converted error, and the finding
earlier read `exposed` only through another test's pin of another variant, the
finding now reads below `exposed`.

## Non-Goals

- Does NOT recognize `expect_err` in a middle position (only at the end of the
  binding expression).
- Does NOT handle indirect rebinding (`let e = err; assert_eq!(e, …)`).
- Does NOT add any Rust-analyzer cross-function flow; this remains lexical.
- Does NOT change `oracle_kind_matches_seam_kind` (unchanged single source of
  truth for seam-kind ↔ oracle-kind matching used by grip grading).
- Does NOT bump `schema_version`.
- Does NOT bump crate version, publish, or touch release workflows.
- Static-language clean: all new code and output uses allowed vocabulary only.

## Required Evidence

### Fixture 1 — POSITIVE (unwrap_err_variant_positive)

- Changed seam: `return Err(CalcError::Negative)`
- Test: `let err = compute(-1).unwrap_err(); assert_eq!(err, CalcError::Negative);`
- Expected: `error_path` → `exposed`, `discriminator yes`, `exact_error_variant`

### Fixture 2 — SIBLING-VARIANT (unwrap_err_sibling_variant)

- Two error returns: `CalcError::Negative` and `CalcError::TooLarge`
- Changed seam: `TooLarge`
- Test: only pins `CalcError::Negative`
- Expected: `error_path` for `TooLarge` → NOT `exposed` (at most `weakly_exposed`)

### Fixture 3 — GENERIC (unwrap_err_generic_is_err)

- Changed seam: `return Err(CalcError::Negative)`
- Test: `let err = compute(-1).unwrap_err(); assert!(err.to_string().contains("error"));`
- Expected: `error_path` → `weakly_exposed` (generic assertion; no variant token)

### Fixture 4 — SUCCESS-PATH NO REGRESSION (existing: weak_error_oracle)

- Test uses `assert!(authenticate("").is_err())` with no `unwrap_err()` binding
- Expected: `error_path` remains `weakly_exposed` (no regression from this PR)

### Fixture 5 — BOXED WRAPPER DOWNCAST WITNESS / TYPED BINDING LIMITATION (error_variant_boxed_wrapper_downcast_witness, #3700)

Final semantics (#3700 design decision): whether a wrapper error conversion
(`callee(..).map_err(..)` over `Box<dyn Error>`) faithfully carries the
converted callee's error variant is **not statically establishable** by
lexical analysis. Three review rounds of lexical binding heuristics each
produced new over/under-credit edge cases, so the fail-closed end state the
issue sanctions is the typed static limitation
(`wrapper_error_binding_unresolved`), not a binding heuristic.

- Positive (parseable-variant path, unchanged main behavior): the typed
  `try_parse_summary` seam `return Err(ParseSummaryError::MalformedSource);`
  classifies `exposed` with `exact_error_variant` / `strong` — credited only
  through the pre-existing variant-bound path, with no wrapper heuristics.
- Wrapper `map_err(Into::into)` seams with asserting observers classify
  `weakly_exposed`, never `exposed`; lexical confirmation is refused by
  construction (every overlap between the seam expression and witness text is
  token coincidence), and the finding carries
  `static_limit_kind: wrapper_error_binding_unresolved` with limitation
  evidence naming the unresolved `Into`/`From`-through-`Box` edge. The downcast
  witness and the typed sibling test are still listed as related, but the
  emitted guidance no longer prescribes an assertion the suite may already
  contain.
- Asserting fail-closed companions in the same input stay `weakly_exposed`: a
  wrong-sibling downcast witness, an unrelated-enum downcast witness, a broad
  `is_err()`-only observer, and a stringified conversion
  (`map_err(|error| error.to_string().into())`).
- The ignored `matches!` result in `theme_summary` is not an asserting observer.
  Its wrapper `error_path` and `return_value` findings classify
  `reachable_unrevealed`, retain a `no_assertion` consumer and `unknown` / `none`
  oracle metadata, and recommend adding an assertion. Secondary missing text
  may retain the unresolved wrapper-binding context while the optional
  `static_limit_kind` and `static_limitation` fields are absent.
- Companion fixtures: `fixtures/error_variant_boxed_wrapper_fail_closed`
  (all-weak source for the wrong-sibling and unrelated-enum shapes) and
  `fixtures/error_variant_wrapper_{callee_only_pin,foreign_pin,
  wrong_receiver_pin}`. All are pinned under RIPR-SPEC-0108 with
  `must_emit_limitation` (`wrapper_error_binding_unresolved`),
  `must_not_promote`, and `maximum_class: weakly_exposed`.
- Follow-up: modeling `Into`/`From`-through-`Box` conversions so a faithful
  typed conversion can be credited is tracked as a follow-up slice (#1617
  family); until then the limitation is the honest output.

## Unit Tests

Tests in `crates/ripr/src/analysis/extract/oracles/` and
`crates/ripr/src/analysis/classify/reveal.rs`:

1. `unwrap_err_binding_recognized_and_variable_collected` — `unwrap_err_bound_variables`
   collects the bound variable name.
2. `is_unwrap_err_bound_error_assertion_upgrades_named_variant` — upgrade fires
   when assertion references bound var AND contains enum variant token.
3. `generic_assertion_on_bound_var_not_upgraded` — assertion without variant
   token stays `ExactValue`.
4. `sibling_variant_assertion_does_not_match_tool_large_probe` —
   `assertion_matches_probe_detail` with `error_path_variant = Some("TooLarge")`
   and assertion text containing only `Negative` → `(false, false)`.

## Test Mapping

| Test | Fixture |
|---|---|
| `unwrap_err_binding_recognized_and_variable_collected` | Part A recognition |
| `is_unwrap_err_bound_error_assertion_upgrades_named_variant` | Fixture 1 positive |
| `generic_assertion_on_bound_var_not_upgraded` | Fixture 3 generic |
| `sibling_variant_assertion_does_not_match_tool_large_probe` | Fixture 2 sibling |
| `question_mark_error_variant_reads_ok_or_and_ok_or_else` | Part C recognition |
| `question_mark_error_variant_refuses_every_other_shape` | Part C fail-closed shapes |
| `question_mark_ok_or_in_the_owner_body_is_a_complete_error_witness` | Part C propagation |
| `question_mark_ok_or_inside_a_closure_or_async_block_is_not_owner_propagation` | Part C enclosure negatives |
| `return_error_path_shapes_skip_closure_and_async_block` | Part C ReturnExpr enclosure (#6904) |
| `repo_inventory_skips_return_ok_or_inside_closure_or_async` | Part C repo ReturnExpr enclosure |
| `diff_skips_return_error_path_inside_closure_or_async` | Part C diff ReturnExpr enclosure |
| `ffi_boundary_is_an_identifier_word_not_a_substring` | Part C opaque-path fix |
| `exact_error_variant_reads_turbofish_and_qualified_constructors` | Part B turbofish binding |
| `error_path_arm_probe_restores_the_removed_expression_on_one_arm_line` | Part D arm view |
| `error_path_removed_variant_pinned_credited` (fixture) | Part D positive |
| `error_path_removed_variant_other_arm_not_credited` (fixture) | Part D other-arm negative |
| `error_path_removed_variant_remapped_not_credited` (fixture) | Part D remapped-result negative |
| `error_path_removed_variant_diagnostic_not_credited` (fixture) | Part D diagnostic-text negative |
| `error_path_removed_variant_shadowed_not_credited` (fixture) | Part D shadowed-owner negative |
| `an_error_built_in_a_closure_or_async_block_is_not_the_owners` | Part C closure payload positives |
| `an_error_built_in_the_owner_or_a_nested_fn_keeps_the_existing_reading` | Part C closure payload owner, call-argument and nested-fn controls |
| `closure_error_path_has_no_owner_sink_and_unknown_propagation` | Part C closure payload production sink and propagation |
| `err_uncalled_closure_payload_control` (fixture) | Part C closure payload honesty corpus row |
| `pins_of_other_variants_do_not_expose_either_closure` | Part I negative, both versionize closures |
| `a_test_that_pins_the_changed_variant_keeps_exposed` | Part I positives |
| `a_caller_or_helper_that_remaps_the_error_keeps_exposed` | Part I item 5 |
| `a_same_named_function_that_converts_the_error_keeps_exposed` | Part I item 5 |
| `issue_18663_pin_of_the_removed_variant_reads_like_a_pin_of_the_new_one` | Part G |
| `issue_18663_pin_of_a_third_variant_stays_below_exposed` | Part G |
| `issue_18663_negative_assertion_on_the_removed_variant_keeps_its_reading` | Part G |
| `issue_18663_removed_variant_still_returned_by_another_exit_stays_below_exposed` | Part G |
| `issue_18663_removed_variant_still_produced_by_a_called_helper_stays_below_exposed` | Part G |
| `issue_18663_removed_line_of_another_enum_is_not_the_old_variant` | Part G |
| `issue_18663_payload_only_change_pinned_on_another_variant_stays_below_exposed` | Part G |
| `issue_18663_swap_to_a_payload_free_variant_credits_the_removed_payload_variant_pin` | Part G |
| `issue_18663_removed_variant_reaching_the_pin_through_another_route_stays_below_exposed` | Part G |
| `issue_18663_pin_where_an_opaque_guard_leaves_the_exit_untaken_stays_below_exposed` | Part G |
| `issue_18663_pin_is_credited_only_when_the_exit_is_first_and_the_input_enters_it` | Part G |
| `issue_18663_a_statement_before_the_guard_stays_below_exposed` | Part G |
| `issue_18663_a_guard_that_is_the_first_statement_of_a_multi_line_owner_is_credited` | Part G |
| `issue_18663_a_different_variant_that_is_only_a_name_stays_below_exposed` | Part G |
| `issue_18663_an_inequality_on_the_removed_variant_in_the_same_test_stays_below_exposed` | Part G |

## Acceptance Examples

Before shows the behavior this spec corrects. It is not an example.

Before (incorrect — weakly_exposed even with exact variant test):

```
Probe
  family: error_path
  delta:  value

Static exposure
  weakly_exposed (warning, confidence 0.92)

Evidence
  - discriminator weak: Medium oracle found: property or partial structural assertion
  - related test tests/errors.rs:4 uses medium exact error variant oracle: assert_eq!(err, CalcError::Negative);
```

1. After (correct — exposed, strong discriminator):

   ```
   Probe
     family: error_path
     delta:  value

   Static exposure
     exposed (info, confidence 1.00)

   Evidence
     - discriminator yes: Strong oracle found: exact error variant assertion
     - related test tests/errors.rs:4 uses strong exact error variant oracle: assert_eq!(err, CalcError::Negative);
   ```

2. (#18663) After a swap `return Err(PayError::Other);` ->
   `return Err(PayError::Code(8));` in `pay`, `assert_eq!(pay(0), Err(PayError::Other))`
   reads `exposed` like `assert_eq!(pay(0), Err(PayError::Code(8)))`, while
   `assert_eq!(pay(0), Err(PayError::Limit))` (a third variant) and
   `assert_ne!(pay(0), Err(PayError::Other))` stay below `exposed`.

## Implementation Mapping

| Behavior | Code location |
|---|---|
| `unwrap_err_bound_variables` body pre-pass | `crates/ripr/src/analysis/extract/oracles/scan.rs` |
| `is_unwrap_err_bound_error_assertion` upgrade gate | `crates/ripr/src/analysis/extract/oracles/patterns.rs` |
| `contains_named_enum_variant` token check | `crates/ripr/src/analysis/extract/oracles/patterns.rs` |
| Lexical path upgrade (`extract_assertions`) | `crates/ripr/src/analysis/extract/oracles/scan.rs` |
| RA path upgrade (`extract_parser_oracles`) | `crates/ripr/src/analysis/syntax/ra.rs` |
| Sibling-variant guard — diff-mode | `crates/ripr/src/analysis/classify/reveal.rs` |
| Sibling-variant guard — repo-exposure | `crates/ripr/src/analysis/test_grip_evidence.rs` |
| `enum_variant_values`, `exact_error_variant` re-exported | `crates/ripr/src/analysis/classify/mod.rs` |
| Part C `question_mark_error_variant` | `crates/ripr/src/analysis/classify/text/error_variant.rs` |
| Part C owner-enclosure gate and error sink | `crates/ripr/src/analysis/classify/flow.rs` |
| Part C ReturnExpr enclosure for ErrorPath shapes (#6904) | `crates/ripr/src/analysis/syntax/ra.rs` |
| Part C closure/`async` block enclosure for the error sink (#18694) | `crates/ripr/src/analysis/classify/flow/deferred_body.rs` |
| Part C established witness edge, FFI word check | `crates/ripr/src/analysis/classify/propagation_witness.rs` |
| Part G removed-variant exit pin | `crates/ripr/src/analysis/classify/reveal.rs`, `crates/ripr/src/analysis/classifier/evidence.rs`, `crates/ripr/src/analysis/classify/arm_selection/guard_entry.rs` |
| Part I closure-built error | `crates/ripr/src/analysis/classify/reveal/closure_built_error.rs`, `crates/ripr/src/analysis/classifier/evidence.rs` |
| Spec registration | `policy/doc-artifacts.toml`, `docs/specs/README.md` |
| Traceability | `.ripr/traceability.toml` |

## Metrics

- `unwrap_err_variant_grip_raise`: `error_path` seam with exact variant
  `unwrap_err` binding → `exposed` (fixture 1).
- `sibling_variant_no_credit`: `error_path` seam for `TooLarge` not credited
  by a `Negative`-only test (fixture 2, fail-closed guard).
