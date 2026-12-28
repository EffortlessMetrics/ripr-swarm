# RIPR-SPEC-0225: Whole-value equality credit for constructed fields

Status: proposed

Owner: product / analysis

Created: 2026-10-04

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #7858 (fields of a returned array element; decision 9)
- #18826 (exact `Display` rendering of the built value; decision 15)

Linked PRs:

- None yet

Support-tier impact:

- No tier change. A Rust `field_construction` finding can read `exposed` when
  a related test compares the owner's whole result against a literal that
  names the changed field, and the type's equality is the derived one. The
  `whole_object_equality` oracle kind stops being assigned from a `{`
  character alone. Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No output schema version bump. The seam cache schema moves (1.48) because
  cached verdicts change.

## Problem

Comparing a whole returned value is the most common way Rust tests pin a
constructor:

```rust
pub fn build(n: u32) -> Config { Config { retries: n + 1, name: "x".into() } }

#[test]
fn builds() {
    assert_eq!(build(3), Config { retries: 4, name: "x".into() });
}
```

The diff changed `retries: n + 2` to `retries: n + 1`, and any wrong value
for `retries` fails this test. ripr reports one
`field_construction` finding and reads it `weakly_exposed`. The oracle is
classified `whole_object_equality` (strong), reveal matches the `retries`
token, and then activation keeps a `FieldValue` missing discriminator because
the assertion neither contains `retries: n + 1` nor reads `.retries` on the
owner result (`analysis/classify/activation.rs`,
`missing_field_value_discriminator` and `reads_owner_result_field`). The
evidence classifier downgrades the finding to weak. A real, ordinary pin is a
false gap. The "Fill spec-defined corpus cases" ledger crate reproduces it
with `Header { kind: 7, len: 3 }` against mutant truth.

RIPR-SPEC-0005 already says credit requires that "the oracle structurally
names the exact constructed field through a member access or record
field/pattern". A struct literal naming the field is a record field, so the
current behavior under-delivers that spec.

The opposite risk sits in the oracle classifier. Any `assert_eq!` or
`assert_ne!` line containing `{` is classified `whole_object_equality` with
strong strength (`analysis/extract/oracles/classify.rs` and
`patterns.rs`, `is_whole_object_equality_assertion`). A brace in a format
string or a closure qualifies. No spec governs that rule, and a derived
`PartialEq` is never checked, so a manual `impl PartialEq` that ignores the
changed field would be credited the moment field credit is added.

## Behavior

### Whole-value oracle

An assertion is `whole_object_equality` only when the parser shows an
`assert_eq!` or `assert_ne!` operand that is a struct literal, or a single
tuple-variant constructor (`Ok`, `Some`, `Err` or an enum tuple variant)
wrapping one struct literal. Braces anywhere else do not make the kind.
Assertions that no longer qualify fall to the kind their other text earns.

### Field credit

A changed `field_construction` probe for field `f` of type `T` in a struct
literal the owner returns is confirmed by a related test when all of these
hold:

1. One `assert_eq!` operand is the owner's call, admitted by the same call
   identity and execution gates as RIPR-SPEC-0197, or an immutable `let`
   binding in the same test whose initializer is that call, with no
   `&mut` borrow, shadowing or interior-mutability write of the binding
   between the call and the assertion. A `let mut` binding gives no credit.
2. The other operand is a struct literal of `T` (wrapped at most once as
   above, matching any wrapper on the owner's return; a wrapper other than
   `Ok`, `Some` or `Err` must itself be a workspace enum that meets rule 3)
   that names `f`
   explicitly with an independent expected value: an expression built only
   from literals, constants, standard-library or prelude constructors and
   conversions on them, and workspace struct, tuple-struct or enum-variant
   literals whose leaves are themselves admissible (`4`, `MAX`, `"x".into()`,
   `Some(4)`, `Retries(4)`, `Retries { n: Count(4) }`). An expected value
   that names any local binding or calls any function of the workspace
   (including a constructor function such as `Retries::new(4)`, and a
   `From`/`Into` conversion or `Default` whose impl is in the workspace)
   gives no credit, because it can carry the owner's result
   (`retries: c.retries`, `let r = c.retries; .. retries: r`,
   `retries: build(3).retries`). Functional update (`..base`) is not
   admissible at any nesting depth.
3. `T` is a workspace type with a visible `#[derive(PartialEq)]` and no
   manual `impl PartialEq for T` in the workspace.
4. The type of `f` compares by value: a primitive, `String`, `&str`, or a
   standard collection or `Option`/`Result` of such types, or a workspace type
   that itself meets rule 3 and whose own field types meet this rule,
   recursively. Any manual `PartialEq` anywhere in that type tree refuses
   credit. No attribute on `f`, `T` or a type in that tree changes equality
   (for example `educe` or `derivative` ignore attributes).

Then activation clears the `FieldValue` missing discriminator for `f` and the
finding may read `exposed`, subject to every other stage.

RIPR-SPEC-0197 rule 6 (clone field pins, #6692) consumes rules 3 and 4 for a
field of a hand-written `Clone::clone` literal compared with its own receiver.
The "No credit" list below, including its bounded separate-binding rule, governs
this spec's literal comparisons; it does not govern rule 6's receiver, whose
independence rule 6 gates itself.

### No credit

The finding does not read `exposed` from whole-value equality when:

- the literal omits `f` through `..base`, or through `..Default::default()`
  outside decision 7's one manual literal `Default`;
- the expected value comes from a helper outside decision 7, an alias, or a
  separate binding outside decision 5's adjacent immutable literal
  admission; it stays `observation_unverified`;
- the compared call is not the owner;
- the assertion is `assert_ne!`: it keeps the `whole_object_equality` kind
  but gives no field credit, because inequality with one wrong value does
  not pin the right one;
- `T` or the type of `f` has a manual `PartialEq`, comes from outside the
  workspace, or its equality cannot be seen (aliases, generics,
  macro-generated types, equality-changing attributes).

A single-field read of the changed field (`assert_eq!(c.retries, 4)`) keeps
crediting as today. A read of a sibling field (`assert_eq!(c.name, "x")`)
keeps the `FieldValue` missing discriminator.

A repo-wide field seam (`ripr check --format repo-exposure-json`) has no diff,
so the current owner is the one version it reads. Two assertions that name the
field give it no strong grip (#7894):

- the owner call is compared with a record whose field value the current owner
  provably does not compute for the call's literal arguments
  (`assert_eq!(build(3).expect("config"), e)` with `retries: 99` where the
  owner computes 4). The call may stand in the assertion, bare or behind
  `.unwrap()` / `.expect(..)`, or be bound first; the record may be bound or
  inline. Such a test fails on the code as it stands. A value the closed
  integer subset cannot compute keeps its reading.
- the field is read on the result of another indexed function that has no call
  path to the owner (`let _ = build(3); assert_eq!(alternative(3).retries, 4);`).
  This applies only where the owner returns the record that holds the field: a
  record the owner stores can be read back through another function, so it
  keeps its reading. A result passed on through locals keeps it too
  (`let c = build(3); let d = wrap(c); assert_eq!(d.retries, 4);`): the
  assertion loses credit only when no value it reads may derive from a call
  that can run the owner.

A direct field literal (`assert_eq!(build(3).retries, 99)`, either operand
order, or through a once-bound owner call `let c = build(3);
assert_eq!(c.retries, 99)`) is read with the same closed field evaluation
as a whole-record literal (#22063). The pin withholds credit when neither
diff version (diff mode) or the current owner alone (repo mode) provably
computes that literal for the call's arguments. Matching the new value keeps
credit; matching only the old value still separates the versions in diff
mode and withholds in repo mode; unknown call arguments keep today's credit.

### Decisions

Steven delegated these choices on 2026-10-04 ("make reasonable documented
decisions and proceed"). Each records the adopted option, why, and the
rejected alternative. Any can be reversed later without touching the rest.

1. **Credit whole-value literals at all.** Adopted: yes, as above. This is
   what RIPR-SPEC-0005's "record field/pattern" wording implies.
2. **Wrapper depth.** Adopted: one level (`Ok(T { .. })`). Rejected:
   none, which keeps `parse()`-style tests as gaps.
3. **Equality gate.** Adopted: derived `PartialEq` on `T` and on the
   field's type, fail closed otherwise. When the gate refuses, the finding
   keeps its `FieldValue` missing discriminator and stays a gap
   (`weakly_exposed`); the #5416 unknown-not-a-gap rule 3 does not withhold
   it, because a missing discriminator is named. Rejected: a new
   withholding route with its own `static_limit_kind`, so a refused equality
   gate reads as an analyzer limit instead of a gap.

4. **First implementation scope (2026-10-07, false-verdict push before
   0.11).** Field credit is an owner-return pin
   (`OwnerReturnPin::establish_whole_value_field`), so rule 1's call
   identity and execution gates are RIPR-SPEC-0197's own. Adopted, each
   narrower than the text above and failing closed:
   - the owner's tail is the literal, or `Ok(..)`/`Some(..)` around it
     matching a declared `Result`/`Option` return; a workspace enum wrapper
     is not read yet, so example 14 is refused at the wrapper;
   - the body has no `return` and no macro that may hide an exit, and `?`
     only around a wrapped tail; the changed field's value evaluates on every
     input;
   - a `let` binding of the owner call counts only when the test names the
     binding exactly twice (the `let` and the compared operand), which also
     refuses examples 12, 13 and 15;
   - an expected field value may be a literal (negated too), a tuple or
     array of admissible values, a CamelCase variant or struct constructor of
     such values, or a string literal's `.to_string()`,
     `.to_owned()`, `String::from(..)` or (for a `String` field) `.into()`;
     constants are refused, since a `const` may be computed by a workspace
     `const fn`; generic types and `.into()` inside nested constructors are
     refused too. `String::from(..)` counts only when `String` names the
     standard type workspace-wide: a workspace `mod String`, type, fn,
     const, static, trait, macro or variant of that name, a rename to it, or
     a non-std `use` of it refuses the pin, because the shadowed `from` can
     return the owner's own field and both compared operands then move
     together (#7066 review);
   A field read inside the braces of an expected literal no longer clears the
   `FieldValue` missing discriminator (example 12, which had read `exposed`).
   The parser-backed `whole_object_equality` classifier change is not part of
   this step: field credit parses the expected literal itself, so a brace
   elsewhere cannot earn it.

5. **Adjacent expected literal binding (2026-10-14).** Example 5 admits
   `let e [: T] = T { .. }; assert_eq!(c, e)` when the immutable plain
   identifier is named exactly twice in the test body (its declaration and
   this complete operand), the declaration is the immediately preceding
   statement in the test's own block, and this exact assertion is established
   as executed. The declaration has no attributes, `ref`, subpattern or
   `let ... else`. The initializer must pass the same independent-field,
   wrapper, type and derived-equality gates as an inline literal. Both
   operand orders are admitted. Expected bindings in helper-loaned assertions,
   aliases, mutable/overwritten/shadowed bindings, intervening statements and
   unresolved flow remain refused. This is separate from #7105's refusal of
   an actual-side field read inside braces, which remains unchanged.

6. **Unwrapped `Ok`/`Some` tails and their early exits (2026-10-14).**
   Beside an `Ok(T { .. })` tail, an early `return Err(..)` is admitted, and
   beside a `Some(T { .. })` tail an early `return None`: each exits with the
   variant the tail does not build, as `?` already does, so every `Ok`/`Some`
   the owner returns is the tail literal. Any other `return` (another
   `Ok(..)`, a call, a method chain on `Err(..)`) still refuses, and so does
   an early exit when a workspace file may rebind `Err`/`None` (a `fn Err`,
   a `use .. as Err`), as the tail's `Ok`/`Some` already must not be. The test may
   then compare `owner(..).unwrap()` or `owner(..).expect("..")` (one plain
   string-literal message), inline or through rule 1's once-used `let`, with
   the bare literal `T { .. }`: both panic on `Err`/`None`, so a passing
   comparison reads the `Ok`/`Some` payload, and the expected literal is
   checked as `Ok(T { .. })`/`Some(T { .. })` against every other gate.
   `unwrap_or*`, a computed `expect` message, an unwrapped bare-tail owner and
   an unwrapped value compared with a wrapped literal give no credit. Rejected:
   leaving early-`Err` owners refused, which kept the common
   `let r = ship(..).unwrap(); assert_eq!(r, Receipt { .. })` shape a false
   gap (ledger-receipt-remaining).

7. **Literal helpers and literal `Default` bases (2026-10-14).** An expected
   operand `helper()` reads as the literal its helper returns when `helper`
   is the workspace's only `fn helper`, a free function (file or module
   level) without attributes, `async` or generics, whose body is exactly a
   bare struct literal, and every mention of the name in every file is
   followed by `(`. A literal `T { .., ..T::default() }` (or
   `..Default::default()`) reads as `T` with each omitted field taken from
   the workspace's only `fn default` in an impl of `T`, a manual
   `impl Default for T` whose body is exactly a bare `T { .. }`/`Self { .. }`
   literal without its own base, when the workspace does not rebind
   `Default`. A derived `Default`, a second `default` for `T`, an attributed
   or generic impl, a helper or `default()` with statements, a field with an
   attribute (`#[cfg(..)]`) in either literal, an `r#` helper name, a name
   a macro may declare, or any workspace glob `use` rooted outside `crate`,
   `self`, `super` and the workspace packages (standard library included,
   since the index cannot list what it binds) or passing through a segment
   that is not a workspace `mod` (`extern crate other as ext;` then
   `use self::ext::*;`) gives no credit. `fn r#default` counts as a
   `default`. Both forms apply to the test's own
   `assert_eq!` operands, not to `==` conditions or borrowed
   check-helper assertions. The substituted literal then passes every rule 2 gate, so the
   changed field still needs an independent value, whether written in the
   test or in the helper or `default()`. Rejected: keeping examples 6 and 7
   `weakly_exposed`, which reported a missing discriminator for tests that
   kill both runtime mutants (spec0225-wv-expected-helper,
   spec0225-wv-functional-update-default).
8. **Literal variant-field patterns (#6578, 2026-10-15).** A pattern
   assertion (`assert_matches!`, `debug_assert_matches!`, or
   `assert!(matches!(..))` whose whole condition is the `matches!` call) in
   a test without `#[should_panic]` also clears `FieldValue` for `f` when its
   scrutinee is exactly a direct call of the owner (bare or path-qualified,
   optionally borrowed) whose arguments are all literals, so the test
   cannot hand the owner a variant value it built, and that settles on the
   owner under the RIPR-SPEC-0197 same-name call-identity rule (when that
   rule builds no identity, only a bare or `crate`/`self`/`super` path that
   the test file does not import from another crate, and only when no
   other production function shares the owner's name, since
   `other::owner(..)` may name a foreign namesake and the identity is also
   absent for layouts it cannot classify); a foreign glob `use` of a path
   outside the workspace packages (when the file does not also explicitly
   import the owner callee from the workspace) defeats the fallback the same
   way a named foreign import does; its pattern names the variant of the
   struct literal holding the changed initializer, with the same last path
   segment and, when both spell one, the same enclosing segment, exactly
   once; that group binds `f` to a literal (integer, float, `bool`, `char`
   or string, never a range); the pattern holds no `|` alternative and no
   `if` guard; the test body spells no `Name {` head outside its pattern
   assertions; and the owner's literal is the only `Name {` (or
   `Name::<`) head for that variant name in the indexed source outside
   executable test bodies and enum declarations, so the pattern cannot
   observe a value a helper (test-module helpers included), a `From` impl,
   a `const` or `static`, a `macro_rules!` body or a same-named variant of
   another enum built. A whole match-arm pattern (`Name { .. } =>`, or
   `Err(Name { .. }) =>`) builds nothing and does not count (#20616); an
   `if let`, a guarded arm or an alternative spelling the head still counts
   and refuses (fail-closed);
   so does each rename of the variant name in the indexed source
   (`use E::Name as Other;`, #17873), because `Other { .. }` then builds
   the variant with no `Name {` head and a test that never reaches the
   owner's literal can still match the pattern;
   a macro that builds `Enum::$v { .. }` or `Enum::$v(..)` from an
   identifier parameter counts one more head for each non-assertion macro call
   that passes the bare variant name (`bad!(Name)`, #18242); the reading is
   textual, so a macro building another enum's same-named variant also
   refuses, and a macro never called with the name changes nothing;
   the builder may be path-qualified (`Enum::$v`, whatever follows it) or
   a whole `$v:path`/`$v:ty` fragment followed by its fields, whitespace
   between the tokens does not matter, a call in a test body counts like a
   test-side literal, and only the std assertion macros are excluded by
   exact name; code the index never reads (`include!`, derive, proc-macro
   or build-script output) and identifiers glued by `paste!` are outside
   this rule's evidence. A literal pattern compares by value
   without `PartialEq`, so rules 3 and 4 do not apply. A wildcard
   (`f: _`), a binding (`f: p`), a range (`f: 0..5`), `..` without `f`, a
   guard, an alternative,
   another variant, a same-named variant of another enum, a scrutinee that
   is not the owner call (`r`, `owner(..).map(..)`), and `assert_eq!`
   (governed by rules 1-4) give no pattern credit. Rejected: crediting a
   pattern that names `f` in any form, which would credit `f: _`
   (lib-assert-matches-variant-field-pinned moves gap to credited; the
   `{ .. }`, `pos: _`, guarded and alternative controls stay unconfirmed).

9. **Fields of a returned array element (2026-10-15, #7858).** When the
   owner is a free function whose whole body is one array literal of struct
   literals of the same type, none with a `..base` and no attribute anywhere
   in the array (a `#[cfg]` element may be compiled out and shift every
   later index), and the changed field `f` is built in exactly one element
   `k`, a related test pins `f` of element `k` when all of these hold:

   - the struct is declared exactly once in the owner's file, in the
     owner's own inline module (a local item takes the name from every
     import, so a macro-generated type or a decoy in another module cannot
     stand in), with no attribute beyond derives, docs and lint levels, no
     generic parameter and no attribute on an enclosing module, and no other
     indexed file declares a type of that name;
   - `f` is declared once, without attributes, as a primitive integer
     (`u8`..`u128`, `usize`, `i8`..`i128`, `isize`) that no workspace type,
     alias, rename or foreign import rebinds in the owner's file, and no
     workspace macro may declare: every file parses, every item-level macro
     call names a macro the workspace defines (or `thread_local!` or
     `compile_error!`), and no macro body or argument that holds `struct`,
     `enum`, `union` or `type` also holds the name or a `$` metavariable.
     So `==` against an integer literal is the built-in comparison and not
     a workspace `PartialEq`. Both forms also need the closed workspace
     the membership bullet below defines: a workspace macro (`use .. as $n`),
     an outside crate's macro or a module in a directory the index skips
     (`src/fixtures/`) may otherwise declare a local `u32`. An outside
     procedural macro's output is not read; a derive or attribute macro that
     declares a type named after a primitive is outside this decision;
   - for the indexed pin above, a sibling element's matching field built from
     anything other than a literal or plain path refuses the pin (blocks,
     calls and non-plain arithmetic), and an owner or element type that ends
     the process before the assertion (`std::process::exit` in the owner or
     in a `Drop`) is outside the pin (#8084);
   - separately, a `return_value` probe on the same owner shape demotes from
     `exposed` to `weakly_exposed` when any struct field initializer or
     non-record array element may exit during array construction (blocks,
     calls, macros and similar exit-capable shapes); where that exit always
     runs, the owner is an exiting helper and the return value reads
     `reachable_unrevealed` (#19595). Ordinary arithmetic on
     literals and paths does not demote (#8084,
     `crates/ripr/src/analysis/classifier/evidence/tests.rs::a_sibling_field_that_may_exit_keeps_return_value_below_exposed`);

   - the owner's name is the name of no other indexed function, because the
     owner call is matched by name and a nested module's `super::rows` or a
     test file's local `fn rows` could take it;
   - the test's only attribute is exactly `#[test]` (an empty attribute
     list, as the lexical fallback and harness-registered tests carry,
     gives no credit), and no token of its body, macro arguments included,
     is `return`, `break`, `continue` or `?`, and it declares no item;
   - the pinning assertion is the test's first statement (or its tail),
     preceded at most by a plain immutable `let` of the owner call and, for the
     element alias below, the alias `let`, that the whole test body binds
     nowhere else, so nothing can rebind the receiver,
     exit or settle the test before it runs;
   - the receiver is that binding or a direct call of the owner by name (or
     `super::`, `crate::`), the call's arguments are literals or paths, and
     the shared free-call binding authority that targeted owner selection
     uses (`targeted_free_call_reaches_owner`) places the call on the owner:
     no `const`, `static`, import or item in the test's scope takes the
     name. The receiver's own `let rows = rows(..)` is read with its binding
     renamed, since the call runs before the binding takes the name;
   - the macro is a bare `assert_eq!` or `assert!` (a qualified path may be
     any crate's macro), and the shared assertion-context validator that
     owner pins use admits the assertion on that line (a local or imported
     rebinding of the macro, an unresolved module composition or an escape
     the oracle scan models refuses it);
   - it is `assert_eq!(recv[k].f, literal)`, in either order, with `k` an
     integer literal, or the same read through one alias the test binds
     right after the receiver (or as the first statement when `recv` is a
     direct owner call): `let r = &recv[k];` then
     `assert_eq!(r.f, literal)` (a plain immutable binding, a shared borrow
     at the probed element's literal index of the receiver or a direct owner
     call, named neither like the owner nor like the receiver, and bound
     nowhere else in the test; `&mut`, `mut r`, a move out of the index and
     another element's index give no credit); or `assert!(recv.iter().any(|r| r.f == literal))`
     (`into_iter`, literal first, no message), where every other element
     builds `f` from a decimal integer literal different from `literal`,
     every literal in range for `f`'s type (an out-of-range literal under
     `overflowing_literals` wraps onto another value), and the workspace is
     closed for iteration: every package holding an indexed file depends
     only on others of them, through plain unrenamed `path` dependencies
     (directly or through `[workspace.dependencies]`), none is a proc-macro
     library, and no manifest `[patch]`/`[replace]` or `.cargo` configuration
     sits between them and the root; the workspace defines no macro
     (`macro_rules!` or `macro`); every `.rs` file under each such package
     (its own `target/` aside) is indexed, with no symbolic link and no
     target `path` in its manifest, since the index skips directories such as
     `fixtures/` that a nested or non-root module may still compile; every indexed file parses, nothing sits outside
     the index (no non-UTF-8 source, include limitation, `include!` macro
     however qualified, or attribute naming `path`, `cfg_attr` included),
     every `use`, macro path and attribute path is rooted in `std`, `core`,
     `alloc`, `crate`, `self`, `super` or a workspace package, there is no
     `extern crate`, no macro body or argument holding `use`, `extern` or
     `include`, no `fn $name` in a macro, and
     every `fn iter`, `fn into_iter` or `fn any` (comments skipped) is an
     indexed free, local or inherent function. An outside crate's trait or a
     generated method could otherwise make the membership iterate something
     other than the returned elements. Most real workspaces import outside
     crates, so both forms credit only small closed ones.

   The membership needs the last condition because it holds through any
   element: with `[Row { total: 33 }, Row { total: a + b }]`,
   `rows(30, 3).iter().any(|r| r.total == 33)` passes whatever the second
   element holds, so it observes nothing. A computed sibling, an index of
   another element, `all`, `!=`, an ordering, a negated membership, a typed
   or pattern closure parameter, a `let mut` or shadowed receiver, a
   `#[should_panic]` or `#[ignore]` test, an assertion message, a statement
   before the assertion (a macro that may rebind the receiver,
   `std::process::exit`), a locally defined `assert_eq!`, a method owner, a
   `const rows: fn(..)` in the test module, a trait `iter` on the array
   (written plainly, behind a comment, or by a macro), an outside crate's
   trait, a `#[path]` module (also behind `cfg_attr`), a macro body that
   imports, a qualified `std::include!`, a wrapping sibling literal, a
   `#[cfg]` element,
   a field type with its own `PartialEq`, a macro that declares a type
   named after the field's primitive or is handed `fn` to write `iter`, an
   item-level macro the workspace does not define, any outside or renamed
   dependency (`alloc = { package = .. }`) and a decoy declaration of the
   struct all keep the `FieldValue` missing discriminator. Owner calls get the same
   same-name import and cross-package defeats as reveal's owner pins. A
   `vec![..]` owner, a `let r = &rows[1]` or `let [_, r] = rows` read and a
   collected scalar owner are not covered. Rejected: crediting any
   `.any(|r| r.f == literal)` on the owner's result, which credits the
   decoy. Verdict-corpus case `spec0231-oracle-any-field-eq-literal`
   (RIPR-SPEC-0231 example 28's membership on a returned array) moves from
   gap to credited.

10. **Associated constructors (2026-11-19, #15345).** Decision 4 kept the
    whole-value field pin off associated functions (`T::new()`), leaving
    `assert_eq!(Cfg::new(), Cfg { retries: 3, .. })` a gap while the same
    line's return value read `exposed`. Adopted: an inherent associated
    function's field pins through RIPR-SPEC-0172's `T::name(..)` call
    identity, the one its return value already uses, so the test must name
    the owner's own type through a direct import; a bare `name(..)`, another
    type's `U::name(..)` and a glob import stay refused, and every
    owner-side gate above is unchanged. The closed-owner check that refuses
    a literal neither version computes reads the admitted `T::name(..)` call
    as the `name(..)` it resolves to, so
    `assert_eq!(Cfg::fresh(3), Cfg { retries: 7, .. })` against
    `retries: n + 1` (was `n + 2`) stays `weakly_exposed`. Rejected: a
    separate parser for associated-call literals beside the owner pin.

11. **Field reads on a value the test built (2026-11-29, #16551).** A
    `.field` read named like a changed field confirmed it from a value that
    was not the owner's result where the assertion read it: a `for p in
    [Point { .. }]` loop, `let (p, _) = (Point { .. }, 0)`, `p = Point { .. }`
    or `mem::replace(&mut p, Point { .. })` after `let p = shift(3)` read
    `field_construction` and `return_value` `exposed`, and `return_value`
    did so for `q.lift` on a hand-built `q` too. Adopted: one reading of what
    a local holds, followed from its nearest visible `let` through later
    binders and whole-value writes (`activation::holding_after`). It is
    `owner` (built from the owner's result or a name derived from it),
    `foreign` (only literals, struct literals, `Some`/`Ok`/`Err`,
    `default()`, macros and field reads on those) or `unknown` (a bare
    local, an index, a helper's result, any other lowercase call such as an
    associated function `Point::new(3)` or a method `p.shift()` that may
    delegate to the owner, a closure or nested `fn` parameter, another
    `&mut` loan, a write in a block that may not run). The owner-result field read credits only
    `owner`; the return-value token for a changed literal field is dropped
    only for a read on a local shown `foreign`
    (`activation::field_read_known_foreign`), so a read through a helper, an
    alias, a tuple pattern, a closure argument or an index keeps the credit
    it had. A binder whose scope closed before the read (`for p in [..] {
    .. }` then `p.lift`) leaves the owner's value. Rejected: requiring the
    return-value read to be proven on the owner's result, which turned eight
    reads that do catch the edit (`let p = make()`, `let q = p;`, `for p in
    [shift(1), shift(2)]`, `let (p, n) = (shift(3), 1)`, `vec![shift(3)]`
    then `v[0].lift`, ...) into gaps. Known limit: a struct pattern that
    binds a name spelled like a later literal's field label
    (`let Point { lift: _, .. } = p; let p = Point { lift: 1, .. }`) reads
    the literal as owner-derived and keeps the credit, as before.

    Inside a top-level assertion, an immediately applied single-parameter
    closure or a match arm can project that same field from a fresh input.
    When the other compared operands are literals or such projections,
    the comparison supplies no evidence for the owner. The input must
    be a record of literals or a locally established primitive-field
    derived default. A captured receiver, owner argument, custom default,
    guard or computed fallback can still carry the changed value.

    A top-level `for` loop may introduce a differently named receiver. Its
    first assertion can compare a field on that binder with a literal, even
    when no earlier `let` names the binder. If every array entry constructs
    that field independently under the same record/default rules, the
    comparison supplies no changed-field evidence. An owner-fed array,
    earlier statement in the loop, or comparison with the owner's field
    keeps its existing credit.

12. **Exact equality on a wrapped variant or struct literal (2026-12-08,
    #17428).** Rules 1-6 read a struct literal the owner returns bare or in
    `Ok`/`Some`; decision 8 reads a pattern assertion. Neither read
    `assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }))` against
    an `Err(InvalidChar { .. })` tail, or
    `assert_eq!(check_pair(b"ag", 2).unwrap_err(), DecodeError::InvalidChar
    { c: 'g', index: 3 })` against an early `return Err(DecodeError::InvalidChar
    { .. });` whose literal opens on the line before the changed initializer,
    so both kept the `FieldValue` gap although the comparison fails for the
    changed field. Adopted: an `assert_eq!` (either operand order, a message
    allowed) in a test without `#[should_panic]` also clears `FieldValue`
    for `f` when every one of these holds:
    - one operand is a direct owner call on literal arguments (byte strings
      and byte literals count) that settles on the owner exactly as in
      decision 8, optionally followed by one `.unwrap_err()` or `.unwrap()`;
    - the struct or struct-variant literal holding the changed initializer
      (its head may sit on an earlier line) is a `return` value or the
      owner's tail, bare or directly inside one `Err`/`Ok`/`Some`;
      a literal bound to a local, passed to a call or followed by a method
      chain is not read;
    - after the call's adapter (`unwrap_err` removes `Err`, `unwrap` removes
      `Ok`/`Some`; any other pairing refuses) the other operand is exactly
      the same wrapper around one `Path { .. }` literal whose path agrees
      with the constructed one as in decision 8 and which gives `f` a
      literal value;
    - the constructed and the written path both resolve to workspace types
      whose equality, and that of every type they embed, is derived (the
      shared RIPR-SPEC-0228 hand-written-`PartialEq` scan);
    - the changed initializer's base and head values both evaluate, through
      the shared bounded value-transfer evaluator, over the call's literal
      arguments to two different values, and the expected literal is one
      of them. Every parameter the initializer reads must be a plain,
      non-`mut` name the owner body names on the changed line only, so no
      rebinding or write can change it first. A literal both versions
      compute (equivalent at the input), one neither computes, or an
      initializer reading a local or an unevaluated operation gives no
      credit;
    - the test body spells no `Name {` head outside constructor-shaped
      `assert_eq!`/`assert_ne!` operands and pattern assertions, and the
      owner's literal is the only production `Name {` head (decision 8's
      count, which now skips `struct Name {` declarations as it skips enum
      bodies). The owner may return the variant from other places too
      (#20616, rust-hex `val`): each such literal must itself be a returned
      literal that spells `f`, and its `f` must evaluate at the call's literal
      arguments to a value other than the pinned one, so the compared value
      can only come from the changed literal. One that gives the pinned value,
      or whose value is not settled, keeps the gap.
    `assert_ne!`, `assert!(a == b)`, an expected value from the owner or a
    helper, `..` without `f`, a different variant or a same-named variant of
    another enum, a mismatched wrapper and a hand-written `PartialEq` give no
    credit. Rejected: reading the wrapper loosely, which credits
    `Ok(InvalidChar { .. })` against an `Err` construction; and crediting
    without the both-versions evaluation, which credits a change equivalent
    at the test's input. Known limit: an owner whose initializer reads a
    local, or a test that reaches the owner through a helper, keeps the gap.

13. **A positional read of an unchanged tuple-struct operand (2026-12-10,
    #18866).** `impl Size { fn kb(n: u64) -> Size { Size(n * 1024, n + 1) } }`
    (was `n`) read `return_value` `exposed` for
    `assert_eq!(Size::kb(2).0, 2048)`: the type name `Size` in the
    assertion's call path shared a token with the changed line. Operand `0`
    holds the same value on both versions, so the test passes on both.
    Adopted: for a `return_value` probe whose old and new lines are each one
    call of the same constructor path, `Self` or the owner's impl type, with
    the same two or more operands, the positions whose token text differs
    are the changed operands
    (`tuple_operand_read::changed_tuple_operands`). An assertion whose
    compared operands call the owner at least once and read every such call
    at once through `.K` for an unchanged `K`
    (`tuple_operand_read::reads_only_unchanged_operands`) gives up its token
    confirmation, and the finding keeps `weakly_exposed`. A read of a changed
    operand, the result compared whole, a method or helper applied to it, a
    bound result, a free-function owner and every other constructor shape
    keep their earlier reading. Rejected: following a `let` binding of the
    result here, which today reads `weakly_exposed` without this gate.
    Known limit: a free function returning a tuple struct is not read.
14. **The old initializer reads its `let`s from the old owner (2026-12-11,
    #19190).** The closed-owner check that refuses a pinned literal neither
    version computes (decision 6, #12394 item 5) read the changed field's
    old initializer from the diff but the straight-line `let`s above it from
    the new owner. When one diff also changed such a `let`, the old value was
    a mixture of versions: `let k = 1; minor: k + 1` to `let k = 2; minor: k`
    (2 on both sides) read old 3, so a pin of 3 neither version computes
    looked like the old value and read `exposed`; `let k = 5; minor: k` to
    `let k = 2; minor: k + 1` (5 then 3) read old 2, so the honest pin of 5
    matched neither and was refused.

    Adopted: the exact old reading only adds refusals; every refusal main's
    mixed reading gives is kept. When the field line is not the owner's only
    changed line, the old `let`s are also read from the old owner, rebuilt by
    putting every changed line up to the field line back to the removed line
    it replaces (the reader never reads past the field line), and a pin is
    refused when either reading refuses it. When that old prefix is not
    shown (an added or removed line in it with no positional replacement, a
    paired old line outside the owner, a removed line in it left unpaired)
    and the new field line reads in the closed subset, the pin is refused for
    every pinned value; the same holds when the old owner is shown but does
    not read where the mixed reading did, or its field line does not hold
    the whole old initializer (a wrapped `minor: k` over `+ 4,`). These
    refusals do not depend on the mixed reading existing (an old field line
    naming a `let` only the old owner has reads nothing mixed). An exact old
    owner that cannot run the test's call (a parameter count the call does
    not fit, a step or a straight-line `let` above the field that leaves the
    integer range) refuses a pin the new version provably misses. Diff
    shapes read by meaning: a block that removes one line and whose first
    added line is the field line (a comment added directly under the field)
    pairs that line with the field, and an unpaired removal the diff places
    at the owner's first line (a comment deleted over the signature) is not
    counted.

    Adopted (2026-12-19, #19572): crediting a pin main's mixed reading
    refuses because only the changed field matches is allowed when the whole
    old owner provably passes the test. The proof from rounds 8 to 11 is kept
    (shorthand siblings pinned to the call's arguments, every old `let`
    provably running, prefix lines equal to the new ones outside `let`s, the
    returned literal holding the field, no owner line after the field changed),
    and round-12 refusal shapes remain refusals (a chain of literal-only `let`s
    that overflows `i32`, `MIN % -1`, a statement on the function or literal
    opener line, plus every shape rounds 8 to 11 already refused). The honest
    old-value pin in `fixtures/whole_value_earlier_let_old_pin` reads
    `exposed`. An unshown old prefix still refuses every pin; so do an old
    last field without a trailing comma and an old field line carrying a
    comment when the proof cannot be formed.
15. **An exact `Display` rendering of the built value (2026-12-10,
    #18826).** `assert_eq!(format!("{}", T::new(1, 2, 3)), "1.2.3")` (or
    the same through a plain non-`mut` `let name = T::new(..);` whose name
    the test mentions only in the binding and in that one assertion) pins a changed integer field when all of
    these hold, and otherwise the gap stays: the owner is already admitted by this spec's whole-value
    gates (so `T` has derived `PartialEq`, one unwrapped struct-literal
    tail); the diff changes the owner's one line and no other line of it
    (the old constructor is then the new one with that line swapped back; an
    earlier changed `let` would pair the new binding with the old field
    line); the diff changes no line of any file holding `T`'s definition or its
    `Display` impl other than that one constructor line (a changed
    template, argument order, printed field or field type would make the
    "before" rendering a mix of the old constructor and the new formatter;
    any other changed line of those files, comments included, refuses, and
    a diff whose per-file line counts were not computed credits nothing, and
    the counts are computed only when the adapter sees every section of the
    diff: a `--path`/`--exclude`/`scope` filter that dropped a section, a
    ripr-artifact or Git LFS pointer file set aside, a generator-header skip,
    a parser limitation, or a deleted, binary, submodule, symlink or truncated
    section leaves the counts absent, since a file the adapter never saw would
    read as unchanged; the constructor's own file must also be counted at
    exactly one added and one removed line before any other file is trusted
    to read as unchanged);
    `T` has exactly one `Display` impl, the standard one,
    uncfg-gated, in a parsed file (and no cfg may drop, as a whole, a file
    holding the impl or `T`'s definition: a gated `mod display;` on the
    chain that compiles it or an inner `#![cfg(..)]` refuses, since the impl
    read is then not known to be the one the test's build compiles; every
    such file must also compile into the one crate target the constructor's
    file does, so an impl in a stray file of another target is not read as
    the type's), whose
    `fmt` is only
    `write!(f, "<template>", ..)` with plain `{}` placeholders (`{{` and
    `}}` are literal braces), every argument spelled exactly `self.<field>`
    (or `&self.<field>`) and every such field a primitive integer; `T` is
    declared once, has no competing `to_string`, and `write!` is not
    rebound (a `#[macro_use]` or the nightly `decl_macro` feature name anywhere in
    the workspace refuses, and so does
    a `macro_rules` whose defined name is not a plain identifier, such as
    `macro_rules! $name` inside another macro or a raw `r#write`, since either can define a
    `write!` the rebinding scan does not see; both are read as raw text, so
    a mention in a comment refuses too; a glob import from outside the
    crate and the standard library in the formatter's file is refused by
    the related-test glob checks and again here). The diff must also leave every ancestor module
    file of those files alone (the crate root, `<dir>.rs` and `<dir>/mod.rs`
    above them; the constructor's own file keeps its one changed line): a
    `write!` definition or import removed there was the one the old
    formatter ran. A printed field whose
    current line names the changed field as a whole word is not read as
    unchanged: that covers a sibling initialized on the replaced line, and
    also withholds when a sibling's own line merely mentions the changed
    field. The `.to_string()` spelling is not credited (2026-12-11
    publication review): method resolution may pick a `to_string` other than
    `ToString`'s, so the assertion passes on both versions. A trait in scope
    with a by-value `to_string(self)` and a blanket impl wins over
    `ToString::to_string(&self)` with no impl naming `T`, and an inherent
    `to_string` may be written by a macro or sit in a file the index skips.
    Four review rounds tried a per-type check, two workspace hazard scans
    and a parser-backed allowlist of the test's file; each still credited a
    test that could not notice the change (a re-export behind an attribute,
    a dependency whose library is named `core`, a local `mod core;`, a
    macro-written inherent method). Ruling these out needs the call
    resolved, which this analysis does not do, while `format!("{}", ..)`
    names `Display` itself. Crediting `.to_string()` stays open on #18826.
    The text is then rendered exactly: every printed field is read
    by the closed owner subset for the call's literal arguments on the old
    and the new constructor (the changed field from the diff, the others
    from their unchanged initializers, a shorthand `minor,` reading as
    `minor: minor`; the shared initializer reader now reads the shorthand
    for this spec's other closed-field rules too), each value is printed in decimal into the template, and
    the expected operand, a plain string literal, must equal exactly one of
    the two renderings while the renderings differ (the convention of
    `ClosedChange::pin_discriminates`: the old or the new value, either
    direction). An expected text equal to neither rendering, an empty one,
    a printed field the closed reader cannot evaluate, a `Display` that
    does not print the field, reads it conditionally, through an expression
    or by delegation, a flagged or `{:?}` placeholder, `assert_ne!`,
    `contains`, `starts_with`, a `{:?}`/derived-`Debug` rendering, a value
    not built by the changed owner, a test that expects a panic and a call
    whose arguments make the two versions agree stay `weakly_exposed`.
    Derived `Debug` is not credited (its output is not modelled). The
    repo-wide seam audit has no second version, so it credits nothing here.
    Tests are read as they stand in the current tree: a test the same diff
    adds or edits is the subject, with no separate "before" reading of it.

## Required Evidence

- The reproduction above reads `exposed`.
- The manual-`PartialEq` control (equality ignores `retries`) does not read
  `exposed`.
- A derived or computed `Default` base, dependent/overwritten
  expected bindings, a computing helper and the non-owner control do not
  read `exposed`.
- The adjacent independent expected literal binding reads `exposed`; unchanged
  literal `4` rejects both `retries: n + 2` and `retries: n` runtime controls.
- A brace inside a format string in an `assert_eq!` message does not produce
  `whole_object_equality`.
- Golden drift: every finding that gains `exposed` names a literal with the
  changed field; every finding that loses `whole_object_equality` is listed
  with the kind it now carries.

## Non-Goals

- No reasoning about `PartialEq` bodies.
- No credit for `Debug`, `Display` or snapshot comparisons (other authorities).
- No change to `return_value` owner-return pins (RIPR-SPEC-0197).
- No credit for nested struct literals more than one level deep.

## Acceptance Examples

The diff changes `retries: n + 2` to `retries: n + 1` in `build`; `Config` derives
`PartialEq` unless stated.

1. `assert_eq!(build(3), Config { retries: 4, name: "x".into() })`: `exposed`.
2. Same, with `impl PartialEq for Config { fn eq(&self, o: &Self) -> bool { self.name == o.name } }`:
   not `exposed`.
3. `assert_eq!(parse("3"), Ok(Config { retries: 4, name: "x".into() }))`,
   `parse` the owner: `exposed`. Under decision 6, `parse` may also
   `return Err(..)` early, and `assert_eq!(parse("3").unwrap(), Config { retries: 4, name: "x".into() })`
   reads `exposed` too.
4. `let c = build(3); assert_eq!(c, Config { retries: 4, name: "x".into() })`: `exposed`.
5. `let c = build(3); let e = Config { retries: 4, name: "x".into() }; assert_eq!(c, e)`:
   `exposed` under decision 5's adjacent immutable binding gates.
6. `assert_eq!(build(3), expected())` with `fn expected() -> Config { Config { retries: 4, name: "x".into() } }`:
   `exposed` under decision 7. A helper that computes or calls the owner:
   `weakly_exposed`.
7. `assert_eq!(build(3), Config { name: "x".into(), ..Config::default() })` with a manual
   `impl Default for Config` returning `Config { retries: 4, name: String::new() }`:
   `exposed` under decision 7. With a derived `Default`: not `exposed`.
8. `assert_eq!(other(), Config { retries: 4, name: "x".into() })`, `other` not the owner: not `exposed`.
9. `let c = build(3); assert_eq!(c.name, "x")`: `weakly_exposed`, `FieldValue`
   missing discriminator kept.
10. `assert_ne!(build(3), Config { retries: 9, name: "x".into() })`: `weakly_exposed`, no field credit.
11. The owner writes `retries: Retries(n + 1)`; `retries` of type `Retries(u32)` with `impl PartialEq for Retries { fn eq(&self, _: &Self) -> bool { true } }`,
    test `assert_eq!(build(3), Config { retries: Retries(4), name: "x".into() })`:
    not `exposed`.
12. `let c = build(3); assert_eq!(c, Config { retries: c.retries, name: "x".into() })`:
    not `exposed`.
13. `let mut c = build(3); c.retries = 4; assert_eq!(c, Config { retries: 4, name: "x".into() })`:
    not `exposed`.
14. The changed literal is in `wrap(n)`, the owner, which returns
    `Wrapped::One(Config { retries: n + 1, name: "x".into() })`; `Wrapped`
    has `impl PartialEq for Wrapped { fn eq(&self, _: &Self) -> bool { true } }`;
    test `assert_eq!(wrap(3), Wrapped::One(Config { retries: 4, name: "x".into() }))`:
    not `exposed`.
15. `let c = build(3); let r = c.retries; assert_eq!(c, Config { retries: r, name: "x".into() })`:
    not `exposed`.
16. The owner writes `retries: Retries { n: Count(n + 1) }`; `retries` of type `Retries { n: Count }` where only
    `Retries` derives `PartialEq` and `Count(u32)` has the manual
    `impl PartialEq for Count { fn eq(&self, _: &Self) -> bool { true } }`,
    test `assert_eq!(build(3), Config { retries: Retries { n: Count(4) }, name: "x".into() })`:
    not `exposed`. The same test with `#[derive(PartialEq)]` on `Count` in place of the manual impl reads
    `exposed`.

## Test Mapping

- Public API/runtime: `crates/ripr/tests/whole_value_expected_binding.rs`
  checks exact field/owner identity, independent literal controls, compiling
  field mutations and dependent/shadowed/overwritten expectations.
- Decision 8: `crates/ripr/tests/variant_field_pattern.rs` (public API:
  the literal pattern reads `exposed`; open, wildcard, guarded,
  alternative and range patterns, a variant a helper, `const` or macro
  also builds, a test-module helper building it, a non-literal call
  argument and a `#[should_panic]` test do not; foreign glob imports without
  an explicit own-package owner import do not) and the unit tests in
  `crates/ripr/src/analysis/classify/variant_field_pattern.rs`; verdict
  corpus `lib-assert-matches-variant-field-pinned`.

- Existing: `fixtures/observation_verified_field_construction`,
  `fixtures/observation_unverified_field_construction`,
  `fixtures/rust_field_construction_token_coincidence`.
- Verdict corpus: 17 cases `spec0225-*` in
  `fixtures/rust-verdict-corpus/cases/`, one per buildable acceptance
  example, each naming its example in its reasoning and labeled with runtime
  mutant truth.
- Honesty corpus: `rust_owner_pin_whole_value_string_from_shadow` in
  `fixtures/evidence-promotion-honesty-corpus/corpus.json`, the
  should-stay-`weakly_exposed` control for the `String::from` shadow
  refusal (#7066 review).
- Decision 9: `crates/ripr/tests/returned_element_field_pin.rs` (the
  membership and index pins read `exposed`; the `total: 33` decoy, a
  computed sibling, another element's index, a shadowed receiver, a faked
  or skipped assertion, a nested module's same-name `rows`, a callable
  `const`, a trait `iter`, a `#[cfg]` element, a custom `PartialEq`, the
  open-world memberships and a decoy struct declaration keep the gap)
  and the unit tests in
  `crates/ripr/src/analysis/classify/element_field_pin.rs`.
- Decision 10: `an_associated_constructor_pins_its_whole_value_field` in
  `crates/ripr/src/analysis/classify/owner_pin/tests.rs`, the fixture
  `fixtures/rust_whole_value_associated_constructor_field` and its control
  `fixtures/rust_whole_value_associated_constructor_unpinned_field`.
- Decision 11: `a_field_read_is_foreign_only_on_a_value_the_test_built` and
  the #16551 rows of
  `a_field_overwritten_before_the_assertion_is_not_the_owner_field` in
  `crates/ripr/src/analysis/classify/activation/tests.rs`; fixtures
  `fixtures/rust_field_construction_long_field_name_loop_shadow`,
  `fixtures/rust_return_value_field_read_on_other_value` and the credited
  control `fixtures/rust_return_value_field_read_through_alias`, with their
  honesty-corpus rows. The assertion-operand cases are
  `fixtures/rust_field_construction_closure_operand_shadow` and
  `fixtures/rust_field_construction_match_operand_shadow`. The two closure
  controls pass an owner result directly or through a custom default.
- Decision 12: the unit tests in
  `crates/ripr/src/analysis/classify/variant_field_pattern/equality/tests.rs`;
  fixtures `fixtures/rust_err_variant_field_whole_equality` (credited) and
  `fixtures/rust_err_variant_field_whole_equality_other_variant` (control),
  with their honesty-corpus rows.
- Decision 13: the unit tests in
  `crates/ripr/src/analysis/classify/reveal/tuple_operand_read/tests.rs`; fixture
  `fixtures/rust_tuple_struct_unchanged_operand_read` and its credited
  control `fixtures/rust_tuple_struct_changed_operand_read_exposed`, with
  their honesty-corpus cases.
- Decision 14: `crates/ripr/tests/closed_reader_mixed_versions.rs` (nineteen
  public-path tests: main's refusal of an old-value pin kept whatever the
  siblings, old `let`s or literal shape, refused unpinned values, the
  equal-valued rewrite's class, unshown old owners including an old-only
  `let` and a pure deletion above the field, a wrapped old initializer (also
  over a renamed `let`), an old signature the call does not fit and an old
  version that panics on the call (also in a `let` the field does not
  name), and lines inserted after the field, directly under it, or deleted
  above the signature keeping the exact reading; disabling the kept mixed
  refusal makes five of them fail, and each other mechanism was shown to fail
  its own test when disabled in the review round that added it, before the
  mixed refusal was kept, which may now also cover some of those cases),
  `an_old_field_line_reads_through_the_old_let` in
  `crates/ripr/src/analysis/classify/owner_value/tests.rs`, and fixtures
  `fixtures/whole_value_earlier_let_mixed_pin`,
  `fixtures/whole_value_earlier_let_unshown_old_pin`,
  `fixtures/whole_value_earlier_let_old_only_let`,
  `fixtures/whole_value_wrapped_old_renamed_let` and
  `fixtures/whole_value_earlier_let_unshown_old_pin` and the other refusal
  fixtures must not promote; `fixtures/whole_value_earlier_let_old_pin` reads
  `exposed` (#19572), with its honesty-corpus row.
- Decision 15: `crates/ripr/tests/display_field_pin.rs` (the exact
  `format!("{}")`, reversed and `let`-bound renderings read
  `exposed`, and so do escaped-brace templates and the new-side rendering;
  an expected text equal to neither rendering, a template without the field,
  an unevaluable printed field, a `should_panic` test, a second changed line
  in the constructor, formatters that skip, condition, delegate, flag or
  compute the field, weak assertion shapes, a `{:?}` rendering, agreeing
  arguments, a literal-built value, another type, a second `Display`, a
  `Display` file a cfg may drop and every `.to_string()` spelling keep the
  gap).
- Planned: oracle classifier unit tests for braces outside struct-literal
  operands.

## Implementation Mapping

- `crates/ripr/src/analysis/extract/oracles/classify.rs` and `patterns.rs`:
  parser-backed `whole_object_equality`.
- `crates/ripr/src/analysis/classify/activation.rs`: clear `FieldValue` for a
  named field in an admitted whole-value literal.
- `crates/ripr/src/analysis/classify/variant_field_pattern.rs`: decision 8's
  literal variant-field pattern, consumed by `activation.rs`.
- `crates/ripr/src/analysis/classify/variant_field_pattern/equality.rs`:
  decision 12's exact equality on a wrapped literal, consumed by
  `activation.rs`.
- `crates/ripr/src/analysis/classify/owner_pin/expected_binding.rs`: bounded
  adjacent expected binding admission before the existing literal gates.
- `crates/ripr/src/analysis/classify/owner_pin.rs`: reuse call identity and
  execution admission (`establish_whole_value_field`, `whole_value_tail`,
  `WholeValueField::admits`, `bound_owner_initializer`); decision 6 adds
  `returns_other_variant` and `unwrapped_call`, covered by
  `an_unwrapped_ok_tail_with_early_err_returns_pins_its_field`. Decision 7
  adds `expected_item_literal` in `expected_binding.rs`, covered by
  `an_expected_helper_or_default_base_reads_as_its_literal`.

- `crates/ripr/src/analysis/classify/owner_pin/display_field.rs`: decision 15's
  formatter reading and exact rendering (`display_pin`, `DisplayPin::pins_rendering`), consumed by
  `establish_whole_value_field` and `admits_candidate` in `owner_pin.rs`.

- `crates/ripr/src/analysis/classify/element_field_pin.rs`: decision 9
  (`observes_returned_element_field`), consumed in
  `crates/ripr/src/analysis/classifier/evidence.rs` where it clears the
  `FieldValue` missing discriminator next to reveal's owner-pin credit.
- `crates/ripr/src/analysis/classify/reveal/tuple_operand_read.rs`: decision 13,
  consumed by the token-confirmation narrowing in
  `crates/ripr/src/analysis/classify/reveal.rs`.

## Metrics

- `field_construction_whole_value_credit`: findings confirmed by a whole-value
  literal naming the changed field.
- `whole_object_equality_lexical_only`: assertions that earned the kind from a
  brace alone; must be zero.
